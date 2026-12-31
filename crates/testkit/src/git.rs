//! Offline Git server fixtures (SPEC §17.4, GIT-AUTH-10): a source repository built with the
//! system `git` and a fake `ssh` that logs its argv and runs the remote command
//! (`git-upload-pack '<path>'`) locally. No network, no sshd.

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::TempDir;

/// 300 000 deterministic pseudo-random bytes (`big.bin`).
pub fn big_content() -> Vec<u8> {
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    (0..300_000)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// The non-UTF-8 file name in the fixture.
pub const LATIN1_NAME: &[u8] = b"caf\xe9.txt";

/// The system `git` (a build requirement, README).
pub fn system_git() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH");
    std::env::split_paths(&path).map(|d| d.join("git")).find(|p| p.is_file()).expect("system git in PATH")
}

/// Runs the system `git` for fixtures only, isolated from the developer's configuration.
pub fn fixture_git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new(system_git())
        .args(["-c", "user.name=Fixture", "-c", "user.email=fixture@example.com", "-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_DATE", "2026-12-12T12:00:00+01:00")
        .env("GIT_COMMITTER_DATE", "2026-12-12T12:00:00+01:00")
        .output()
        .expect("run fixture git");
    assert!(out.status.success(), "fixture git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).expect("utf-8").trim().to_owned()
}

/// What the fake `ssh` does instead of serving.
pub enum SshMode {
    Serve,
    HostKeyUnknown,
    HostKeyChanged,
    Denied,
}

/// A "server" repository reached through the fake `ssh`:
///
/// - commit `c1` on `main` (tags `v1` annotated, `light` lightweight): `d/a.txt`, `big.bin`
///   (300 000 bytes), `run.sh` (executable), `link` → `d/a.txt`, a non-UTF-8 name, gitlink `sub`;
/// - commit `c2` on `dev`: adds `dev.txt`.
pub struct GitServer {
    pub src: PathBuf,
    pub c1: String,
    pub c2: String,
    /// The fake `ssh` program.
    pub ssh: PathBuf,
    log: PathBuf,
    mode_file: PathBuf,
}

impl GitServer {
    /// Builds the repository in `tmp/<name>` and its fake `ssh` in `tmp/bin/ssh-<name>`.
    pub fn new(tmp: &TempDir, name: &str) -> GitServer {
        GitServer::new_in(tmp.path(), name)
    }

    /// [`GitServer::new`] under any directory `root`. The fake `ssh` runs the remote command in
    /// `root`, so the scp form `git@fakehost:<name>` (a relative path) reaches it too: a fixed
    /// address for scenarios typed as keys (G.0R step 3).
    pub fn new_in(root: &Path, name: &str) -> GitServer {
        let put = |rel: &str, content: &[u8]| -> PathBuf {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().expect("parent")).expect("fixture dir");
            std::fs::write(&p, content).expect("fixture file");
            p
        };
        let src = root.join(name);
        std::fs::create_dir_all(&src).expect("repository dir");
        fixture_git(&src, &["init", "-q"]);
        put(&format!("{name}/d/a.txt"), b"hello\n");
        put(&format!("{name}/big.bin"), &big_content());
        put(&format!("{name}/run.sh"), b"#!/bin/sh\necho run\n");
        std::fs::set_permissions(src.join("run.sh"), std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::os::unix::fs::symlink("d/a.txt", src.join("link")).expect("symlink");
        let latin1 = std::ffi::OsStr::from_bytes(LATIN1_NAME);
        let on_disk = std::fs::write(src.join(latin1), b"latin1\n").is_ok();
        fixture_git(&src, &["add", "-A"]);
        if !on_disk {
            // APFS takes only names in UTF-8: into the repository without a file on the disk.
            let blob = root.join("latin1-blob");
            std::fs::write(&blob, b"latin1\n").expect("blob");
            let id = fixture_git(&src, &["hash-object", "-w", blob.to_str().expect("utf-8")]);
            let mut entry = std::ffi::OsString::from(format!("100644,{id},"));
            entry.push(latin1);
            let added = std::process::Command::new(system_git())
                .args(["update-index", "--add", "--cacheinfo"])
                .arg(entry)
                .current_dir(&src)
                .status()
                .expect("run fixture git");
            assert!(added.success(), "latin1 name into the index");
        }
        fixture_git(&src, &["update-index", "--add", "--cacheinfo", "160000,1111111111111111111111111111111111111111,sub"]);
        fixture_git(&src, &["commit", "-q", "-m", "one"]);
        let c1 = fixture_git(&src, &["rev-parse", "HEAD"]);
        fixture_git(&src, &["tag", "-a", "v1", "-m", "release one"]);
        fixture_git(&src, &["tag", "light"]);
        fixture_git(&src, &["checkout", "-q", "-b", "dev"]);
        put(&format!("{name}/dev.txt"), b"dev\n");
        // Only dev.txt: `add -A` would drop the gitlink `sub`, which has no directory.
        fixture_git(&src, &["add", "dev.txt"]);
        fixture_git(&src, &["commit", "-q", "-m", "two"]);
        let c2 = fixture_git(&src, &["rev-parse", "HEAD"]);
        fixture_git(&src, &["checkout", "-q", "main"]);

        let log = root.join(format!("ssh-{name}.log"));
        let mode_file = root.join(format!("ssh-{name}.mode"));
        let ssh = put(
            &format!("bin/ssh-{name}"),
            format!(
                r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
case "$(cat '{mode}' 2>/dev/null)" in
  unknown) echo "No ED25519 host key is known for fakehost and you have requested strict checking." >&2; echo "Host key verification failed." >&2; exit 255;;
  changed) echo "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @" >&2; echo "Host key verification failed." >&2; exit 255;;
  denied) echo "git@fakehost: Permission denied (publickey)." >&2; exit 255;;
esac
for last; do :; done
cd '{root}' || exit 1
GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=uploadpack.allowFilter GIT_CONFIG_VALUE_0=true exec sh -c "$last"
"#,
                log = log.display(),
                mode = mode_file.display(),
                root = root.display()
            )
            .as_bytes(),
        );
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).expect("chmod fake ssh");
        GitServer { src, c1, c2, ssh, log, mode_file }
    }

    /// `ssh://git@fakehost/<absolute path of the repository>`.
    pub fn url(&self) -> String {
        format!("ssh://git@fakehost{}", self.src.display())
    }

    pub fn set_mode(&self, mode: SshMode) {
        let text = match mode {
            SshMode::Serve => "",
            SshMode::HostKeyUnknown => "unknown",
            SshMode::HostKeyChanged => "changed",
            SshMode::Denied => "denied",
        };
        std::fs::write(&self.mode_file, text).expect("ssh mode");
    }

    /// The fake `ssh` starts so far, one argument line each.
    pub fn ssh_calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log).map(|t| t.lines().map(str::to_owned).collect()).unwrap_or_default()
    }

    /// Adds a commit on `main`; returns its id.
    pub fn commit_on_main(&self, file: &str, content: &[u8]) -> String {
        std::fs::write(self.src.join(file), content).expect("write");
        fixture_git(&self.src, &["add", file]);
        fixture_git(&self.src, &["commit", "-q", "-m", file]);
        fixture_git(&self.src, &["rev-parse", "HEAD"])
    }
}

/// The HTTPS server of [`HttpsServer`]: `git http-backend` behind TLS, a request log, an
/// optional redirect of every request, `401` for paths below `/private/`.
const HTTPS_SERVER: &str = r#"
import http.server, ssl, subprocess, sys, os, socketserver
root, cert, key, logf, redirect_to = sys.argv[1:6]
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def one(self, method):
        with open(logf, "a") as f: f.write(f"{method} {self.path}\n")
        if redirect_to:
            self.send_response(301); self.send_header("Location", redirect_to + self.path); self.send_header("Content-Length", "0"); self.end_headers(); return
        if self.path.startswith("/private/"):
            self.send_response(401); self.send_header("WWW-Authenticate", 'Basic realm="test"'); self.send_header("Content-Length", "0"); self.end_headers(); return
        path, _, query = self.path.partition("?")
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n) if n else b""
        env = {"GIT_PROJECT_ROOT": root, "GIT_HTTP_EXPORT_ALL": "1", "PATH_INFO": path, "QUERY_STRING": query,
               "REQUEST_METHOD": method, "CONTENT_TYPE": self.headers.get("Content-Type", ""), "CONTENT_LENGTH": str(len(body)),
               "GIT_PROTOCOL": self.headers.get("Git-Protocol", ""), "REMOTE_ADDR": "127.0.0.1",
               "GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "uploadpack.allowFilter", "GIT_CONFIG_VALUE_0": "true",
               "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null", "HOME": root, "PATH": os.environ.get("PATH", "/usr/bin:/bin")}
        if self.headers.get("Content-Encoding"): env["HTTP_CONTENT_ENCODING"] = self.headers.get("Content-Encoding")
        out = subprocess.run(["git", "http-backend"], input=body, env=env, capture_output=True).stdout
        head, _, data = out.partition(b"\r\n\r\n")
        status, hdrs = 200, []
        for line in head.split(b"\r\n"):
            k, _, v = line.decode().partition(":")
            if k.lower() == "status": status = int(v.strip().split()[0])
            elif k: hdrs.append((k, v.strip()))
        self.send_response(status)
        for k, v in hdrs: self.send_header(k, v)
        self.send_header("Content-Length", str(len(data))); self.end_headers(); self.wfile.write(data)
    def do_GET(self): self.one("GET")
    def do_POST(self): self.one("POST")
class S(socketserver.ThreadingMixIn, http.server.HTTPServer): daemon_threads = True
s = S(("127.0.0.1", 0), H)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); ctx.load_cert_chain(cert, key)
s.socket = ctx.wrap_socket(s.socket, server_side=True)
print(s.server_address[1], flush=True)
s.serve_forever()
"#;

fn openssl(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("openssl").args(args).current_dir(dir).output().expect("openssl(1) is needed for HTTPS tests");
    assert!(out.status.success(), "openssl {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// A test certificate authority and a server certificate for `127.0.0.1` / `localhost`.
pub struct TestCa {
    /// The CA certificate (PEM): what a client is told to trust.
    pub ca: PathBuf,
    pub cert: PathBuf,
    pub key: PathBuf,
}

impl TestCa {
    pub fn new(tmp: &TempDir, name: &str) -> TestCa {
        let d = tmp.dir(format!("tls-{name}"));
        openssl(
            &d,
            &["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.pem", "-days", "2", "-subj", "/CN=FileCraft Test CA"],
        );
        openssl(&d, &["req", "-newkey", "rsa:2048", "-nodes", "-keyout", "srv.key", "-out", "srv.csr", "-subj", "/CN=localhost"]);
        std::fs::write(d.join("ext.cnf"), "subjectAltName=DNS:localhost,IP:127.0.0.1\n").expect("ext");
        openssl(
            &d,
            &[
                "x509",
                "-req",
                "-in",
                "srv.csr",
                "-CA",
                "ca.pem",
                "-CAkey",
                "ca.key",
                "-CAcreateserial",
                "-out",
                "srv.pem",
                "-days",
                "2",
                "-extfile",
                "ext.cnf",
            ],
        );
        TestCa { ca: d.join("ca.pem"), cert: d.join("srv.pem"), key: d.join("srv.key") }
    }
}

/// A local HTTPS Git server (smart HTTP over `git http-backend`) serving every repository below
/// `root` as `https://127.0.0.1:<port>/<relative path>`. Stopped on drop.
pub struct HttpsServer {
    pub port: u16,
    log: PathBuf,
    child: std::process::Child,
}

impl HttpsServer {
    /// Serves `root`; with `redirect_to`, answers every request with a 301 there instead.
    pub fn start(tmp: &TempDir, name: &str, root: &Path, ca: &TestCa, redirect_to: Option<&str>) -> HttpsServer {
        use std::io::BufRead;
        let script = tmp.file(format!("bin/https-{name}.py"), HTTPS_SERVER.as_bytes());
        let log = tmp.path().join(format!("https-{name}.log"));
        let mut child = std::process::Command::new("python3")
            .arg("-I")
            .arg(&script)
            .args([root.as_os_str(), ca.cert.as_os_str(), ca.key.as_os_str(), log.as_os_str()])
            .arg(redirect_to.unwrap_or(""))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("python3 is needed for HTTPS tests");
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().expect("stdout")).read_line(&mut line).expect("port");
        let port = line.trim().parse().unwrap_or_else(|_| panic!("the HTTPS test server did not start: {line:?}"));
        HttpsServer { port, log, child }
    }

    pub fn url(&self, rel: &str) -> String {
        format!("https://127.0.0.1:{}/{rel}", self.port)
    }

    /// `METHOD /path` of every request so far.
    pub fn requests(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log).map(|t| t.lines().map(str::to_owned).collect()).unwrap_or_default()
    }
}

impl Drop for HttpsServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
