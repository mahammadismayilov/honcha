# OpenCopper

A native Windows companion for AI-assisted work. Save useful answers, collect context, and queue the prompts you want to try next. Built in **Rust with Rune** (the native GPU UI framework by the OpenCode team), with direct Win32 and UI Automation integration. No Electron, browser runtime, account, sync, or telemetry.

Independent software inspired by [Copper](https://shadcn.com/copper), not affiliated with its creator. See [the research notes](docs/research.md) for the product demo and creator posts used to establish the workflow.

## Run on Windows

Extract `OpenCopper-windows-x64.zip` and run `OpenCopper.exe`, or run `OpenCopper-Setup-0.3.7.exe` for the guided installer (per-user install with shortcuts and uninstall support). Version 0.3.7 is an optimized, self-contained native release build. Its rendering shaders are embedded in the executable. It does not need Node, Rust, PowerShell, a Cargo checkout, the Windows SDK, or a separate Visual C++ runtime on the user's machine. Windows 10 version 1903 or newer / Windows 11, x64, with a Direct3D 12-capable graphics driver.

Quit the previous version with **Ctrl+Q** before starting this update.

The release build can be produced with the included PowerShell script or GitHub Actions workflow (`windows-2025` runner, MSVC), which also renders the extracted package headlessly as a first-render check. Capture, focus switching, shortcuts, tray behavior, and window controls still need testing on a real Windows desktop — the interactive suites in `tests/windows-panel.rs` and `tests/windows-capture.rs` cover the Win32 paths there.

If startup fails, run the executable from a terminal: Rune prints framework diagnostics and the error chain to stderr.

## Use it

- Write a note or prompt, then click **Save** or press **Ctrl+Enter**. Notes support native Markdown rendering. Drafts are only committed when you save.
- Notes are grouped under section headings. Click a heading to choose where new notes go; **New section** in the header’s right-click menu adds a group. Search matches note text, source application titles, and attachment names across sections. **Show completed notes** in that menu reveals completed notes.
- Click a note to select it; **Ctrl-click** adds or removes notes from the selection. **Ctrl+C** copies one note directly, or multiple notes as a Markdown list. **Ctrl+M** merges the selection in its original order.
- Right-click a note for **Copy**, **Copy as List**, completion, expand, edit, merge, moving between sections, and delete. **Send to Previous App** or **Ctrl+Enter** with notes selected copies them and pastes into the previous Windows app. It does not submit the prompt or press Enter in that app. If Windows blocks focus/input, the text remains available to paste manually.
- **Ctrl+Shift+Space** captures selected text from another app. **Left Shift × 2** does the same and can be disabled independently in Settings. Capture runs in a separate process with an eight-second timeout. It tries Windows UI Automation on an MTA thread first, then an explicit Ctrl+C after backing up the clipboard data. Completed fallback captures restore the original clipboard; a newer clipboard update is preserved. Provider failure or timeout reports an error without terminating the notes app. Capture saves without activating the panel; summon it when you want to review the note. Capture errors remain available in the panel status and startup log. There is no background clipboard history. Recognized password fields are excluded.
- **Right Shift × 2** toggles the panel: summon it from another app or hide it when focused. **Ctrl+Alt+Space** or the tray icon summons it. Summoning focuses the composer and keeps your draft; hiding returns focus to the external app you came from when Windows allows it. The **minimize**, **maximize/restore**, and **close** buttons share the search row with a settings gear. Close or **Alt+F4** hides the Windows window; **Ctrl+Q** or **Quit OpenCopper** in the header’s right-click menu exits it. **Always on top** is in settings. Drag the empty padding or gaps around the header to move the window. Double-click that area to maximize or restore.
- **Ctrl+K** opens the section switcher: type to filter, **Enter** or click to switch the active section. **Ctrl+F** focuses search; **Ctrl+N** focuses the composer. Typing `# Name` alone as a draft and pressing **Ctrl+Enter** creates that section and switches to it instead of saving a note. **Escape** closes a panel or clears the note selection, then hides the Windows window.
- Click the composer or press **Ctrl+N** to reveal **File**, **Sketch**, and **Save**. **File** copies attachments into the data folder. **Sketch** supports pen, boxes, ellipses, colors, and undo. Attach the resulting PNG to a prompt or copy the image straight into another app.
- Click the **gear** to open a separate **Settings** window. **General** contains always-on-top, start with Windows, Shift gestures with adjustable tap timing, and backup tools; **Shortcuts** lists keyboard commands and lets you remap the global capture and show chords (click a chord, then press the new keys; **Esc** cancels, conflicts keep the old chord). Repeated clicks focus the same window. Its close button or **Escape** closes only settings, preserving the notes window and draft. Preferences save immediately. Settings offers full backup export/restore, including attachments. Import asks before replacing existing notes. Each successful write also preserves the previous JSON file as `notes.json.bak`.

Notes and attachments are stored in the Windows local application-data directory returned by `directories::ProjectDirs` (normally `%LOCALAPPDATA%\OpenCopper\OpenCopper\data`). Settings → **Open data folder** shows the actual location. They are ordinary local files, not encrypted. Removing a note retains its attachment files so deleting a note does not unexpectedly delete your context. Exported backups contain saved notes and their referenced attachments.

## Build on Windows

Install [Rust](https://rustup.rs) and Visual Studio Build Tools with **Desktop development with C++** and the Windows 10/11 SDK. From the repository:

```powershell
./scripts/build-windows.ps1
```

The script activates Visual C++ tooling, runs tests, builds the release executable, checks the embedded Common Controls v6 manifest using the SDK's `mt.exe`, creates the ZIP, then extracts it and renders the packaged app headlessly (`scripts/test-windows-package.ps1`) with disposable notes. It stops on failures. The pinned Rust toolchain and `Cargo.lock` make dependency resolution repeatable; the Rune framework and its five patched forks are pinned by git revision (see the workspace-root `Cargo.toml`).

For development, run `cargo run --locked` in Developer PowerShell. GPU rendering is native Rune/wgpu (Direct3D 12 on Windows). Neither installation nor runtime uses a webview.

## Development checks

```sh
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --check
```

On Windows, the `windows-panel` suite creates disposable Win32 windows and exercises minimize, maximize, restore, drag, and close commands. That regression check needs an interactive desktop: set `OPENCOPPER_INTERACTIVE_TESTS=1` to run it and the capture suite, otherwise they skip (as they do in CI). The mouse-injection lib test is likewise `#[ignore]`d; run it with `cargo test -- --ignored` on a desktop. It never opens your notes.

The storage/backup unit tests run headlessly in the workspace unit suite (`cargo test --workspace --lib --bins --locked`). The native sketch PNG test is part of the unit suite.

Packaging is verified by `scripts/test-windows-package.ps1`, which extracts the ZIP and renders the packaged app headlessly (`--snap`) with disposable notes. The executable embeds its icon and Common Controls v6 manifest via `build.rs` (`embed-resource`); the build script's `mt.exe` check validates the embedded manifest in the produced binary.

The Windows executable, taskbar/windows, and tray use the supplied rose-gold pen artwork, embedded at ten sizes from 16 to 256 pixels. The original transparent PNG is preserved in `resources/windows/opencopper.png`.

Notes show their full text by default; use the context menu to collapse a note. The composer grows to eight lines and then scrolls. Enter adds a newline, Ctrl+Enter saves, and Ctrl+Home / Ctrl+End move through a long draft.

The UI follows Copper's compact search row, section dividers, pale rounded cards, blue selection outlines, and collapsed composer. The search bar and composer float as liquid glass, and notes scroll underneath. The window has an opaque interior, Win11-default 8-DIP corners (square when maximized), and a one-physical-pixel gray outline, drawn on Rune's transparent custom-titlebar frame; note and composer radii match the window radius family (8 DIP). Control hover fills use square slots clipped to the shared pill; individual buttons have no corner radius. Maximized windows use square edges. Note entry and selection, the composer toolbar, and settings/sketch panels use short transitions, skipped when Windows client-area animations are disabled. [Current screenshot](docs/screenshot.png) and [settings](docs/settings-general.png) are headless renders of the real Rune app; Windows controls and the desktop compositor still need a real Windows desktop to validate.

Windows is the target platform. Rune's headless tooling (`--snap`, `--script`, `--tree`) drives UI verification without a display server; it does not validate Windows behavior. `cargo test --locked --test windows-panel` on an interactive Windows desktop exercises the native panel commands (separate-window lifecycle, settings ownership, draft preservation). `cargo test --locked --test windows-capture` on an interactive Windows desktop exercises Unicode selection capture from a separate Win32 app, clipboard restoration, empty selections, worker failure, timeout, and recovery. Set `OPENCOPPER_CAPTURE_APP_EXE` to an absolute release executable path to exercise that executable's helper entry point.

## Scope

This implements the core prompt backlog and the attachment/sketch workflow. Text annotations in sketches, cross-device sync, image thumbnails, and sending attached files to agents are not implemented. Attachments open as local context files; **Send** sends note text only. Export backups are limited to 250 MB on import and individual attachments to 50 MB.

## License

MIT for OpenCopper. Dependencies retain their licenses; see [THIRD_PARTY.md](THIRD_PARTY.md).
