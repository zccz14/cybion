# Thread usage and composer drafts

> **Reference specification** — implementation and protocol details for maintainers and integrators. For getting started, see [docs/README.md](../README.md).

Thread lists and conversation headers show cumulative reported Token usage and
an input-weighted cache rate. Unsent composer text is saved in this browser,
independently for each account, thread, and the new-thread page.

## Token accounting

Each Thread API view includes `usage`:

| Field | Meaning |
| --- | --- |
| `input_tokens` | Sum of reported input Tokens across this thread's retained audits |
| `output_tokens` | Sum of reported output Tokens |
| `total_tokens` | Input + output; cached input is not added again |
| `cached_tokens` | Sum of reported cached input Tokens |
| `cache_hit_rate` | Cached input / input, as a fraction from 0 to 1; `null` when unavailable |

All request kinds and statuses are included: inference, compaction, title
creation, retries, and failed/cancelled requests with reported usage. Request
status is not a substitute for whether Tokens were consumed. Each audit row is
counted once; updating its streaming/final state does not add a second copy.
This is reported usage, not a billing estimate. The same reported numbers, plus
the `cost_usd_nanos` each answer states, are what the Thread reads about
itself: the request tail aggregates this Thread's audits on every inference
request and renders one line from them (see
[The request tail](context.md#what-the-tail-says)). Nothing is stored a second
time — no rollup table, no triggers to keep in step — because the aggregate is
cheap and because the rows behind it keep changing while their requests run.

The conversation header separately shows the latest context: the input Tokens of
the most recent inference request (`context_tokens`, cleared to `null` after a
newer checkpoint until a post-checkpoint inference settles) against the effective
automatic compaction budget (`context_budget_tokens` on the thread, falling back
to the user's default). The chip turns warning-colored once the recorded context
reaches the budget, and reads "auto-compaction off" when the budget is 0.

The same header area lists the Manuals the Thread has read inside that window:
a name, a link, and a marker only when the copy the model holds is no longer the
current one; see [Thread context replay](context.md).

SQL sums recorded values independently for each Token field and skips `NULL`
values. Cache rate divides summed cached input by summed input, rather than
averaging request percentages. A positive input count without cache data, or a
cache count without its corresponding input count, makes the aggregate rate
unavailable (`null` in the API, `—` in the UI). Zero cached Tokens with positive
input gives `0%`; zero input gives `—`. The tooltip explains the cumulative scope
and calculation.

## Presentation and refresh

- Each thread row shows compact cumulative Tokens and cache rate. Its keyboard/
  hover tooltip includes exact counts, the input/output/cache breakdown, and scope.
- The conversation header shows exact cumulative Tokens and cache rate. A native
  disclosure opens the same breakdown on keyboard, pointer, or touch input.
- The open thread's list row and header use the same detail snapshot.
- The existing list/detail polls refresh these metrics when audits are saved.
  The browser does not add streaming previews to the persisted totals.
- New threads show zero Tokens and `—` cache rate. Changing model, renaming,
  stopping, continuing, or compacting does not reset accumulated usage.
- Existing audit history is used immediately; no counter backfill, schema
  migration, extra per-thread HTTP call, or second stored total is introduced.

## Query scope and performance

The list query joins one grouped audit aggregate. Single-thread reads put the
thread filter **inside** that aggregate, using the existing
`reasoning_audits_thread_started` index; they do not aggregate all other threads.
Thread metadata, display status, and usage come from one SQLite statement.
Database ownership remains the existing per-user database boundary.

### v0.4.4 baseline

A bounded in-memory SQLite probe on MacMini used 100 threads, three measured
samples, three repetitions per query, and a 30-second VM deadline. Independent
Python sums matched the query's canonical integer output byte-for-byte.

| Audit rows | List median | One-thread median |
| ---: | ---: | ---: |
| 10,000 | 1.825 ms | 0.026 ms |
| 100,000 | 19.194 ms | 0.219 ms |
| 200,000 | 38.324 ms | 0.410 ms |

Performance gate: **PASS** for the observed 200,000-row/100-thread target, against
200 ms list / 10 ms detail budgets. The measured list scaling exponent was 1.018;
the target is the largest measured sample, so no larger-scale extrapolation is
claimed. This is a synthetic local probe, not a production latency guarantee.
The batch-only probe uses a SQLite VM callback for a deadline; no production
instrumentation or speculative denormalized counters are needed.

## Draft ownership and persistence

Storage keys use the verified `/api/me` user ID plus either a Thread ID or the
separate new-thread scope. `/threads` and `/threads/new` share that new-thread
draft. An account is resolved before any composer is mounted. The workspace is
keyed by user ID and conversation components by route so a late submission keeps
its source draft identity.

- Store the exact text synchronously on each input change, including newlines
  and surrounding whitespace. There is no debounce window that a refresh can lose.
- Save in `localStorage` in the current browser profile. Drafts are not sent to a
  server, are not cross-device synchronization, and remain after navigation/reload.
- A successful server acknowledgement clears only the submitted raw text if the
  stored draft is still the same. Failed sends leave the draft intact. A newer
  edit and other thread/new-thread drafts are never cleared by that acknowledgement.
- Explicitly emptying a composer and successful deletion of its thread remove
  that draft key. Clearing browser storage also removes drafts.
- Browser storage events synchronize matching keys between tabs. A scoped local
  event also updates a composer reopened in the same window while a send was in
  flight. Concurrent edits use the last stored text; there is no collaborative merge.
- Storage failures keep the current input editable in memory and show a warning
  to copy it before leaving/reloading. The UI does not claim that failed writes
  were persisted.
- Worker-provided initial text seeds an empty new-thread draft, preserving an
  existing nonempty draft. Consume the navigation prefill state once so Back or
  Refresh cannot resurrect a successfully sent instruction.
- Per-call new-thread navigation only occurs while its originating composer is
  still mounted; a late acknowledgement does not redirect a different active page.

## Validation and complexity

Backend tests cover weighted sums, request kinds/statuses, nullable fields, zero
input, cross-thread/user isolation, repeated audit updates, large counts, rename,
status changes, and deletion. Frontend/browser tests cover exact/compact usage,
unknown versus 0%, narrow bilingual themes, draft ownership, refresh, failure,
late acknowledgements, prefills, storage failure, and cross-tab updates.

Necessary paths are limited to nullable cache rates / zero denominators, the
verified-owner loading/error boundary, and draft lifecycle rules (empty scope,
conditional clearing, key-filtered notifications, storage-error recovery).
Storage errors use a real in-memory fallback with a visible warning. There are
no new compatibility paths, schema migrations, or inference-control changes.

## USD budget

A Thread carries a concrete spend limit in `threads.budget_usd_nanos` (copied
from its starting preset at creation, or `0` for a child Thread that names no
preset and no explicit budget). `0` keeps the limit off.

The limit is checked once per inference attempt, inside the request loop and
before the context compiles — a Thread that cannot afford another request
freezes no request tail for one and spends nothing on the compaction that would
otherwise shrink its context first. Only a cost an answer actually stated
counts (`SUM(reasoning_audits.cost_usd_nanos)`), so a request still running is
never treated as free; the practical bound is therefore one request wide, and a
response that states no amount never trips the limit.

Reaching it stops the turn without an error: the Thread is marked `blocked` (the
same axis `block_thread` uses) and a `system` activity record states the amount,
the limit, and how to continue. Only the user's next message clears the
block, exactly as for a model-declared block; the gate then fires again unless
the limit was raised. `blocked=1` is written conditionally, so resuming a
running Thread after a Controller restart does not stack a second record.

Image generation and web search are separate upstream calls with no audit row,
so their cost is not covered by this limit.
