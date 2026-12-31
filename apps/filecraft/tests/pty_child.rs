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
    assert!(text.contains("Running") && (text.contains("pts/") || text.contains("ttys")) && text.contains("\n42"), "{text}");
    assert!(!text.contains("no job control"), "{text}");
}

#[test]
fn a_missing_shell_is_named() {
    let text = screen_after(&["/nonexistent/shell"], "", "cannot start");
    assert!(text.contains("cannot start /nonexistent/shell: No such file"), "{text}");
}

#[test]
#[ignore = "child process of the test below"]
fn interrupt_child() {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let ignored = status.lines().find_map(|l| l.strip_prefix("SigIgn:")).unwrap();
    assert!(u64::from_str_radix(ignored.trim(), 16).unwrap() & 0b111 == 0b111, "HUP, INT and QUIT are ignored here");
    let text = screen_after(&["/bin/bash", "--norc", "--noprofile"], "trap; grep SigIgn /proc/self/status; echo $((40+2))\r", "\n42");
    assert!(!text.contains("trap -- ''"), "{text}");
    let mask = text.lines().find_map(|l| l.strip_prefix("SigIgn:")).unwrap();
    assert_eq!(u64::from_str_radix(mask.trim(), 16).unwrap() & 0b111, 0, "{text}");
    let text = screen_after(&["/nonexistent/shell"], "", "cannot start");
    assert!(text.contains("cannot start /nonexistent/shell: No such file"), "{text}");
}

/// FileCraft started by a script in the background or by `nohup` ignores Ctrl+C and the hang-up;
/// its terminal must not inherit that.
#[test]
#[cfg_attr(target_os = "macos", ignore = "reads /proc")]
fn ctrl_c_works_also_when_filecraft_was_started_in_the_background() {
    let out = std::process::Command::new("sh")
        .args(["-c", "trap '' HUP INT QUIT; exec \"$0\" interrupt_child --exact --ignored --nocapture"])
        .arg(std::env::current_exe().unwrap())
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "{text}");
}
