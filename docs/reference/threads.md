# Thread model

> **Reference specification** — implementation and protocol details for maintainers and integrators. For getting started, see [docs/README.md](../README.md).

Every conversation is an independent thread owned by one Auth Mini user. A
thread is identified by a time-ordered UUID v7 and carries a title, model,
reasoning effort, Fast mode, an optional context-budget override, an optional
image generation model override, status, timestamps, its creation origin, and
an append-only history.
Inference requests always include the `normai_web_search` tool, and include
`normai_image_generation` while an image generation model is configured. Both
are controller-side tools: when a model calls `normai_web_search`, the
Controller sends `POST {upstream}/web-search` (the hosted gateway routes the
pinned `deepseek` source to a load-balancing upstream) and appends the result
sources as its tool output; when a model calls `normai_image_generation`, the
Controller sends `POST {upstream}/images/generations` with the configured
image model (the hosted gateway routes it over the upstream's image catalog;
`GET {upstream}/models?kind=image` lists the callable image models) and the
`reference_images` the call selected — one-based positions of the pictures
attached to the turn's input, at most 4, resolved to their data URLs — then
appends the tool output and the generated image (as an object reference) to
the Thread in one transaction, and the turn continues. Each Thread owns its own `image_generation_model` (copied from the chosen preset at creation), and an empty value keeps the
tool out of the request. Failures answer the model instead of failing the
turn, and a superseded request keeps the outcome as activity like a late
Worker result. Users and API clients can append input to any thread they own.

```text
user database
  └── thread
        ├── metadata
        └── history_records (ordered by id)
```

Binary media is stored outside the database; records reference it (see
[objects.md](objects.md)).

An input record is written before inference begins. Responses output items and
Worker results are appended as they arrive, so a later request can reconstruct
the thread from durable records after a process restart. A context checkpoint
is another history record; it summarizes an earlier prefix without removing
the source records.

An input is one Responses `input` item. Text stays a plain string; a pasted
image makes it a message whose `content` array holds an `input_text` part and
one `input_image` part per image. The record keeps an `image_ref` (the bytes
live in the object store); replay resolves it to the same data URL it always
sent. The append endpoints accept optional `images`, at most 4 per input and
each a png/jpeg/webp/gif base64 data URL of at most 4 MiB of characters. The
browser downsizes larger pastes before sending, and the estimate prices each
stored image - inline or referenced - at a bounded token cost instead of its
base64 length.

An integration can also hand a Thread background it already holds without
starting a turn: `POST /api/threads/{id}/context` with `{"content":"..."}`
stores an `activity` record of type `context`, and the compiler replays it as
a developer message. The conversation folds it into the process group with the
rest of the controller's bookkeeping, so the host's own state (a Ticket, a chat
room, an email thread) stays out of the human bubbles while remaining part of
what the model reads. The first user
input after it starts inference, which is why the supported integration shape
is: create the Thread empty, append the context, then send the person's
message. Context records are ordinary append-only history; a compaction
summarizes them with the rest of the conversation.

The UI exposes `idle`, `running`, and `failed` thread states. Failures append
an activity record and leave the thread ready for a later input. While a Thread
runs, its view also carries `running_summary`: the one-sentence intent of the
newest unanswered Worker call in the current turn, or, with no call in flight,
the newest reasoning summary recorded after the last input or tool result. It is
`null` when neither source has anything to say.

The composer also offers **Stop**, **Continue**, and **Compact**:

- Stop cancels the current model request and prevents further inference or
  Worker dispatch for that request. Completed history records stay unchanged.
  Already dispatched Worker actions may finish; their late results are kept as
  activity and cannot restart reasoning. The thread returns to `idle`.
- Continue starts from the latest saved protocol record without
  appending a user message or sending a synthetic prompt. New outputs are
  appended to the same thread. The composer draft is retained.
- Compact creates a validated checkpoint from the current context, preserves
  all source records, and returns to `idle` without resuming inference. The
  next continuation starts from that checkpoint. Compaction can also be stopped.

Before each inference request, the thread also compacts automatically once its
estimated replayed context exceeds `threads.context_budget_tokens` (copied from the
chosen preset at creation, built-in `default` preset value 200,000 tokens; `0`
disables proactive compaction). Thread presets and the thread settings popover
edit the same concrete field.

Continue and Compact require saved protocol history and an idle or failed
thread. Stop the running request first. New user input can still supersede a
running request as before. Control operations are recorded as `activity` with
`type: "thread_control"` and an `action` of `cancel`, `continue`, or `compact`.
These records are execution boundaries, never model input. They keep late
responses and concurrent requests isolated even without a new user message, and
the view folds them into the process group, so pressing Stop or Compact leaves
no line standing where the turn's answer would have been.

The conversation view supports a minimal mode. It folds each turn — the span
from one user input to the next — down to the input plus a single tail item:
the turn's last AI reply or its last activity the turn itself produced,
whichever came later. A controller notice — a Manual load, a scheduled retry, a
restart, injected context, a sharing change, a control request, a Worker result
stored as activity — never becomes the tail item, because it reports
bookkeeping rather than the turn's outcome.
Earlier replies, activities, and protocol records join the collapsed process
group; a checkpoint keeps its own card only where the turn shows it, so minimal
mode folds it like every other non-tail record. The turn's images never fold
away: generated images, viewed images, and ledger-marked screenshots collect
into one image group shown with the tail item. The
personal default is stored in the user's database and edited under
Configuration → Personal settings; each thread can override it from the
thread settings popover, and the thread value wins. The setting is display
only: it is stored on the preset and thread rows, and never part of model
input or context compilation.

A Thread also records the Manuals it starts with. The built-in `default` preset
(under Thread presets) provides the starting `initial_manual_ids` list for
Threads that name no preset; each Thread keeps its own concrete list in
`threads.initial_manual_ids`, editable from the thread settings popover, and
creating a Thread binds that list into the loaded set before its first input, so a Thread
opens with those copies already in front of the model. The list must fit the
loaded-Manual cap — every named Manual becomes a binding — and editing it on a
live Thread loads what it gained and releases what it left, leaving a Manual
the Thread loaded on its own alone. See
[Initial Manuals](context.md#initial-manuals) for storage and the picker
endpoint.

The authenticated browser endpoints accept an empty POST body:

| Endpoint | Result |
| --- | --- |
| `/api/threads/{id}/cancel` | Updated thread; stopping an idle thread is a no-op |
| `/api/threads/{id}/continue` | Accepted request with its activity `record_idx` |
| `/api/threads/{id}/compact` | Accepted request with its activity `record_idx` |
| `/api/threads/{id}/title` | Updated thread; names it from the full compiled context |

All four operate only within the signed-in user's database. Busy or empty
threads reject Continue and Compact with HTTP 409, and a thread without
protocol history rejects title generation. Automatic naming after a successful
request and the title endpoint share one request path: replay the thread's
compiled context with the naming instruction appended as the final user
message, so both name from the whole conversation. The endpoint stores the
returned title unconditionally for the rename form; automatic naming only
fills a still-`Untitled thread` title. Poll thread history and status to
observe completion; inference snapshots also follow continuation requests.
Reasoning and Worker audits refer to the request's originating history record,
which may be an input or a control activity.

Deleting a thread removes its history, checkpoints, audit rows, and Worker-call
rows within the owning user database. Copies already read into another Thread's
history remain in that destination Thread until it is deleted. Other users'
databases are unaffected.

## Origin and external references

A Thread records where it came from. A browser session creates a `web` Thread;
`POST /api/threads` with an API key creates an `api` Thread and stores the key id
that created it, so integration traffic can be attributed and audited. An integration
client may also send an optional `external_ref` at creation (1-200 visible
characters after trimming) mapping the Thread to its own identifier, such as a
room or task.

Creation records these once, and the Thread views return them. The web UI
marks `api` Threads with an `API` chip in the thread list and the conversation
header, and shows the external reference in the row tooltip.

## Archive and list filters

Archiving hides a Thread from the thread list without deleting anything.
`GET /api/threads` returns active Threads only, and
`GET /api/threads?archived=true` returns the archived ones; both views expose
`archived_at`. `PATCH /api/threads/{id}` with `{"archived":true}` archives a
Thread and `{"archived":false}` restores it. Archived Threads keep their
history, audits, Worker calls, and recovery state, and stay usable through
their normal endpoints; appending input does not restore them. Archived
Threads have their own view: the **Archived** chip in the thread list control
bar turns the whole list into the archived roster, with the same search, the
same paging, a per-row restore action, and `#/threads?view=archived` as its
address. The conversation header offers Archive and Restore for the Thread
that is open.

The list endpoint filters and paginates on the server. Every provided
parameter must match; omitted parameters match anything:

| Parameter | Behavior |
| --- | --- |
| `status` | Persisted execution status: `idle`, `running`, or `failed`. `running` covers both the Running and Compacting displays. |
| `origin` | Creation origin: `web` or `api`. |
| `q` | Case-insensitive substring of the title or `external_ref`; trimmed; at most 200 characters. |
| `limit` | Page size, 1-100; default 30. |
| `cursor` | `next_cursor` from the previous page; walks the filtered list by keyset (`updated_at DESC, id DESC`). |

The response is `{"items": [...], "next_cursor": "…", "total": n}`: `items`
is the page (at most `limit` entries), `next_cursor` continues the walk and
is `null` on the last page, and `total` counts the whole filtered list.
Invalid `status`/`origin`/`limit`/`cursor` values and over-long `q` values
return HTTP 400.

The web UI drives these parameters through one shared control bar: a search
box (300 ms debounce) plus single-select view chips — All / Web / API /
Running / Failed / Blocked / Archived / Shared with me. Web (the existing
`view=mine` URL) maps to `origin=web` and opens by default; API maps to
`origin=api`, Running to `status=running`, Failed to `status=failed`, Blocked to
`blocked=true`, and Archived to `archived=true`; search combines with the
selected view. Shared with me is the one chip that does not read `/api/threads`
at all: it pages `/api/shared-threads` and renders the same rows with the owner
named on them, so Thread sharing is a category of this list rather than a
separate screen (see [Thread sharing](../guides/thread-sharing.md)). The selection lives
in the page URL (for example `#/threads?view=api&q=room`), so a thread list
link is shareable, a reload keeps the selection, and back/forward step through
filter changes. The default view omits `view`, and `q` stores the raw search
text while the server request still trims it. More pages load automatically
when the list footer scrolls into view, in the archived view too, so the
roster is browsable to its end. An empty result offers a one-click "Show all"
reset to the widest selection; an empty archived roster says so instead and
offers no reset.

The list owns its own data. The component that renders it runs the paged
query, the two-second refresh and the restore action; the shell above it
passes the filter selection and nothing else. Archived Threads are the same
query with one more server parameter, not a second list, so the archived view
inherits the paging, the polling and the cache. Two properties follow,
and both are about how the app feels rather than what it stores. Opening a
Thread never refetches the list and never unmounts it: the conversation column
is keyed by Thread id, so a switch remounts that column alone. And the list
renders from rows it already has while `GET /api/threads/{id}` and the history
window are still in flight, so a slow Thread settles inside its own column
without blanking the layout around it. One polling window counts as fresh
cache, so a list that remounts inside it reuses the rows the poll would have
returned a moment later.

## Report-purpose Threads

Daily reports were removed from Cybion; new Threads are always purpose
`work`. Databases from the feature's lifetime may still contain Threads with
purpose `reports`; those rows are kept untouched, and nothing generates or
maintains them any more.

## Read-only sharing

Owners may authorize existing users to view a live Thread through the separate
[Thread sharing](../guides/thread-sharing.md) endpoints. Ownership, execution, integration
API keys and model tools retain their existing owner-only scope. Shared browser
reads authorize against the owner's grant in the same transaction as the read;
recipient discovery entries do not themselves confer access. Deleting a Thread
also atomically revokes its grants while keeping synchronization tombstones.

## Presets

A Thread may be started from a **preset**: a named settings snapshot stored per
user (`thread_presets`). `POST /api/threads`, `POST /api/threads/start` and the
`create_thread` tool all accept `preset`; an unknown name is a 404 whose message
lists the names the account does have, which is how a model that only learned
preset names from a Manual discovers the real ones.

A preset is a **snapshot, not a reference**. Every setting it holds is pinned
onto the Thread at creation, and the Thread records the name in
`threads.preset_name` for counting and display. Nothing resolves through that
name: editing or deleting a preset never changes a Thread that already exists,
and a later change to the built-in `default` preset never reaches one either.
There is no version history and no back-reference by design — the day a Thread
has to show "this preset changed, sync it?" is the day it becomes a referenced
entity, and that is a different, larger feature.

There is only one preset concept: the built-in `default` preset lives in the
same `thread_presets` table and uses the exact same `ThreadSettings` schema as
every named preset. Creating a Thread with no `preset` simply snapshots `default`.

### What a preset says about itself

Each preset carries a `use_when`: the condition that says when to reach for it,
written the way a Manual's Use When is written — when to look, not what it holds
("when a task needs several Manuals and the strongest reasoning", not "a research
Thread"). `cybion_list_thread_presets` returns it first, so a model can choose
between presets instead of guessing from their names, and then name the one it
picked in `create_thread`'s `preset`. A wrong name still answers with the names
the account does have, as a second line of discovery.

### Renaming

`PUT /api/thread-presets/{name}` takes the current name in the path and an
optional `name` in the body: a different one renames the preset. A rename moves
two things and only two: the row, and the `threads.preset_name` label on the
Threads that recorded the old one — otherwise "used 12 times" would read 0 after
a rename, and a statistic would look like lost history. **No Thread's settings
ever move**: a rename says nothing about how a Thread runs.

The known cost of keeping the name as the key: if a preset is renamed away and a
new preset takes the old name, the new one inherits the old usage count. Fixing
that needs a stable id, which is the reference model this design deliberately
avoids until a Thread has to ask "did my preset change?".
