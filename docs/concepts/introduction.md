# Cybion hosted service

Cybion is a hosted inference and execution service for users who want a
browser-managed thread, an integration API, and a personal-device Worker.

Users authenticate with Auth Mini using one access token whose audiences are
`cybion.ntnl.io`, `linkit.ntnl.io`, `openai.ntnl.io`, `ctx.ntnl.io`, and `normai.ntnl.io`, plus the hostname of
the web entry being used (so reverse-proxied domains such as `cybion.ntnl.top`
work). Each service verifies only its own audience. Every account runs on one
endpoint: the **Norm** gateway (`norm.ntnl.io/v1`), reached with a consumer key
the user pastes into Personal settings. That row is the whole configuration —
Cybion sends each model request to `{base_url}/responses` and reads the model
catalog from `{base_url}/models` — and the key stays in the user's SQLite
database and is never returned to the browser. Stopping is deleting the row:
the account then has no endpoint, and Threads say so until a key is pasted
again. Upgrading an older database converts its single legacy configuration
(explicit key or consumer credential) into that row. Completion
and failure notifications use a user-owned Linkit Bot and that same subject's
private conversation; the connection is ensured automatically on workspace
load and a switch in Configuration controls delivery. Notification delivery is
independent of model inference.

The service is deployed at `cybion.ntnl.io` in Tokyo. Its deployment artifact is
a single Linux x86_64 Rust binary with the React web application embedded.
