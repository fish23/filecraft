//! T1 of the built-in terminal (D-48, docs/PLAN-terminal.md): real shells on a real
//! pseudoterminal. Job control, Ctrl+C, size, answers to queries, a flood of output, an end
//! without processes left behind.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use filecraft_terminal::{Options, Pumped, Terminal};
use filecraft_testkit::{TempDir, pty_helper};

struct Run {
    t: Terminal,
    seen: Pumped,
    wakes: Arc<AtomicUsize>,
    dir: TempDir,
}

fn run(argv: &[&str]) -> Run {
    let dir = TempDir::new("pty");
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    let o = Options {
        argv: argv.iter().map(Into::into).collect(),
        cwd: Some(dir.path().to_path_buf()),
        env: vec![("PS1".into(), "$ ".into()), ("ENV".into(), String::new()), ("HISTFILE".into(), String::new())],
        helper: pty_helper(dir.path()),
        rows: 24,
        cols: 80,
        scrollback: 1000,
    };
    let t = Terminal::spawn(
        o,
        Arc::new(move || {
            let _ = w.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .expect("a terminal");
    Run { t, seen: Pumped::default(), wakes, dir }
}

fn bash() -> Run {
    let mut r = run(&["/bin/bash", "--norc", "--noprofile"]);
    r.until("the prompt", |t| t.screen().contents().starts_with("$"));
    r
}

impl Run {
    fn until(&mut self, what: &str, done: impl Fn(&Terminal) -> bool) {
        let start = Instant::now();
        loop {
            let p = self.t.pump();
            self.seen.bell |= p.bell;
            self.seen.output |= p.output;
            self.seen.exited |= p.exited;
            if done(&self.t) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{what}; the screen:\n{}", self.t.screen().contents());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn line(&mut self, text: &str) {
        self.t.write(format!("{text}\r").as_bytes());
    }

    /// Starts a program that runs until a signal and waits until it really does.
    fn running(&mut self, tag: &str) {
        self.line(&format!("sh -c 'echo run$(({tag}+1)); exec sleep 60'"));
        let n: u32 = tag.parse().unwrap();
        self.shows(&format!("\nrun{}", n + 1));
        self.until("it is in the foreground", Terminal::busy);
    }

    fn shows(&mut self, text: &str) {
        self.until(text, |t| t.screen().contents().contains(text));
    }
}

fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
}

#[test]
fn a_shell_has_a_controlling_terminal_and_job_control() {
    let mut r = bash();
    r.line("tty; echo done$((1+1))");
    r.shows("done2");
    let text = r.t.screen().contents();
    assert!(["/dev/pts/", "/dev/ttys"].iter().any(|d| text.contains(d)) && !text.contains("no job control"), "{text}");
    r.until("the shell waits at its prompt", |t| !t.busy());
    // The program says that it runs: a signal between bash's fork and exec would be lost.
    r.running("3");
    r.t.write(&[3]);
    r.until("Ctrl+C ends it", |t| !t.busy());
    r.running("5");
    r.t.write(&[26]);
    r.shows("Stopped");
    r.until("the shell is back", |t| !t.busy());
    assert!(r.wakes.load(Ordering::SeqCst) > 0, "the host is woken by output");
}

/// Rust programs ignore SIGPIPE; what runs in the terminal must not (`yes | head` would not end).
#[test]
fn signals_are_the_defaults() {
    let mut r = bash();
    r.line("yes | head -n 1; echo ends=$(( ${PIPESTATUS[0]} - 141 ))");
    r.shows("ends=0");
}

#[test]
fn the_shells_directory_is_known() {
    let mut r = bash();
    assert_eq!(r.t.shell_cwd().as_deref(), Some(r.dir.path()));
    r.line("cd /usr && echo moved");
    r.shows("\nmoved");
    assert_eq!(r.t.shell_cwd().as_deref(), Some(std::path::Path::new("/usr")));
}

#[test]
fn a_program_learns_the_size_and_its_change() {
    let mut r = bash();
    r.line("stty size");
    r.shows("\n24 80");
    r.t.resize(10, 120);
    assert_eq!((r.t.screen().size().0.get(), r.t.screen().size().1.get()), (10, 120));
    r.line("stty size");
    r.shows("\n10 120");
    r.t.resize(0, 0);
    assert!(r.t.screen().size().0.get() >= 1, "nothing to draw on is no reason to fail");
}

#[test]
fn questions_to_the_terminal_are_answered() {
    let mut r = bash();
    // Cursor position, status, device attributes: what vim, fish and others wait for.
    for (ask, answer) in [(r"\e[6n", "^[[1;1R"), (r"\e[5n", "^[[0n"), (r"\e[c", "^[[?62;22c"), (r"\e[>c", "^[[>0;0;0c")] {
        r.line(&format!("clear; stty -echo raw; printf '{ask}'; dd bs=1 count={} 2>/dev/null | cat -v; stty sane; echo", answer.len() - 1));
        r.shows(answer);
    }
}

#[test]
fn the_bell_the_title_and_full_screen_programs_are_noticed() {
    let mut r = bash();
    r.line(r"printf '\a\e]2;my title\a'; printf '\e[?1049h'; sleep 1; printf '\e[?1049l'");
    r.until("the alternate screen", |t| t.screen().alternate_screen());
    assert!(r.seen.bell);
    assert_eq!(r.t.title(), "my title");
    r.until("and back", |t| !t.screen().alternate_screen());
}

/// Hostile output: a title with control characters, the clipboard, broken sequences.
#[test]
fn output_cannot_reach_beyond_the_screen() {
    let mut r = bash();
    r.line(r"printf '\e]2;a\x01\x1b[31mb\xc2\x9bc\a\e]52;c;aGVsbG8=\a\xff\xfe\e[999999999999;1H\e[?99999hEND\n'");
    r.shows("END");
    assert!(r.t.title().chars().all(|c| !c.is_control()), "{:?}", r.t.title());
}

#[test]
fn a_flood_of_output_comes_in_pieces_and_ctrl_c_stops_it() {
    let mut r = bash();
    r.line("yes 0123456789012345678901234567890123456789");
    r.until("the flood", |t| t.screen().scrollback_len() >= 1000);
    let mut longest = Duration::ZERO;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(700) {
        let t = Instant::now();
        r.t.pump();
        longest = longest.max(t.elapsed());
    }
    assert!(longest < Duration::from_millis(150), "one pump held the caller for {longest:?}");
    assert_eq!(r.t.screen().scrollback_len(), 1000, "the history is bounded");
    r.t.write(&[3]);
    r.until("Ctrl+C gets through", |t| !t.busy());
    r.line("echo still here");
    r.shows("\nstill here");
}

/// A program that does not read must not hold up whoever pastes.
#[test]
fn writing_never_waits_for_the_program() {
    let mut r = bash();
    r.line("sleep 60");
    r.until("sleep runs", Terminal::busy);
    let t = Instant::now();
    r.t.write(&vec![b'x'; 1 << 20]);
    assert!(t.elapsed() < Duration::from_millis(200));
}

#[test]
fn exit_is_reported_once_the_output_is_there() {
    let mut r = bash();
    r.line("echo last words; exit 3");
    r.until("the end", |_| true);
    let start = Instant::now();
    while !r.seen.exited {
        r.until("the end", |_| true);
        assert!(start.elapsed() < Duration::from_secs(10));
    }
    assert!(r.t.screen().contents().contains("\nlast words"));
    assert!(!r.t.busy());
}

#[test]
#[cfg_attr(target_os = "macos", ignore = "looks for the processes in /proc")]
fn closing_leaves_no_process_behind() {
    let mut r = bash();
    r.line("sleep 1234 & sleep 1235");
    r.until("sleep runs", Terminal::busy);
    let shell = r.t.pid();
    let children = std::fs::read_to_string(format!("/proc/{shell}/task/{shell}/children")).unwrap();
    let mut pids: Vec<u32> = children.split_whitespace().map(|p| p.parse().unwrap()).collect();
    assert_eq!(pids.len(), 2, "{children:?}");
    // Between bash's fork and exec a signal would be lost: wait until both really are `sleep`.
    let is_sleep = |p: &u32| std::fs::read_to_string(format!("/proc/{p}/comm")).is_ok_and(|c| c.trim() == "sleep");
    r.until("both run", |_| pids.iter().all(is_sleep));
    pids.push(shell);
    drop(r);
    let start = Instant::now();
    while pids.iter().any(|p| alive(*p)) {
        assert!(start.elapsed() < Duration::from_secs(5), "still alive: {pids:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_missing_shell_is_an_error_one_can_show() {
    let mut r = run(&["/nonexistent/shell"]);
    let start = Instant::now();
    while !r.seen.exited {
        r.until("the end", |_| true);
        assert!(start.elapsed() < Duration::from_secs(10));
    }
    assert!(r.t.screen().contents().contains("/nonexistent/shell"), "{}", r.t.screen().contents());
}

/// Whatever bytes arrive, the emulator must not panic (it runs on the UI thread).
#[test]
fn random_output_does_not_bring_the_emulator_down() {
    let mut p = vt100::Parser::new(24.try_into().unwrap(), 80.try_into().unwrap(), 50);
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let bits: [&[u8]; 12] = [b"\x1b[", b"\x1b]", b";", b"?", b"H", b"r", b"L", b"M", b"P", b"@", b"\x1b[?1049h", "\u{4f60}\u{300}".as_bytes()];
    for round in 0..60_000u32 {
        let r = next();
        match r % 4 {
            0 => p.process(&r.to_le_bytes()),
            1 => p.process(bits[(r >> 8) as usize % bits.len()]),
            2 => p.process(format!("\x1b[{};{}{}", r >> 8 & 0xff, r >> 16 & 0xffff, char::from(b'@' + (r >> 40) as u8 % 60)).as_bytes()),
            _ => p.process(format!("{}", r >> 50).as_bytes()),
        }
        if round % 500 == 0 {
            let (rows, cols) = (1 + (r >> 8) as u16 % 40, 1 + (r >> 24) as u16 % 100);
            p.set_size(rows.try_into().unwrap(), cols.try_into().unwrap());
            p.screen_mut().set_scrollback((r >> 40) as usize % 80);
            let _ = p.screen().contents();
        }
    }
}
