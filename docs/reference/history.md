# History table

> **Reference specification** — implementation and protocol details for maintainers and integrators. For getting started, see [docs/README.md](../README.md).

`#/archive` is the Archive kind of Context: it browses the
authenticated user's `history_records` table across all threads, append-only and
read only. It is reached from Context → Archive. Each database
row is one table row.
It is read only. Filters, sort order, page, and page size are retained in the URL.
The thread column shows the current `threads.title` above the original ID, with
a link icon beside the ID that opens the thread. The title comes from the same
database read snapshot as the page and is returned as `thread_title` metadata;
it is not a history column or a snapshot of the thread's former name.

The browser-authenticated `GET /api/history` endpoint accepts:

| Parameter | Behavior |
| --- | --- |
| `page` | Positive page number, default 1; beyond the last page returns the last page. |
| `page_size` | 1–100, default 20. |
| `sort` | `id`, `thread_id`, `kind`, `payload`, or `created_at`; default `id`. |
| `direction` | `asc` or `desc`, default `desc`; equal values use `id` in the same direction. |
| `id`, `thread_id`, `kind` | Exact equality. |
| `created_from`, `created_to` | Inclusive Unix-second bounds on `created_at`. The UI accepts local date/time. |
| `q` | Case-sensitive literal substring in the complete `payload`. |

The response contains `items`, filtered `total`, effective `page`, `page_size`,
`sort`, and `direction`. SQLite performs filtering, sorting, and LIMIT/OFFSET;
the count and rows share a read transaction. The browser does not load the
whole table to compute a page.

List rows preview the first 240 characters of `payload` and carry an explicit
`payload_truncated` flag. Expanding a row fetches `GET /api/history/{id}`, which
returns `id`, `thread_id`, `kind`, `payload`, and `created_at` in full. `payload`
stays a text string, preserving its original formatting even when it is not
valid JSON. `created_at` stays Unix seconds. The UI marks empty text as `""`
and displays `created_at` as a local date/time string in both the table
and expanded row. Filtering and sorting still use the stored numeric value.

Conversation history returns the same five fields, with `payload` decoded as
JSON, plus `screenshot: true` on tool outputs whose Worker call ledger entry is
a `browser_control`/`computer_use` screenshot. The conversation renders inputs,
messages, reasoning summaries, tool results, checkpoints, and runtime activity
directly from `kind` and `payload`. A reasoning card shows the item's `summary`;
when that is empty it shows the item's own `content` parts (the `reasoning_text`
entries), because some upstreams ship the thinking there and leave `summary` an
empty array — the card then shows the reasoning instead of an empty box, and only
an item with no text at all keeps the placeholder. Every built-in tool call
renders through its own card: `bash` commands, `browser_control` actions,
`computer_use`
actions, `view_image` pictures, `normai_web_search` queries,
`normai_image_generation` prompts, and the controller-side context and machine
tools. A Worker tool card shows the one-sentence `summary` the model wrote
with the call — why it makes the call — under the title; a call recorded before
the field existed keeps its card without that line. A `bash` card counts its
own clocks down while its call is in flight: the controller-served
`delay_seconds` while the call waits, then the Worker's `timeout_seconds` (600
when the call names none) once it runs, both anchored at the call record's own
timestamp because the browser sees no other clock for a call. The countdown shows only for a call in the newest turn whose output record
has not landed yet, in a Thread that is still running, and it disappears the
moment that record arrives, so a stopped Thread never leaves a countdown behind. A
`load_manual`/`unload_manual` card resolves the Manual title and its
Use When description through the same caches the Manuals page fills and links to
that Manual, and a `write_manual` card
resolves the same way, notes a move into the trash, and shows a create call's
title and parent; an id that does not resolve keeps the monospace id. A call whose arguments are incomplete or whose action
is unknown keeps the generic protocol rendering, and every card keeps its raw
payload behind the existing disclosure. An input may carry pasted images as
`input_image` content parts; the conversation shows them inside the user message
with an open-image dialog, while the History table keeps exposing the raw
stored payload. Records may carry object references (`image_ref`,
`result_ref`); the conversation and window endpoints resolve them to inline
media, the History table does not. A generated image (`image_generation_call`
with its resolved base64 result) renders as an image inline, and a marked
screenshot output that carries PNG data renders its capture with the same
open-image dialog, as does a `view_image` output that carries its `input_image`
part; an output without usable image data — a failed capture or view, for
example — keeps the ordinary tool output rendering.
Thread naming reads the input text from its payload.

The conversation opens on a bounded window instead of the whole thread. The
browser-authenticated `GET /api/threads/{id}/history/window` endpoint accepts:

| Parameter | Behavior |
| --- | --- |
| (none) | Tail window: records from the thread's newest `input` record through the newest record, ascending, with `has_older` when earlier rows exist. |
| `before` | Positive record id cursor. Returns the previous turn: records from the newest `input` record older than the cursor up to the record just below the cursor, ascending, with its own `has_older` for anything older still. |

Every window is one whole turn because it starts at an `input` record — Cybion
writes that record before inference begins. The first screen always shows the
user message that started the latest turn and never opens mid-run, and each
load-earlier step reveals exactly one more whole turn starting at the previous
user input, however long that turn is. The browser loads older pages on demand
from the window endpoint and keeps using `GET /api/threads/{id}/history?after=`
as its incremental append channel. A thread that somehow held records but no
input record — not produced by the current protocol — returns every record
with `has_older` false instead of hiding rows, and a page that finds no older
`input` returns everything older than its cursor with `has_older` false.

`GET /api/threads/{id}/history/loaded` serves the header's loaded-context
indicator: the `head` and `tail` of the context the Thread replays now, plus the
`manual_id`s the Thread keeps loaded in the order it loaded them. The row names
each Manual without printing an id, so the browser needs no fingerprint. See
[Thread context replay](context.md).

## Conversation process groups

The conversation derives its display from the combined durable history and
pending response items. Inputs, assistant `response_output` items of type
`message`, `activity` records other than the controller's own notices,
`checkpoint` records, and image records — a generated image, a viewed image, or
a ledger-marked screenshot with PNG data — stay outside process groups and end
the preceding group. All other consecutive records form a `ThreadProcessGroup`,
including a single record. Expanding the group renders the original records in
their original order, with their existing payload inspection controls.

A `manual_loaded`/`manual_unloaded` activity is the controller's own bookkeeping
between requests rather than something the turn produced, so it folds into the
process group around it instead of opening a card of its own: the fact it
reports travels inside the request that follows it, and the Thread header
already names the Manuals the Thread keeps loaded (see
[Loaded Manuals](context.md#loaded-manuals)). Folded into the group it keeps
everything it showed before — name, timestamp, record id — so the evidence is
still one disclosure away.

The controller's other notices fold the same way, because none of them is
something the turn produced:

| Record | What it reports |
| --- | --- |
| `type: request_interrupted` | a request the controller closed across a restart. Records written before that type existed are recognised by the exact wording the controller ever used, `Request interrupted by a Cybion restart`. |
| `next_retry_at` | a retry the Thread scheduled for itself, so its answer comes later |
| `type: context` | background a host appended with `POST /api/threads/{id}/context` |
| `type: request_tail` | the frozen request tail a request carried — the notes block it replayed |
| `type: thread_share` | a grant or revoke of viewer access |
| `type: thread_control` | a Stop, Continue or Compact request |
| `type: late_worker_result`, or an activity carrying a `call_id` | a Worker result stored as activity because the call it answers had already settled or been superseded |

Folding is display only: an injected `context` still compiles into a developer
message, and a control request is still an execution boundary. A request that
ends in a failure the Thread gave up on is different — it is the turn's outcome
and keeps a card of its own. The image exemption is checked before the fold, so
a collapsed group never hides a picture, not even the one inside a superseded
Worker result.

A `checkpoint` is a compression boundary, so it ends the group before it and
starts none: the Markdown it stores never hides behind a group the reader must
open first, and the groups on either side keep their own counts and elapsed
times. The record renders as its own card — label, `内部记录` / `Internal`
badge, timestamp, and one line of the checkpoint's own first prose, which the
section headings and any fenced evidence never supply — and its body stays
folded until the reader opens the card. That body renders the stored Markdown
through the shared Markdown renderer, the same rendering assistant replies use,
and keeps the raw payload behind the existing disclosure.

Every Markdown surface shares one renderer. Fenced code blocks labelled
`mermaid` are drawn as diagrams instead of code: a definition that parses
renders inline as SVG in the neutral palette of the current light or dark
theme, and a definition that fails to parse — for example a diagram still
streaming in — stays visible as an ordinary code block until it becomes valid.

Each group starts collapsed and shows its record count and its elapsed time,
the difference between its maximum and minimum `created_at` values (Unix
seconds). Chinese labels use `运行了 hh 小时 mm 分钟 ss 秒`; English labels use
`Ran for 01h 02m 03s`, for example. Hours do not wrap after 24. A singleton or
same-timestamp group reports zero, and standalone messages never contribute to
a duration. While the Thread runs, its newest group — the one no message
follows — is still growing: it measures from its earliest `created_at` to the
current browser clock, so the label advances every second instead of freezing
at its latest record, and it falls back to the recorded span once a message
closes the group or the run ends. The clock never shortens a span the group's
own records already prove, so a browser running behind the server cannot
rewind the counter. Pending items retain the existing response preview
timestamp (`started_at`) until durable timestamps become available.

Minimal mode never folds image content away. Each turn's image records collect
into one image group rendered with the turn's tail item — its last reply or
activity line; a controller notice is never the tail item, because it reports
bookkeeping rather than the turn's outcome — in record order. A
turn with several images browses them in a single-row carousel with
previous/next controls; a single image renders without controls. Each image
opens the zoom dialog. An image record that is itself the tail item stays the
tail item, and only the turn's other images join the group; a folded turn
without a tail item still shows its images as one image group. The image
records are removed from the folded remainder, so expanding the process group
never duplicates them.

Grouping and disclosure state exist only in the browser. They do not change
stored rows, API payloads, or model context. Stable group keys keep disclosures
open across polling, appends and the preview-to-durable handoff when the
Responses item ID is available. Switching threads or reloading starts with
collapsed groups.

## Storage schema

Schema 9 contains exactly `id`, `thread_id`, `kind`, `payload`, and `created_at`.
All runtime appends use one writer accepting the latter four fields; SQLite
assigns `id`. Binary media is not part of the schema: records reference
content-addressed objects under `~/.cybion/objects/`, and the read endpoints
resolve references to inline media (see [objects.md](objects.md)). Records
written before the object store keep their inline base64. Display text and roles are derived from the protocol payload.
Current-request checks use the input record's ID without storing an additional
association on each history row.

The upgrade from schemas 7/8 drops `role`, `content`, `visible`,
`request_input_id`, and the request-association index in one transaction. It
preserves all five retained values, the auto-increment sequence, and foreign
keys from audits and Worker calls. It does not create turn tables or reserialize
existing payloads.

Both endpoints resolve the database from the authenticated identity. A thread
filter or record ID cannot select another user's database.

Threads can also read a single complete `history_records` row directly via the
built-in `read_history_record` Controller tool by passing its positive integer
`record_id` (`#id`). It returns the same five raw columns (`id`, `thread_id`,
`kind`, `payload`, `created_at`) verbatim without truncating `payload` or
expanding object references. An ordinary Thread may only read records belonging
to itself (other Threads' IDs return not found); a Thread with
`workspace_control` enabled may read any record in the authenticated user's
database.

## Shared conversation projection

[Shared Threads](../guides/thread-sharing.md) reuse these history windows through a separate
authorized source read. They receive allowlisted conversation content, not the
owner's global History table, private sharing audit events, encrypted protocol
state or upstream response metadata. Screenshot flags retain trusted Controller
provenance, and a viewed `view_image` output crosses as its `input_image` parts
with display fields only. Owner history and stored protocol payloads remain
unchanged.
