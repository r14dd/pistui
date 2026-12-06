# Known gaps

Things that are missing, unverified or knowingly rough. Each line says what is
affected and what would close it. Remove a line when it is closed; do not
delete one because it is inconvenient. Last updated 2026-12-06.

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
- **Unknown step kinds lose their name.** Kinds outside the known ten read as
  `UNKNOWN`.

## The run view

- **Long traces are cut, and now say so, but at two sizes.** `get` reads up to
  5,000 observations, the terminal UI and web UI 2,000. Both print or show CUT;
  cost and counts then cover the part read. Checked with a test, not on a real
  trace that long. On the legacy API `get` warns at 5,000 although it reads all.
- **`ls --errors` needs the current API.** On the legacy API it refuses, since
  that API does not say which traces failed.
- **An empty tool marker still shows** when an agent sends no payloads at all
  (ADK without content): nothing distinguishes it from a real tool call.
- **Step rows are cut at the pane edge with no marker.** The full text is in
  the step pane on the right, but nothing on the row says it was cut.
- **Trace names over 48 columns are still cut** in the trace list (the list
  grows with the terminal up to that width).
- **`get --errors` also keeps WARNING steps**, while `ls --errors` means ERROR
  level only. Decide whether `--errors` should include warnings, then document it.
- **The browser UI does not style WARNING steps** (`static/tree.js` knows only
  `error`), so they look healthy there.
- **The CUT line's count** is the sum of the span, generation and event counters,
  which can differ from the rows read; the test for it uses a hand-set flag.
- **`summary` and the browser UI** still read a tool's message wrapper; only the
  step pane, `get --step` and `get --json --full` unwrap it.
- **Colour:** `get` prints plain text; the terminal UI colours by meaning only.

## Not measured

- `lftrace` on the benchmark trace (running it was blocked), and the Langfuse
  MCP's size.

## Housekeeping

- Publishing plan not carried out: the `pistui` GitHub organization, copyright
  lines, the `authors` field in `Cargo.toml`.
- `launch-options.md` in this repo holds game launch options and is public on
  GitHub.
- Seven Dependabot pull requests are open.
