# Integration API

Cybion exposes an HTTP API so external services, bots, and workflows can create
Threads, inject background context, drive turns, and read full execution history
without using the web console.

## Base URLs

Both hosted entries serve the same API and share the same accounts:

- Global: `https://cybion.ntnl.io`
- Mainland China (reverse-proxied entry): `https://cybion.ntnl.top`

## Authentication and security boundary

Create an API key in the web console under **Configuration → API keys**. Each
key is scoped to one Auth Mini account (`cyb_<user-id>_<secret>`) and is shown
only once. Send it as a Bearer token:

```sh
Authorization: Bearer $CYBION_API_KEY
```

**Scope boundary:** an API key authenticates the entire console API — Threads,
Manuals, Notes, Devices (Workers and eXe), Ultimate Machines, presets, sharing,
and audit logs. Treat it like a password for the whole account.

**Session-only exceptions (API keys are rejected):**

- Managing API keys (`/api/api-keys` list, create, delete) requires a live
  browser session, so a leaked key cannot mint new keys or interfere with its
  own revocation.
- Linkit bot setup (`/api/integrations/linkit` provisioning that delegates Auth
  Mini identity) requires a browser session.

## Recommended integration pattern: create → context → inputs

For services that attach structured ticket, issue, or job background before the
first user message, create an empty Thread, append integration context as a
folded developer message (which starts no turn), then submit the first input:

```sh
export CYBION_BASE="https://cybion.ntnl.io"
export CYBION_API_KEY="cyb_<user-id>_<secret>"

# 1. Create an empty Thread tied to your own external_ref
THREAD_ID=$(curl -sS -X POST "$CYBION_BASE/api/threads"   -H "Authorization: Bearer $CYBION_API_KEY"   -H "Content-Type: application/json"   -d '{
    "title": "Ticket #12: checkout timeout",
    "external_ref": "ticket:12",
    "model": "deepseek-flash"
  }' | jq -r '.id')

# 2. Append background context (stored as a folded developer message; starts no turn)
curl -sS -X POST "$CYBION_BASE/api/threads/$THREAD_ID/context"   -H "Authorization: Bearer $CYBION_API_KEY"   -H "Content-Type: application/json"   -d '{"content": "Ticket #12 · checkout times out · service: payments-api"}'

# 3. Send input and start inference
curl -sS -X POST "$CYBION_BASE/api/threads/$THREAD_ID/inputs"   -H "Authorization: Bearer $CYBION_API_KEY"   -H "Content-Type: application/json"   -d '{"input": "Check the payments-api logs on Linux US and report the root cause."}'
```

Then poll `GET /api/threads/{id}` for status and `GET /api/threads/{id}/history`
for durable records in index order.

## Core endpoints

### Threads

| Method | Path | Purpose |
| --- | --- | --- |
| `GET` | `/api/threads` | List and filter Threads (`status`, `origin`, `q`, `archived`, `limit`, `cursor`). |
| `POST` | `/api/threads` | Create an empty Thread (`title`, `external_ref`, `model`, `reasoning_effort`, `service_tier_fast`, `initial_manual_ids`, `context_budget_tokens`, `max_loaded_manuals`, `image_generation_model`, `audio_transcription_model`, `search_model`, `minimal_mode`, `budget_usd_nanos`). |
| `POST` | `/api/threads/start` | Create a Thread and submit its first input in one request (supports `preset`). |
| `GET` | `/api/threads/{id}` | Read Thread metadata, status, and current request state. |
| `PATCH` | `/api/threads/{id}` | Update Thread settings, title, or archive state. |
| `DELETE` | `/api/threads/{id}` | Delete a Thread, its history, and its Notes. |
| `GET` | `/api/threads/{id}/history` | Read all durable `history_records` in index order. |
| `GET` | `/api/threads/{id}/history/window` | Read a paginated window of history records. |
| `GET` | `/api/threads/{id}/response` | Read the live streaming preview for an active turn. |
| `POST` | `/api/threads/{id}/context` | Append integration background (`{"content": "..."}`, 1–100,000 chars); starts no turn. |
| `POST` | `/api/threads/{id}/inputs` | Append input (`input`, optional `images` / `audios` data URLs) and start inference. |
| `POST` | `/api/threads/{id}/cancel` | Cancel the in-flight turn. |
| `POST` | `/api/threads/{id}/continue` | Resume a stopped or blocked Thread. |
| `POST` | `/api/threads/{id}/compact` | Trigger manual context compaction into a checkpoint. |
| `GET` | `/api/threads/{id}/branches` | Inspect child Threads created under this Thread. |

### Manuals, Notes, Devices, and Ultimate Machines

| Area | Endpoints | Reference |
| --- | --- | --- |
| Manuals | `GET/POST /api/manuals`, `GET/PATCH/DELETE /api/manuals/{id}`, `POST /api/manuals/{id}/move`, `POST /api/manuals/{id}/restore`, `GET /api/manual-summaries` | [Context replay](../reference/context.md) |
| Notes | `GET /api/notes`, `POST /api/notes/{id}/done`, `DELETE /api/notes/{id}` | [Sticky notes](../reference/notes.md) |
| Devices | `GET /api/workers`, `GET/PATCH/DELETE /api/workers/{id}`, `POST /api/workers/{id}/check`, `POST /api/workers/{id}/upgrade`, `GET /api/exe`, `POST /api/exe/devices` | [Worker onboarding](worker-onboarding.md) · [eXe devices](exe-devices.md) |
| Ultimate Machines | `GET/POST /api/machines`, `GET/PATCH/DELETE /api/machines/{id}`, `POST /api/machines/{id}/run` | [Ultimate machines](machines.md) |
| Thread Presets | `GET /api/thread-presets`, `PUT/DELETE /api/thread-presets/{name}` | [Thread model](../reference/threads.md#presets) |
| Archive & Audit | `GET /api/history`, `GET /api/history/{id}`, `GET /api/insights`, `GET /api/reasoning-audits`, `GET /api/worker-calls` | [History table](../reference/history.md) · [Usage statistics](../reference/usage-statistics.md) |

### Initial Manuals and attachments

- `initial_manual_ids` on `POST /api/threads` binds those Manuals before the
  first input compiles. Omit it to snapshot the chosen preset (or the built-in
  `default` preset from **Thread presets**). See [Initial Manuals](../reference/context.md#initial-manuals).
- `POST /api/threads/{id}/inputs` accepts `images` (up to 4 png/jpeg/webp/gif
  base64 data URLs, each up to 4 MiB) and `audios` (audio data URLs when a
  speech-to-text model is configured). See [Attachments](../reference/attachments.md)
  and [Audio input](../reference/audio-input.md).

## Proving Thread identity back to your service

When an API-created Thread needs to call back into your service, do not place a
long-lived secret in the prompt or conversation history. Instead, let the Thread
call `create_thread_token`, which mints a 60-second EdDSA JWT whose `sub` is the
calling Thread's ID and `user_id` is the owning user's ID.

Your service verifies the token against Cybion's public JWKS at
`https://cybion.ntnl.io/.well-known/jwks.json`:

```ts
import { createRemoteJWKSet, jwtVerify } from 'jose';

const jwks = createRemoteJWKSet(
  new URL('https://cybion.ntnl.io/.well-known/jwks.json'),
);

const { payload } = await jwtVerify(token, jwks, {
  issuer: 'https://cybion.ntnl.io',
  algorithms: ['EdDSA'],
});

// Authorize using payload.sub (Thread ID) and payload.user_id (owning user ID)
```

The token asserts **which Thread is calling and which user owns it**, and carries no capability (`aud` is
omitted). Your verifier decides what that Thread ID is allowed to access. See
[Thread identity](../reference/thread-identity.md) for key rotation and verifier
requirements.
