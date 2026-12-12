#!/usr/bin/env python3
"""FC-ECO-01 measurements of the built program: cold start, idle CPU, wake-ups and memory.

Starts an Xvfb of its own (GL from Mesa's software driver) and a pseudo-terminal; sends no input
and reads no screen. "Cold" is a new process with a warm page cache.

    scripts/bench_app.py target/release/filecraft [idle seconds]
"""
import os
import pty
import shutil
import signal
import subprocess
import sys
import tempfile
import time

BIN = os.path.abspath(sys.argv[1])
IDLE = int(sys.argv[2]) if len(sys.argv) > 2 else 60
TICK = os.sysconf("SC_CLK_TCK")


def cpu_seconds(pid):
    fields = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / TICK


def status(pid, key):
    total = 0
    for task in os.listdir(f"/proc/{pid}/task"):
        for line in open(f"/proc/{pid}/task/{task}/status"):
            if line.startswith(key):
                total += int(line.split()[1])
    return total


def rss_mib(pid):
    for line in open(f"/proc/{pid}/status"):
        if line.startswith("VmRSS:"):
            return int(line.split()[1]) / 1024
    return 0.0


def idle(name, pid):
    time.sleep(5)
    cpu, wakeups, start = cpu_seconds(pid), status(pid, "voluntary_ctxt_switches"), time.monotonic()
    time.sleep(IDLE)
    elapsed = time.monotonic() - start
    print(f"BENCH idle {name} seconds={elapsed:.0f} cpu_percent_of_one_core={100 * (cpu_seconds(pid) - cpu) / elapsed:.2f} "
          f"wakeups_per_s={(status(pid, 'voluntary_ctxt_switches') - wakeups) / elapsed:.1f} rss_mib={rss_mib(pid):.0f}", flush=True)


def main():
    work = tempfile.mkdtemp(prefix="fc-bench-")
    os.mkdir(os.path.join(work, "a"))
    for i in range(100):
        open(os.path.join(work, "a", f"file{i:03}.txt"), "w").close()
    env = dict(os.environ, HOME=work, XDG_STATE_HOME=os.path.join(work, "state"), XDG_CONFIG_HOME=os.path.join(work, "config"),
               TERM="xterm-256color")
    env.pop("WAYLAND_DISPLAY", None)
    read, write = os.pipe()
    server = subprocess.Popen(["Xvfb", "-displayfd", str(write), "-screen", "0", "1280x800x24", "-nolisten", "tcp"],
                              pass_fds=(write,), stderr=subprocess.DEVNULL)
    os.close(write)
    try:
        env["DISPLAY"] = ":" + os.read(read, 16).decode().strip()
        folder = os.path.join(work, "a")
        for flag in ("--gui", "--soft"):
            times = []
            for _ in range(11):
                start = time.monotonic()
                done = subprocess.run([BIN, flag, "--exit-after-frames=1", folder], env=env, capture_output=True, timeout=60)
                times.append((time.monotonic() - start) * 1000)
                assert done.returncode == 0, done.stderr
            times = sorted(times[1:])
            print(f"BENCH start {flag} to_first_frame_and_exit_p50_ms={times[len(times) // 2]:.0f} max_ms={times[-1]:.0f}", flush=True)
        for flag in ("--gui", "--soft"):
            app = subprocess.Popen([BIN, flag, folder], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            try:
                idle(flag, app.pid)
                assert app.poll() is None, "the program ended by itself"
            finally:
                app.kill()
                app.wait()
        env.pop("DISPLAY")
        pid, fd = pty.fork()
        if pid == 0:
            os.execve(BIN, [BIN, "--tui", folder], env)
        os.set_blocking(fd, False)
        try:
            time.sleep(1)
            try:
                os.read(fd, 1 << 20)
            except BlockingIOError:
                pass
            idle("--tui", pid)
        finally:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
    finally:
        server.terminate()
        server.wait()
        shutil.rmtree(work, ignore_errors=True)


main()
