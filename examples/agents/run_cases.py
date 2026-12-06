"""Run pistui over every case from gen_cases.py and hold it to the invariants.

usage: run_cases.py PISTUI_BINARY CASES_DIR [case-name ...]
Prints one line per broken rule; exits 1 if any rule broke. Needs only Python.
"""
import json, os, re, subprocess, sys, time

binary, d = sys.argv[1], sys.argv[2]
only = sys.argv[3:]
expect = json.load(open(os.path.join(d, "expect.json")))
BAD = re.compile("[\x00-\x08\x0b-\x1f\x7f-\x9f\u2028\u2029\u202a-\u202e\u2066-\u2069]")  # newline and tab are fine
bad_count = 0


def sh(args, timeout=60):
    t = time.time()
    try:
        p = subprocess.run([binary, *args], capture_output=True, timeout=timeout,
                           env={k: v for k, v in os.environ.items() if not k.startswith("LANGFUSE")})
    except subprocess.TimeoutExpired:
        return None, "", "", time.time() - t
    return p.returncode, p.stdout.decode("utf8", "replace"), p.stderr.decode("utf8", "replace"), time.time() - t


def fail(case, msg):
    global bad_count
    bad_count += 1
    print(f"FAIL {case}: {msg}")


for case, exp in expect.items():
    if only and case not in only:
        continue
    f = os.path.join(d, case + ".json")
    if not os.path.exists(f):
        continue
    want_exit = exp.get("exit", 0)
    code, out, err, secs = sh(["get", "--file", f])
    if code is None:
        fail(case, "get timed out (60s)")
        continue
    if "panicked" in err or "RUST_BACKTRACE" in err:
        fail(case, "panic: " + err.strip().splitlines()[0][:120])
    if code != want_exit:
        fail(case, f"exit {code}, wanted {want_exit}: {err.strip()[:140]}")
        continue
    if want_exit != 0:
        if not err.strip():
            fail(case, "refused with no message on stderr")
        continue
    if secs > 15:
        fail(case, f"get took {secs:.1f}s")
    m = BAD.search(out)
    if m:
        fail(case, f"control/bidi character U+{ord(m.group()):04X} reached stdout")
    lines = out.splitlines()
    if len(lines) > 330:
        fail(case, f"default get printed {len(lines)} lines")
    for s in exp.get("contains", []):
        if s not in out:
            fail(case, f"output lacks {s!r}")
    for s in exp.get("absent", []):
        if s in out:
            fail(case, f"output has {s!r}")
    # determinism
    code2, out2, _, _ = sh(["get", "--file", f])
    if out2 != out:
        fail(case, "two runs differ")
    # json
    code, js, err, _ = sh(["get", "--file", f, "--json"])
    try:
        j = json.loads(js)
    except Exception as e:
        fail(case, f"--json invalid: {e}")
        continue
    if BAD.search(js.replace("\\n", "")) and not re.search(r"\\u", js):
        pass
    ns = [s["n"] for s in j["steps"] if s["n"] is not None]
    if ns and ns != sorted(ns):
        fail(case, "step numbers not ascending in --json")
    allj = json.loads(sh(["get", "--file", f, "--json", "--all"])[1])
    nums = [s["n"] for s in allj["steps"]]
    if nums != list(range(1, len(nums) + 1)):
        fail(case, f"step numbers are not 1..N: {nums[:8]}…")
    if exp.get("calm_wrappers"):
        treej = json.loads(sh(["get", "--file", f, "--json", "--tree", "--all"])[1])["steps"]
        loud = [s["name"] for s in treej if s["health"] == "propagated"]
        if loud:
            fail(case, f"wrappers still propagated after a retry: {loud}")
    if "order" in exp:
        names = [s["name"] for s in allj["steps"]]
        if names != exp["order"]:
            fail(case, f"steps in order {names}, wanted {exp['order']}")
    if "shown" in exp and len(nums) != exp["shown"]:
        fail(case, f"{len(nums)} steps shown, wanted {exp['shown']}")
    if "errors" in exp and j["trace"]["errors"] != exp["errors"]:
        fail(case, f"{j['trace']['errors']} errors, wanted {exp['errors']}")
    if exp.get("retried") is not None:
        got = sum(1 for s in allj["steps"] if s["health"] == "retried")
        if got != exp["retried"]:
            fail(case, f"{got} retried, wanted {exp['retried']}")
    if exp.get("lanes") and not any(s.get("lane") for s in allj["steps"]):
        fail(case, "no [agent] labels")
    # no row of the file may vanish from the tree view
    rows = len(json.load(open(f, encoding="utf-8-sig"))["observations"]) if os.path.getsize(f) < 50_000_000 else None
    tree = json.loads(sh(["get", "--file", f, "--json", "--tree", "--all"])[1])["steps"]
    if rows is not None and rows <= 5000 and len(tree) != rows:
        fail(case, f"{rows} rows in the file, {len(tree)} steps in --tree")
    # next: names a step that exists and prints
    mm = re.search(r"next: pistui get \S+ --step (\d+)", out)
    if nums and not mm:
        if "--tree" not in out.splitlines()[-1]:
            fail(case, "no next: line")
    if mm:
        n = int(mm.group(1))
        c, so, se, _ = sh(["get", "--file", f, "--step", str(n)])
        if c != 0:
            fail(case, f"next: step {n} does not print: {se.strip()[:100]}")
        elif "final" in exp and exp["final"] not in so.splitlines()[0]:
            fail(case, f"next: points at {so.splitlines()[0]!r}, wanted a step named {exp['final']!r}")
        if BAD.search(so):
            fail(case, "control character in --step output")
    # other views
    for extra in (["--tree"], ["--errors"], ["--full"], ["--tree", "--json"]):
        c, o, e, s = sh(["get", "--file", f, *extra])
        if c is None:
            fail(case, f"{' '.join(extra)} timed out")
        elif c != 0:
            fail(case, f"{' '.join(extra)} exit {c}: {e.strip()[:100]}")
        elif "--json" not in extra and BAD.search(o):
            fail(case, f"control character in {' '.join(extra)}")
    c, o, e, _ = sh(["ls", "--file", f])
    if c != 0:
        fail(case, f"ls exit {c}: {e.strip()[:100]}")
    elif BAD.search(o) or len(o.strip().splitlines()) != 1:
        fail(case, f"ls output is not one clean line: {o!r}"[:140])
    for k in (1, len(nums)) if nums else ():
        c, o, e, _ = sh(["get", "--file", f, "--step", str(k)])
        if c != 0:
            fail(case, f"--step {k} exit {c}")
        if BAD.search(o):
            fail(case, f"control character in --step {k}")

print(f"{'FAILED' if bad_count else 'ok'}: {bad_count} broken rule(s)")
sys.exit(1 if bad_count else 0)
