# midmail ✉

Fast Gmail + Outlook client for Windows, written in Rust (GPUI). Syncs every ~5 s while focused, has iPhone-style **Fill from Email** for one-time codes in Chrome/Edge/Brave, and a floating **desktop widget**.

## Install (Windows 10/11)

**Option A: build on your PC**
1. Install [rustup](https://rustup.rs) and *Visual Studio Build Tools* (workload: **Desktop development with C++**).
2. `powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Install`
   (the pinned nightly toolchain is picked up from `rust-toolchain.toml`; GPUI needs nightly)

**Option B: GitHub Actions**: push this folder to a repo, run the *windows-build* workflow, download `midmail-windows-x64.zip`, unzip, run `install.ps1`.

`install.ps1` copies the app to `%LOCALAPPDATA%\midmail`, registers the native-messaging host for Chrome/Edge/Brave, adds autostart (`--background` = widget only) and a Start-menu shortcut.

## First run: connect your accounts (5 min, one time)

Open **⚙ Config** in the app → edit `config.toml`. You use your *own* OAuth client, so nobody sits between you and your mail.

**Google (Gmail)**
1. console.cloud.google.com → new project → enable **Gmail API**.
2. *OAuth consent screen* → External → add yourself as a test user → then **Publish app → In production**.
   ⚠ Leave it in *Testing* and Google kills your login every 7 days. In production it shows an "unverified app" warning once; click *Advanced → continue*.
3. *Credentials → Create OAuth client ID → Desktop app*. Paste `client_id` and `client_secret` into `config.toml`.

**Microsoft (Outlook / Hotmail / 365)**
1. entra.microsoft.com → App registrations → New → *Personal + work accounts*.
2. *Authentication* → add platform **Mobile and desktop** → redirect `http://localhost`.
3. *API permissions* → Microsoft Graph, delegated: `Mail.ReadWrite`, `Mail.Send`, `User.Read`, `offline_access`.
4. Paste the *Application (client) ID* into `config.toml`.

Restart midmail, click **＋ Gmail** / **＋ Outlook**, sign in in your browser. Done.

## OTP "Fill from Email"

1. `chrome://extensions` → Developer mode → **Load unpacked** → `%LOCALAPPDATA%\midmail\extension`.
2. Click into any code field (`autocomplete="one-time-code"`, fields named *otp / code / verification…*, or 6-box split inputs).
3. A chip appears under the field: `✉ 482913  Google  · 30s ago`. Click it → filled. Codes from the site's brand sort first.

- Detects English + Arabic mails (including Arabic-Indic digits), `G-123456` style, `123 456`, 4–8 digits, short alphanumerics.
- Ignores years, amounts, order numbers, URLs. Codes expire from the chip after 15 minutes.
- Never fills without your click, never touches password fields.
- Security: the extension only talks to a local native host that reads the local SQLite cache read-only, and the host refuses any caller except this extension's pinned ID. Nothing leaves your PC.
- The widget also shows the latest code with a **Copy** button (works in any app, not just the browser).

## Desktop widget

Borderless floating panel (top-right by default): unread count, newest unread mails, latest code. Drag it by the header; click a mail to open it. Config: `widget_enabled`, `widget_on_top` (stay above every window).

## How it stays fast / up to date

- One lightweight background runtime; per-account poll: **5 s focused / 20 s idle** (`poll_*_secs`), instant refresh when you focus the window.
- Gmail: `history.list` incremental sync (tiny calls). Outlook: Graph *delta* queries. Only new/changed mail is downloaded.
- SQLite (WAL) cache; list queries never load bodies; virtualised message list; 400 newest mails kept per account.
- Release profile: LTO + single codegen unit + stripped.
- Tokens: encrypted at rest (ChaCha20-Poly1305), key in Windows Credential Manager.

## Layout

```
crates/core   sync engine, OAuth, Gmail/Graph, SQLite, OTP detector (tests)
crates/app    GPUI app: main window + desktop widget
crates/host   Chrome native-messaging host
extension/    MV3 extension (pinned key → stable ID)
scripts/      install / uninstall / build
```

## Known limits (v0.1)

- Inbox only (no folders/labels/drafts/search-on-server), no attachments, no HTML rendering (HTML mail is shown as clean text), compose is plain text.
- Gmail + Outlook accounts only (no generic IMAP).
- Sync is polling, not push: new mail shows within ≤5 s focused, ≤20 s in background.
- Extension is side-loaded (not on the Web Store).
- Not an auto-updater: rebuild or re-run the workflow for new versions.

## The UI (v0.2): simple on purpose

One calm list. No sidebar, no folders, no toolbar clutter.

- **Important / Other / Snoozed** tabs. People land in Important; newsletters, receipts and no-reply bots land in Other. The split is a heuristic (`crates/core/src/triage.rs`), so it can be wrong; nothing is ever hidden, just sorted.
- **Hover a row** for ✓ Done, 💤 Snooze, 🗑 Delete. Click it and the message opens over the list. **Esc** goes back.
- **Snooze**: In 1 hour, Later today, Tomorrow 8:00, This weekend, Next week. It comes back to Important with a notification. Snooze is stored locally in midmail only (the mail stays in your server inbox), so it won't snooze on your phone.
- **⋯** holds everything else: refresh, unread only, add account, config folder.
- Verification codes still show on the desktop widget and fill in Chrome via the extension.

## Look (v0.3)

- Frosted-glass window (acrylic blur on Windows) with a soft colour behind a rounded glass panel, like Superhuman.
- Company mail shows the company's logo. Logos are downloaded once per sender domain and cached in `%APPDATA%\midmail\logos`. Until one arrives (or if none exists) you get a brand-colour badge. Real people get a person icon.
- Small floating pill confirms actions ("Marked done ✓", "Snoozed until ...").

## Widget (v0.4)

- **Floating mode (default):** a small pill pinned top-right, above everything. New mail or a code slides a toast in, then it folds back. Click the pill for the full card.
- **Desktop mode:** switch in the card footer (or the ⋯ menu). Then you get two switches: *Keep expanded* and *Always on top*. Drag it anywhere; it remembers.
- Settings live in `%APPDATA%\midmail\prefs.json`.
- Window is frameless with its own rounded glass panel and min / max / close buttons.
- The app icon is embedded in `midmail.exe` (see `crates/app/build.rs`) and in the Chrome extension.


## v0.5 additions
- 🏷️ Pill labels on rows (receipt, newsletter, security, travel, event, work, social) with hover explanations
- ↩️ Undo send (5 s) and 🕒 Later (scheduled send, survives restarts: `outbox.json`)
- 🔔 "Remind me if no reply" (2 / 3 / 7 days, button in compose)
- 📅 Invite cards (from `.ics` attachments) with Accept / Decline (sends a reply email)
- ✨ Summary + Draft reply: put `anthropic_api_key` in config.toml
- 📎 Attachments (Gmail) with image previews, click to open
- 🚫 One-click unsubscribe (RFC 8058 POST, else opens the page, else mailto)
- 🔕 Mute thread, 📌 Pin to top
- ✍ Signatures per account (⋯ menu), unified inbox via the account chip
- Drag a row onto Done / Tomorrow / Pin / Trash
- "midmail" wordmark watermark (SVG paths from Space Grotesk), midnite film grain, Lucide SVG icons everywhere (no emojis)
- Tooltips on everything that isn't obvious

Not done yet: ✨ "find a time" (needs a calendar connection), attachments / unsubscribe for Outlook accounts, Accept/Decline updating your actual calendar.

## v0.6
- Settings screen (⋯ → Settings): accounts, sign-in keys, sync, notifications, widget, signature, AI. Applies instantly, no config.toml editing (your old one is still read once).
- Intro animation: recent mails float and get pulled into the icon on start, on first connect, and while an account is signing in.
- System tray icon (Windows) with Open / Quit.

## v0.7 floating widget
- Invisible by default. Push the mouse into the top-right corner: a dark capsule grows out with your unread count. Click it: it opens into a panel (unread first, then recent, plus the latest code).
- New code or mail: black notch that melts out of the screen corner (sender, title, preview blurs in, code + copy icon, Ctrl+Alt+C to copy), or a toast that slides in. Pick in Settings.
- Ctrl+Alt+C copies the newest code from anywhere (Windows).
