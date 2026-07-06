# rust-alt-tab

A fast, native **window switcher for macOS** — a Cmd+Tab / Cmd+`` ` `` replacement
that switches between individual **windows** (with live thumbnails), not just
applications.

Built with [Tauri](https://tauri.app) v2 (Rust backend, HTML/CSS/JS overlay) and
the macOS system frameworks via FFI. The hot paths — event interception, window
enumeration, image capture — run in native Rust; the overlay UI is a
transparent web view.

> **Status:** working, self-signed pre-release. Apple Silicon (`aarch64`) only.
> Not yet notarized — see [Installing](#installing) for the Gatekeeper steps.

## Features

- **Window-level switching** — Cmd+Tab cycles through every open window, each
  shown as a live thumbnail with its app icon and title.
- **Same-app cycling** — Cmd+`` ` `` cycles only the frontmost app's windows.
- **Keyboard + mouse** — Tab / Shift+Tab and ← / → to navigate, Esc to cancel,
  release Cmd to commit. Or hover a thumbnail and click to switch.
- **True MRU order** — windows are ordered by genuine most-recently-used
  history, so a quick Cmd+Tab tap toggles between your two latest windows
  reliably (macOS's own z-order clusters an app's windows together; this
  tracks per-window recency instead).
- **Minimized & other-Space windows** — included in the list and restored on
  switch, marked with a `hidden` badge.
- **Works over full-screen apps** — the overlay floats above full-screen
  spaces.
- **Menu-bar utility** — no dock icon. Tray menu shows running status, a
  **Start at Login** toggle, and Quit.
- **Single instance** — a second launch exits cleanly instead of fighting the
  first over the event tap.

## Requirements

- macOS on Apple Silicon
- Two permissions (macOS will prompt on first launch):
  - **Accessibility** — required to intercept Cmd+Tab and raise windows.
  - **Screen Recording** — required for window thumbnails and titles.

## Installing

Download the `.dmg` from the
[Releases](https://github.com/Pushpendra1998/Rust-Alt-Tab/releases) page (or build
it yourself — see [Building](#building)), then:

1. Open the `.dmg` and drag **rust-alt-tab** to Applications.
2. The app is **ad-hoc signed**, so Gatekeeper blocks the first launch.
   Right-click the app → **Open** → **Open**, or clear the quarantine flag:
   ```sh
   xattr -cr /Applications/rust-alt-tab.app
   ```
3. Launch it. Grant **Accessibility** when prompted. It then opens the
   **Screen & System Audio Recording** settings pane — enable rust-alt-tab
   there, then **quit and relaunch** (Screen Recording only applies at
   process start).
4. Press **Cmd+Tab**. The overlay should appear with window thumbnails.

### If permissions "don't take" after reinstalling

Because the build is ad-hoc signed, its identity changes on every rebuild, and
macOS invalidates the old permission grants. After installing a new build,
reset the stale entries and re-grant:

```sh
tccutil reset Accessibility com.pushpendra.rustalttab
tccutil reset ScreenCapture com.pushpendra.rustalttab
```

Then relaunch and grant again. Always run the copy in `/Applications`, never
the one left inside `target/` — they share an identity and will conflict.

## Building

Prerequisites: [Rust](https://rustup.rs) and [Node.js](https://nodejs.org)
(only for the Tauri CLI).

```sh
# Run in development (uses your terminal's permissions — no reinstall dance)
cd src-tauri
cargo run

# Produce a release .app and .dmg
npx @tauri-apps/cli@^2 build
# Artifacts:
#   src-tauri/target/release/bundle/macos/rust-alt-tab.app
#   src-tauri/target/release/bundle/dmg/rust-alt-tab_<version>_aarch64.dmg
```

> If the `.dmg` step fails with a `bundle_dmg.sh` error, an old rust-alt-tab
> disk image is probably still mounted. Run `hdiutil detach /Volumes/rust-alt-tab`
> and rebuild.

## How it works

```
src-tauri/src/
  main.rs             app entry, tray icon, overlay window, activation policy
  event_tap.rs        CGEventTap: intercepts Cmd+Tab / Cmd+` / arrows / Esc
  window_manager.rs   enumerates windows (CGWindowList) + frontmost app
  capture.rs          window thumbnails (CGWindowListCreateImage → PNG)
  icons.rs            app icons (NSRunningApplication → PNG)
  switcher_state.rs   controller thread: session state, MRU history, commit
  focus.rs            raises/​un-minimizes the chosen window (Accessibility API)
  permissions.rs      Accessibility + Screen Recording checks and prompts
  launch_agent.rs     Start-at-Login via a LaunchAgent plist
src/
  index.html / switcher.js / style.css   the overlay UI
```

Key design points:

- The event tap is an **active tap** at the session level. Matched keystrokes
  are consumed by rewriting them to a null event, so the default macOS
  switcher never sees them.
- The tap callback stays microsecond-cheap: it only pushes commands onto a
  channel. A dedicated **controller thread** owns all switcher state and drives
  the overlay, so slow work (enumeration, capture) never stalls event
  handling.
- Window focusing matches by `CGWindowID` via the (private but stable)
  `_AXUIElementGetWindow`, the same approach AltTab and yabai use.
- Thumbnails are captured off-thread and streamed into the overlay after it
  appears, so the switcher shows instantly and images fill in.

## Roadmap

- Migrate capture to **ScreenCaptureKit** (`CGWindowListCreateImage` is
  deprecated).
- Settings UI (thumbnail size, titles on/off, hold-to-show delay).
- Type-to-filter search within the switcher.
- Universal binary (Intel + Apple Silicon) and notarized releases.

## Acknowledgements

Inspired by [AltTab](https://alt-tab-macos.netlify.app/). Thumbnail-capture and
window-matching techniques follow prior art from AltTab and
[yabai](https://github.com/koekeishiya/yabai).

## License

MIT — see [LICENSE](LICENSE).
