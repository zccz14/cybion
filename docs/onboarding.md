# First-use guidance

Cybion's onboarding teaches three separate concepts:

- A **conversation (Thread)** keeps the messages and execution history for one task.
- A **Manual** is a lightweight reference: the source's purpose, location and
  reading instructions. Original files, books and project folders stay on Worker
  devices or network services. The model discovers references and
  accesses sources as the task requires; registration does not preload everything
  into every conversation.
- A **Worker** connects a particular device for file access and execution. It is
  optional for normal conversation, which still requires a working model service.
  Existing pairing consent and execution-permission disclosures remain in place.

The Manual editor still stores the existing `name`, `description`, `content` and
`parent_id` fields. This change guides users to store references rather than a
copy of the original material. It does not migrate existing content, add file
uploads, index source files or change the model's tool protocol. Material read
for a task may appear in its conversation history; the help explicitly distinguishes
that from hosting the original library.

## Entry and recovery

`/#/help` is a normal, bilingual route available without a successful model
connection. Contextual, keyboard-operable help dialogs use the same copy as that
page. No forced tour, onboarding-complete flag or sample records are created.

On narrow screens the default view is still a conversation list. A confirmed
empty workspace opens the existing composer instead. The check runs on that
screen only, from an unsearched Web/All entry view, and costs the Thread List
nothing: an unfiltered `GET /api/threads?limit=1` asks for the active total, and
only when that is zero does a second `GET /api/threads?archived=true&limit=1`
check for archived Threads. API-only workspaces, search/status filters, archived
conversations and unknown totals must not be mistaken for first use. Both
answers are cached, and the composer waits for them rather than appearing and
being withdrawn while a request is in flight. Counts only select a view; no data
or permissions are changed by this decision.

Examples fill an empty draft. Manual examples fill an editable form and require
an explicit save. “Use in a conversation” uses the saved reference ID/name and
the existing empty-only draft seeding mechanism. An existing draft is never
overwritten. None of these actions automatically sends a message or runs a tool.

Model initialization reads the account's endpoint: the Norm card's own status
query. An account that has not pasted a key sees a notice naming that fix and
linking to Personal settings, while the composer stays usable — catalog
discovery, Worker pairing and optional integrations are never a prerequisite for
a configured model. A rejected first-message submission retains the draft and
exposes recovery actions. Having an endpoint is not a claim that the gateway has
sufficient quota or that an inference request has already succeeded.

## Verification

Unit tests cover empty-workspace eligibility, unfiltered count wiring, complete
Chinese/English copy, reference examples, saved-reference handoff and recovery.
The onboarding Playwright suite loads the actual application entry point, verifies
a test-only signed Auth Mini token against an intercepted JWKS, and intercepts all
remote services. It covers first use, returning/filtered/unknown states, source
references, unchanged drafts, explicit sending, model failure,
light/dark palettes and narrow screens. No real account, provider charge or device
authorization is created by those tests.

New production branches are limited to confirmed first use, an empty draft,
context examples/saved references and model initialization errors. These reflect
user-visible states, not compatibility paths. There are no new dependencies,
backend endpoints or database migrations.
