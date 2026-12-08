# Worker onboarding

## User flow

**Connect a device → install/start → explicitly authorize → verify execution.**
The guide distinguishes this computer from a remote target, requires an explicit
platform choice, serves a recommended release manifest, and supplies downloads,
checksum-verified commands, recovery instructions and a manual-config escape hatch.

Device-initiated setup opens `#/workers?code=…`. Auth Mini's callback preserves
only the validated, non-secret code. A signed-in user reviews self-reported device
metadata, matches the code on the target and explicitly confirms scope before
approval. Refreshes restore server-side state from the code URL. The first task
is prefilled with the exact Worker ID and still requires the user's Send action.

## Protocol and security boundaries

- `POST /worker/v1/pairings`: device-generated secret, credential **hash**, hostname,
  platform and version. Returns a random request ID, 48-bit human code and expiry.
- `GET /worker/v1/pairings/{id}`: requires the separate high-entropy device secret
  as a Bearer header. Returns status and, after approval, account/machine IDs.
  The device already owns its long-lived token; it is never delivered through
  a browser, URL, command, or server plaintext store.
- `/api/worker-pairings/{code}`: authenticated GET review, POST explicit approval,
  DELETE reject. Ownership is permanently reserved before provisioning a tenant
  record; retries can only resume for the same owner. Approval is idempotent and
  never recreates a deleted, already-approved Worker. Metadata polling is
  intentionally replayable until expiry to recover lost network responses.
- `POST …/calls/{call_id}/received` and `…/checks/{id}/received`: per-delivery
  receipts. A 0.2.1+ Worker posts one receipt for every received tool call,
  duplicated deliveries included, and retries it like a result upload. Receipts
  are idempotent; a call receipt must match the boot ID the call was delivered
  to. A same-process reconnect replays only calls without a receipt, so
  acknowledged calls are not re-sent. An accepted result also records the receipt.
- Codes expire after 10 minutes. Approval gives a fresh 10-minute claim window.
  Expired sessions are removed 24 hours after expiry. Request creation is capped
  globally at 120/min; polling at 6000/min and once per 2 seconds per request;
  authenticated lookups at 60/min/account and approvals/rejections at 30/min/account.
  Admission caps are global, not spoofable forwarded-IP limits. This bounds abuse,
  but global saturation can temporarily deny pairing; the UI/CLI expose retries.
- `pairings.sqlite3` contains hashes and state in the private controller data
  directory. Tenant Worker records remain in the owning user's database. All
  normal Worker routes use existing per-worker credential authentication.

Provisioning crosses two SQLite databases. The durable `approving` reservation
is committed first, followed by idempotent tenant insertion and final approval.
A transient failure resumes under the same owner; it never switches accounts.
This single-controller deployment serializes approval with revocation. Removal
cancels the durable pairing reservation before deleting the tenant record, so
neither an in-flight retry nor recovery after a restart can resurrect the device.
An abandoned, partially provisioned request may leave a never-connected record,
which is visible and removable. There is no claim of cross-database atomicity.

## Readiness

- Never connected is displayed separately from offline.
- Heartbeat online does not mean executable.
- An authenticated `POST /api/workers/{id}/check` queues a fixed `diagnostics`
  operation through the real SSE event channel. Its result is posted to
  `/worker/v1/users/{user}/workers/{worker}/checks/{id}/result` using the Worker
  credential. These checks never create a model thread or incur inference.
- Checks expire after 30 seconds; duplicate requests within that window reuse the
  same check. Results are bound to the delivered check and exact Worker ID.
- Shell is ready only after the fixed command succeeds. Browser detection and
  desktop permission guidance are explicitly unverified. A headless Linux host
  can be ready for shell work without desktop capability. No automatic desktop
  input or screen capture occurs during diagnosis.
- Checking old Workers returns an explicit v0.1.4 upgrade requirement. Existing
  execution remains unchanged. Stop pre-v0.1.4 processes before starting the new
  binary: old releases do not participate in the per-config process lock. Deleted Workers' open event streams terminate.

## Download mirror and remote upgrades

The Controller also serves the downloads themselves: `GET
/worker-release/{version}/{asset}` streams the official archive or checksum
file for the five published CLI platforms and the Android app, so devices on
networks that cannot reach GitHub can still install and upgrade. The guide's
download button and install commands use this origin, and Worker 0.2.4+ prefers
it for remote upgrades with a direct GitHub fallback. Android builds are
published by `zccz14/cybion-worker-for-android` as
`cybion-worker-android-aarch64.apk` (plus its `.sha256` checksum) and mirrored
from that repository; `worker-release.json` carries the Android release under
`android`, and remote upgrades target it for devices whose pairing platform
starts with `android`. The platform selector offers that app as
`Android · arm64 (APK)`: its download button and release-notes link point at the
Android release line (`/worker-release/{android version}/cybion-worker-android-aarch64.apk`),
and the shell install commands are withheld because an APK is installed on the
device itself. Selector options therefore come from the manifest (CLI platforms
plus the optional Android entry), not from a hardcoded list. The release gate verifies the GitHub-published assets of
every mirrored platform, and the public smoke downloads one CLI asset and the
APK through the production mirror and checks both SHA-256 checksums.

Background mode keeps the Worker running in the current OS session; it does not install a reboot-persistent system service. The manual-pairing configuration (`worker.toml`) remains available under **Advanced** for scripted or restricted setups.
