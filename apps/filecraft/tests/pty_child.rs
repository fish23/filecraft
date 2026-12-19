//! D-48: the launcher itself is the helper that gives the built-in terminal's shell its
//! controlling terminal (no `unsafe`, no other program needed).

use std::sync::Arc;
use std::time::{Duration, Instant};

use filecraft_terminal::{Options, Terminal};

fn screen_after(argv: &[&str], input: &str, wanted: &str) -> String {
    let o = Options {
        argv: argv.iter().map(Into::into).collect(),
        cwd: Some("/".into()),
        env: vec![("PS1".into(), "$ ".into())],
        helper: env!("CARGO_BIN_EXE_filecraft").into(),
        rows: 24,
        cols: 100,
        scrollback: 0,
    };
    let mut t = Terminal::spawn(o, Arc::new(|| {})).unwrap();
    t.write(input.as_bytes());
    let start = Instant::now();
    loop {
        t.pump();
        let text = t.screen().contents();
        if text.contains(wanted) || start.elapsed() > Duration::from_secs(15) {
            return text;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_launcher_becomes_the_shell_with_job_control() {
    let text = screen_after(&["/bin/bash", "--norc", "--noprofile"], "sleep 9 & jobs; ps -o tty= -p $$; echo $((40+2))\r", "\n42");
    assert!(text.contains("Running") && text.contains("pts/") && text.contains("\n42"), "{text}");
    assert!(!text.contains("no job control"), "{text}");
}

#[test]
fn a_missing_shell_is_named() {
    let text = screen_after(&["/nonexistent/shell"], "", "cannot start");
    assert!(text.contains("cannot start /nonexistent/shell: No such file"), "{text}");
}
