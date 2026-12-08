# Cybion Documentation

Documentation is organized by reader intent and depth:

- **Guides (`guides/`)** — task-focused instructions for starting a Thread, connecting devices, setting up Ultimate Machines, sharing, and calling the Integration API.
- **Concepts (`concepts/`)** — product model, principles, terminology, and trust/storage boundaries.
- **Reference (`reference/`)** — internal replay, storage, status, accounting, and protocol specifications.
- **Archive (`archive/`)** — completed migration and parity records kept for audit history.

## Start here by goal

| If you want to… | Read |
| --- | --- |
| Start your first Thread or pair a device | [First-use guidance](guides/onboarding.md) · [Worker onboarding](guides/worker-onboarding.md) · [eXe devices](guides/exe-devices.md) |
| Evaluate security, ownership, and system boundaries | [Soul statements](concepts/soul.md) · [Product boundary](concepts/product-boundary.md) · [Hosted service overview](concepts/introduction.md) |
| Understand Context (Manual / Note / Archive / World) | [Glossary](concepts/glossary.md) · [Thread context replay](reference/context.md) · [Sticky notes](reference/notes.md) |
| Run automated self-checks and self-repair | [Ultimate machines](guides/machines.md) |
| Drive Cybion from another service | [Integration API](guides/api.md) · [Thread identity](reference/thread-identity.md) |
| Share Threads or Workers with other users | [Thread sharing](guides/thread-sharing.md) · [Worker sharing](guides/worker-sharing.md) |

## Guides (`guides/`)

- [First-use guidance](guides/onboarding.md) — workspace entry, Norm endpoint setup, and reference Manuals.
- [Worker onboarding](guides/worker-onboarding.md) — installing, pairing, diagnosing, and upgrading a Cybion Worker.
- [eXe devices](guides/exe-devices.md) — connecting end-to-end encrypted eXe clients alongside Workers.
- [Ultimate machines](guides/machines.md) — scheduled check commands and automatic repair Threads.
- [Integration API](guides/api.md) — API keys, Thread lifecycle endpoints, context injection, and Thread identity verification.
- [Thread sharing](guides/thread-sharing.md) — read-only conversation sharing and revocation.
- [Worker sharing](guides/worker-sharing.md) — lending device execution without sharing credentials or Threads.

## Concepts (`concepts/`)

- [Soul statements](concepts/soul.md) — the eleven commitments that define Cybion's boundaries, plus current limitations.
- [Glossary](concepts/glossary.md) — Context and its four kinds (Manual, Note, Archive, World) and naming rules.
- [Hosted service overview](concepts/introduction.md) — Auth Mini, Norm gateway, Linkit notifications, and deployment topology.
- [Product boundary](concepts/product-boundary.md) — detailed storage, execution, retry, and account boundaries.

## Reference (`reference/`)

- **Threads & replay:** [Thread model](reference/threads.md) · [Context replay](reference/context.md) · [Context compaction](reference/context_compacting.md) · [Sticky notes](reference/notes.md) · [History table](reference/history.md) · [Thread status](reference/thread-status.md) · [Thread recovery](reference/thread-recovery.md) · [Thread usage & drafts](reference/thread-usage-and-drafts.md) · [Thread identity](reference/thread-identity.md)
- **Media & rendering:** [Object store](reference/objects.md) · [Attachments](reference/attachments.md) · [Audio input](reference/audio-input.md) · [Math rendering](reference/math.md)
- **Operations & parity:** [Usage statistics](reference/usage-statistics.md) · [Administrator users](reference/admin-users.md) · [Interface performance](reference/route-performance.md) · [Responses/Codex parity](reference/responses-codex-parity.md) · [Stable time anchors](reference/design-tricks/05-time-awareness.md)

## Archive (`archive/`)

- [Renaming Context → Manual](archive/rename-context-to-manual.md)
- [Thread View extraction parity](archive/thread-view-extraction-parity.md)
