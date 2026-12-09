---
name: pistui
description: Read a Langfuse agent trace from the shell. Use when asked why a trace or agent run failed, cost much, was slow or called a tool, or to find recent traces.
---

# pistui

`pistui` turns a Langfuse trace into the short ordered account of what the agent did: model calls and tool calls in order, wrapper spans hidden, failures flagged. Read it instead of raw trace JSON or the Langfuse MCP.

Needs `LANGFUSE_HOST`, `LANGFUSE_PUBLIC_KEY` and `LANGFUSE_SECRET_KEY` in the environment. Output goes to stdout; messages go to stderr.

## Find the trace

- `pistui ls --since 2h --errors` lists recent failing traces, one per line, id first.
- Narrow with `--name`, `--session`, `--user`, `--tag`; cap with `--limit`.
- `pistui get --file trace.json` reads a saved trace with no server.

## Answer "why did it fail"

1. `pistui get <id> --errors` shows every failed step and the steps around them. Each failed step names its cause; the last line is the `--step` command to run next.
2. `pistui get <id> --step N` prints that step's full input and output.
3. State the failing step and its cause. Stop when both are named.

Other questions start from `pistui get <id>`: the run with tokens, cost and duration per step. Add `--tree` for every nested span and `--full` for uncut payloads. Payloads are cut by default and every cut says how much was dropped, so ask for `--step N` when a cut hides what you need. The last line of the output names a next command.

`output: none recorded` means the agent sent no payload for that step. `--json` gives the same run for a program. WARN marks a step that reported an error without failing. CUT means the trace was longer than pistui reads: it keeps the start and the end and says how many rows from the middle are left out. A line `… N more steps` means `get` printed only the start, the end and the first failures of a run over 300 steps; `--all` prints every step, and `--errors` lists every failure and the first 5 retried steps, then folds the rest of the retries into one `… N more retried steps` line (`--all` lists them). RETRIED means a call failed and the same call later succeeded; only steps marked ERROR still failed. `[name]` after the step kind is the sub-agent the step ran under. A `scores …` line under the header holds eval scores for the trace (`resolved=false`, with the evaluator's comment); read it first when asked whether a run succeeded.

Exit codes: 2 bad request, 3 credentials, 4 network, 5 server error, 6 trace not found.
