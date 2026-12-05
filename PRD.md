# pistui PRD: Langfuse traces in the terminal, for agents first

Status: draft 2, 2026-12-05. No code written yet. Section 11 lists what the
self-review changed.

## 1. Problem

To let a coding agent look at a Langfuse trace today, I either download the
trace's JSON from the Langfuse page and paste it in, or I wire up the Langfuse
MCP server. The JSON is large and mostly repeated prompts. The MCP costs a
server and a tool schema in every session. Agents are fastest with one shell
command whose output they can read, cut and pipe.

## 2. Users

1. **A coding agent** (Claude Code, Codex, any shell-capable agent) asked "why
   did this trace fail / cost so much / call that tool".
2. **Me at the terminal**, wanting to find and read a trace without the browser.

The agent is the first user. Every output decision is judged by what it costs
in the agent's context.

## 3. What exists already (checked 2026-12-05)

| Thing | What it is | What it does not do |
|---|---|---|
| `@langfuse/cli` (official, TypeScript, 71 stars, pushed 2026-12-04) | `langfuse api <resource> <action>`, generated from the API schema, "built for AI agents". Exit codes, `--json`, field groups, cursor paging. | Returns API rows. The agent groups rows by `traceId`, rebuilds the tree and picks field groups itself. Needs Node. |
| `langfuse/skills` (official, 352 stars) | A skill that teaches agents to use that CLI. | Documents the API wrapper. No "show me this trace" command. |
| Langfuse MCP server | Tool access from an agent. | What I already find heavy. |
| `fasouto/lftrace` (Python, MIT, 1 star, first commit 2026-10-22) | **The same idea, as a prototype.** Draws a trace as a box diagram, sequence diagram, timeline or Mermaid text. Already on the new API. About 1,000 lines. | By its own README: no inputs, outputs or scores, so it shows that a tool ran but not what it was called with or what came back. No trace list. Shows six children per step. Diagrams get wide on deep traces. |
| `agx-tui`, `agtrace`, `otelite` (Rust) | Terminal viewers for agent session logs or OpenTelemetry data. | Not Langfuse. |
| Langfuse terminal UI | None found. GitHub searches for "langfuse tui / terminal / ratatui" and the first 20 of 105 "langfuse" crates on crates.io are all SDKs and tracing plugins. | |

So the gap is not "no CLI" and not "nobody thought of it". The gap is **the
trace with its contents, in one command, sized for a context window**: the
tree, the tool arguments and results on demand, the error, a trace list, and
later a real terminal UI.

## 4. The fact that changes the plan

Langfuse Cloud removed the old read endpoints on **2026-11-16**, including
`GET /traces`, `GET /traces/{id}`, `GET /observations` and `GET /scores`.
pistui calls all four (`src/langfuse.rs:65-116`). So pistui 0.3.0 is expected
to be broken against Langfuse Cloud right now. Not yet verified by running it.

The replacements are a different model:

- `GET /api/public/v2/observations`. There is no trace object; a trace is its
  observation rows grouped by `traceId`. No single-observation getter. Paging
  is by cursor, newest first. Queries should be bounded by a time range.
- `input` / `output` come back as raw strings, not parsed JSON.
- Fields are opt-in by group (`core,basic,io,usage,trace_context`); a field
  from a group not requested is absent, not null.
- Scores move to `GET /api/public/v3/scores`, also with field groups, and
  always return a list.
- Self-hosted: Langfuse's docs tie the new SDKs to server v4.59.0 or later.
  Whether that is also the exact floor for the v2 endpoint needs confirming
  against my server. Older self-hosted servers serve only the old endpoints.

This helps the product: field groups let `get` fetch the tree without the
payloads, and fetch one span's payload only when asked.

## 5. Product

One binary, `pistui`, four commands.

### `pistui get <trace-id>`: the reason this exists

Default output is a tree an agent can read in one pass. Mock-up, not final:

```
trace 7f3a91c2  support-agent  2026-12-05 14:02:11Z  4.8s  12,340 in / 890 out  $0.0412  1 error
session s-91  user u-17  tags prod,v2

#1 SPAN  agent.run                                   4.8s
#2 ├ GEN   plan            gpt-4.1                   1.2s  3,100/210  ttft 340ms
#3 │ └ TOOL  search_orders  {"customer_id":"c-17"}   0.3s  -> 3 rows (1.4 kB, cut)
#4 ├ GEN   answer          gpt-4.1                   2.9s  9,240/680
#5 └ TOOL  refund          {"order":"o-5"}           0.1s  ERROR 403 Forbidden

next: pistui get 7f3a91c2 --span 5
```

Requirements:

- **G1** One line per observation: short number, kind, name, model, duration,
  tokens in/out, status. Errors are marked and counted in the header.
- **G2** Tool calls are shown whether they are their own observation or sit
  inside a generation's output as `tool_calls`. Arguments are shown, cut to a
  budget. This is the main thing lftrace does not do.
- **G3** Payloads are cut by default, and every cut says how much was dropped.
  `--span N` prints one observation in full. `--full` prints everything.
- **G4** `--errors` prints only failing observations and their ancestors.
- **G5** `--json` prints the same normalized tree as compact JSON (not the raw
  API rows).
- **G6** The last line names the next useful command, so an agent needs no
  manual.
- **G7** Unknown observation kinds render as their name; they never fail the
  parse. pistui's `SpanKind` knows three kinds today, and Langfuse traces now
  carry more (AGENT, TOOL, RETRIEVER, EMBEDDING appear in lftrace's examples).
- **G8** stdout is data only, stderr is diagnostics, colour only on a terminal,
  exit codes separate "not found", "bad credentials", "network" and "API error".
- **G9** Credentials: the same variables as the official CLI
  (`LANGFUSE_PUBLIC_KEY`, `LANGFUSE_SECRET_KEY`, `LANGFUSE_HOST` or
  `LANGFUSE_BASE_URL`), so a machine set up for one works for the other.
- **G10** `--file trace.json` reads a trace exported from the Langfuse page,
  so the tool is useful before any API access is set up.

### `pistui ls`

Recent traces, one line each: id, name, time, duration, cost, error count.
Filters: `--since 1h`, `--errors`, `--name`, `--session`, `--user`, `--tag`,
`--limit`. `--json` as above. Always time-bounded (default: last 24 h).

### `pistui tui`: milestone 2

A ratatui interface over the same data and the same tree renderer: trace list,
span tree with latency bars, detail pane, filter, and `y` to copy the current
trace or span in the agent format. This is what the name always promised.

### `pistui web`

The existing browser UI, kept and not extended. It shares the client, so the
migration fixes it too. Bare `pistui` prints help until the TUI exists, then
opens the TUI. Nobody depends on the current default (0 stars, no releases).

### The skill file

`skills/pistui/SKILL.md`, about 30 lines: when to use `get`, `ls`, `--span`,
`--errors`. This is how other people's agents learn the tool exists.

## 6. Not in scope

- The promptfoo-style eval runner. A separate project, later; it would reuse
  this renderer.
- Writing to Langfuse (scores, prompts, datasets). The official CLI does it.
- An MCP server. The point is to not need one.
- Other backends (LangSmith, Phoenix, raw OpenTelemetry).
- Diagrams (boxes, sequence, Mermaid). lftrace does them; a plain tree costs
  fewer characters and survives deep traces.
- "Explain this trace" inside the CLI. The agent reading the output is the
  explainer. The existing web-UI explain feature stays as it is.

## 7. Language

**The honest comparison.** For `get` alone, Python wins on time to a working
tool: lftrace is the proof, about 1,000 lines built in roughly a month by one
person, already on the new API. Speed is not an argument either way; the work
is waiting on HTTP.

**Why Rust anyway**, in order of weight:

1. **The terminal UI.** ratatui is the reason to be in Rust. If M2 were
   dropped, this reason goes away.
2. **One static binary.** No Python, no Node, nothing to install on a
   locked-down server; an agent's first call does not pay an `npx` download.
3. **Existing code, counted properly.** Of pistui's roughly 3,000 lines, the
   Langfuse client and its cache (about 1,150 lines, with the tests that mock
   the old endpoints) are rewritten by the migration. What carries over is the
   tree builder (`src/parser.rs`, 612 lines), the domain types, the web server
   and the explain feature: about 1,500 lines. That is a head start, not the
   decisive one I first claimed.

**So the rule is:** Rust for the binary. Not Rust: the skill file (markdown)
and the web UI's JavaScript, which stay as they are. If M0 says stop (section
8), the answer is no new code in any language.

**Current versions** (from the crates.io API, 2026-12-05):

| Crate | Version | Needs Rust | Note |
|---|---|---|---|
| ratatui | 0.30.2 | 1.88 | pistui declares 1.80, so the minimum rises to 1.88. Installed toolchain is 1.94. |
| crossterm | 0.29.0 | 1.63 | ratatui's default backend |
| clap | 4.6.10 | 1.85 | already used (derive) |
| insta | 1.49.0 | 1.66 | snapshot tests for `get` output |
| tui-tree-widget | 0.24.1 | 1.86 | candidate for the span tree; confirm it builds against ratatui 0.30 at M2 |

Practices that follow from this:

- Move the crate to edition 2024, since the minimum Rust rises past 1.85
  anyway and ratatui and clap are already on it.
- Snapshot-test every `get` output shape. The text format is the product, so
  each change to it must show up as a reviewable diff.
- Hand-write the two read calls with the existing reqwest setup. There is a
  generated Langfuse API crate (`langfuse-client-base`), but pulling a full
  generated client in for two endpoints is more code to trust than to write.
- Prebuilt binaries for macOS and Linux from CI on a tag. There is no release
  workflow today, only `ci.yml`.

## 8. Milestones

Each ends with something run on a real Langfuse project. Sizes are estimates
in days of focused work.

**M0a: Measure (half a day). Needs one thing from me: a Langfuse host and
keys in the environment, and one real failing trace id.**

On that trace, compare what an agent needs to answer "why did this fail":

1. the downloaded JSON pasted in (size);
2. the Langfuse MCP (size of tool schema plus responses);
3. `@langfuse/cli` with the official skill (commands run, total size);
4. `lftrace --mermaid` (size, and whether the answer is reachable without
   inputs and outputs);
5. a hand-written target `get` output for the same trace.

Also run pistui 0.3.0 once to confirm whether it is broken.

**Go / no-go, straight after M0a.** Stop if either holds:

- path 3 answers in two commands at under about twice the size of the target;
  then the product is a 30-line skill with a `jq` recipe;
- path 4 answers correctly; then the right move is contributing payloads to
  lftrace, or using it, and the only remaining case for pistui is the TUI.

**M0b: Migrate (1 to 2 days).** Move the client to `/v2/observations` and
`/v3/scores`: cursor paging, field groups, raw-string payloads, grouping rows
into traces, tolerant observation kinds. Keep the old endpoints only if my
server needs them (open question 1). Done when the existing web UI shows a
real trace again.

**M1: `get`, `ls`, skill, release (2 to 3 days). Version 0.4.**
Done when an agent given only a trace id and the skill file answers "why did
this fail" correctly on three different real traces, with no JSON download
and no MCP, and the binary installs with one command on macOS and Linux.

**M2: `tui` (4 to 6 days). Version 0.5.**
Done when I can find a trace from the last hour, open it and copy a span to an
agent without touching the browser.

**Launch at M1, not M2:** a short terminal recording, the README rewritten
around `get`, a post in Langfuse's GitHub Discussions. The ratatui showcase
comes with M2.

Total to a public 0.4: about a week. To 0.5: about two.

## 9. Risks

1. **Langfuse adds a trace view to its own CLI.** It is actively developed and
   aimed at agents. Mitigation: ship M1 quickly, stay narrow on reading traces
   well, and accept that the TUI is the part they are least likely to build.
2. **The saving is smaller than assumed.** The official CLI's default field
   groups already leave payloads out. M0a measures this before anything is
   built.
3. **Small audience.** The official CLI, from Langfuse itself, has 71 stars;
   its skill has 352; lftrace has 1 after six weeks. Realistic outcome is tens
   to low hundreds of users, not thousands. "Gets users quickly" is the
   weakest part of this plan. What argues for doing it anyway: I use it daily,
   and it is the renderer the eval runner needs later.
4. **Two API generations.** Supporting both old and new endpoints doubles the
   client. Avoid unless open question 1 forces it.
5. **Big traces.** Hundreds of observations mean several pages and a long
   tree. `get` needs a line budget and collapsing of repeated siblings; the
   rule is to be set against a real large trace in M1.

## 10. Open questions

1. Which Langfuse do I use: Cloud, or self-hosted and which version? No host
   is configured in the shell on this Mac. Decides whether the old endpoints
   must stay.
2. Does `/v2/observations` require a time range when `traceId` is given? If
   so, `get <id>` needs a default window and a `--since` flag.
3. How do tool calls appear in my traces: as their own observations, inside
   generation output, or both? Decides how much of G2 comes first.
4. "The line choose UI is confusing": which screen was that about? If it is
   pistui's trace list, it belongs in M2's requirements.

## 11. What the self-review changed

- **Found a direct competitor I had listed as "not read yet".** lftrace is the
  same idea in Python. It is now in the baseline and has its own stop rule.
- **Rust's case got weaker and more honest.** "3,000 lines already exist"
  became "about 1,500 carry over"; the TUI is now the first reason, and the
  section says Python wins for `get` alone.
- **Go / no-go moved before the migration**, not after it, and the MCP was
  added to the baseline because it is one of the two things I use today.
- **Scores were missing from the migration.** They moved to a different
  endpoint too.
- **"Gets users" was oversold.** The official CLI's 71 stars is the real
  signal; risk 3 now says so.
- **Milestones had no sizes.** They do now.
- **Two claims were softened** to what the sources say: the self-hosted
  version floor, and which crate versions were checked where.
