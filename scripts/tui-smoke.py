#!/usr/bin/env python3
"""FC.06b TUI smoke test in a real pseudo-terminal (D-28), with a sandbox session (FC.08).

Starts the binary the way a user does - with --tui, and without any flag in a terminal that has
no graphical session - reads the screen it draws, presses keys (F7, a name, Enter; F10) and
checks that the directory was made, that it exits 0, and that the terminal is restored.

    scripts/tui-smoke.py [target/release/filecraft]
"""
import fcntl
import os
import pty
import struct
import termios
import select
import re
import shutil
import sys
import tempfile
import time

BIN = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else "target/debug/filecraft")


def run(args, keys, env_extra):
    work = tempfile.mkdtemp(prefix="fc-tui-smoke-")
    os.mkdir(os.path.join(work, "a"))
    open(os.path.join(work, "a", "hello.txt"), "w").write("hi\n")
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
    env.update({"TERM": "xterm-256color", "HOME": work, "XDG_STATE_HOME": os.path.join(work, "state"),
                "XDG_CONFIG_HOME": os.path.join(work, "config")})
    env.update(env_extra)
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(work)
        os.execve(BIN, [BIN] + args + [os.path.join(work, "a")], env)
    # A real terminal has a size: 100 columns, 30 rows.
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
    out = b""

    def read_for(seconds):
        nonlocal out
        end = time.time() + seconds
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.05)
            if r:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:
                    return
                if not chunk:
                    return
                out += chunk

    read_for(1.5)
    first_screen = out
    for k in keys:
        os.write(fd, k)
        read_for(0.4)
    deadline = time.time() + 10
    status = None
    while time.time() < deadline:
        read_for(0.1)
        done, st = os.waitpid(pid, os.WNOHANG)
        if done:
            status = st
            break
    if status is None:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
    made = os.path.isdir(os.path.join(work, "a", "smoke"))
    shutil.rmtree(work, ignore_errors=True)
    return first_screen, out, status, made


F7, F10, ENTER = b"\x1b[18~", b"\x1b[21~", b"\r"
fail = 0


def check(name, ok, detail=""):
    global fail
    print(("PASS " if ok else "FAIL ") + name + (": " + detail if detail else ""))
    fail |= not ok


# D-39: without a flag a terminal opens the TUI, also inside a desktop (DISPLAY set).
for name, args, extra in [("tui", ["--tui"], {}), ("auto-in-terminal", [], {}), ("auto-in-desktop-terminal", [], {"DISPLAY": ":99"})]:
    first, out, status, made = run(args, [F7, b"smoke", ENTER, F10], extra)
    # The screen as drawn: escape sequences removed (text runs between them stay whole).
    import re
    text = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", first.decode("utf-8", "replace"))
    check(f"{name} draws panels", "FileCraft" in text and "hello.txt" in text and "F10" in text)
    check(f"{name} F7 makes a directory", made)
    check(f"{name} F10 exits 0", status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))
    tail = out[-400:]
    check(f"{name} restores the terminal", b"\x1b[?1049l" in tail, "leaves the alternate screen")
# Smart Open of a program (D-34 a): Enter asks "Run program?", Enter runs it in this terminal,
# Enter after it ends returns to FileCraft, F10 quits.
def run_program():
    work = tempfile.mkdtemp(prefix="fc-tui-run-")
    os.mkdir(os.path.join(work, "a"))
    marker = os.path.join(work, "ran.txt")
    script = os.path.join(work, "a", "go.sh")
    open(script, "w").write("#!/bin/sh\necho 'hello from the script'\necho ran > '%s'\n" % marker)
    os.chmod(script, 0o755)
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
    env.update({"TERM": "xterm-256color", "HOME": work, "XDG_STATE_HOME": os.path.join(work, "state"),
                "XDG_CONFIG_HOME": os.path.join(work, "config"), "XDG_CACHE_HOME": os.path.join(work, "cache")})
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(work)
        os.execve(BIN, [BIN, "--tui", os.path.join(work, "a")], env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
    out = b""

    def read_for(seconds):
        nonlocal out
        end = time.time() + seconds
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.05)
            if r:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:
                    return
                if not chunk:
                    return
                out += chunk

    read_for(1.5)
    for k in [b"\x13go", b"\x1b", b"\r"]:
        os.write(fd, k)
        read_for(0.5)
    # ratatui leaves cells that already hold a blank of the same colour (D-40 blue panels), so
    # the space may be a cursor move: compare the text without escapes and spaces.
    asked = b"Runprogram?" in re.sub(rb"\x1b\[[0-9;?]*[A-Za-z]", b"", out).replace(b" ", b"")
    os.write(fd, b"\r")
    read_for(1.0)
    ran = os.path.exists(marker) and b"hello from the script" in out and b"Press Enter to return" in out
    os.write(fd, b"\r")
    read_for(1.0)
    os.write(fd, F10)
    deadline = time.time() + 10
    status = None
    while time.time() < deadline:
        read_for(0.1)
        done, st = os.waitpid(pid, os.WNOHANG)
        if done:
            status = st
            break
    if status is None:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
    shutil.rmtree(work, ignore_errors=True)
    return asked, ran, status


# F4 (D-29): $EDITOR runs in this terminal on the file under the cursor, then FileCraft returns.
def edit_file():
    work = tempfile.mkdtemp(prefix="fc-tui-edit-")
    os.mkdir(os.path.join(work, "a"))
    open(os.path.join(work, "a", "note.txt"), "w").write("x\n")
    marker = os.path.join(work, "edited.txt")
    editor = os.path.join(work, "ed.sh")
    open(editor, "w").write("#!/bin/sh\necho \"editing $1\"\nprintf '%%s' \"$1\" > '%s'\n" % marker)
    os.chmod(editor, 0o755)
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY", "VISUAL")}
    env.update({"TERM": "xterm-256color", "HOME": work, "EDITOR": editor, "XDG_STATE_HOME": os.path.join(work, "state"),
                "XDG_CONFIG_HOME": os.path.join(work, "config"), "XDG_CACHE_HOME": os.path.join(work, "cache")})
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(work)
        os.execve(BIN, [BIN, "--tui", os.path.join(work, "a")], env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
    out = b""

    def read_for(seconds):
        nonlocal out
        end = time.time() + seconds
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.05)
            if r:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:
                    return
                if not chunk:
                    return
                out += chunk

    read_for(1.5)
    for k in [b"\x13note", b"\x1b", b"\x1bOS"]:
        os.write(fd, k)
        read_for(0.6)
    edited = open(marker).read() if os.path.exists(marker) else ""
    os.write(fd, b"\r")
    read_for(1.0)
    os.write(fd, F10)
    deadline = time.time() + 10
    status = None
    while time.time() < deadline:
        read_for(0.1)
        done, st = os.waitpid(pid, os.WNOHANG)
        if done:
            status = st
            break
    if status is None:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
    shutil.rmtree(work, ignore_errors=True)
    return edited.endswith("/a/note.txt"), status


edited, status = edit_file()
check("F4 runs $EDITOR on the file in the terminal", edited)
check("back from the editor, F10 exits 0", status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))

asked, ran, status = run_program()
check("Enter on a program asks first", asked)
check("the program runs in the terminal and FileCraft waits", ran)
check("back in FileCraft, F10 exits 0", status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))

# A real mouse click (SGR report) on "F10 Quit" in the key bar: bottom row; "F10" starts at
# column 67 (0-based 66) after "F3 View F4 Edit F5 Copy F6 Move F7 MkDir F8 Trash Shift+F8 Delete ".
CLICK_F10 = b"\x1b[<0;68;30M\x1b[<0;68;30m"
first, out, status, made = run(["--tui"], [CLICK_F10], {})
check("mouse click on F10 quits", status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))
check("mouse capture switched on and off", b"\x1b[?1000h" in out and b"\x1b[?1000l" in out)
first, out, status, made = run(["--tui", "--soft"], [], {})
check("tui rejects GUI renderer options", status is not None and os.WEXITSTATUS(status) == 2)


def pty_run(argv, cwd, env, keys, pause=0.4):
    """Runs argv in a 100x30 pseudo-terminal, sends keys, returns (first screen, all output, exit status)."""
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.execve(BIN, [BIN] + argv, env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
    out = b""

    def read_for(seconds):
        nonlocal out
        end = time.time() + seconds
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.05)
            if r:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:
                    return
                if not chunk:
                    return
                out += chunk

    read_for(1.5)
    first = out
    for k in keys:
        os.write(fd, k)
        read_for(pause)
    deadline = time.time() + 10
    status = None
    while time.time() < deadline:
        read_for(0.1)
        done, st = os.waitpid(pid, os.WNOHANG)
        if done:
            status = st
            break
    if status is None:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
    return first, out, status


def screen(b):
    import re
    return re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", b.decode("utf-8", "replace"))


# FC.08: a sandbox session. F7 makes a directory in the overlay only; Enter on a script shows it
# in the viewer, nothing runs; F10 leaves the sandbox CLOSED; --sandbox-open continues it.
def sandbox_session():
    import json
    work = tempfile.mkdtemp(prefix="fc-tui-sandbox-")
    os.mkdir(os.path.join(work, "a"))
    open(os.path.join(work, "a", "hello.txt"), "w").write("hi\n")
    marker = os.path.join(work, "ran.txt")
    open(os.path.join(work, "a", "zz.sh"), "w").write("#!/bin/sh\ntouch '%s'\n" % marker)
    os.chmod(os.path.join(work, "a", "zz.sh"), 0o755)
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
    env.update({"TERM": "xterm-256color", "HOME": work, "XDG_STATE_HOME": os.path.join(work, "state"),
                "XDG_CONFIG_HOME": os.path.join(work, "config"), "XDG_CACHE_HOME": os.path.join(work, "cache")})
    END, ESC = b"\x1b[F", b"\x1b"
    first, out, status = pty_run(["--tui", "--sandbox", "a", "--label", "smoke"], work, env,
                                 [F7, b"made", ENTER, END, ENTER, ESC, F10], pause=0.6)
    text = screen(first)
    ok = "SANDBOX smoke" in text and "hello.txt" in text
    check("sandbox: indicator and the base in the panels", ok, "" if ok else text[-300:])
    check("sandbox: F10 exits 0", status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))
    check("sandbox: F7 changed only the overlay", not os.path.exists(os.path.join(work, "a", "made")))
    check("sandbox: Enter on a script ran nothing", not os.path.exists(marker))
    store = os.path.join(work, "state", "filecraft", "sandboxes")
    ids = os.listdir(store) if os.path.isdir(store) else []
    meta = json.load(open(os.path.join(store, ids[0], "sandbox.json"))) if len(ids) == 1 else {}
    check("sandbox: closed on exit", meta.get("state") == "closed", str(meta.get("state")))
    if len(ids) == 1:
        first, out, status = pty_run(["--tui", "--sandbox-open", ids[0]], work, env, [F10])
        text = screen(first)
        ok = "SANDBOX smoke" in text and "made" in text
        check("sandbox: --sandbox-open continues it", ok, "" if ok else text[-300:])
        check("sandbox: second F10 exits 0", status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))
    # AT-FC-AP-05B: under an explicit (read-only) root: both indicators, F7 into the overlay.
    first, out, status = pty_run(["--tui", "--root", work, "--sandbox", "a"], work, env, [F7, b"rooted", ENTER, F10], pause=0.6)
    text = screen(first)
    ok = "RESTRICTED SESSION" in text and "SANDBOX" in text
    check("sandbox under a root: both indicators", ok, "" if ok else text[-300:])
    check("sandbox under a root: F10 exits 0", status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))
    check("sandbox under a root: F7 only in the overlay", not os.path.exists(os.path.join(work, "a", "rooted")))
    first, out, status = pty_run(["--tui", "--sandbox", "missing"], work, env, [])
    check("sandbox: a missing base exits 2", status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 2, str(status))
    shutil.rmtree(work, ignore_errors=True)


sandbox_session()


# D-48: the built-in terminal. Alt+T (and Ctrl+O) open $SHELL in the panel's directory through the
# real binary's helper, `exit` closes it, F10 asks while a program runs and leaves none behind.
def shell_session():
    work = tempfile.mkdtemp(prefix="fc-tui-shell-")
    os.mkdir(os.path.join(work, "a"))
    open(os.path.join(work, "a", "hello.txt"), "w").write("hi\n")
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
    env.update({"TERM": "xterm-256color", "HOME": work, "SHELL": "/bin/sh", "PS1": "$ ", "XDG_STATE_HOME": os.path.join(work, "state"),
                "XDG_CONFIG_HOME": os.path.join(work, "config"), "XDG_CACHE_HOME": os.path.join(work, "cache")})
    read = lambda n: open(os.path.join(work, n)).read().strip() if os.path.exists(os.path.join(work, n)) else ""
    for key, name in ((b"\x1bt", "Alt+T"), (b"\x0f", "Ctrl+O")):
        first, out, status = pty_run(["--tui", os.path.join(work, "a")], work, env,
                                     [key, b"pwd > ../shell-pwd.txt; tty > ../shell-tty.txt\r", b"exit\r", F10], pause=0.8)
        check(f"{name}: the shell runs in the panel's directory", read("shell-pwd.txt") == os.path.join(work, "a"), read("shell-pwd.txt"))
        check(f"{name}: on a terminal of its own", read("shell-tty.txt").startswith("/dev/pts/"), read("shell-tty.txt"))
        check(f"{name}: exit closes it, F10 exits 0", b"ended" in out and status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))
        for n in ("shell-pwd.txt", "shell-tty.txt"):
            if os.path.exists(os.path.join(work, n)):
                os.remove(os.path.join(work, n))
    # T3: the command line runs in the panel's directory, the panels keep the keys.
    first, out, status = pty_run(["--tui", os.path.join(work, "a")], work, env, [b"pwd > ../line.txt\r", F10], pause=1.2)
    check("the command line runs in the panel's directory", read("line.txt") == os.path.join(work, "a"), read("line.txt"))
    check("after it F10 exits 0", status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))
    first, out, status = pty_run(["--tui", os.path.join(work, "a")], work, env,
                                 [b"\x1bt", b"echo $$ > ../pid.txt; sleep 4321\r", b"\x1bt", F10, b"\r"], pause=0.8)
    check("F10 with a running program asks, Enter quits", b"Quitting" in out and status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))
    pid = read("pid.txt")
    time.sleep(0.5)
    check("quitting leaves no shell behind", pid != "" and not os.path.exists(f"/proc/{pid}/cwd"), pid)
    shutil.rmtree(work, ignore_errors=True)


shell_session()
sys.exit(fail)
