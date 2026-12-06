"""Open every case in the terminal UI, press keys, quit; report crashes and leaks.

usage: run_tui_cases.py PISTUI_BINARY CASES_DIR [case-name ...]
Needs only Python. Waits for the screen to go quiet after each key instead of
sleeping, so a slow redraw is not mistaken for a lost key. Does not press `y`
(it would overwrite the clipboard).
"""
import fcntl, json, os, pty, re, select, signal, struct, sys, termios, time

# what trace text must never put on the terminal (the UI's own ESC sequences are fine)
LEAK = re.compile("[\x00\x07\x80-\x9f\u2028\u2029\u202a-\u202e\u2066-\u2069]")

binary, d = sys.argv[1], sys.argv[2]
only = sys.argv[3:]
KEYS = [b"\t", b"jjj", b"k", b"G", b"g", b"e", b"t", b"b", b"?", b"?", b"n", b"p", b"\t", b"/", b"\x1b"]
bad = 0


def fail(case, msg):
    global bad
    bad += 1
    print(f"FAIL {case}: {msg}")


def drive(path, cols=120, rows=30):
    env = {k: v for k, v in os.environ.items() if not k.startswith("LANGFUSE")}
    env["TERM"] = "xterm-256color"
    pid, fd = pty.fork()
    if pid == 0:
        os.execve(binary, [binary, "--file", path], env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    raw = bytearray()

    def settle(quiet=0.15, cap=6.0):
        t0, last = time.time(), time.time()
        while time.time() - t0 < cap:
            r, _, _ = select.select([fd], [], [], 0.1)
            if r:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    return False
                if not data:
                    return False
                raw.extend(data)
                last = time.time()
            elif time.time() - last > quiet:
                return True
        return True

    settle(0.5, 30)
    try:
        for k in KEYS:
            os.write(fd, k)
            if not settle():
                break
        os.write(fd, b"\x1b")
        settle(0.3, 3)
        os.write(fd, b"q")
        settle(0.3, 5)
    except OSError:
        pass  # the program closed its terminal: its exit status says why
    # keys queue behind a slow redraw, so q can take a while; keep reading the
    # terminal while waiting, or a program blocked on output cannot exit
    def reap(seconds):
        end = time.time() + seconds
        while time.time() < end:
            p, status = os.waitpid(pid, os.WNOHANG)
            if p:
                return status
            settle(0.1, 0.5)
        return None

    status = reap(40)
    if status is None:
        os.kill(pid, signal.SIGKILL)
        reap(5)
        return bytes(raw), None
    return bytes(raw), os.waitstatus_to_exitcode(status)


expect = json.load(open(os.path.join(d, "expect.json")))
for case, exp in expect.items():
    if only and case not in only:
        continue
    f = os.path.join(d, case + ".json")
    if exp.get("exit", 0) != 0 or not os.path.exists(f):
        continue
    t = time.time()
    raw, code = drive(f)
    secs = time.time() - t
    if code is None:
        fail(case, "did not quit on q within 4s (or hung)")
    elif code != 0:
        fail(case, f"exit {code}" + (f" (signal {-code})" if code < 0 else ""))
    if b"panicked" in raw:
        fail(case, "panic on screen")
    leak = LEAK.search(raw.decode("utf8", "replace"))
    if b"\x1b]0;owned" in raw or leak:
        fail(case, "data reached the terminal as a control sequence: " + (leak.group().encode("unicode_escape").decode() if leak else "OSC title"))
    if b"\x1b[?1049l" not in raw:
        fail(case, "did not leave the alternate screen")
    print(f"  {case}: {secs:.0f}s", flush=True)
    if secs > 150:
        fail(case, f"took {secs:.0f}s")
print(f"{'FAILED' if bad else 'ok'}: {bad} broken rule(s)")
sys.exit(1 if bad else 0)
