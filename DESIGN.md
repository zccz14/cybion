# Design

## Visual direction

Cybion is a focused operational workspace. Surface depth, typography, spacing,
and explicit execution status establish hierarchy.

Light mode uses cool near-white surfaces and a deep indigo action color. Dark
mode uses neutral near-black and charcoal surfaces, near-white primary actions,
and restrained semantic status colors. The two themes share layout and behavior.

## Color tokens

`web/src/styles.css` is the implementation source for the semantic tokens below.
Keep the existing light palette when changing dark mode. In dark mode, base
surfaces, borders, text, selection, and focus colors are achromatic (R = G = B).

### Light palette

| Token | Value |
| --- | --- |
| `background` | `oklch(0.975 0.006 265)` |
| `card`, `popover` | `oklch(1 0 0)` |
| `foreground` | `oklch(0.23 0.026 265)` |
| `muted-foreground` | `oklch(0.47 0.026 265)` |
| `primary` | `oklch(0.43 0.17 274)` |
| `primary-foreground` | `oklch(0.99 0.002 265)` |
| `border`, `input` | `oklch(0.88 0.014 265)` |
| `destructive` | `oklch(0.577 0.245 27.325)` |

### Dark palette

| Token | Value | Use |
| --- | --- | --- |
| `background` | `#121212` | Main working surface |
| `sidebar` | `#161616` | Navigation surface |
| `card` | `#1C1C1C` | Cards and reasoning panels |
| `popover` | `#242424` | Floating menus and selection lists |
| `secondary`, `muted` | `#262626` | Secondary surfaces and controls |
| `accent`, `sidebar-accent` | `#303030` | Hover and selected surfaces |
| `border`, `sidebar-border` | `#383838` | Dividers and panel boundaries |
| `input` | `#454545` | Input boundaries and translucent input fills |
| `foreground` | `#F2F2F2` | Main text and icons |
| `muted-foreground` | `#A3A3A3` | Secondary text and metadata |
| `primary`, `sidebar-primary` | `#E5E5E5` | Primary actions |
| `primary-foreground`, `sidebar-primary-foreground` | `#171717` | Text and icons on primary actions |
| `ring`, `sidebar-ring` | `#D4D4D4` | Keyboard focus; also remains visible at 50% opacity |
| `user-message` | `#262626` | User message surface, independent of action color |
| `user-message-foreground` | `#F2F2F2` | User message text |
| `destructive` | `oklch(0.704 0.191 22.216)` | Destructive actions and errors |

Card, popover, secondary, accent, and sidebar foregrounds inherit `foreground`.
Sidebar action, border, and focus tokens alias their corresponding main tokens.
Surface levels remain distinct through neutral luminance steps.

## Conversation surfaces

User messages use the dedicated `user-message` tokens: in light mode these alias
`primary` / `primary-foreground`; in dark mode they alias `muted` / `foreground`.
Near-white primary buttons therefore remain compact action signals while long
user messages remain dark gray, and one footer row below each user message
bubble carries the shared copy control and the record id with its timestamp.
Cybion replies render as plain Markdown directly on the working surface; replies
carry no avatar, name, or bubble, and their copy control and timestamp follow the
content the same way. A checkpoint is the one record that announces itself: a
dashed card on the muted surface carries a database icon, its label, the
`内部记录` / `Internal` badge, its timestamp, and one line of the checkpoint's own
prose, so a compression point stays legible in the transcript without opening
it; its Markdown body and raw payload stay folded behind that summary.
Reasoning panels use the card surface in dark mode, and reasoning-panel
boundaries use the neutral border.

Dark Markdown uses the neutral typography palette for body text, headings,
quotes, links, tables, and code. Light Markdown keeps its existing palette.

## Typography, interaction, and accessibility

Use Geist Variable/system sans-serif, 12–28px type steps, compact controls, and
rounded panels. Motion is limited to 180ms state transitions and the
active-execution loader; both are removed for reduced-motion users.

Keep text contrast at least 4.5:1 on its rendered surface. Check secondary text
on selected/hovered rows as well as default rows. Primary action text and keyboard
focus must remain visible. Native controls and scrollbars use the active theme's
`color-scheme`. Keyboard, mobile, and reduced-motion behavior remain available.

Dialogs never outgrow the viewport: the shared `DialogContent` caps its height at
`calc(100svh - 2rem)` and scrolls its own content. Long forms therefore stay
readable on short windows and phones, the page behind keeps its scroll position,
and a dialog never needs its own height or scroll overrides.

## Themes and language

The UI follows the OS light/dark preference on first load, then retains the
operator's explicit choice. Theme switching changes the existing root `.dark`
class and its CSS tokens. English and Simplified Chinese are first-class UI
languages and use the same compact product layout.

## Layout

Desktop uses a narrow persistent navigation rail, a contextual top bar, and a
single dense primary work area. On smaller screens navigation collapses before
conversation controls do. Machine identity is always visible near the action.

### Navigation and configuration ownership

- **Work** contains Threads, Workers, and Ultimate Machines. Device management
  and scheduled machine checks belong to the user's work, alongside
  conversations.
- **Context** contains the three stored kinds of context, ordered by lifetime:
  Notes (`#/notes`, cleared to zero), the Manual (`#/manuals`, the knowledge tree
  read on demand), and the Archive (`#/archive`, the append-only record).
- **Audit** contains usage statistics, reasoning requests, and Worker calls. Usage statistics combines token accounting, request
  outcomes, Worker call duration and traffic; see
  [usage statistics](docs/reference/usage-statistics.md).
- **Administration**, visible only to administrators, contains Users, System
  resources, and **System configuration** (`#/admin/configuration`). Users
  reports every running Thread by the party that owes its next step — kernel,
  inference or device — see [administrator users](docs/reference/admin-users.md).
- **Configuration** contains **Personal settings** (`#/configuration`), API keys,
  and Tools. Personal settings contains new-thread defaults, the Norm card
  (the account's only endpoint: one pasted consumer key, and stopping is the
  whole undo), notification integrations, and their API/Worker shortcuts. This
  scope is the same for administrators and ordinary users.

System configuration owns the global experimental request switches (`thread-id`,
`session-id`). The page explains that these affect all users' upstream requests.
It checks the current session's administrator identity before mounting or fetching
the editors; loading, failed access checks, and non-administrator access are
distinct states. The backend continues to enforce administrator authorization on
every global setting write.

## Thread execution status

Use the shared [Thread status vocabulary](docs/reference/thread-status.md): amber segmented
loader for running, amber inward arrows for compaction, green check for completed,
red warning triangle for failed, muted square for stopped, and muted dashed message
square for ready. Every list row shows a status label. Selection is neutral and
separate from execution status.

Dark status colors stay amber `#FCD34D`, green `#6EE7B7`, and red `#FCA5A5`.
Color remains supplementary to the icon and visible label.

## Thread usage and input drafts

Every Thread row shows cumulative reported Tokens and input-weighted cache rate
in secondary text, alongside its existing title and status. The conversation
header exposes exact totals and an expandable input/output/cache breakdown.
Unknown cache data is `—`, distinct from a measured `0%`.
See [accounting and persistence](docs/reference/thread-usage-and-drafts.md).

Composer text is independent for every account, Thread, and the new-thread page.
Restore it from this browser on navigation/reload. Only server-acknowledged input
clears the matching submitted draft; newer edits and other drafts remain intact.
Pasted images are attachments of the live composer, not stored drafts: they show
as removable thumbnails, are sent with the next message, and clear on success.
A user message shows its attached images above the text, each opening a preview
dialog on click.

The composer's `[+]` button is the single entry point for every other
attachment. It opens a file picker and routes what was picked by kind: images
join the pasted thumbnails, audio joins the voice clips, and a text file becomes
a removable chip that is sent inside the message as a named, fenced block. A
file the composer cannot send is named with its reason rather than dropped
silently, and a message past the Controller's input ceiling explains itself
before sending. See [attachments](docs/reference/attachments.md).
Explain local persistence visibly and warn if browser storage cannot save it.
Existing drafts take precedence over automatic prefills. Draft persistence does
not imply cross-device synchronization or automatic submission.

## Thread native tool switches

Every Thread header keeps **Web search** and **Image generation** switches next
to Fast mode. They control whether the inference request to the configured
provider includes the matching native tool. Personal settings carry the same
switches as new-thread defaults; each Thread keeps its own switches when
defaults change. Both start on, matching the requests users already received.

## Thread sharing

Owned Thread headers expose **Share Thread** and an active recipient count. The
dialog picks the recipient through the Linkit user picker and requires explicit
acknowledgement that all existing conversation content and future updates will
be visible. **Work → Shared with
me** is independent of the owner's Thread list and its Web/API origin filters.

Shared conversations keep the existing history renderer, status, usage, image
previews and live updates, but replace all execution controls with a persistent
read-only/owner notice. Viewer display preferences never write owner settings.
Revocation removes cached content and stops polling; temporary failures offer
retry without pretending access was revoked. See [Thread sharing](docs/guides/thread-sharing.md).
