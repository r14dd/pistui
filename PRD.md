# pistui PRD: see what your agent did, in the terminal

Status: 2026-12-06. M0 to M3 built on branch `m1-sources`; M4 (release) open. Section 12 lists every decision taken and who took it.

## 1. Problem

Two problems, one cause.

1. **The Langfuse trace page is hard to read.** To learn what an agent did, I
   click through a deep tree of nested spans, most of them framework wrappers,
   and open large JSON panels one at a time. "What happened, in order, and
   where did it go wrong" takes many clicks.
2. **Getting a trace to a coding agent is clumsy.** I download the trace's
   JSON and paste it in, or wire up the Langfuse MCP server. The JSON is large
   and mostly repeated prompts; the MCP costs a server and a tool schema in
   every session.

The cause: a trace is stored and shown as raw nesting, and nobody turns it
into the short ordered account a person or an agent actually wants.

## 2. Users

1. **Me, and people like me:** someone running agents who wants to read a run
   without the browser.
2. **A coding agent** (Claude Code, Codex, anything with a shell) asked "why
   did this trace fail / cost so much / call that tool".

Both matter equally. The same view serves both: what is short enough for an
agent's context is also what a person can read at a glance.

## 3. What exists already (checked 2026-12-05)

| Thing | What it is | What it does not do |
|---|---|---|
| `@langfuse/cli` (official, TypeScript, 71 stars) | `langfuse api <resource> <action>`, generated from the API schema, "built for AI agents". | Returns API rows. The agent rebuilds the trace itself. Needs Node. |
| `langfuse/skills` (official, 352 stars) | A skill that teaches agents to use that CLI. | No "show me this trace" command. |
| Langfuse MCP server | Tool access from an agent. | What I already find heavy. |
| `fasouto/lftrace` (Python, MIT, 1 star, since 2026-10-22) | The nearest thing: draws a trace as a box diagram, sequence diagram, timeline or Mermaid text. About 1,000 lines, a prototype. | By its own README: no inputs, outputs or scores. No trace list. Shows the raw nesting. New Langfuse API only. |
| `agx-tui`, `agtrace`, `otelite` (Rust) | Terminal viewers for agent session logs or OpenTelemetry data. | Not Langfuse. Not compared in detail. |
| Langfuse terminal UI | None found on GitHub or in the first 20 of 105 "langfuse" crates. | |

The gap: **the flat, ordered account of a run, with contents on demand, as a
command and as a terminal UI, working on old and new self-hosted Langfuse.**

## 4. The core idea: the run view

Every trace is shown first as a flat list in time order:

```
trace 7f3a91c2  support-agent  2026-12-05 14:02:11Z  4.8s  12,340 in / 890 out  $0.0412  1 error
session s-91 (turn 3 of 5)  user u-17  tags prod,v2

 1  MODEL  gpt-4.1      plan             1.2s  3,100/210
 2  TOOL   search_orders {"customer_id":"c-17"}      0.3s  -> 3 rows (1.4 kB, cut)
 3  MODEL  gpt-4.1      answer           2.9s  9,240/680
 4  TOOL   refund        {"order":"o-5"}             0.1s  ERROR 403 Forbidden

7 wrapper steps hidden (--tree shows them)
next: pistui get 7f3a91c2 --step 4
```

(Mock-up. The real format is fixed against real traces in milestone 2.)

The rule that produces it is generic, with no framework-specific code:

- **R1** Show every model call, every tool call, and every step with an error
  or warning.
- **R2** Hide a step that is only a container for other steps. Say how many
  were hidden.
- **R3** A tool call is shown once, whether it appears as its own step, inside
  a model's output, or both.
- **R4** Unknown step kinds are shown under their own name and never fail the
  parse.
- **R5** The full tree is always one flag or one key away.
- **R6** An error propagates up through every ancestor (LangGraph marks the
  failing model call, its agent step and the root all as ERROR). Show the
  deepest errored step as the origin and the ancestors as "propagated".
- **R7** A failed step's cause comes from the status message; when that is
  only a code such as `TOOL_ERROR`, from an `error` key in the step's output.
  A tool that is not marked failed but whose output is `{"error": ...}` is
  shown as a warning.

The rule is tested on a LangGraph trace (what the bank produces, and the
noisiest shape) and at least one non-LangGraph trace. A framework-specific fix
is added only where the generic rule visibly fails on a real trace.

## 5. Product

One binary, `pistui`.

### `pistui get <trace-id>`

- **G1** Default output is the run view above.
- **G2** Payloads are cut by default, and every cut says how much was dropped.
  `--step N` prints one step in full. `--full` prints everything.
- **G3** `--tree` prints the full nesting. `--errors` prints only failing
  steps and what led to them.
- **G4** `--json` prints the same normalized run as compact JSON, not the raw
  API rows.
- **G5** The last line names the next useful command, so an agent needs no
  manual.
- **G6** stdout is data only, stderr is diagnostics, colour only on a
  terminal, and exit codes separate "not found", "bad credentials", "network"
  and "API error".
- **G7** Credentials use the same variables as the official CLI
  (`LANGFUSE_PUBLIC_KEY`, `LANGFUSE_SECRET_KEY`, `LANGFUSE_HOST` or
  `LANGFUSE_BASE_URL`).
- **G8** `--file trace.json` reads a trace from a file instead of a server.

### `pistui ls`

Recent traces, one line each: id, name, time, duration, cost, error count.
Filters: `--since`, `--errors`, `--name`, `--session`, `--user`, `--tag`,
`--limit`. `ls --session <id>` lists a conversation's turns in order.

### `pistui` (the terminal UI)

Built with ratatui. Three panes:

- **Left:** the trace list, filterable, optionally grouped by session.
- **Middle:** the selected trace as the run view. One key switches it to the
  full tree, another to timing bars.
- **Right:** the selected step's full input and output.

Keys: move, filter, toggle hidden steps, jump to the next error, previous and
next turn of the same conversation, and `y` to copy the current trace or step
in the `get` format for pasting to an agent.

Colour carries meaning only: errors, warnings and the kind of step. Nothing
decorative.

### `pistui web`

The existing browser UI. Kept working, not extended.

### The skill file

`skills/pistui/SKILL.md`, about 30 lines, telling an agent when to use `get`,
`ls`, `--step` and `--errors`.

## 6. Sources of traces

One internal seam, three sources behind it. The views do not know which is in
use.

1. **Langfuse, old read endpoints** (`/traces`, `/observations`, `/scores`).
   This is what the bank's Langfuse 3.x serves and what pistui already speaks.
   The existing client stays.
2. **Langfuse, new read endpoints** (`/v2/observations`, `/v3/scores`). Served
   by Langfuse 4 and by Langfuse Cloud, which removed the old ones on
   2026-11-16. New client, added beside the old one. Differences it has to
   absorb: no trace object (a trace is its rows grouped by `traceId`), cursor
   paging, time-bounded queries, payloads as raw strings, and fields that are
   absent unless their group is requested.
3. **A file.** An exported trace JSON.

Which Langfuse client to use is decided at startup from the server's version
(`/api/public/health`), with a flag to force one.

Not in the first release: a built-in receiver that agents send traces to
directly, with no Langfuse at all. It is the obvious way to reach people who
do not run Langfuse. Decide after release, once the run view is proven.

## 7. Requirements from where it runs

The main place of use is a bank's internal cluster, test and prod. That sets
rules for everyone:

- **One file, no dependencies.** A static Linux binary and macOS builds, each
  copyable by hand.
- **One host.** The tool talks only to the Langfuse it was pointed at. No
  update check, no usage reporting.
- **"Explain" is off** unless a model endpoint is configured, and then it
  calls only that endpoint.
- **Synthetic data only in public.** Every fixture, example and recording
  comes from throwaway agents. Nothing from the bank's Langfuse goes into the
  repo or onto the development laptop.

## 8. Language

Rust for the binary. The reasons, in order:

1. **The terminal UI is core, and ratatui is the library for it.**
2. **One static binary** is a requirement (section 7), not a preference.
3. **Existing code.** Of pistui's roughly 3,000 lines, the tree builder,
   domain types, web server and, because the bank is on 3.x, the old-endpoint
   client and its tests all stay.

Where another language would win: for printing a trace as text and nothing
else, Python gets there sooner, and lftrace shows it. That is not this
product. Not Rust, and staying that way: the skill file and the web UI's
JavaScript.

Versions (crates.io API, 2026-12-05):

| Crate | Version | Needs Rust | Note |
|---|---|---|---|
| ratatui | 0.30.2 | 1.88 | pistui declares 1.80; the minimum rises to 1.88. Toolchain here is 1.94. |
| crossterm | 0.29.0 | 1.63 | ratatui's default backend |
| clap | 4.6.10 | 1.85 | already used |
| insta | 1.49.0 | 1.66 | snapshot tests |
| tui-tree-widget | 0.24.1 | 1.86 | candidate for the tree view; confirm against ratatui 0.30 |

Practices:

- Edition 2024, since the minimum Rust passes 1.85 anyway.
- Snapshot tests on every output shape of `get` and on rendered terminal UI
  frames. The format is the product; every change must show as a diff.
- The run-view rule is a pure function from a trace to a list of steps, with
  no I/O, so the command, the terminal UI and the tests share it.
- The two Langfuse read calls are hand-written on the existing reqwest setup,
  not pulled in from a generated client.
- Release binaries built in CI on a tag. Today there is only `ci.yml`.

## 9. Milestones

Time is not the constraint; each milestone ends when it is good, on real
traces. Rough sizes in days of focused work are a guide only.

**M0: Real traces and a benchmark. Done 2026-12-06.**
Code in `examples/agents/`, fixtures in `tests/fixtures/` (synthetic, project
id and public key redacted). Results are in section 9a.

**M1: Sources. Done 2026-12-06 (branch `m1-sources`).**
The seam, the new-endpoint client beside the old one, version detection, and
file loading. Done when `pistui web` shows a trace from the Cloud project and
the old-endpoint tests still pass.

**M2: The run view, `get`, `ls`. Done 2026-12-06.**
Done when, on the fixtures, the default `get` output meets the bar in section
10 and reads correctly for both the LangGraph and the non-LangGraph trace.

**M3: The terminal UI. Done 2026-12-06, pending your own use of it on real traces.**
Done when I can find a trace, read it, jump to its error and copy a step to an
agent without the browser, and it holds up on a trace with hundreds of steps.

**M4: Release. Open.** Built: `skills/pistui/SKILL.md`, `.github/workflows/release.yml` (tag build for macOS arm64, macOS x86_64 and static Linux; not yet run in CI). Left: a README recording, a first tag, the move to the project's GitHub home (section 11).

First written as:
Binaries for macOS and static Linux from CI, the skill file, a README rebuilt
around a terminal recording, the move to the project's own GitHub home
(section 11).

**After release, in order of likely value:** the merged conversation view
across a session's turns; the built-in receiver; the promptfoo-style eval
runner as a separate project reusing the run view.

## 9a. What M0 found

Sources: a scripted LangGraph support agent (5 scenarios, 7 traces), the ADK
on-call agent (2 scenarios, each captured with and without message content),
and pistui's seed script (2 traces). 13 fixtures. Langfuse Cloud 4.94.0.

**The API**
- `GET /v2/observations?traceId=...` works with no time range, and a trace is
  its rows (14 rows for the 3-step LangGraph run, 124 for the 25-step one).
  Open question 2 is answered for Cloud.
- The default field groups (`core,basic`) carry no payloads, no model name and
  no latency. The tool must request `time,io,model,usage,metrics` (and
  `metadata`, `trace_context` as needed). All were accepted together.
- `input` and `output` are strings holding JSON, in every source.
- The old `/traces` endpoint answers 410 "Removed on 2026-11-16" on Cloud, so
  pistui 0.3.0 is confirmed broken there.

**The traces**
- Step kinds seen: LangGraph gives AGENT, CHAIN, GENERATION, TOOL; ADK gives
  SPAN, AGENT, GENERATION, TOOL; the seed script gives SPAN, GENERATION.
  pistui's `SpanKind` knows three. (R4 stands.)
- LangGraph wrappers are most of the trace: 9 of 14 rows in the small run and
  100 of 124 in the large one are agent, chain and route steps with no content
  of their own. The hide-containers rule has plenty to hide.
- Tool calls appear twice in LangGraph: as a TOOL step and inside the previous
  model call's output (R3 confirmed).
- A failing tool is a TOOL step with level ERROR and the cause in
  `statusMessage` (R1). A failing run marks three rows ERROR (R6).
- ADK sends no prompts, tool arguments or results unless three environment
  variables are set on the agent (`ADK_EXPERIMENTAL_TELEMETRY`,
  `OTEL_SEMCONV_STABILITY_OPT_IN`, `OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT`).
  Without them a tool step has no arguments at all, only a name and
  `TOOL_ERROR`. Both captures mark the failed tool ERROR; with content on, the
  cause sits in the output (`{"error": ...}`), which `get` reads (R7). Both
  versions are fixtures. (An earlier draft of this section said content-on
  traces lose the ERROR mark. That was wrong; the fixtures show ERROR in both.)
  `get` should say when a step has no payload because the agent did not send
  one.

**The page's download (`tests/fixtures/page-download.json`, the run-fails trace)**
- Format: `{"observations": [...], "scores": [...]}`, the same rows, ids and
  string payloads as the API capture, so `--file` reads it and the API
  fixtures with one loader (G8). The trace id is on each row, not on the top
  level.
- It carries three fields the API capture lacks: `toolCalls`, `toolCallNames`
  and `toolDefinitions` on generation rows. Langfuse already extracts the tool
  calls out of the model output, which makes R3 (show a tool call once) a join
  on tool-call id instead of parsing the output text.
- It lacks the cost and price fields the API capture has.

**Not measured**
- `lftrace`. Running it against the project was blocked (third-party code
  with the project's keys). Its README says it shows no inputs or outputs, so
  it cannot name the refund arguments; unconfirmed by a run.
- The MCP's size. Not installed here.

## 10. The bar

Measured on the M0 fixtures, fixed before M2 ends:

- The default `get` output is at most one twentieth of the raw v2 rows with
  all field groups, on the fixtures that have payloads. The hand-written
  target is one fifty-fifth on the tool-error trace, so one twentieth leaves
  room. On the 124-row trace the same limit applies to the line budget, not
  just the payloads.
- An agent given only a trace id and the skill file names the failing step and
  its cause in at most two commands, on three different traces.
- Results (2026-12-06): the size bar is met (1/57, 1/39, 1/240 of the raw rows).
  The agent bar is met: three `grunt` agents, each given the skill file and one
  trace id (support-agent tool error, document-summarizer rate limit, ADK
  workflow permission error), named the failing step and cause in two commands.
  The person bar is untested: it is yours to try.
- A person reading the run view of a trace they have not seen can say what the
  agent did and where it failed without opening the tree.

## 11. Publishing

- The name stays `pistui`. It is free on crates.io and on GitHub.
- The project moves to a GitHub organization of the same name, `pistui/pistui`,
  so it is presented as a project and not headlined with a person's name. I
  stay a visible member.
- Copyright lines become "the pistui authors" and the `authors` field in
  `Cargo.toml` is dropped. Existing history is kept.
- The employment and policy check is done (2026-12-06): publishing is fine.
- Launch: the README recording, a post in Langfuse's GitHub Discussions, the
  ratatui showcase.

## 12. Decisions

| Decision | Taken by |
|---|---|
| The product is for me and for agents equally; the Langfuse page being hard to read is half the problem | me |
| Rust, stars, users, usefulness all wanted; none dropped | me |
| Main view is the flat run view; wrappers hidden; tree is secondary | proposed, I agreed |
| Used mostly on the bank's self-hosted Langfuse (3.x, upgrade to 4 expected) and locally on 4 | me |
| Speak both old and new Langfuse endpoints behind one seam | follows from the above |
| Langfuse plus files in the first release; receiver later | delegated |
| Framework-agnostic: one generic rule; the bank's traces are LangGraph | me |
| First public release has the commands and the terminal UI together | proposed |
| Time is not the constraint | me |
| No stop rule; a measured bar instead | delegated |
| Static binary, one host, explain off by default, synthetic data only | proposed; bank install is a later request |
| A trace is the unit; a session is navigation | delegated |
| Web UI frozen; three-pane terminal layout; colour only for meaning | delegated |
| I want the product; the code is written for me | me |
| Name stays `pistui` | delegated |
| Monster-trace calls (2026-12-06), taken in the build, open to change: steps numbered by start time; `get` prints at most 300 steps (first and last third plus the first failures in between, up to a third of the cap; `--tree` and `--errors` uncut); a failed call is RETRIED when the same name and a recorded, identical input later succeeded; steps carry a `[agent]` label when two or more AGENT steps sit directly under the root; `next:` is the failure after the last model call if there is one, else the first; a cut keeps the first and last half of the rows plus the deepest unrecovered failures from the middle (up to a quarter of the cap), read up to 20,000; nesting past 300 levels is flattened | proposed |
| Development traces from a free Langfuse Cloud project | me |
| Published from a `pistui` organization, not headlined with my name | me |

## 13. Still open

1. The bank's exact Langfuse version ("I think 3"). One request to
   `/api/public/health` on the work network settles it.
2. Whether older 4.x self-hosted versions also accept a trace id with no time
   range. Cloud (4.94.0) does.
3. Which API field group returns `toolCalls` / `toolCallNames` on generation
   rows. The page's download has them; the API capture does not. Settled in M1.
4. Risks that stay risks: Langfuse may add a trace view to its own CLI; the
   audience of Langfuse users who work in a terminal is small (the official
   CLI has 71 stars), which is why the receiver is next after release.
