# Known gaps

Things that are missing, unverified or knowingly rough. Each line says what is
affected and what would close it. Remove a line when it is closed; do not
delete one because it is inconvenient. Last updated 2026-12-06.

## Found by the monster trace (2026-12-06)

A synthetic multi-agent trace (40 to 600 workers, retries, parallel tools,
malformed rows, hostile bytes; generator `gen_monster.py`). Remove each line
when its fix is committed with a test.

- **A cut still loses the end past 20,000 rows** on the current API, which is
  read up to that ceiling. `get` and the UIs keep the start and the end of what
  was read. The legacy API reads every page, so it has no ceiling.
- **Agent labels are a heuristic:** a step is labelled with the AGENT step
  directly under the root, when there are two or more differently named ones
  (a LangGraph run repeats one name and gets none). Agents that share a name, sit
  deeper, or are not typed AGENT get no labels.
- **A retried failure leaves its parents marked "propagated"** in `--tree`, as
  Langfuse recorded them, though the error count says 0.
- **The terminal UI and the web UI read every page of a long trace** (up to
  20,000 rows) to show its end, then keep 2,000.
- **`e` skips retried steps; `get --errors` lists them.**
- **The terminal UI takes about 5 s to its first view of a 34 MB, 5,900-row
  trace**, and `get` about 8 s. A key now answers in about 0.2 s. Debug build
  only; a release build was not timed.
- **A model call for a tool that never ran** is not flagged.

## Evidence: what "works" rests on

Everything below is why a green test run does not yet mean the product is good.

- **No real use.** The person bar (PRD §10) is untested: Riad has not used the
  terminal UI on a trace of his own. Every fixture comes from an agent written
  for the benchmark (scripted LangGraph, Google ADK, a seed script) or from the
  synthetic generators, with failures chosen by the author.
- **The agent bar is thin.** It was checked by `grunt` (haiku) agents on three
  fixtures and on one generated monster trace, all of them the author's.
- **The size bar flatters.** 1/57, 1/39 and 1/240 are against the raw v2 rows
  with every field group, which nobody would paste. Payloads are cut by default,
  so the output is small partly because it holds less.
- **The bank's traces were never seen.** The main place of use (LangGraph on
  Langfuse 3.x) is covered by mocks and by a scripted LangGraph agent only.
- **Release is unproven.** `release.yml` has never run; the static Linux
  (musl) build was never built; the macOS binaries were never copied to a second
  machine. No release-profile build has been timed.
- **Colour was never seen.** The terminal UI was checked by reading its text
  through a fake terminal; the colours, and the web UI in a browser, were not.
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

- **Scores are fetched but never shown.** `get`, `--json` and the terminal UI
  print no score, so an eval result such as `resolved=false` or a comment on a
  step is invisible. The corpus has no score cases for that reason.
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
- **Three big cases were never opened in the terminal UI** (30,000 rows, 300 rows
  of 200 kB, one 5 MB output): the runner waits for the screen to go quiet after
  every key and did not finish them in 30 minutes. `get` handles all three. How
  slowly the UI redraws on them is unmeasured.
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
- **The web UI in a browser** was not opened after the move to the current API.
  Its JSON responses were checked.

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
