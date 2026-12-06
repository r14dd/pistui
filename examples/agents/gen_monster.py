"""Synthetic monster trace: multi-agent LangGraph-ish run, in page-download format.
usage: gen_monster.py OUT.json [workers=40]
  SMALL=1    short prompts and payloads (the tests/fixtures/monster.json one: SMALL=1 ... 12)
  OVERLAP=1  workers start every 2 s and last 8 s, so they interleave (default: one after another)
rows ~ 10 * workers"""
import json, os, random, sys, datetime as dt

out = sys.argv[1]
WORKERS = int(sys.argv[2]) if len(sys.argv) > 2 else 40
random.seed(7)
TRACE = "feedfacefeedfacefeedfacefeedface"
T0 = dt.datetime(2026, 12, 6, 8, 0, 0, tzinfo=dt.timezone.utc)
rows, n = [], 0
clock = 0.0  # seconds since T0


def ts(s):
    return (T0 + dt.timedelta(seconds=s)).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"


def oid():
    global n
    n += 1
    return f"{n:016x}"


def row(type_, name, parent, start, dur, **kw):
    r = {
        "id": kw.pop("id", None) or oid(), "traceId": TRACE, "userId": "user-monster",
        "sessionId": "monster-session", "projectId": "REDACTED",
        "startTime": ts(start), "endTime": ts(start + dur) if dur is not None else None,
        "parentObservationId": parent, "type": type_, "environment": "default",
        "name": name, "level": kw.pop("level", "DEFAULT"), "traceName": "orchestrator",
        "statusMessage": kw.pop("status", ""), "model": kw.pop("model", ""),
        "modelParameters": {}, "completionStartTime": None,
        "usageDetails": kw.pop("usage", {}), "costDetails": kw.pop("cost", {}),
        "latency": dur, "toolCallNames": kw.pop("names", []), "toolCalls": kw.pop("calls", []),
        "tags": ["synthetic", "monster"], "toolDefinitions": {},
        "input": kw.pop("inp", None), "output": kw.pop("outp", None),
        "metadata": {"langgraph_node": name, "langgraph_step": n},
    }
    r.update(kw)
    rows.append(r)
    return r["id"]


def j(x):
    return json.dumps(x, ensure_ascii=False)


SMALL = os.environ.get("SMALL") == "1"  # fixture size: short prompts, small blob
SYSTEM = "You are a careful research supervisor. " + "Follow the policy. " * (6 if SMALL else 300)


def llm(parent, start, dur, calls, text="", level="DEFAULT", status="", model="gpt-4.1", reasoning=False):
    msgs = [{"role": "system", "content": SYSTEM}, {"role": "user", "content": "Investigate the incident and report."}]
    tc = [{"name": c[0], "args": c[1], "id": c[2], "type": "tool_call"} for c in calls]
    usage = {"input": random.randint(2000, 9000), "output": random.randint(20, 400)}
    if reasoning:
        usage["output_reasoning_tokens"] = 3000
        usage["input_cached_tokens"] = 1500
    usage["total"] = usage["input"] + usage["output"]
    return row("GENERATION", "ChatModel", parent, start, dur, model=model, usage=usage,
               cost={"total": round(usage["total"] * 2e-6, 6)}, level=level, status=status,
               names=[c[0] for c in calls],
               calls=[j({"id": c[2], "arguments": j(c[1]), "type": "tool_call", "index": i}) for i, c in enumerate(calls)],
               inp=j(msgs), outp=j({"role": "assistant", "content": text, "tool_calls": tc}),
               completionStartTime=ts(start + dur / 3))


def tool(parent, name, start, dur, args, result, cid, level="DEFAULT", status="", raw=False):
    outp = result if raw else j({"content": j(result) if not isinstance(result, str) else result,
                                 "type": "tool", "name": name, "tool_call_id": cid})
    return row("TOOL", name, parent, start, dur, inp=j(args), outp=outp, level=level, status=status,
               metadata={"tool_call_id": cid})


root = row("AGENT", "orchestrator", None, 0, 400.0, inp=j({"task": "Why is auth degraded? Fix or escalate."}),
           outp=j({"report": "see steps"}), level="ERROR", status="1 worker escalated")
planner = row("AGENT", "planner", root, 0.1, 5.0)
c1 = row("CHAIN", "route", planner, 0.1, 0.01)
llm(planner, 0.2, 2.0, [("get_service_status", {"name": "auth"}, "c-s1"), ("get_recent_errors", {"name": "auth"}, "c-s2"),
                         ("search_runbook", {"q": "auth degraded"}, "c-s3")], reasoning=True)
# parallel tools: listed out of start order, overlapping
tools_chain = row("CHAIN", "tools", planner, 2.2, 3.0)
tool(tools_chain, "search_runbook", 2.4, 2.0, {"q": "auth degraded"}, "Runbook 4.2: restart pods (see §3).\nTHEN page oncall.", "c-s3", raw=True)
tool(tools_chain, "get_service_status", 2.2, 0.5, {"name": "auth"}, {"name": "auth", "status": "degraded"}, "c-s1")
tool(tools_chain, "get_recent_errors", 2.3, 1.0, {"name": "auth"}, {"error": "log backend timeout"}, "c-s2")  # error-in-output, not marked failed

clock = 6.0
rank = []
for w in range(WORKERS):
    wk = row("AGENT", f"worker_{w}", root, clock, 8.0, inp=j({"shard": w}))
    sub = row("AGENT", "sub_agent", wk, clock + 0.1, 7.5)           # 3 levels of agents
    inner = row("CHAIN", "graph", sub, clock + 0.1, 7.4)
    row("CHAIN", "route", inner, clock + 0.1, 0.01)
    cid = f"c-{w}-a"
    llm(inner, clock + 0.2, 1.5, [("fetch_shard", {"shard": w, "page": 1}, cid)], model="gpt-4.1" if w % 3 else "claude-sonnet-5-5")
    tc_ = row("CHAIN", "tools", inner, clock + 1.7, 3.0)
    kind = w % 10
    if kind == 0:   # retry storm: 429, 429, ok
        tool(tc_, "fetch_shard", clock + 1.7, 0.2, {"shard": w, "page": 1}, "", cid, level="ERROR", status="429 Too Many Requests")
        tool(tc_, "fetch_shard", clock + 2.0, 0.2, {"shard": w, "page": 1}, "", cid + "b", level="ERROR", status="429 Too Many Requests")
        tool(tc_, "fetch_shard", clock + 2.6, 0.4, {"shard": w, "page": 1}, {"rows": 3}, cid + "c")
    elif kind == 1:  # huge output (300 kB), cut expected
        tool(tc_, "fetch_shard", clock + 1.7, 0.9, {"shard": w, "page": 1}, {"rows": [{"id": i, "blob": "x" * 60} for i in range(40 if SMALL else 3500)]}, cid)
    elif kind == 2:  # hostile text: ANSI escapes, OSC title, bell, RTL, emoji, wide CJK, NULs, no-space line
        evil = "\x1b[2J\x1b[Hpwned\x1b]0;owned title\x07\x07 ‮evil‬ 😀 日本語テキスト \x00\x01 " + "A" * (200 if SMALL else 4000)
        tool(tc_, "fetch_shard", clock + 1.7, 0.3, {"shard": w, "note": evil[:80]}, evil, cid, raw=True)
    elif kind == 3:  # text that looks like a number / json-ish
        tool(tc_, "fetch_shard", clock + 1.7, 0.3, {"shard": w}, "007", cid, raw=True)
    elif kind == 4:  # tool errors, cause only in output
        tool(tc_, "fetch_shard", clock + 1.7, 0.3, {"shard": w}, {"error": "shard offline", "code": 503}, cid, level="ERROR", status="TOOL_ERROR")
    elif kind == 5:  # WARNING level, and unknown kinds
        tool(tc_, "fetch_shard", clock + 1.7, 0.3, {"shard": w}, {"rows": 0}, cid, level="WARNING", status="empty page")
        row("RETRIEVER", "vector_search", inner, clock + 2.0, 0.4, inp=j({"q": "x"}), outp=j({"docs": [1, 2]}))
        row("GUARDRAIL", "pii_filter", inner, clock + 2.1, 0.1, outp=j({"blocked": False}))
        row("FOOBAR", "mystery", inner, clock + 2.2, 0.1)
        row("EMBEDDING", "embed", inner, clock + 2.3, 0.1, model="text-embed-3", usage={"input": 12, "total": 12})
        row("EVENT", "checkpoint", inner, clock + 2.4, None)
    elif kind == 6:  # tool that is itself an agent (container with a model + tool inside)
        outer = row("TOOL", "delegate", tc_, clock + 1.7, 3.0, inp=j({"to": "specialist"}), outp=j({"ok": True}))
        sp = row("AGENT", "specialist", outer, clock + 1.8, 2.8)
        llm(sp, clock + 1.9, 1.0, [("deep_probe", {"w": w}, cid + "p")])
        tool(sp, "deep_probe", clock + 3.0, 1.0, {"w": w}, {"ok": 1}, cid + "p")
    elif kind == 7:  # model asks for a tool that never runs; plus a tool run nobody asked for
        llm(tc_, clock + 1.7, 0.5, [("never_ran", {"w": w}, cid + "n")])
        tool(tc_, "unasked_tool", clock + 2.4, 0.2, {"w": w}, {"hi": 1}, "c-orphan-" + str(w))
    elif kind == 8:  # malformed rows: orphan parent, self-parent, missing end, end before start, duplicate id
        row("TOOL", "orphan_tool", "deadbeefdeadbeef", clock + 1.7, 0.1, inp=j({}), outp=j({"o": 1}))
        sid = oid(); row("SPAN", "self_parent", sid, clock + 1.8, 0.1, id=sid)
        row("TOOL", "no_end", tc_, clock + 1.9, None, inp=j({"a": 1}))
        row("TOOL", "backwards", tc_, clock + 2.5, -0.5, inp=j({"a": 1}), outp=j({"a": 1}))
        dup = oid(); row("TOOL", "dup_a", tc_, clock + 2.0, 0.1, id=dup); row("TOOL", "dup_b", tc_, clock + 2.1, 0.1, id=dup)
    else:            # plain success, nulls and empties everywhere
        tool(tc_, "fetch_shard", clock + 1.7, 0.3, {"shard": w, "page": 1}, {"rows": random.randint(1, 9)}, cid)
        row("TOOL", "empty_io", tc_, clock + 2.0, 0.1)
        row("TOOL", "empty_strings", tc_, clock + 2.0, 0.1, inp="", outp="")
    llm(inner, clock + 4.8, 2.5, [], text=f"shard {w} done" + (" — résumé ✓" if w % 2 else ""))
    if kind == 4:  # error propagates up through every ancestor, run continues
        for r in rows:
            if r["id"] in (inner, sub, wk):
                r["level"] = "ERROR"; r["statusMessage"] = "TOOL_ERROR"
    clock += 2.0 if os.environ.get("OVERLAP") == "1" else 8.2

# final: supervisor aggregates, one real unhandled crash at the end
agg = row("AGENT", "aggregator", root, clock, 6.0)
llm(agg, clock + 0.1, 3.0, [("escalate", {"to": "oncall", "why": "auth degraded; 4 shards offline"}, "c-esc")], reasoning=True)
tool(agg, "escalate", clock + 3.2, 1.0, {"to": "oncall"}, "", "c-esc", level="ERROR", status="PagerDuty 403: integration key revoked")

json.dump({"observations": rows, "scores": []}, open(out, "w"), ensure_ascii=False)
print(len(rows), "rows")
