# pistui

See what your agent did. Reads [Langfuse](https://langfuse.com) traces and shows them as the short ordered account a person or an agent can read: each model call and each tool call, in order, with what went in and what came out, and the step that failed. Wrapper spans are hidden; `--tree` brings them back.

![MIT/Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)

## Install

```
cargo install --git https://github.com/r14dd/pistui
```

## Connect

```
export LANGFUSE_HOST=https://cloud.langfuse.com
export LANGFUSE_PUBLIC_KEY=pk-lf-...
export LANGFUSE_SECRET_KEY=sk-lf-...
```

The same as flags: `--host`, `--public-key`, `--secret-key`. `--file trace.json` reads one trace from a file instead (the page's "download JSON", or a capture of `/v2/observations`) and ignores the server settings.

`--api auto|legacy|v2` picks the Langfuse read API. `auto` asks the server for its version: before 4.59 it uses the old read API (`/traces`), from 4.59 and on Langfuse Cloud it uses the current one (`/v2/observations`).

## Use

```
pistui                       # terminal UI: traces | run | step
pistui ls --since 2h --errors
pistui get TRACE_ID          # the run, as text
pistui get TRACE_ID --step 4 # one step in full
pistui get TRACE_ID --json   # the same, for a program
pistui web                   # the browser UI
```

`pistui get` prints something like:

```
trace db9902e7bdee67af4dd47931c0601f67  support-agent  22ms  226 in / 109 out  1 error

 1  MODEL  scripted-gpt-4.1  calls lookup_order  3ms  51/35
 2  TOOL   lookup_order  {"order_id":"A-1002"} -> {"status":"delivered",...}  1ms
 3  MODEL  scripted-gpt-4.1  calls issue_refund  1ms  74/35
 4  TOOL   issue_refund  {"order_id":"A-1002",...}  ERROR 403 Forbidden: refunds above 100.00 need manager approval
 5  MODEL  scripted-gpt-4.1  "The refund needs manager approval..."  1ms  101/39
```

`get` flags: `--step N`, `--tree`, `--errors` (failed and WARNING steps with their parents), `--full`, `--json`, `--budget CHARS`. `ls` flags: `--since`, `--name`, `--session`, `--user`, `--tag`, `--errors` (ERROR-level traces only), `--limit`, `--json`. Output goes to stdout and messages to stderr. Exit codes: 2 bad request, 3 credentials, 4 network, 5 server error, 6 not found.

In the terminal UI press `?` for the keys. Colour carries meaning only (red failed, yellow warning) and `NO_COLOR` turns it off.

`pistui web` takes `--port` and `--no-open`, and an optional trace id to open straight on.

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

# lint
cargo clippy --all-targets
cargo fmt --check
```

The `debug-embed` feature means you can edit HTML/CSS/JS files and just refresh the browser. No Rust recompile needed for frontend work.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT License](LICENSE-MIT), at your option.
