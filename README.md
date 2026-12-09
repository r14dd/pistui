# pistui

See what your AI agent did, in the terminal.

[Langfuse](https://langfuse.com) is an open-source server that records what LLM applications do. One recorded agent run is a **trace**. A trace holds hundreds of nested records, mostly framework plumbing, and the Langfuse page makes you click through them one at a time.

`pistui` reads a trace and prints the short, ordered account: each model call and each tool call, in order, with what went in, what came out, and the step that failed. It is made for two readers equally: a person at a terminal, and a coding agent that needs the answer in a few lines.

![MIT/Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)

## Install

```
cargo install --git https://github.com/r14dd/pistui
```

This needs [Rust](https://rustup.rs) and compiles from source, which takes a few minutes. Tagged releases will also carry one prebuilt binary each for macOS and static Linux, with a `.sha256` file: copy the binary onto your `PATH` and check it with `shasum -a 256 -c pistui-*.tar.gz.sha256`. No release has been published yet.

## Try it in 30 seconds, no account needed

After installing, from a clone of this repository (or `cargo run --` in place of `pistui`):

```
pistui get --file tests/fixtures/tool_error.json
```

That prints the run below. It is a made-up support agent that tried to refund an order and was refused.

## Connect to Langfuse

```
export LANGFUSE_HOST=https://cloud.langfuse.com   # or your own server
export LANGFUSE_PUBLIC_KEY=pk-lf-...
export LANGFUSE_SECRET_KEY=sk-lf-...
```

You find the keys in your Langfuse project settings. `LANGFUSE_BASE_URL` works in place of `LANGFUSE_HOST`.

Prefer the variables to the flags (`--host`, `--public-key`, `--secret-key`): a flag value shows up in `ps` and in your shell history. `--help` never prints key values.

`--file trace.json` reads one trace from a file instead of a server: the "download JSON" button on a Langfuse trace page, or a saved `/v2/observations` response. With `--file`, `get` needs no trace id and no keys.

**Langfuse versions.** Langfuse Cloud and servers from 4.59 are read with the current API (`/v2/observations`); this is tested on Langfuse Cloud 4.94. Older servers, including the 3.x line, are read with the older API (`/traces`); that path is tested against recorded responses and not yet against a real 3.x server. `--api auto|legacy|v2` overrides the choice; `auto` asks the server for its version.

## Use

```
pistui                         # the terminal UI: traces | run | step (needs an interactive terminal)
pistui ls --since 2h --errors  # recent traces, one per line
pistui get TRACE_ID            # one trace as text
pistui get TRACE_ID --errors   # only the failed steps
pistui get TRACE_ID --step 4   # one step in full: all of its input and output
pistui get TRACE_ID --json     # the same run, for a program
pistui web                     # the older browser UI
```

Find a `TRACE_ID` with `pistui ls`: it is the first column.

### Reading the output

`pistui get` prints:

```
trace db9902e7bdee67af4dd47931c0601f67  support-agent  2026-12-06 07:22:10Z  22ms  226 in / 109 out  1 error
session tool_error-16567d  user user-demo-17  tags synthetic,error

 1  MODEL  scripted-gpt-4.1  calls lookup_order  3ms  51/35
 2  TOOL   lookup_order  {"order_id":"A-1002"} -> {"order_id":"A-1002","status":"delivered","carrier":"UPS","eta":null,"total":129.0}  1ms
 3  MODEL  scripted-gpt-4.1  calls issue_refund  1ms  74/35
 4  TOOL   issue_refund  {"order_id":"A-1002","amount":129.0}  ERROR 403 Forbidden: refunds above 100.00 need manager approval  1ms
 5  MODEL  scripted-gpt-4.1  "The refund needs manager approval because it is above 100.00. I have not issued it; a manager will review order A-1002."  1ms  101/39

9 wrapper steps hidden (--tree shows them)
next: pistui get db9902e7bdee67af4dd47931c0601f67 --step 4
```

| You see | It means |
|---|---|
| `trace <id>  name  time  duration` | The trace id, its name, when it started (UTC) and how long the whole run took. |
| `226 in / 109 out` | Tokens the model read and wrote, summed over the run. |
| `$0.0019` | Estimated cost in US dollars. Shown only when the trace has a cost. |
| `1 error` | How many steps failed. A failure inside a tool counts once, however many wrapper steps it passed through. |
| `session`, `user`, `tags` | The Langfuse session id (one conversation), user id and trace tags, if the agent set them. |
| `MODEL` | One call to a language model. `51/35` at the end is tokens in / tokens out for that call. |
| `TOOL` | One call to a tool. `{args} -> {result}` is what it was called with and what it returned. |
| `ERROR ...` | The step failed; the text is the reason the trace recorded. |
| `ERROR (propagated)` | A wrapper step that failed only because a step inside it failed. The real error is the step inside. |
| `WARN ...` | The step did not fail but reported a problem: a WARNING level, or a tool whose result was `{"error": ...}`. |
| `3ms`, `<1ms` | How long the step took. `<1ms` is under a millisecond. |
| `N wrapper steps hidden` | Steps that only contain other steps (framework plumbing). `--tree` shows them, marked `WRAP`. |
| `1 2 4`, then `-` | Numbers count model and tool steps only. The number is what `--step N` takes. `-` rows (only in `--tree`) are wrappers and have none. |
| `"quoted text"` | What a model said. `calls lookup_order` means the model asked for that tool. |
| `… (+1.4 kB)` | A payload was cut to keep the output short; the number is how much was left out. `--step N` prints it in full. |
| `CUT: N observations from the middle of the run are left out` | The trace is longer than pistui keeps (5,000 rows in `get`). It keeps the start and the end; counts and cost cover the rows kept. |
| `… N more steps (--all prints every step)` | A run of more than 300 steps: `get` printed the start, the end and the first failures in between (never more than a third of 300). `--all` prints all of it; a failure past that is in `--errors`. |
| `scores resolved=false  helpfulness=0.4 "comment"` | Scores on the trace (an eval result), under the header. A score on one step is on that step's line and in `--step`. |
| `RETRIED ok after …` | A call failed and the same call later succeeded (in the same sub-agent). It is not counted in the error count. |
| `NEVER RAN: name` | On a model step: the model asked for this tool and no later step ran it. Only shown when the run's tool steps carry the names the model uses. |
| `CUT: the API has more rows than the 20,000 read` | The current API had more rows than pistui reads; the end of the run is not shown. |
| `[worker_3]` after the step kind | The sub-agent the step ran under, shown when a run has two or more. |
| `next: pistui get ...` | The command for the first failed step, or for the last step if nothing failed. |

`pistui ls` prints one trace per line:

```
3ff82546851cb9c1ce06e610d40b0cd6  2026-12-06 07:22:10  11ms  support-agent  session run_fails-8d02ec  tags crash,synthetic,error  FAILED
```

Left to right: trace id, start time (UTC; `get` writes the same time with a `Z`), duration, name, `session` (one conversation), `tags`, and `FAILED` when the whole trace ended in an error. A trace whose tool failed but whose agent carried on shows no `FAILED` there; `get` shows its `1 error`.

`pistui get TRACE_ID --step 4` prints one step in full:

```
step 4  TOOL  issue_refund  1ms
ERROR 403 Forbidden: refunds above 100.00 need manager approval

input:
{
  "order_id": "A-1002",
  "amount": 129.0
}

output: none recorded
```

`input` and `output` are exactly what the agent recorded. `output: none recorded` means the agent sent none for this step.

### Flags

`get`: `--step N` (one step in full), `--tree` (every step, nested), `--errors` (failed and WARNING steps; with `--tree`, also the wrappers around them; after the first 5 retried steps the rest fold into one line, and `--all` lists them), `--full` (do not cut payloads), `--all` (print every step of a long run; `--tree` and `--errors` always print what they select), `--json` (the same run; `lane`, `health` such as `retried`, `omitted` rows cut from the middle, and `stepsLeftOut` steps the 300-step cap left out), `--budget CHARS` (how long a payload may be before it is cut; default 110).

`ls`: `--since 30m|2h|7d`, `--name TEXT`, `--session ID` (one conversation, oldest first), `--user`, `--tag`, `--errors` (only FAILED traces), `--limit N`, `--json`. `ls --errors` needs the current API.

`pistui web` takes `--port` (default: any free port) and `--no-open`, and an optional trace id to open straight on.

Output goes to stdout and messages to stderr. Colour carries meaning only (red failed, yellow warning); `NO_COLOR` turns it off.

### Exit codes

| Code | Meaning |
|---|---|
| 0 | Success, including a list with no matches. |
| 2 | Bad request: a wrong flag, an unreadable file, a step number that does not exist. |
| 3 | Credentials missing or refused. |
| 4 | Network: the server could not be reached. |
| 5 | The server answered with an error (including rate limiting) or something unreadable. |
| 6 | Trace not found. |
| 1 | The optional browser explain call failed. |

### The terminal UI

Run `pistui` in a real terminal (in a pipe it prints the help instead). Three panes: traces on the left, the run in the middle, the selected step on the right. Press `?` for the keys, `q` to quit. The keys are listed under [Keyboard shortcuts](#keyboard-shortcuts).

## Privacy and network

For a security review:

- **The Langfuse host.** pistui reads from the Langfuse server you point it at, with read-only `GET` requests. It never writes to Langfuse.
- **A second host, only through Explain.** The browser UI's optional "Explain" button makes one `POST` per click, sending the trace to an OpenAI-compatible model endpoint. It is off unless the server was started with `LLM_API_KEY` (a key set for other tools, such as `OPENAI_API_KEY`, does not turn it on), or the click itself carries a key or an endpoint typed into the page. The endpoint is `LLM_BASE_URL` (default `https://api.openai.com/v1`), unless the page names its own, which replaces it for that click. `get`, `ls` and the terminal UI never call a model.
- **No telemetry and no update check.**
- **Nothing is written to disk.** The trace cache is in memory. Data leaves the process in three ways: requests to Langfuse, the Explain request above, and `y` in the terminal UI, which hands text to your system clipboard tool (`pbcopy`, `wl-copy`, `xclip` or `xsel`), or to the terminal's own clipboard escape (OSC 52) when none is found.
- **Credentials.** The secret key is used for the request header only and is never printed. `pistui web` prints the first 8 characters of the public key once on stderr when it connects; `get`, `ls` and the terminal UI print nothing. Keys never appear in `--help`.
- **Payloads are not redacted.** `--full` and `--step` print what the agent recorded, which may hold personal or secret data. Treat the output as sensitive.
- **The browser UI** (`pistui web`) listens on `127.0.0.1` only. It rejects any request whose `Host` header is present and is not `127.0.0.1`, `::1` or `localhost`, which stops a web page on another domain from reaching it through DNS rebinding. A request with no `Host` header is served.

## Features

**Run view.** A trace as the steps that matter: model calls and tool calls, in order, with wrapper spans hidden (`t` or `--tree` shows them). Failed steps are red, WARNING steps yellow, and the view opens on the first failure. A tool result is shown as its result, not as the framework's message object.

**Terminal UI.** Three panes: traces, run, step. Sessions are walked turn by turn with `n` / `p`. `y` copies the step or the trace.

**Commands.** `get`, `ls` and `--json` print the same views for scripts and agents. The default `get` is a small fraction of the raw rows; `--full` prints the payloads.

**Browser UI** (`pistui web`) has the older views below.

### Browser UI

**Trace list** with sortable columns (name, time, duration, cost, tags) and text filtering.

**Span tree** with expand/collapse, latency waterfall bars, input/output panels, and error highlighting. Filter spans by name, model, status, or kind.

**Sessions** group traces by `session_id`. Toggle between trace list and session view.

**Compare mode** for viewing two traces side by side with a stats diff bar.

**Copy buttons** for trace and span IDs. "Open in Langfuse" link on trace details.

**Explain** (optional) pipes trace data through an LLM for a plain-language summary. Requires an OpenAI-compatible API key, either via env vars (`LLM_API_KEY`, `LLM_BASE_URL`, `LLM_MODEL`) or configured in the browser.

## Keyboard shortcuts

### Terminal UI

| Key | Action |
|-----|--------|
| `j` / `k`, arrows | Move in the focused pane |
| `Tab`, `h` / `l` | Switch between the list and the steps |
| `Enter` | Open the selected trace |
| `g` / `G` | First / last |
| `t` | Run view / full tree |
| `b` | Timing bars on / off |
| `e` / `E` | Next / previous error |
| `n` / `p` | Next / previous turn of the same session |
| `d` / `u` | Scroll the step's payloads |
| `y` | Copy the step (steps) or the trace (list) |
| `/` | Filter traces by name, id, session, user, tag |
| `r` | Reload the list |
| `q`, `Ctrl-C` | Quit |

### Browser UI: trace list

| Key | Action |
|-----|--------|
| `j` / `k` | Move down / up |
| `Enter` | Open selected trace |
| `/` | Focus filter input |
| `R` | Refresh traces |
| `Esc` | Clear filter focus |

### Browser UI: span tree

| Key | Action |
|-----|--------|
| `j` / `k` | Move down / up |
| `Enter` | Expand / collapse node |
| `o` | Toggle input/output panel |
| `Esc` | Back to trace list |

## Architecture

Library crate with zero UI dependencies. All business logic (Langfuse client, trace parser, cache) is testable without a browser.

```
src/
  lib.rs, model.rs      types and error definitions
  langfuse.rs            REST client (Basic auth, paginated fetching)
  parser.rs              flat observations -> span tree (pure functions)
  cache.rs               in-memory trace cache
  explain.rs             optional LLM explain (OpenAI-compatible)
  server.rs              axum router, API routes, embedded static assets
  bin/pistui/            CLI binary

static/                  vanilla JS, no build step, embedded via rust-embed
  index.html, style.css, app.js, tree.js
```

## Development

```bash
# run with debug-embed (reads static/ from disk, no recompile for frontend changes)
cargo run -- --host https://cloud.langfuse.com --public-key pk-... --secret-key sk-...

# tests
cargo test                    # all tests
cargo test --lib              # unit tests only
cargo test --test integration # integration tests
cargo test --test e2e         # end-to-end tests
cargo test --test cases       # ~75 synthetic traces, one per situation (needs python3)

# the case corpus by hand: more cases with --big, and every case in the terminal UI
python3 examples/agents/gen_cases.py /tmp/cases --big
python3 examples/agents/run_cases.py target/debug/pistui /tmp/cases
python3 examples/agents/run_tui_cases.py target/debug/pistui /tmp/cases

# lint
cargo clippy --all-targets
cargo fmt --check
```

The `debug-embed` feature means you can edit HTML/CSS/JS files and just refresh the browser. No Rust recompile needed for frontend work.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT License](LICENSE-MIT), at your option.
