<div align="center">
  <img src="resources/windows/honcha.png" alt="Honcha app icon" width="112">
  <h1>Honcha</h1>
  <p><strong>Save useful answers, collect context, and queue the prompts you want to try next.</strong></p>
  <p>A native, local-first Windows prompt backlog with direct Win32 and UI Automation integration.<br>
  Built in Rust with <a href="https://github.com/anomalyco/rune">Rune</a> (native GPU UI). No Electron, webview, account, or telemetry.</p>
  <p>
    <a href="https://github.com/mahammadismayilov/honcha/releases/latest">
      <img src="https://img.shields.io/badge/Download_for_Windows-0.5.0-0a66d6?style=for-the-badge&logo=windows11&logoColor=white" alt="Download Honcha 0.5.0 for Windows">
    </a>
  </p>
  <p>
    <img src="https://img.shields.io/badge/Platform-Windows_10_%7C_11_x64-394148?style=flat-square" alt="Platform: Windows 10 and 11 x64">
    <img src="https://img.shields.io/badge/Rust_%2B_Rune-Native_GPU_UI-b4532a?style=flat-square" alt="Built with Rust and Rune">
    <img src="https://img.shields.io/badge/Data-Local--first-394148?style=flat-square" alt="Local-first data">
    <img src="https://img.shields.io/badge/License-MIT-394148?style=flat-square" alt="License: MIT">
  </p>
</div>

<p align="center">
  <img src="docs/demo.gif" alt="Honcha demo: type a prompt, save it, search, and switch sections" width="400">
</p>
<p align="center"><a href="docs/demo.mp4">Watch the 1080x1920 60fps demo (13.5s)</a></p>

## Why Honcha

- **Capture from anywhere.** `Ctrl+Shift+Space` or double-tap Left Shift captures selected text from another app without stealing focus. Windows UI Automation is tried first, with a clipboard fallback that restores your original clipboard.
- **Keep context together.** Markdown notes, grouped sections, source titles, attachments, an in-app image lightbox, and a built-in sketch pad with vector tool icons (pen, line, arrow, box, circle, text labels, eraser), stroke weights, dot grid, and screenshot/screen-snip background annotation. Drag notes to reorder within a section or across sections. Paste images or drop files into the composer with compact attachment rows, thumbnails for pictures, and attachment drag-out.
- **Reuse and send.** Multi-select notes, copy them as Markdown or `@file` attachment paths, merge a selection, then send to the previous app with `Ctrl+Enter` when you are ready to paste it.
- **Keyboard-first & adaptive theme.** Navigate notes with `Up`/`Down`, toggle done with `Space`, edit with `E`, delete with `Del`, jump sections with `Ctrl+1..9` or the frosted glass `Ctrl+K` switcher, and switch between System, Light, and Dark liquid-glass themes in Settings.
- **Local CLI & MCP server.** Run `honcha-cli mcp` over stdio to let local AI coding agents read, search, add, complete, or move notes in your backlog directly, with live sync into the open desktop window and zero cloud services.
- **Yours on disk.** No account, cloud sync, telemetry, or background clipboard history. Notes and attachments live in normal files under `%LOCALAPPDATA%\Honcha\Honcha\data`, with cross-process locking and JSON backup/restore including attachments.
- **Native, not wrapped.** One self-contained executable built with Rust and Rune on wgpu/Direct3D 12, with Win32 window, taskbar, tray, and capture integration.

## Screenshots

<table>
  <tr>
    <td align="center"><img src="docs/screenshot.png" alt="Honcha main window showing notes in a section" width="300"></td>
    <td align="center"><img src="docs/settings-general.png" alt="Honcha Settings, General tab" width="320"></td>
    <td align="center"><img src="docs/settings-shortcuts.png" alt="Honcha Settings, Shortcuts tab" width="320"></td>
  </tr>
  <tr>
    <td align="center"><sub>Notes and sections</sub></td>
    <td align="center"><sub>Settings: General</sub></td>
    <td align="center"><sub>Settings: Shortcuts</sub></td>
  </tr>
</table>

## Install on Windows

**Installer (recommended):** download [`Honcha-Setup-0.5.0.exe`](https://github.com/mahammadismayilov/honcha/releases/download/v0.5.0/Honcha-Setup-0.5.0.exe) and run it. Per-user install with Start Menu and desktop shortcuts, plus an uninstaller. Silent upgrades are supported with `--auto`.

**Portable:** download [`Honcha-windows-x64.zip`](https://github.com/mahammadismayilov/honcha/releases/download/v0.5.0/Honcha-windows-x64.zip), extract it, and run `Honcha.exe`.

Requirements: Windows 10 version 1903 or newer, or Windows 11, x64, with a Direct3D 12-capable graphics driver. The release build is self-contained: no Node, Rust, PowerShell, Cargo checkout, Windows SDK, or separate Visual C++ runtime is needed. Upgrading from OpenCopper: install Honcha 0.5.0 separately; notes and attachments in `%LOCALAPPDATA%\OpenCopper\OpenCopper\data` are copied to `%LOCALAPPDATA%\Honcha\Honcha\data` automatically on first launch.

## Shortcuts

| Action | Default |
| --- | --- |
| Capture selected text | `Ctrl+Shift+Space` or double-tap Left Shift |
| Show or hide notes | `Ctrl+Alt+Space`, double-tap Right Shift, or tray icon |
| New note | `Ctrl+N` |
| Search notes | `Ctrl+F` |
| Switch section | `Ctrl+K` or `Ctrl+1..9` |
| Navigate / triage notes | `Up` / `Down`, `Space` (done), `E` (edit), `Del` |
| Save draft / send selection | `Ctrl+Enter` |
| Copy selected notes | `Ctrl+C` |
| Merge selected notes | `Ctrl+M` |
| Dismiss or hide notes | `Esc` |
| Quit Honcha | `Ctrl+Q` |

The two global chords are remappable in **Settings > Shortcuts**; conflicts keep the old chord, and **Reset** restores the defaults. Shift gestures and tap timing are in **Settings > General**.

## Good to know

- **Sending is paste-only.** Send to Previous App copies the note text and pastes it into the previous window; it does not press Enter or submit the prompt. If Windows blocks focus or input, the text stays available to paste manually.
- **Capture stays simple.** Standard Windows controls are read through UI Automation first, with clipboard copy and restore as fallback. Password fields are excluded, and there is no clipboard history.
- **Backups are plain JSON.** Settings includes export, restore, and **Open data folder**. Each successful write keeps the previous file as `notes.json.bak`. Import asks before replacing existing notes; limits are 250 MB per backup and 50 MB per attachment.
- **Window controls.** Close or `Alt+F4` hides the notes window; `Ctrl+Q` exits. Drag the header gaps to move the window and double-click them to maximize or restore.

## Build from source

Requirements: [Rust](https://rustup.rs) and Visual Studio Build Tools with **Desktop development with C++** and the Windows 10/11 SDK.

```powershell
./scripts/build-windows.ps1
```

The script activates MSVC tooling, runs tests, builds the release executable, validates the embedded Common Controls v6 manifest with `mt.exe`, builds the custom Rune installer, creates the portable ZIP, and extracts the package for a headless first-render check.

Releases are built by GitHub Actions: bump the version in `Cargo.toml` and the README links, merge to `main`, then push the matching tag (for example `v0.5.0`). The Windows workflow runs the same script, verifies the tag matches `Cargo.toml`, and publishes a GitHub release with the installer and portable ZIP. Main and PR pushes only upload workflow artifacts.

For development, run the app from a checkout:

```powershell
cargo run --locked
```

### Live glass tuning (dev)

```powershell
./scripts/dev-windows.ps1
```

This builds the `release-fast` profile, launches `honcha.exe --glass-tuner`, opens the Glass Tuner window, and creates `glass-tuning.json` in the data directory. Drag the sliders to tune lens optics, colours, and surface frost/veil live; edits save to the file on release. The Dark/Light buttons preview that theme in the main window without changing the saved setting, and Reset defaults restores the shipped values. Close the tuner window and reopen it from the main window right-click menu. You can also edit the JSON directly or from another terminal (`honcha-cli glass set dark.veil 0.62`, `glass show`, `glass get <key>`, `glass reset`, `glass path`). File edits and CLI changes apply in about 120 ms; invalid JSON leaves the last good values in place and shows an error toast. Pass `-DataDir <path>` to run against a separate data directory while the installed app is open. The shipped `release` profile is unaffected.

Checks used in CI and locally:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The interactive suites in `tests/windows_panel.rs` and `tests/windows_capture.rs` self-skip unless `HONCHA_INTERACTIVE_TESTS=1` is set on a real Windows desktop. The pinned Rust toolchain and `Cargo.lock` keep dependency resolution repeatable; Rune and its patched forks are pinned by git revision in the workspace-root `Cargo.toml`.

## Project layout

- `src/` - framework-free model, storage, version check, and Win32 / UI Automation native layer.
- `apps/honcha/` - Rune desktop app and UI, including the glass search bar, notes list, composer, sketch pad, and Settings window.
- `apps/installer/` - custom Rune installer.
- `scripts/` - release packaging and extracted-package verification.

## Credits

Independent software inspired by [Copper](https://shadcn.com/copper), not affiliated with its creator. Product research notes are in [docs/research.md](docs/research.md).

## License

MIT for Honcha. Dependencies retain their licenses; see [THIRD_PARTY.md](THIRD_PARTY.md) and `LICENSES/`.
