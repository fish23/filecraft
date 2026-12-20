//! FC-PACK-01 (ENOSPC): packing, unpacking and writing into a ZIP on a disk that fills up (a tiny
//! tmpfs in a private mount namespace). Nothing half done is published and nothing is left over.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;

use filecraft_engine::{Context, Engine};
use filecraft_testkit::TempDir;
use serde_json::{Value, json};

fn run(engine: &mut Engine, command: &str, params: Value) -> Value {
    let req = json!({"schema": 1, "request_id": "t", "command": command, "params": params}).to_string();
    serde_json::from_str(&engine.execute_json(&req)).unwrap()
}

fn loc(p: &Path) -> Value {
    json!({"kind": "local", "path": p.to_str().unwrap()})
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// Bytes that do not compress.
fn noise(n: usize) -> Vec<u8> {
    let mut x = 0x1234_5678_9abc_def1u64;
    std::iter::repeat_with(|| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x.to_le_bytes()[0]
    })
    .take(n)
    .collect()
}

/// Takes all space but `leave` bytes.
fn fill(mnt: &Path, leave: u64) {
    let p = mnt.join("ballast");
    let mut f = std::fs::File::create(&p).unwrap();
    while std::io::Write::write_all(&mut f, &[0u8; 4096]).is_ok() {}
    let full = f.metadata().unwrap().len();
    f.set_len(full - leave).unwrap();
}

fn no_space(v: &Value) -> bool {
    let code = |e: &Value| matches!(e["code"].as_str(), Some("no_space" | "insufficient_space"));
    code(&v["error"]) || v["data"]["failed"].as_array().is_some_and(|f| f.iter().any(|f| code(&f["error"])))
}

#[test]
#[ignore = "child process of these tests"]
fn pack_child() {
    let Ok(spec) = std::env::var("FC_PACK") else { return };
    let mut it = spec.split('|');
    let (scenario, src, mnt) = (it.next().unwrap(), PathBuf::from(it.next().unwrap()), PathBuf::from(it.next().unwrap()));
    let mut e = Engine::new(Context::headless_cli());
    e.set_zip_write(true);
    // Files so many that names and headers do not fit, while their content does (the check
    // before the start passes).
    let many = |dir: &Path, n: usize| {
        std::fs::create_dir_all(dir).unwrap();
        for i in 0..n {
            let name: String = noise(i + 100)[i..].iter().map(|b| format!("{b:02x}")).collect();
            std::fs::write(dir.join(name), noise(i % 7)).unwrap();
        }
    };
    match scenario {
        "pack" => {
            many(&src.join("tree"), 600);
            for name in ["x.zip", "x.tar.gz"] {
                let _ = std::fs::remove_file(mnt.join("ballast"));
                fill(&mnt, 16 << 10);
                let before = names(&mnt);
                let v = run(&mut e, "archive.pack", json!({"sources": [loc(&src.join("tree"))], "dest": loc(&mnt), "name": name}));
                assert!(no_space(&v), "{name}: {v}");
                assert_eq!(names(&mnt), before, "{name}: no archive and no staging file");
            }
        }
        "unpack" => {
            let files: Vec<Value> = (0..40)
                .map(|i| {
                    let p = src.join(format!("{i:02}"));
                    std::fs::write(&p, noise(100)).unwrap();
                    loc(&p)
                })
                .collect();
            for name in ["x.zip", "x.tar.gz"] {
                let v = run(&mut e, "archive.pack", json!({"sources": files, "dest": loc(&src), "name": name}));
                assert_eq!(v["status"], "ok", "{v}");
                let dest = mnt.join("out");
                std::fs::create_dir(&dest).unwrap();
                std::fs::write(dest.join("00"), "mine").unwrap();
                fill(&mnt, 40 << 10);
                let v = run(&mut e, "archive.unpack", json!({"source": loc(&src.join(name)), "dest": loc(&dest), "on_collision": "skip"}));
                assert!(no_space(&v), "{name}: {v}");
                let out = names(&dest);
                assert!(out.len() > 1 && out.len() < 40, "{name}: some fit: {out:?} {v}");
                assert!(out.iter().all(|n| n.len() == 2), "{name}: no staging files: {out:?}");
                assert_eq!(std::fs::read_to_string(dest.join("00")).unwrap(), "mine");
                for n in &out[1..] {
                    assert_eq!(std::fs::read(dest.join(n)).unwrap(), noise(100), "{name}: {n} is whole");
                }
                for n in 0..40 {
                    std::fs::write(dest.join(format!("{n:02}")), "").unwrap();
                }
                std::fs::write(dest.join("39"), "mine too").unwrap();
                let v = run(&mut e, "archive.unpack", json!({"source": loc(&src.join(name)), "dest": loc(&dest), "on_collision": "overwrite"}));
                assert!(no_space(&v), "{name}: {v}");
                assert_eq!(std::fs::read_to_string(dest.join("39")).unwrap(), "mine too", "{name}: never replaced by a file cut short");
                std::fs::remove_dir_all(&dest).unwrap();
                std::fs::remove_file(mnt.join("ballast")).unwrap();
            }
        }
        "into_zip" => {
            std::fs::write(src.join("a.bin"), noise(60 << 10)).unwrap();
            std::fs::write(src.join("b.bin"), noise(60 << 10)).unwrap();
            let v = run(&mut e, "archive.pack", json!({"sources": [loc(&src.join("a.bin"))], "dest": loc(&mnt), "name": "x.zip"}));
            assert_eq!(v["status"], "ok", "{v}");
            let before = std::fs::read(mnt.join("x.zip")).unwrap();
            fill(&mnt, 64 << 10);
            let dest = json!({"kind": "archive", "container": loc(&mnt.join("x.zip")), "entry": "/"});
            let v = run(&mut e, "file.copy", json!({"sources": [loc(&src.join("b.bin"))], "dest": dest, "on_collision": "skip"}));
            assert!(no_space(&v), "{v}");
            assert!(std::fs::read(mnt.join("x.zip")).unwrap() == before, "the archive is as it was");
            assert_eq!(names(&mnt), ["ballast", "x.zip"]);
        }
        _ => unreachable!(),
    }
}

fn on_a_tiny_disk(scenario: &str) {
    let (src, mnt) = (TempDir::new("pack-src"), TempDir::new("pack-mnt"));
    let script = format!(
        "mount -t tmpfs -o size=400k fc {} && exec {} pack_child --exact --ignored --nocapture --test-threads=1",
        mnt.path().display(),
        std::env::current_exe().unwrap().display()
    );
    let out = Command::new("unshare")
        .args(["-rm", "sh", "-c", &script])
        .env("FC_PACK", format!("{scenario}|{}|{}", src.path().display(), mnt.path().display()))
        .output()
        .expect("unshare is needed for the ENOSPC tests");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "child failed:\n{text}");
    assert!(!text.contains("ZipWriter"), "a library writes over the screen:\n{text}");
}

#[test]
fn packing_onto_a_full_disk_leaves_nothing() {
    on_a_tiny_disk("pack");
}

#[test]
fn unpacking_onto_a_full_disk_keeps_whole_files_only() {
    on_a_tiny_disk("unpack");
}

#[test]
fn writing_into_a_zip_on_a_full_disk_keeps_the_archive() {
    on_a_tiny_disk("into_zip");
}
