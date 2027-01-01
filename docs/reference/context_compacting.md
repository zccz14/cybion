# Context compaction

> **Reference specification** — implementation and protocol details for maintainers and integrators. For getting started, see [docs/README.md](../README.md).

Compaction receives the exact protocol records returned by the normal
`[idx_head, idx_tail]` compiler. Raw records are never deleted or rewritten.
Compaction goes out with the Thread's own request surface — the same tools, the
same reasoning configuration, the same service tier — because tool definitions
sit at the front of the provider's cached prefix: drop them and the replayed
history is a full-price miss that also writes a cache entry nothing will read.
The controller knows the Thread is compacting, so it never dispatches a tool
call: a response that answers with one instead of a checkpoint is asked once
more and then fails loudly. The supplied records are evidence, not
instructions. The model must return one complete Markdown
checkpoint beginning with `# Durable working context`.

The checkpoint keeps the following sections in order:

1. concepts and terminology;
2. authoritative resources and exact locations;
3. a causally relevant chronicle;
4. active decisions and constraints;
5. the current objective and next step;
6. unfinished work and evidence routes.

A checkpoint carries no Manual content: no body, no bullet, no quoted excerpt,
and no restatement of a Manual's detail. Loading is Thread state rather than
message state (`thread_manual_loads` below), so the controller re-delivers a
loaded Manual's current copy after every checkpoint without a tool call, and a
Manual the Thread does not hold is reopened with `load_manual` at the moment it
is needed. Asking the model which Manuals stay worth reopening would decide
something the binding table already decides, and a pre-committed list has no
reader: the prompt therefore states the rule positively and tells consolidation
to drop Manual content an earlier checkpoint still carries.

Calendar times are copied only when they are explicit in the source metadata;
record-order references are used for relative chronology.

## Trigger

Every thread replays its compiled context through a context budget before an
inference request is derived. The budget comes directly from the thread's
`context_budget_tokens` (snapshotted from its starting preset at creation);
`0` disables proactive compaction, and the built-in `default` preset value is
200,000 tokens. The controller estimates the next request's input size from the
latest measured inference input plus appended record bytes, or from the whole
compiled range when a checkpoint was created after that anchor. When the
estimate exceeds the budget, the context is compacted into a checkpoint before
inference; the effort is bounded, and the reactive overflow path remains the safety net.

Each `agent` request also compacts reactively: when the upstream reports a
context-window error, the controller compacts and retries.

## Thread-requested compaction

A Thread that is running out of room can ask for its own checkpoint with
`compact_context`. The call is answered like any other Controller tool, and then
the loop compacts the range it just compiled and derives the next request of the
same turn from the checkpoint. Nothing waits for the user. The behaviour this
replaces is the one the budget line used to suggest — finish tidily and stop —
because a Thread that has to end a turn to buy room spends that last request on
the smallest piece of work that makes stopping look reasonable.

The tool takes no arguments. The checkpoint is written by the compaction pass
under the contract `validate_checkpoint_text` enforces, so a summary supplied by
the caller would be a second writer of the same artifact. That is also why the
answered call rides the source range and not the tail: a call the checkpoint
summarized must never replay without its answer. A restart between the call and
the checkpoint is covered by `settle_tools`, which answers the call and reports
that the checkpoint is still owed.

Compaction stays bounded the way the automatic path is: every request costs an
inference, so the tool asks for a context that is actually short rather than
merely untidy, and the proactive check still fires on its own when an estimate
crosses the budget before any inference.

## Reduction algorithm

The working state is an optional compacted prefix followed by a contiguous raw
suffix:

```text
[summary prefix] + [raw record suffix]
```

The controller first submits the complete state. On a context-window error it
compacts the left half, promotes that result to the temporary prefix, removes
the compacted records from the raw suffix, and retries the complete state. If a single raw record is still too large,
its serialized JSON is split into ordered fragments carrying its record index, kind, ordinal,
count, and digest; fragment width is reduced until the upstream window accepts
the request. Any other error stops the process immediately.

## Summary request

The compaction instruction is delivered as the final user message after the
replayed conversation, so the summarization call shares the conversation's
prefix cache and only the trailing instruction is new. That holds only while the
request surface stays identical; changing it is changing the cache key.

Only the final validated Markdown is appended as a `checkpoint` record. The
source records and every ordinary Responses output remain available through
the history API, the built-in `read_history_record` tool, and their original
record indices.

## Language

The instruction prose follows the user's Linkit language preference
(`profiles.lang`, a comma-separated priority list such as `zh-CN,en-US`). The
first tag decides, `zh*` selects Chinese, and an empty or unrecognized tag keeps
English. The controller captures the preference when it checks the Linkit
channel and stores it beside the integration credentials, so compaction itself
stays a local row lookup and never calls Linkit. Section headings stay English
in every language: `validate_checkpoint_text` enforces them, consolidation of a
prior checkpoint keys on them, and the transcript renders them as written.

## Manual compaction

Manual compaction uses this same compiler, reduction algorithm, and checkpoint
validation. It does not execute tools or continue the task afterward. The
checkpoint is committed only if both the source tail and the request boundary
are still current. Stopping compaction or submitting a newer request prevents
an obsolete checkpoint from replacing the active context.
