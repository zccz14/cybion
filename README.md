# Cybion

[English](README.md) · [简体中文](README.zh-CN.md)

**A hosted control surface for AI work that reaches real machines.**

Cybion ([`cybion.ntnl.io`](https://cybion.ntnl.io) · Mainland China: [`cybion.ntnl.top`](https://cybion.ntnl.top)) is an operational AI harness. Model inference, durable history, and context management run in the hosted controller; command execution runs on devices you explicitly enroll. You operate macOS, Linux, and Windows machines — through Bash, Browser Control, and Computer Use — from one web console or one HTTP API, without putting model keys or databases on your machines.

[Quick start (1–3 min)](#quick-start) · [How it works](#how-cybion-works) · [Trust & boundaries](#trust-boundaries-and-footprint) · [Integration API](#integration-api) · [Documentation](#documentation)

```mermaid
flowchart LR
  U["Web Console & API Keys<br/>cybion.ntnl.io / .top"] <--> C["Hosted Controller<br/>Threads · Manuals · Notes · Archive<br/>per-user SQLite"]
  C <--> N["Model Gateway<br/>Norm (norm.ntnl.io)"]
  C <--> D["Enrolled Devices<br/>Cybion Worker / eXe<br/>bash · browser · desktop · view_image"]
```

## How Cybion works

Cybion separates **thinking** (in the cloud), **acting** (on your machines), and **working material** (stored where you can inspect and govern it).

### Core concepts

| Concept | What it is |
| --- | --- |
| **Thread** | An independent, durable task session with its own model settings, append-only history, execution state, and optional child branches. Survives controller restarts. |
| **Device (`Worker` / `eXe`)** | A machine you explicitly enroll. Runs **Cybion Worker** (a 2–3 MB single binary over one outbound connection) or an **[eXe](https://exe.ntnl.io)** client (end-to-end encrypted via `exe trust`). Both execute `bash` and `view_image` (invoke `agent-browser` / `agent-desktop` via `bash` for browser and desktop automation). |
| **Norm** | The single model gateway per account (`norm.ntnl.io/v1`). Paste one Norm consumer key in **Personal settings** and every Thread runs through it — no model keys ever touch your devices. |
| **Ultimate Machine** | A scheduled check command on an owned device. Stays silent while the command exits `0`; when it fails, its dedicated repair Thread is triggered to make it exit `0` again. |

### Context: four kinds, three you control

Instead of hidden "AI memory", every piece of material a Thread works from belongs to exactly one of four named kinds, ordered by lifetime:

| Kind | 中文 | Surface | Lifetime | Stored | You control it |
| --- | --- | --- | --- | --- | --- |
| **Note** | 便签 | `#/notes`, `add_notes` / `cross_out_notes` | Clears to zero | Yes, per Thread | Yes |
| **Manual** | 手册 | `#/manuals`, `write_manual` / `load_manual` | Converges | Yes, versioned tree | Yes |
| **Archive** | 档案 | `#/archive` | Only grows | Yes, append-only | Yes |
| **World** | 世界 | None (sampled via tools) | Unbounded | **No** | **No** |

- **Notes** are short-lived obligations owned by one Thread. While notes remain open, Cybion keeps continuing the Thread until they are crossed out or the Thread blocks for user input. Crossing out stamps completion rather than erasing the record.
- **Manuals** are durable instructions and pointers you maintain in a tree (`title`, `Use When` condition, Markdown body). A Thread loads only what a task cites with `load_manual`; the controller automatically re-delivers the latest copy when edited or after compaction. Lock any Manual in the UI to prevent Threads from modifying it.
- **Archive** is the immutable, append-only protocol log (`history_records`). Long Threads compact into checkpoints before hitting the context window ceiling without deleting source records.
- **World** is everything outside those three (`Universe − Notes − Manuals − Archive`): live servers, local files, web pages. A Thread samples it through tools and stores the returned evidence in the Archive.

Full naming and classification rules live in the [Glossary](docs/concepts/glossary.md).

## Typical workflows

**1. Operate multiple machines from one Thread**
- **Input:** *"Check why disk usage spiked on Linux US and clean old build artifacts without touching live data."*
- **Execution:** The Thread lists enrolled devices (`cybion_list_workers`), loads your `Project Locations` Manual, runs `bash` explicitly targeted at `Linux US`, and reports the evidence.
- **Result:** Every command, stdout/stderr, and target device ID is recorded in the Archive.

**2. Zero-noise self-healing with Ultimate Machines**
- **Setup:** Configure a check command and interval on `#/machines` (or ask a Thread to create one):
  ```sh
  test $(df -Pk / | awk 'NR==2 {print $5}' | tr -d %) -lt 90
  ```
- **Execution:** While the check exits `0`, Cybion stays silent and consumes **zero tokens**. On non-zero exit, the controller appends the command, exit code, output tail, and intent to the machine's dedicated Thread (`终极机器 · <name>`).
- **Result:** The Thread diagnoses and fixes the cause; once its turn finishes, the machine immediately re-checks to verify exit `0`. Offline devices notify once per episode via Linkit. See [Ultimate machines](docs/guides/machines.md).

**3. Drive Cybion from an external service (API + Thread identity)**
- **Setup:** Your ticket or CI system calls `POST /api/threads`, attaches structured background via `POST /api/threads/{id}/context`, and starts work via `POST /api/threads/{id}/inputs`.
- **Execution:** When the Thread needs to call back into your service, it calls `create_thread_token` to mint a 60-second EdDSA JWT proving its own Thread ID (`sub`) and owning user ID (`user_id`), verified against `/.well-known/jwks.json`.
- **Result:** Your service never embeds a long-lived API secret into prompts or chat history. See [Integration API](docs/guides/api.md).

## Trust, boundaries, and footprint

Giving an AI execution access to real machines is a high-stakes decision. Cybion's safety model is explicit boundaries rather than hidden heuristics:

| Question | How Cybion handles it |
| --- | --- |
| **Where do model keys live?** | Only in your isolated per-user SQLite database on the controller (`~/.cybion/users/<uid>.sqlite3`, owner-only permissions). Never sent back to the browser and never placed on a Worker device. |
| **Does a device expose an inbound port?** | No. A Cybion Worker opens one outbound HTTPS/SSE connection; an eXe device communicates through sealed end-to-end encrypted envelopes with trust configured only on the device (`exe trust`). |
| **Is Worker sandboxed?** | **No.** A Worker runs as the OS user you launch it under and executes real commands. Every tool call names the exact `worker_id` and target machine. |
| **What if a device drops mid-command?** | Cybion never guesses success or failure. Unconfirmed timeouts or restarted Workers settle as `execution_outcome: unknown` and instruct the model to inspect and clean up. |
| **How does billing work?** | You pay Norm for model tokens read and written. Cybion does not bill per device, per seat, or for idle Workers; healthy Ultimate Machine checks consume zero tokens. |
| **What happens when I share a Thread or Worker?** | Seeing (read-only Thread sharing), using (Worker grants), and paying (Norm key) are three separate switches. Lending a Worker lets the recipient run *their* Thread with *their* model key on your machine; they cannot read your Threads or re-share the grant. Revocation takes effect immediately (without pretending to undo commands already run). |

### Device footprint

A Cybion Worker is a 2–3 MB single binary with no local database and no model credentials. Measured on macOS 26.5 and Debian 13 (October 2026, idle and executing tasks): **≈10–19 MB resident** (private footprint ~5–7 MB), staying flat under load.

![Memory footprint: empty vs under load — measured Cybion Worker vs public data](docs/images/worker-footprint.png)

<details>
<summary>Measurement notes and public reference numbers</summary>

Public reference points for scale (different machines, versions, and methods — order-of-magnitude comparison only): Codex CLI ~15 MB, OpenCode ~130 MB, Claude Code ~360–750 MB, ChatGPT Desktop 0.5–3.9 GB, Pi 1.0 on Rivet 0.82 MB incremental per live session (223 MB backend RSS baseline). Sources: [HN](https://news.ycombinator.com/item?id=46904791), [aiya.de5.net](https://aiya.de5.net/t/topic/197), [openai/codex#38404](https://github.com/openai/codex/issues/38404), [Rivet](https://rivet.dev/changelog/2026-10-01-introducing-pi-1-0-for-rivet/).

"Resident" is RSS (≈ Activity Monitor "Real Memory"). macOS virtual address space (466 GB) is reserved address space, not memory usage. Child processes spawned by tasks and Chrome launched by Browser Control are counted separately.

</details>

### Design commitments and current limitations

Cybion is governed by eleven explicit commitments — *"The brain is in the cloud, the hands are on your devices"*, *"A device holds nothing that matters"*, *"'I don't know' is a real answer"*, *"The system never pretends it can undo reality"*, *"Lending a hand is not lending a brain"*, and *"Cybion is a base, not a destination"*. Read the full [Soul statements](docs/concepts/soul.md) and [Product boundary](docs/concepts/product-boundary.md).

**Not finished yet:**
- Manuals and Notes are edited in the console or by Thread tools; one-click full Archive export is not packaged yet (records remain readable in full via API).
- Shared Worker jobs do not yet carry a formal deliverable or deadline contract.
- Android and iOS Worker apps are in early development (the iOS app is not yet in the controller download mirror).

## Quick start

Choose the shortest path for what you want to verify first:

### Path A: Try Threads in the browser (1 minute, no device required)

1. **Sign in** at [`cybion.ntnl.io`](https://cybion.ntnl.io) (or [`cybion.ntnl.top`](https://cybion.ntnl.top) from mainland China — same account, reverse-proxied entry).
2. **Connect Norm** — open **Configuration → Personal settings**, paste a consumer key created on [`norm.ntnl.io`](https://norm.ntnl.io) (under Downstream tokens), and save.
3. **Start a Thread** — open **Threads**, send your first message, and optionally add a Manual under `#/manuals` (for example, your project locations).

### Path B: Connect a device (3 minutes)

Once Path A is complete, enroll any macOS, Linux, or Windows machine using either option:

- **Option 1 — Cybion Worker (recommended for most setups):**
  Open **Work → Workers → Connect a device**, download the binary for your platform (served from the controller mirror for networks without GitHub access), and start it:
  ```sh
  ./cybion-worker run --background        # macOS / Linux
  .\cybion-worker.exe run --background    # Windows PowerShell
  ```
  Authorize the 12-character pairing code in Cybion. Configuration writes automatically on the device, and the guide verifies command execution before marking it ready. See [Worker onboarding](docs/guides/worker-onboarding.md).

- **Option 2 — eXe device (end-to-end encrypted, no Worker binary needed):**
  Run `exe trust <your Cybion eXe address>` on the device, then paste the device address from `exe status` into **Workers**. See [eXe devices](docs/guides/exe-devices.md).

Then start a Thread referencing that machine — for example: *"Check what is filling up `/var` on Linux US."* In-app guidance is always available at `/#/help` (see [First-use guidance](docs/guides/onboarding.md)).

## Integration API

Create a per-user API key in **Configuration → API keys**. A key drives the entire console API (Threads, Manuals, Notes, Devices, Ultimate Machines, and sharing) — except managing API keys and Linkit bot setup, which stay browser-session-only.

```sh
export CYBION_API_KEY='cyb_<user-id>_<secret>'

# Create a Thread, attach folded background context, then start a turn
THREAD_ID=$(curl -sS -X POST https://cybion.ntnl.io/api/threads   -H "Authorization: Bearer $CYBION_API_KEY" -H 'Content-Type: application/json'   -d '{"title":"Summarize the release","model":"deepseek-flash"}' | jq -r '.id')

curl -sS -X POST "https://cybion.ntnl.io/api/threads/$THREAD_ID/context"   -H "Authorization: Bearer $CYBION_API_KEY" -H 'Content-Type: application/json'   -d '{"content":"Ticket #12 · checkout times out · reporter CZ"}'

curl -sS -X POST "https://cybion.ntnl.io/api/threads/$THREAD_ID/inputs"   -H "Authorization: Bearer $CYBION_API_KEY" -H 'Content-Type: application/json'   -d '{"input":"Check why checkout hangs after pressing pay."}'
```

When a Thread calls back into your service, it mints a 60-second EdDSA JWT via `create_thread_token` (`sub` = Thread ID, `user_id` = owning user ID), verifiable against `https://cybion.ntnl.io/.well-known/jwks.json`.

See the full endpoint table, presets, attachments, and JWKS verification example in [Integration API](docs/guides/api.md) and [Thread identity](docs/reference/thread-identity.md).

### Black-box Voice Assistant API

Third-party apps can embed full-duplex Cybion voice dialogue in two steps without touching STT, TTS, decision models, or backchannel fillers (all encapsulated server-side):

1. Create a Thread via `POST /api/threads` (e.g. `{"preset": "voice"}`) with a browser JWT or API key.
2. Talk continuously on that Thread:
   - `GET /api/threads/{id}/voice/events?language=zh` — SSE stream delivering ordered `speech` frames (`text` + `audio_base64` + `media_type`, seamlessly including any opening/working fillers and streamed answer sentences), `state` (`thinking` / `working` / `speaking` / `idle`), and `done`.
   - `POST /api/threads/{id}/voice/utterance` — multipart `audio` (or `text`) upload; runs STT + parallel filler decision + inference dispatch inside Cybion.
   - `POST /api/threads/{id}/voice/interrupt` — immediately cancels in-flight inference and pending speech synthesis.

For React apps, `@zccz14/cybion-components` exports `<CybionVoiceAssistant />` and `useCybionVoice()` for drop-in integration in 3 lines of JSX.

## Documentation

Full index: [docs/README.md](docs/README.md)

| Layer | Purpose | Key docs |
| --- | --- | --- |
| **Guides** | Step-by-step setup and operations | [First-use guidance](docs/guides/onboarding.md) · [Worker onboarding](docs/guides/worker-onboarding.md) · [eXe devices](docs/guides/exe-devices.md) · [Ultimate machines](docs/guides/machines.md) · [Integration API](docs/guides/api.md) · [Thread sharing](docs/guides/thread-sharing.md) · [Worker sharing](docs/guides/worker-sharing.md) |
| **Concepts** | Mental model, commitments, and boundaries | [Soul statements](docs/concepts/soul.md) · [Glossary](docs/concepts/glossary.md) · [Hosted service overview](docs/concepts/introduction.md) · [Product boundary](docs/concepts/product-boundary.md) |
| **Reference** | Replay, storage, status, accounting, and parity specs | [Threads](docs/reference/threads.md) · [Context replay](docs/reference/context.md) · [Compaction](docs/reference/context_compacting.md) · [Notes](docs/reference/notes.md) · [History](docs/reference/history.md) · [Recovery](docs/reference/thread-recovery.md) · [Usage statistics](docs/reference/usage-statistics.md) · [Thread identity](docs/reference/thread-identity.md) |
| **Design & Product** | UI design system and product positioning | [PRODUCT.md](PRODUCT.md) · [DESIGN.md](DESIGN.md) |

## Viewer clients

The web console at `cybion.ntnl.io` / `cybion.ntnl.top` runs directly in modern browsers. For platforms that need a native window or lack `Ed25519` in `crypto.subtle`, [`clients/`](clients/) packages minimal native viewer shells ([`clients/android/`](clients/android/) and [`clients/macos/`](clients/macos/)) with a shared [Ed25519 shim](clients/shell/ed25519-polyfill.js). Viewer shells hold no model, Worker, or credentials. See [clients/README.md](clients/README.md).

## Development and release

This repository contains the hosted controller (Rust) and the web console (React); the release binary embeds `web/dist` and targets Linux `x86_64`.

```sh
pnpm --dir web install --frozen-lockfile
pnpm --dir web run check
pnpm --dir web run build
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

- Production state lives under `/root/.cybion/users/`; binary media lives in content-addressed storage under `~/.cybion/objects/` (see [Object store](docs/reference/objects.md)).
- CI runs frontend checks, Playwright e2e, parity checks, smoke tests, and Rust checks — see [`.github/workflows/ci.yml`](.github/workflows/ci.yml).
- Pushing a `v*` tag builds the release binary and deploys via AWS Systems Manager (`AWS_DEPLOY_ROLE_ARN`, `AWS_REGION`, `EC2_INSTANCE_ID`). Releases: [GitHub Releases](https://github.com/zccz14/cybion/releases).
- Related repositories: [`cybion-worker`](https://github.com/zccz14/cybion-worker) (desktop/headless Worker), [`cybion-worker-for-android`](https://github.com/zccz14/cybion-worker-for-android), [`cybion-worker-for-ios`](https://github.com/zccz14/cybion-worker-for-ios).
