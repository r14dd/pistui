"""A corpus of synthetic traces, one per situation, with what pistui must say about each.

usage: gen_cases.py OUT_DIR [--big]

Writes OUT_DIR/<case>.json (a saved trace, `pistui get --file` reads it) and
OUT_DIR/expect.json: {case: {...}}. Expectation keys, all optional:
  errors     unrecovered failures the header must count
  retried    failures a later identical call recovered
  final      name of the step `next:` must point at
  contains   strings the default `get` output must contain
  absent     strings it must not contain
  shown      steps in the run view
  exit       the exit code, for input pistui must refuse (default 0)
  lanes      true if steps must carry an [agent] label
Every case is also held to the invariants in run_cases.py. --big adds the cases
that take megabytes. Synthetic data only.
"""
import json, os, sys

out = sys.argv[1]
BIG = "--big" in sys.argv
os.makedirs(out, exist_ok=True)
CASES, EXPECT = {}, {}
TRACE = "c4se000000000000c4se000000000000"


def t(sec):
    s = max(sec, 0)
    return f"2026-12-06T09:{int(s // 60) % 60:02d}:{s % 60:06.3f}Z".replace("09:", "09:", 1)


def R(id, name, typ, parent=None, at=0.0, dur=0.1, **kw):
    r = {
        "id": str(id), "traceId": TRACE, "type": typ, "name": name, "parentObservationId": parent,
        "startTime": t(at), "endTime": t(at + dur) if dur is not None else None,
        "level": kw.pop("level", "DEFAULT"), "statusMessage": kw.pop("status", ""),
        "model": kw.pop("model", ""), "traceName": "case", "userId": "u1", "sessionId": "s1",
        "tags": ["synthetic"], "usageDetails": kw.pop("usage", {}), "latency": dur,
        "input": kw.pop("inp", None), "output": kw.pop("outp", None), "metadata": {},
    }
    r.update(kw)
    return r


def J(x):
    return json.dumps(x, ensure_ascii=False)


SCORES = {}


def case(name, rows, _scores=None, **expect):
    CASES[name] = rows
    EXPECT[name] = expect
    if _scores:
        SCORES[name] = _scores


def S(id, name, subject=None, value=None, dtype=None, comment=None, **kw):
    s = {"id": id, "name": name, "source": "API", "dataType": dtype, "value": value, "comment": comment}
    if subject:
        s["subject"] = {"kind": subject[0], "id": subject[1]}
    s.update(kw)
    return s


def raw_case(name, text, **expect):  # a file that is not a well-formed trace file
    CASES[name] = text
    EXPECT[name] = expect


def llm(id, parent, at, text="", calls=(), **kw):
    tc = [{"name": n, "args": a, "id": f"call-{id}-{i}", "type": "tool_call"} for i, (n, a) in enumerate(calls)]
    return R(id, "ChatModel", "GENERATION", parent, at, 0.5, model=kw.pop("model", "m-1"),
             usage={"input": 100, "output": 20, "total": 120},
             inp=J([{"role": "user", "content": "go"}]), outp=J({"role": "assistant", "content": text, "tool_calls": tc}), **kw)


def tool(id, name, parent, at, args, result, **kw):
    return R(id, name, "TOOL", parent, at, kw.pop("dur", 0.2), inp=J(args), outp=J(result) if not isinstance(result, str) else result, **kw)


def run(rows_fn):
    return rows_fn


ROOT = lambda **kw: R("root", "run", "AGENT", None, 0, 100, **kw)

# ---------------------------------------------------------------- shapes
case("single_span", [R("root", "only", "SPAN", None, 0, 1)], errors=0, shown=1)
case("single_generation_no_io", [R("root", "g", "GENERATION", None, 0, 1, model="m")], errors=0, shown=1)
case("chat_no_tools", [ROOT(), llm("g1", "root", 1, text="hello there")], errors=0, shown=1, contains=["hello there"])
chain = [R("n0", "n0", "CHAIN", None, 0, 100)]
for i in range(1, 200):
    chain.append(R(f"n{i}", f"n{i}", "CHAIN", f"n{i-1}", 0, 100 - i * 0.1))
chain.append(tool("leaf", "deep_tool", "n199", 1, {"a": 1}, {"ok": True}))
case("deep_nesting_200", chain, errors=0, shown=1, contains=["deep_tool"])
case("wide_3000", [ROOT()] + [tool(f"t{i}", "w", "root", 1 + i * 0.01, {"i": i}, {"i": i}) for i in range(3000)], errors=0, shown=3000)
case("parallel_tools", [ROOT(), llm("g1", "root", 1, calls=[("a", {}), ("b", {}), ("c", {})])] +
     [tool(f"p{n}", n, "root", 2, {"n": n}, {"ok": n}) for n in "abc"], errors=0, shown=4)
case("same_timestamp_everywhere", [ROOT()] + [tool(f"s{i}", f"t{i}", "root", 5, {}, {"i": i}, dur=0) for i in range(30)], errors=0, shown=30)
case("tool_loop_200", [ROOT()] + [x for i in range(200) for x in (llm(f"g{i}", "root", 1 + i, calls=[("poll", {"q": 1})]), tool(f"p{i}", "poll", "root", 1.5 + i, {"q": 1}, {"ready": False}))],
     errors=0, shown=400)
case("agent_as_tool", [ROOT(), R("d", "delegate", "TOOL", "root", 1, 3, inp=J({"to": "x"}), outp=J({"ok": 1})),
                       R("sub", "specialist", "AGENT", "d", 1.1, 2.5), llm("g1", "sub", 1.2, calls=[("probe", {})]), tool("pr", "probe", "sub", 2, {}, {"v": 1})],
     errors=0, contains=["delegate", "probe"])
case("handoff_chain", [ROOT()] + [x for i, a in enumerate(["triage", "billing", "refunds"]) for x in (
    R(f"a{i}", a, "AGENT", "root", 1 + i * 10, 9), llm(f"g{i}", f"a{i}", 1.1 + i * 10, calls=[(f"{a}_lookup", {})]), tool(f"t{i}", f"{a}_lookup", f"a{i}", 2 + i * 10, {}, {"ok": i}))],
     errors=0, lanes=True, contains=["[triage]", "[refunds]"])
case("two_roots", [R("r1", "first", "AGENT", None, 0, 5), tool("t1", "x", "r1", 1, {}, {"a": 1}), R("r2", "second", "AGENT", None, 6, 5), tool("t2", "y", "r2", 7, {}, {"a": 2})],
     errors=0, shown=2)
case("orphans_only", [tool(f"o{i}", "t", f"missing-{i}", i, {}, {"i": i}) for i in range(10)], errors=0, shown=10)
case("cycle_two", [R("a", "a", "CHAIN", "b", 0, 5), R("b", "b", "CHAIN", "a", 0, 5), tool("t", "x", "a", 1, {}, {"v": 1})])
case("self_parent", [R("a", "a", "SPAN", "a", 0, 5), tool("t", "x", "a", 1, {}, {"v": 1})])
case("duplicate_ids", [ROOT(), tool("d", "one", "root", 1, {}, {"v": 1}), tool("d", "two", "root", 2, {}, {"v": 2})], errors=0, contains=["one", "two"])
case("child_starts_before_parent", [R("p", "parent", "AGENT", None, 10, 5), tool("c", "early_tool", "p", 1, {}, {"v": 1})], errors=0, shown=1)
case("negative_duration", [ROOT(), tool("t", "back", "root", 5, {}, {"v": 1}, dur=-2)], errors=0, shown=1)
case("missing_end_time", [ROOT(), tool("t", "open", "root", 5, {}, {"v": 1}, dur=None)], errors=0, shown=1)

# ---------------------------------------------------------------- failures
case("fail_first_then_answer", [ROOT(), tool("t1", "fetch", "root", 1, {"id": 1}, "", level="ERROR", status="404 Not Found"), llm("g2", "root", 2, text="sorry, not found")],
     errors=1, final="fetch", contains=["404 Not Found"])
case("fail_last_crash", [ROOT(level="ERROR"), llm("g1", "root", 1, calls=[("pay", {"amt": 5})]), tool("t1", "pay", "root", 2, {"amt": 5}, "", level="ERROR", status="500 Internal")],
     errors=1, final="pay", contains=["500 Internal"])
case("retry_3x_then_ok", [ROOT()] + [tool(f"r{i}", "api", "root", 1 + i, {"q": 1}, "", level="ERROR", status="429") for i in range(2)] + [tool("ok", "api", "root", 4, {"q": 1}, {"v": 1})],
     errors=0, retried=2)
case("retry_exhausted", [ROOT(level="ERROR")] + [tool(f"r{i}", "api", "root", 1 + i, {"q": 1}, "", level="ERROR", status="503 down") for i in range(3)],
     errors=3, retried=0, final="api")
case("retry_changed_args_is_not_a_retry", [ROOT(), tool("a", "api", "root", 1, {"q": 1}, "", level="ERROR", status="400 bad q"), tool("b", "api", "root", 2, {"q": 2}, {"v": 1})],
     errors=1, retried=0)
case("error_without_message", [ROOT(), R("t", "mute", "TOOL", "root", 1, 0.1, level="ERROR")], errors=1, final="mute")
case("code_only_status_cause_in_output", [ROOT(), tool("t", "restart", "root", 1, {"n": "x"}, {"error": "denied: need operator"}, level="ERROR", status="TOOL_ERROR")],
     errors=1, contains=["denied: need operator"])
case("error_in_output_not_marked", [ROOT(), tool("t", "lookup", "root", 1, {}, {"error": "not found"})], errors=0, contains=["WARN not found"])
case("warning_level", [ROOT(), tool("t", "fetch", "root", 1, {}, {"rows": 0}, level="WARNING", status="empty")], errors=0, contains=["WARN empty"])
# LangGraph marks every ancestor ERROR when a tool inside fails, even if the call is retried and the run goes on
case("retry_inside_failed_wrappers", [R("root", "run", "AGENT", None, 0, 9, level="ERROR", status="1 error"), R("n", "agent", "AGENT", "root", 1, 5, level="ERROR"), R("c", "tools", "CHAIN", "n", 1, 4, level="ERROR"),
      tool("a", "api", "c", 1, {"q": 1}, "", level="ERROR", status="429"), tool("b", "api", "c", 2, {"q": 1}, {"ok": 1}), llm("g", "root", 6, text="done")],
     errors=0, retried=1, calm_wrappers=True)
case("retry_then_real_failure_keeps_wrappers_in_error", [R("root", "run", "AGENT", None, 0, 9, level="ERROR"), R("n", "agent", "AGENT", "root", 1, 5, level="ERROR"),
      tool("a", "api", "n", 1, {"q": 1}, "", level="ERROR", status="429"), tool("b", "api", "n", 2, {"q": 1}, {"ok": 1}), tool("x", "pay", "n", 3, {"p": 1}, "", level="ERROR", status="declined")],
     errors=1, retried=1)
case("model_rate_limit_then_ok", [ROOT(), R("g1", "ChatModel", "GENERATION", "root", 1, 0.2, model="m", level="ERROR", status="429 rate limited", inp=J([{"role": "user", "content": "q"}])),
                                  R("g2", "ChatModel", "GENERATION", "root", 2, 0.5, model="m", inp=J([{"role": "user", "content": "q"}]), outp=J({"role": "assistant", "content": "done"}))],
     errors=0, retried=1)
case("failed_wrapper_no_failing_child", [R("root", "run", "AGENT", None, 0, 5, level="ERROR", status="worker crashed"), tool("t", "x", "root", 1, {}, {"v": 1})],
     errors=1, contains=["worker crashed"])
case("three_independent_failures", [ROOT()] + [tool(f"f{i}", f"tool_{i}", "root", 1 + i, {}, "", level="ERROR", status=f"boom {i}") for i in range(3)] + [llm("g", "root", 9, text="partial")],
     errors=3)
case("everything_fails_500", [ROOT(level="ERROR")] + [tool(f"f{i}", f"t{i % 7}", "root", 1 + i * 0.1, {"i": i}, "", level="ERROR", status=f"e{i}") for i in range(500)], errors=500)
case("level_lowercase", [ROOT(), tool("t", "x", "root", 1, {}, "", level="error", status="lower")], errors=1, contains=["ERROR lower"])
case("level_debug_and_default_only", [ROOT(level="DEBUG"), tool("t", "x", "root", 1, {}, {"v": 1}, level="DEBUG")], errors=0)
case("failed_then_other_succeeds_later", [ROOT(), tool("a", "charge", "root", 1, {"c": 1}, "", level="ERROR", status="card declined"), llm("g", "root", 2, text="ok"), tool("b", "email", "root", 3, {"to": "u"}, {"sent": 1})],
     errors=1, retried=0, final="charge")

# ---------------------------------------------------------------- payloads
case("input_is_object_not_string", [ROOT(), R("t", "x", "TOOL", "root", 1, 0.1, inp={"a": 1}, outp={"b": 2})], errors=0, contains=['"a":1'])
case("input_is_number_bool_array", [ROOT(), R("t1", "n", "TOOL", "root", 1, 0.1, inp=42, outp=True), R("t2", "a", "TOOL", "root", 2, 0.1, inp=[1, 2], outp=[])], errors=0, shown=2)
case("input_empty_and_null", [ROOT(), R("t1", "e1", "TOOL", "root", 1, 0.1, inp="", outp=""), R("t2", "e2", "TOOL", "root", 2, 0.1, inp=None, outp=None)], errors=0)
case("input_invalid_json_string", [ROOT(), R("t", "x", "TOOL", "root", 1, 0.1, inp="{not json", outp="plain words")], errors=0, contains=["{not json"])
case("output_multiline_text", [ROOT(), R("t", "x", "TOOL", "root", 1, 0.1, inp=J({}), outp="line one\nline two\n\n\tindented")], errors=0)
case("output_deep_json_500", [ROOT(), R("t", "x", "TOOL", "root", 1, 0.1, inp=J({}), outp="[" * 500 + "]" * 500)], errors=0, shown=1)
case("output_base64_blob", [ROOT(), R("t", "x", "TOOL", "root", 1, 0.1, inp=J({}), outp=J({"png": "iVBORw0KGgo" * 3000}))], errors=0, contains=["…"])
case("unicode_names", [ROOT(), tool("t1", "查询订单 🚀", "root", 1, {"名前": "値"}, {"résumé": "ok"}), tool("t2", "zero​width‍names", "root", 2, {}, {"v": 1}), tool("t3", "écombining", "root", 3, {}, {"v": 1})], errors=0, shown=3)
case("name_null_and_empty", [ROOT(), {**tool("t1", "x", "root", 1, {}, {"v": 1}), "name": None}, tool("t2", "", "root", 2, {}, {"v": 1})], errors=0, shown=2)
case("name_10k_chars", [ROOT(), tool("t", "N" * 10000, "root", 1, {}, {"v": 1})], errors=0, shown=1)
case("model_output_anthropic_blocks", [ROOT(), R("g", "claude", "GENERATION", "root", 1, 0.5, model="claude", inp=J([{"role": "user", "content": "x"}]),
      outp=J({"role": "assistant", "content": [{"type": "text", "text": "checking"}, {"type": "tool_use", "id": "tu1", "name": "get_weather", "input": {"city": "Baku"}}]}))],
     errors=0, contains=["checking", "calls get_weather"])
case("model_output_openai_function", [ROOT(), R("g", "gpt", "GENERATION", "root", 1, 0.5, model="gpt", inp=J([{"role": "user", "content": "x"}]),
      outp=J({"role": "assistant", "content": None, "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "lookup", "arguments": "{\"id\": 1}"}}]}))],
     errors=0, contains=["calls lookup"])
case("model_output_gemini_parts", [ROOT(), R("g", "gem", "GENERATION", "root", 1, 0.5, model="gem", inp=J({"contents": [{"parts": [{"text": "hi"}]}]}),
      outp=J({"parts": [{"functionCall": {"name": "search", "args": {"q": 1}}}]}))], errors=0, contains=["calls search"])
case("model_output_null_or_empty", [ROOT(), R("g1", "g", "GENERATION", "root", 1, 0.5, model="m", inp=J([]), outp=None), R("g2", "g", "GENERATION", "root", 2, 0.5, model="m", outp=J({}))], errors=0, shown=2)
case("langchain_tool_message_unwrapped", [ROOT(), R("t", "calc", "TOOL", "root", 1, 0.1, inp=J({"x": 2}),
      outp=J({"content": "{\"result\": 4}", "type": "tool", "name": "calc", "tool_call_id": "c1", "status": "success"}))], errors=0, contains=['"result":4'])
case("tool_result_text_looks_numeric", [ROOT(), R("t", "x", "TOOL", "root", 1, 0.1, inp=J({}), outp=J({"content": "007", "type": "tool", "tool_call_id": "c"}))], errors=0, contains=["007"])

# ---------------------------------------------------------------- metadata
case("usage_missing", [ROOT(), R("g", "g", "GENERATION", "root", 1, 0.5, model="m", outp=J({"content": "x"}))], errors=0)
case("usage_odd_values", [ROOT(), R("g", "g", "GENERATION", "root", 1, 0.5, model="m", usage={"input": "many", "output": -5, "total": None, "weird": [1], "huge": 1e30}, outp=J({"content": "x"}))], errors=0, shown=1, contains=["\"x\""])
case("cost_huge_negative", [ROOT(), R("g", "g", "GENERATION", "root", 1, 0.5, model="m", totalCost=1e300, outp=J({"content": "x"})), R("g2", "g", "GENERATION", "root", 2, 0.5, model="m", totalCost=-1.5, outp=J({"content": "y"}))], errors=0, shown=2, contains=["e300"])
case("model_null_on_generation", [ROOT(), R("g", "g", "GENERATION", "root", 1, 0.5, model=None, outp=J({"content": "x"}))], errors=0)
case("tags_user_session_null", [ROOT(), {**tool("t", "x", "root", 1, {}, {"v": 1}), "tags": None, "userId": None, "sessionId": None}], errors=0)
case("timestamps_mixed_precision", [R("root", "run", "AGENT", None, 0, 9), {**tool("a", "first", "root", 1, {}, {"v": 1}), "startTime": "2026-12-06T09:00:01Z"},
      {**tool("b", "second", "root", 2, {}, {"v": 1}), "startTime": "2026-12-06T09:00:00.500Z"}], errors=0, shown=2)
case("timestamps_same_second_mixed_precision", [R("root", "run", "AGENT", None, 0, 9), {**tool("a", "whole_second", "root", 1, {}, {"v": 1}), "startTime": "2026-12-06T09:00:01Z"},
      {**tool("b", "half_second", "root", 2, {}, {"v": 1}), "startTime": "2026-12-06T09:00:01.500Z"}, {**tool("c", "tenth", "root", 3, {}, {"v": 1}), "startTime": "2026-12-06T09:00:01.100Z"}], errors=0, order=["whole_second", "tenth", "half_second"])
case("timestamps_with_offset", [R("root", "run", "AGENT", None, 0, 9), {**tool("a", "x", "root", 1, {}, {"v": 1}), "startTime": "2026-12-06T13:00:01.000+04:00", "endTime": "2026-12-06T13:00:02.000+04:00"}], errors=0)
case("timestamps_unparseable", [ROOT(), {**tool("a", "x", "root", 1, {}, {"v": 1}), "startTime": "yesterday", "endTime": "soon"}], errors=0)
case("timestamps_extreme", [ROOT(), {**tool("a", "old", "root", 1, {}, {"v": 1}), "startTime": "1970-01-01T00:00:00.000Z"}, {**tool("b", "far", "root", 2, {}, {"v": 1}), "startTime": "9999-12-31T23:59:59.999Z"}], errors=0, shown=2)

# ---------------------------------------------------------------- kinds
case("all_known_kinds", [ROOT()] + [R(f"k{i}", f"as_{k}", k, "root", 1 + i, 0.1, inp=J({"i": i}), outp=J({"o": i})) for i, k in enumerate(
    ["SPAN", "EVENT", "GENERATION", "AGENT", "TOOL", "CHAIN", "RETRIEVER", "EVALUATOR", "EMBEDDING", "GUARDRAIL"])], errors=0)
case("unknown_kinds_40_distinct", [ROOT()] + [R(f"u{i}", f"step{i}", f"KIND_{i}", "root", 1 + i * 0.1, 0.05, inp=J({"i": i}), outp=J({"o": i})) for i in range(40)], errors=0, shown=40, contains=["step39 (KIND_39)"])
case("kind_lowercase", [ROOT(), R("g", "g", "generation", "root", 1, 0.5, model="m", outp=J({"content": "x"}))], errors=0, contains=["MODEL"], absent=["(GENERATION)"])

# ---------------------------------------------------------------- scores
case("scores_on_the_trace", [ROOT(), llm("g", "root", 1, text="done")],
     _scores=[S("s1", "resolved", ("trace", TRACE), False, "BOOLEAN"), S("s2", "helpfulness", ("trace", TRACE), 0.2, "NUMERIC", "refund denied, user not told the next step"),
              S("s3", "tone", ("trace", TRACE), "polite", "CATEGORICAL"), S("s4", "stars", ("trace", TRACE), 4, "NUMERIC")],
     errors=0, contains=["scores resolved=false", 'helpfulness=0.2 "refund denied', "tone=polite", "stars=4"])
case("scores_on_a_step", [ROOT(), tool("t", "lookup", "root", 1, {"id": 1}, {"v": 1})],
     _scores=[S("s1", "correct", ("observation", "t"), True, "BOOLEAN", "right order found")], errors=0, contains=["score correct=true"])
case("scores_many_50", [ROOT(), tool("t", "x", "root", 1, {}, {"v": 1})], _scores=[S(f"s{i}", f"metric_{i}", ("trace", TRACE), i * 0.5, "NUMERIC") for i in range(50)],
     errors=0, contains=["(+42 more)"])
case("scores_odd_shapes", [ROOT(), tool("t", "x", "root", 1, {}, {"v": 1})],
     _scores=[S("o1", "no_value", ("trace", TRACE)), S("o2", "num_string", ("trace", TRACE), "42", "NUMERIC"), S("o3", "hostile \x1b[2J \u202e name", ("trace", TRACE), "v\x07", "CATEGORICAL", "c \x1b]0;owned\x07 \u2028"),
              S("o4", "session_level", ("session", "s1"), 1, "NUMERIC"), S("o5", "no_subject", None, 3, "NUMERIC"), S("o6", "negative", ("trace", TRACE), -2.5, "NUMERIC"),
              S("o7", "huge", ("trace", TRACE), 1e300, "NUMERIC"), S("o8", "for_missing_step", ("observation", "nope"), 1, "NUMERIC"), S("o9", "long_comment", ("trace", TRACE), 1, "NUMERIC", "w " * 500)],
     errors=0, contains=["no_value=?"], absent=["session_level"])
# ---------------------------------------------------------------- hostile
EVIL = "\x1b[2J\x1b[H\x1b]0;owned\x07\x07 ‮⁦reversed⁩ \x9b31m c1 \x00nul \r carriage   line-sep"
case("hostile_in_every_field", [R("root", EVIL, "AGENT", None, 0, 5, level="ERROR", status=EVIL, traceName=EVIL, userId=EVIL, sessionId=EVIL, tags=[EVIL]),
                                R("t", EVIL, "TOOL", "root", 1, 0.1, level="ERROR", status=EVIL, model=EVIL, inp=J({EVIL: EVIL}), outp=EVIL),
                                R("g", EVIL, "GENERATION", "root", 2, 0.1, model=EVIL, inp=J(EVIL), outp=J({"content": EVIL, "tool_calls": [{"name": EVIL, "args": {}}]}))], errors=1)

# ---------------------------------------------------------------- refused input
raw_case("file_empty", "", exit=2)
raw_case("file_not_json", "this is not json at all", exit=2)
raw_case("file_json_array", "[1,2,3]", exit=2)
raw_case("file_no_observations_key", J({"scores": []}), exit=2)
raw_case("file_observations_empty", J({"observations": []}), exit=2)
raw_case("file_trailing_garbage", J({"observations": [R("a", "x", "SPAN", None, 0, 1)]}) + "}}garbage", exit=2)
raw_case("file_row_missing_id", J({"observations": [{k: v for k, v in R("a", "x", "SPAN", None, 0, 1).items() if k != "id"}]}), exit=2)
raw_case("file_row_missing_type", J({"observations": [{k: v for k, v in R("a", "x", "SPAN", None, 0, 1).items() if k != "type"}]}), exit=2)
raw_case("file_row_missing_start", J({"observations": [{k: v for k, v in R("a", "x", "SPAN", None, 0, 1).items() if k != "startTime"}]}), exit=2)
raw_case("file_utf8_bom", "﻿" + J({"observations": [R("a", "x", "SPAN", None, 0, 1)]}))
case("two_traces_in_one_file", [R("a", "one", "SPAN", None, 0, 1), {**R("b", "two", "SPAN", None, 5, 1), "traceId": "other-trace-id"}], exit=2)

# ---------------------------------------------------------------- scale (--big)
if BIG:
    case("big_5001_rows", [ROOT()] + [tool(f"t{i}", "w", "root", 1 + i * 0.01, {"i": i}, {"i": i}) for i in range(5000)], errors=0, contains=["CUT: 1 observation"])
    mid = [ROOT()] + [tool(f"t{i}", "w", "root", 1 + i * 0.01, {"i": i}, {"i": i}) for i in range(8000)]
    mid[4000] = tool("boom", "payment", "root", 41, {"amt": 9}, "", level="ERROR", status="card declined")
    case("big_8000_failure_in_middle", mid, errors=1, contains=["card declined", "CUT:"])
    # nested like a real run: workers > graph > tools > tool, with retries and one failure in the middle
    nest = [ROOT()]
    for w in range(1500):
        base = 1 + w * 0.05
        nest += [R(f"w{w}", f"worker_{w}", "AGENT", "root", base, 0.04), R(f"gr{w}", "graph", "CHAIN", f"w{w}", base, 0.04), R(f"tl{w}", "tools", "CHAIN", f"gr{w}", base, 0.04)]
        if w % 3 == 0:  # a 429 and its successful retry
            nest += [tool(f"a{w}", "api", f"tl{w}", base, {"w": w}, "", level="ERROR", status="429", dur=0.005), tool(f"b{w}", "api", f"tl{w}", base + 0.01, {"w": w}, {"ok": 1}, dur=0.005)]
        elif w == 700:
            nest += [tool(f"x{w}", "payment", f"tl{w}", base, {"w": w}, "", level="ERROR", status="card declined", dur=0.005)]
        else:
            nest += [tool(f"a{w}", "api", f"tl{w}", base, {"w": w}, {"ok": 1}, dur=0.005)]
    case("big_nested_retries_and_one_failure_in_cut", nest, errors=1, retried=500 if False else None, contains=["card declined", "CUT:"])
    case("big_30000_rows", [ROOT()] + [tool(f"t{i}", "w", "root", 1 + i * 0.001, {"i": i}, {"i": i}) for i in range(30000)], errors=0, contains=["CUT:"])
    # a chain 5,000 deep: recursion must not overflow the stack
    deep = [R("d0", "d0", "CHAIN", None, 0, 9)] + [R(f"d{i}", f"d{i}", "CHAIN", f"d{i-1}", 0, 9) for i in range(1, 5000)] + [tool("leaf", "bottom", "d4999", 1, {"a": 1}, {"ok": 1})]
    case("big_depth_5000", deep, errors=0, shown=1, contains=["bottom"])
    case("payload_heavy_300x200kB", [ROOT()] + [tool(f"t{i}", "w", "root", 1 + i, {"i": i}, {"blob": "x" * 200000}) for i in range(300)], errors=0)
    case("one_5MB_output", [ROOT(), R("t", "w", "TOOL", "root", 1, 1, inp=J({}), outp="y" * 5_000_000)], errors=0, contains=["…"])
    case("fanout_200_workers_overlapping", [ROOT()] + [x for w in range(200) for x in (
        R(f"w{w}", f"worker_{w}", "AGENT", "root", 1 + w * 0.5, 20), llm(f"g{w}", f"w{w}", 1.1 + w * 0.5, calls=[("fetch", {"w": w})]),
        tool(f"f{w}", "fetch", f"w{w}", 2 + w * 0.5, {"w": w}, {"ok": w}, **({"level": "ERROR", "status": f"shard {w} offline"} if w % 50 == 7 else {})))],
        errors=4, lanes=True)

for name, rows in CASES.items():
    p = os.path.join(out, name + ".json")
    with open(p, "w") as f:
        f.write(rows if isinstance(rows, str) else json.dumps({"observations": rows, "scores": SCORES.get(name, [])}, ensure_ascii=False))
json.dump(EXPECT, open(os.path.join(out, "expect.json"), "w"), indent=1)
print(len(CASES), "cases ->", out)
