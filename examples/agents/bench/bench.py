"""Does an agent find the real failure faster with pistui than with the raw trace?

usage: bench.py PISTUI_BINARY OUT_DIR [--reps N] [--model M] [--case NAME ...] [--pilot]

Each run: a fresh empty directory holding only trace.json (a neutral name), the
same prompt and tools for both arms, and for the `pistui` arm the binary on PATH
plus skills/pistui/SKILL.md appended to the system prompt. The agent answers on
one `ANSWER:` line; key.json (written by hand, before any run) grades it by
script. Cost, tokens and turns come from `claude -p --output-format json`.
Results append to OUT_DIR/results.jsonl, so a rerun skips what is done.
Synthetic traces only; the author wrote both the traces and the key.
"""
import json, os, re, shutil, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "../../.."))
binary, out = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
args = sys.argv[3:]
reps = int(args[args.index("--reps") + 1]) if "--reps" in args else 3
model = args[args.index("--model") + 1] if "--model" in args else "claude-sonnet-5-5"
only = [args[i + 1] for i, a in enumerate(args) if a == "--case"]
pilot = "--pilot" in args
key = {k: v for k, v in json.load(open(os.path.join(HERE, "key.json"))).items() if not k.startswith("_")}
os.makedirs(out, exist_ok=True)

PROMPT = (
    "trace.json in the current directory is a saved Langfuse trace (JSON) of an AI agent run. "
    "Find every step that failed and was never recovered. A failed step counts as recovered only "
    "if the same call (same tool name and same input) was made again later and succeeded. Ignore "
    "recovered failures, and ignore steps that only contain a failed step. "
    "Finish with one line and nothing after it: `ANSWER: <step name> | <cause as recorded>` for "
    "each unrecovered failure, joined with ` ; `."
)
skill = open(os.path.join(REPO, "skills/pistui/SKILL.md")).read().split("---", 2)[2].strip()

# cases the generator writes; the gen directory is outside the repo and holds expect.json,
# which the agent never sees
gen = os.path.join(out, "_gen")
if not os.path.exists(gen):
    subprocess.run([sys.executable, os.path.join(REPO, "examples/agents/gen_cases.py"), gen, "--big"],
                   check=True, stdout=subprocess.DEVNULL)


def source(case):
    s = key[case]["source"]
    return os.path.join(gen, case + ".json") if s == "cases" else os.path.join(REPO, s)


def grade(case, text):
    m = re.findall(r"^\s*`?ANSWER:(.*?)`?\s*$", text or "", re.M)
    segs = [x.strip() for x in m[-1].split(" ; ")] if m else []
    want = key[case]["answers"]
    used, found = set(), 0
    for a in want:
        for i, s in enumerate(segs):
            if i not in used and a["step"] in s and any(c.lower() in s.lower() for c in a["cause_any"]):
                used.add(i)
                found += 1
                break
    extra = len(segs) - len(used)
    return {"found": found, "wanted": len(want), "extra": extra, "ok": found == len(want) and extra == 0}


def run(case, arm, rep):
    d = tempfile.mkdtemp(prefix="bench-", dir=out)
    shutil.copy(source(case), os.path.join(d, "trace.json"))
    env = {k: v for k, v in os.environ.items() if not k.startswith(("LANGFUSE", "ANTHROPIC", "CLAUDE"))}
    cmd = ["claude", "-p", PROMPT, "--model", model, "--output-format", "json",
           "--setting-sources", "", "--strict-mcp-config", "--disable-slash-commands",
           "--no-session-persistence", "--max-budget-usd", "1.5",
           "--tools", "Bash,Read", "--permission-mode", "dontAsk",
           "--allowedTools", "Bash", "Read"]
    if arm == "pistui":
        bindir = os.path.join(d, ".bin")
        os.makedirs(bindir)
        shutil.copy(binary, os.path.join(bindir, "pistui"))
        env["PATH"] = bindir + os.pathsep + env["PATH"]
        cmd += ["--append-system-prompt", skill]
    t0 = time.time()
    try:
        p = subprocess.run(cmd, cwd=d, env=env, capture_output=True, text=True, timeout=900)
        j = json.loads(p.stdout) if p.stdout.strip().startswith("{") else {}
        err = None if j else (p.stderr or p.stdout)[:300]
    except subprocess.TimeoutExpired:
        j, err = {}, "timeout"
    u = j.get("usage") or {}
    row = {"case": case, "arm": arm, "rep": rep, "secs": round(time.time() - t0, 1),
           "cost": j.get("total_cost_usd"), "turns": j.get("num_turns"),
           "in": u.get("input_tokens"), "cache_read": u.get("cache_read_input_tokens"),
           "cache_write": u.get("cache_creation_input_tokens"), "out": u.get("output_tokens"),
           "error": err or (j.get("subtype") if j.get("is_error") else None),
           "answer": (j.get("result") or "")[-400:], **grade(case, j.get("result"))}
    shutil.rmtree(d, ignore_errors=True)
    return row


done = set()
rp = os.path.join(out, "results.jsonl")
if os.path.exists(rp):
    for line in open(rp):
        r = json.loads(line)
        done.add((r["case"], r["arm"], r["rep"]))
cases = only or list(key)
if pilot:
    cases, reps = only or ["monster"], 1
for rep in range(reps):
    for case in cases:
        for arm in ("raw", "pistui"):
            if (case, arm, rep) in done:
                continue
            r = run(case, arm, rep)
            with open(rp, "a") as f:
                f.write(json.dumps(r) + "\n")
            print(f"{case:48} {arm:7} rep{rep} ok={r['ok']} found={r['found']}/{r['wanted']} extra={r['extra']} "
                  f"cost={r['cost']} turns={r['turns']} err={r['error']}", flush=True)
