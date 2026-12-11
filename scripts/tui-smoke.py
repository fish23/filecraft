#!/usr/bin/env python3
"""FC.06b TUI smoke test in a real pseudo-terminal (D-28).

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


for name, args, extra in [("tui", ["--tui"], {}), ("auto-in-terminal", [], {})]:
    first, out, status, made = run(args, [F7, b"smoke", ENTER, F10], extra)
    # The screen as drawn: escape sequences removed (text runs between them stay whole).
    import re
    text = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", first.decode("utf-8", "replace"))
    check(f"{name} draws panels", "FileCraft" in text and "hello.txt" in text and "F10" in text)
    check(f"{name} F7 makes a directory", made)
    check(f"{name} F10 exits 0", status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))
    tail = out[-400:]
    check(f"{name} restores the terminal", b"\x1b[?1049l" in tail, "leaves the alternate screen")
# A real mouse click (SGR report) on "F10 Quit" in the key bar: bottom row, column 59 (0-based 58).
CLICK_F10 = b"\x1b[<0;60;30M\x1b[<0;60;30m"
first, out, status, made = run(["--tui"], [CLICK_F10], {})
check("mouse click on F10 quits", status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, str(status))
check("mouse capture switched on and off", b"\x1b[?1000h" in out and b"\x1b[?1000l" in out)
first, out, status, made = run(["--tui", "--soft"], [], {})
check("tui rejects GUI renderer options", status is not None and os.WEXITSTATUS(status) == 2)
sys.exit(fail)
