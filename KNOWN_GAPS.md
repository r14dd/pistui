# Known gaps

Things that are missing, unverified or knowingly rough. Each line says what is
affected and what would close it. Remove a line when it is closed; do not
delete one because it is inconvenient. Last updated 2026-12-06.

## Found by the monster trace (2026-12-06)

A synthetic multi-agent trace (40 to 600 workers, retries, parallel tools,
malformed rows, hostile bytes; generator `gen_monster.py`). Remove each line
when its fix is committed with a test.

- **Past 20,000 rows the real end of a run is never fetched** on the current
  API. `get` and the terminal UI now say so ("the end of the run is not shown",
  "END NOT READ"); the rows themselves are still missing. The legacy API reads
  every page.
- **Cutting a long run ignores the lane when it drops retried failures:** a
  failure whose call succeeded later in another sub-agent can be left out of
  the cut middle. The run view itself matches retries within a lane.
- **NEVER RAN matches by name, per run:** it only judges a run when some tool
  step carries a name the model asked for, then flags any requested name no
  later step has. A tool logged under a different form of its name (an MCP
  prefix, an alias) is flagged though it ran, and a tool asked for twice that
  ran once is not flagged.
- **Agent labels are a heuristic:** a step is labelled with the AGENT step
  directly under the root, when there are two or more differently named ones
  (a LangGraph run repeats one name and gets none). Agents that share a name, sit
  deeper, or are not typed AGENT get no labels.
- **The terminal UI and the web UI read every page of a long trace** (up to
  20,000 rows) to show its end, then keep 2,000.
- **`e` skips retried steps; `get --errors` lists them.**
- **Release build timings (2026-12-07, `get --file`):** 0.13 s for 5,001 rows
  (2 MB), 0.58 s for 30,000 rows (13 MB), 0.83 s for the 60 MB payload-heavy
  case. The terminal UI's first view in a release build is not timed on its
  own; a whole key sequence per big case takes 4 to 6 s in the runner.

## Evidence: what "works" rests on

Everything below is why a green test run does not yet mean the product is good.

- **No real use.** The person bar (PRD §10) is untested: Riad has not used the
  terminal UI on a trace of his own. Every fixture comes from an agent written
  for the benchmark (scripted LangGraph, Google ADK, a seed script) or from the
  synthetic generators, with failures chosen by the author.
- **The agent benchmark (2026-12-09, `examples/agents/bench`, sonnet 5.5, 6
  synthetic cases, 3 reps, both arms with the trace file on disk and Bash/Read)
  does not show that pistui makes an agent cheaper.** Pass: pistui 18/18, raw
  15/18. The 3 raw misses are one case where a tool returned `{"error": ...}`
  without a failed status: pistui calls it WARN and the hand-written key agrees,
  but an agent reading the raw trace may fairly call it a failure. Cost: $0.64
  against $0.69 in total; pistui was cheaper on small cases and dearer on the
  nested 1,500-worker case ($0.093 against $0.042): `--errors` printed 27 KB,
  384 of it recovered retries. Fixed by folding retries past 5 (now 0.8 KB). Rerun
  on that case, 3 reps per arm, all correct: pistui $0.022 against raw $0.037. Same author wrote traces,
  key and tool; one model; no Codex; no Langfuse MCP arm; no real trace.
- **The size bar flatters.** 1/57, 1/39 and 1/240 are against the raw v2 rows
  with every field group, which nobody would paste. Payloads are cut by default,
  so the output is small partly because it holds less.
- **The bank's traces were never seen.** The main place of use (LangGraph on
  Langfuse 3.x) is covered by mocks and by a scripted LangGraph agent only.
- **Release is unproven.** `release.yml` has never run; the static Linux
  (musl) build was never built; the macOS binaries were never copied to a second
  machine. A release build was timed for `get` only (see below).
- **Colour was never seen.** The terminal UI was checked by reading its text
  through a fake terminal; the colours were not.
- **The size of the product.** Three surfaces (`get`, the terminal UI, the web
  UI) and two Langfuse APIs behind one binary; the web UI is frozen but still
  ships and was last opened before the move to the current API.
- **Risks that stay risks:** Langfuse may add a trace view to its CLI; the
  audience of Langfuse users who work in a terminal is small.

## What the case corpus covers, and what it does not

`examples/agents/gen_cases.py` writes about 75 synthetic traces (about 80 with
`--big`): odd shapes (deep, wide, loops, cycles, orphans, duplicate ids), every
failure pattern (first, middle, last, retried, exhausted, hidden in a cut),
payload shapes, timestamps, kinds, hostile bytes in every field, and files that
must be refused. `run_cases.py` holds each to the same rules (exit code, no
control bytes, valid `--json`, steps numbered 1..N, no row lost, `next:` prints,
`ls --file` one clean line, deterministic) and `run_tui_cases.py` opens each in
the terminal UI. `cargo test --test cases` runs the first two. It does not cover:

- **Real framework output** beyond LangGraph and ADK: CrewAI, AutoGen,
  LlamaIndex, Vercel AI SDK, the OpenAI Agents SDK, Pydantic AI. Their tool-call
  and message shapes are guessed from three model formats in the corpus.
- **Multimodal payloads** (images or audio inside messages) and **streaming**
  (`timeToFirstToken`) beyond a timestamp.
- **The server paths:** paging and cursors, retries on 429 and 5xx, auth
  failures, timeouts, a server that returns rows for another trace, the legacy
  API. They are covered by mocked tests, not by the corpus.
- **Sessions:** `ls --session`, `n` and `p` across turns, and a session of many
  traces.
- **The terminal UI on the biggest cases is slow, not broken.** All seven big
  cases open, take the keys and quit cleanly. A key takes about 1 s on the 5 MB
  single output (debug build); the 60 MB trace opens in a few seconds.
- **The web UI** and the clipboard copy (`y`), including what `y` puts on the
  clipboard from a hostile trace.
- **Terminal sizes** other than 120x30 in the case runs; narrow and tiny
  terminals are covered only by the snapshot tests on the fixtures.
- **Names in the browser:** bidi characters in trace names are not stripped
  by the web UI.
- **The invariants are mine.** They catch crashes, lost rows and leaks; they do
  not judge whether a run view reads well.

## Unverified against a real server

- **Langfuse 3.x (the bank).** The legacy read path is covered only by mocked
  tests. Close it by running `pistui` against the bank's test cluster.
- **The 4.59 version threshold.** `--api auto` uses the legacy API below 4.59
  and the current one from 4.59. 4.59 is the floor Langfuse documents for its
  SDKs, not for the endpoint. The endpoint was confirmed only on Langfuse Cloud
  4.94.0. `--api legacy|v2` overrides it.
- **Scores on the current API.** Numeric and boolean scores on a trace were
  checked against Cloud. Categorical scores, and scores attached to a single
  step, were checked only with hand-written JSON.
- **Older 4.x self-hosted servers** may require a time range when a trace id
  is given. Cloud does not.
- **The web UI was opened in headless Chrome (2026-12-07):** the trace list and
  the detail page of the monster trace rendered, with the run view (steps,
  RETRIED, WARN, CUT notes) first and the tree behind a toggle. Clicks, the
  run/tree toggle, keys, compare, sessions and explain were not driven. A step
  in the run view does not open its full payload yet.

## Data the current API makes thin

- **Trace list cost is empty** on the current API: a root row does not carry
  its trace's cost. The detail view sums it correctly.
- **The trace list reaches back 7 days and 1,000 traces.** It is sorted newest
  first after the cut, so it relies on the server returning newest first by
  default; that was seen on Langfuse Cloud only.
- **No per-trace error count in the list.** Only the root step's level is
  known there, so a handled tool error does not show as a failure in a list.
- **`toolCalls` / `toolCallNames`** appear in the page's JSON download but not
  in the API capture. Which field group returns them is unknown, so tool calls
  are read from the model's output text.

## The run view

- **Long traces are cut, and say so, but at two sizes.** `get` keeps 5,000
  observations, the terminal UI and web UI 2,000. Both print or show CUT; cost
  and counts then cover the part kept. Checked with tests, not on a real trace
  that long.
- **`ls --errors` needs the current API.** On the legacy API it refuses, since
  that API does not say which traces failed.
- **An empty tool marker still shows** when an agent sends no payloads at all
  (ADK without content): nothing distinguishes it from a real tool call.
- **Colour:** `get` prints plain text; the terminal UI colours by meaning only.

## Not measured

- `lftrace` on the benchmark trace (running it was blocked), and the Langfuse
  MCP's size.

## Housekeeping

- Publishing: copyright lines and the `authors` field are done. The `pistui`
  GitHub organization is not created (an organization cannot be made from here),
  so `Cargo.toml` and the README install line still point at `r14dd/pistui`.
- `launch-options.md` was removed from the tree but stays in git history.
  Rewriting history is a separate decision.
- Seven Dependabot pull requests are open.
