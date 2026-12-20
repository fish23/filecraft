//! FC-MCP-02, FC-FILE-04: `notifications/cancelled` ends a running search, also inside a large
//! archive, and drops a request that still waits. A cancelled request gets no response.
#![cfg(target_os = "linux")]

mod common;

use std::io::Write;
use std::time::{Duration, Instant};

use common::{Mcp, home, modern_meta};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn call(id: Value, tool: &str, arguments: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": {"name": tool, "arguments": arguments, "_meta": modern_meta("filecraft-test", "1.0")}})
}

fn cancel(id: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id, "reason": "enough"}})
}

/// A gzip stream that takes long to read through: 300 MiB of noise after an empty ustar start.
fn slow_tar_gz(path: &std::path::Path) {
    let mut gz = std::process::Command::new("gzip")
        .arg("-1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::fs::File::create(path).unwrap())
        .spawn()
        .unwrap();
    let mut out = gz.stdin.take().unwrap();
    let mut h = [0u8; 512];
    h[..5].copy_from_slice(b"noise");
    h[100..107].copy_from_slice(b"0000644");
    h[124..135].copy_from_slice(format!("{:011o}", 300u64 << 20).as_bytes());
    h[136..147].copy_from_slice(b"00000000000");
    h[156] = b'0';
    h[257..265].copy_from_slice(b"ustar\x0000");
    h[148..156].copy_from_slice(b"        ");
    let sum: u64 = h.iter().map(|&b| u64::from(b)).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    out.write_all(&h).unwrap();
    let mut x = 88_172_645_463_325_252u64;
    let block: Vec<u8> = (0..(4 << 20) / 8)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x.to_le_bytes()
        })
        .collect();
    for _ in 0..75 {
        out.write_all(&block).unwrap();
    }
    out.write_all(&[0u8; 1024]).unwrap();
    drop(out);
    assert!(gz.wait().unwrap().success());
}

#[test]
fn a_cancelled_request_ends_at_once_and_is_not_answered() {
    let t = TempDir::new("mcp-cancel");
    let root = t.dir("root");
    t.file("root/in/a.txt", b"");
    slow_tar_gz(&root.join("in/z.tar.gz"));
    let mut mcp = Mcp::spawn(&home(&t), t.path(), &["--root", root.to_str().unwrap(), "--read-root", "./in", "--write-root", "./in"]);
    let dir = |p: &str| json!({"kind": "local", "path": p});
    let find = json!({"command": "file.find", "params": {"root": dir("/in"), "mask": "*.txt", "include_archives": true, "max_seconds": 60}});
    // How long it takes when nobody interferes.
    let start = Instant::now();
    mcp.send(&call(json!("whole"), "execute", find.clone()));
    assert_eq!(mcp.recv()["id"], "whole");
    let whole = start.elapsed();
    // The scan is kept once read: a changed archive is read again.
    std::fs::File::options().write(true).open(root.join("in/z.tar.gz")).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    // One running (its batch would go on to make a directory), one waiting; both cancelled.
    let start = Instant::now();
    let mkdir = |name: &str| json!({"command": "file.mkdir", "params": {"parent": dir("/in"), "name": name}});
    mcp.send(&call(json!(1), "batch", json!({"commands": [find, mkdir("after")], "on_error": "continue"})));
    mcp.send(&call(json!(2), "execute", mkdir("waiting")));
    std::thread::sleep(whole / 10);
    mcp.send(&cancel(json!(2)));
    mcp.send(&cancel(json!(99)));
    mcp.send(&cancel(json!(1)));
    mcp.send(&call(json!(3), "execute", mkdir("third")));
    let v = mcp.recv();
    assert_eq!(v["id"], 3, "only the third is answered: {v}");
    assert!(!v["result"]["isError"].as_bool().unwrap_or(false), "the next request is not cancelled: {v}");
    assert!(start.elapsed() < whole / 2 + Duration::from_millis(200), "{:?}; a whole search takes {whole:?}", start.elapsed());
    assert!(root.join("in/third").is_dir());
    assert!(!root.join("in/after").exists() && !root.join("in/waiting").exists(), "nothing more was done");
}
