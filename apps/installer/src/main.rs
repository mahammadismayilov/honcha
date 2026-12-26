//! Honcha custom installer (Rune UI).
//!
//! Single-window wizard with Honcha styling: Welcome -> Options ->
//! Installing (per-step progress) -> Done, plus an `--uninstall` mode.
//! The app payload (Honcha.exe and honcha-cli.exe) is staged raw-deflect
//! compressed by scripts/build-windows.ps1 as `payload/*.deflate` and
//! decompressed at install time to keep the setup binary smaller.
//! Installs per-user to %LOCALAPPDATA%\Programs\Honcha — no admin
//! rights needed. Uninstall never touches the user's notes data dir.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use rune::tok::type_;
use rune::{
    App, AppHandle, AppSpec, Color, Cx, El, TextEdit, Tx, WindowOptions, col, el, row, text,
    text_input,
};
use std::path::{Path, PathBuf};

static PAYLOAD_EXE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/payload/Honcha.exe.deflate"
));
static PAYLOAD_CLI_EXE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/payload/honcha-cli.exe.deflate"
));
static README_TEXT: &str = include_str!("../../../README.md");
static LICENSE_TEXT: &str = include_str!("../../../LICENSE");
static THIRD_PARTY_TEXT: &str = include_str!("../../../THIRD_PARTY.md");
static LICENSE_APACHE: &str = include_str!("../../../LICENSES/Apache-2.0.txt");
static LICENSE_RUNE: &str = include_str!("../../../LICENSES/Rune-MIT.txt");

const BG: &str = "#e5e8ea";
const CARD: &str = "#f6f7f8";
const INK: &str = "#262b2e";
const MUTED: &str = "#858d93";
const LINE: &str = "#d4d9dd";
const WINDOW_BORDER: &str = "#b5bbc1";
const ACCENT: &str = "#007aff";

fn c(s: &str) -> Color {
    rune::color::hex(s).expect("static hex colour")
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Welcome,
    Options,
    Installing,
    Done,
    UninstallConfirm,
    Uninstalling,
    Uninstalled,
}

#[derive(Clone, Copy, PartialEq)]
enum StepState {
    Pending,
    Active,
    Done,
    Failed,
}

struct State {
    handle: Option<AppHandle<State>>,
    page: Page,
    already_installed: bool,
    install_dir: TextEdit,
    desktop_shortcut: bool,
    steps: Vec<(&'static str, StepState)>,
    install_finished: bool,
    status: String,
    auto: bool,
    auto_launch: bool,
    auto_started: bool,
}

fn default_install_dir() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local).join("Programs").join("Honcha");
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        return PathBuf::from(profile)
            .join("AppData")
            .join("Local")
            .join("Programs")
            .join("Honcha");
    }
    std::env::temp_dir().join("Honcha")
}

fn init_state() -> State {
    let args: Vec<String> = std::env::args().collect();
    let uninstall_mode = args.iter().any(|a| a == "--uninstall");
    let auto = args.iter().any(|a| a == "--auto") && !uninstall_mode;
    let auto_launch = args.iter().any(|a| a == "--launch");
    // Uninstall targets the directory this setup copy lives in (it is
    // copied into the install dir at install time), not the default path.
    let dir = if uninstall_mode {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(default_install_dir)
    } else {
        // Upgrade in place when a previous install registered its location.
        read_install_location().unwrap_or_else(default_install_dir)
    };
    let already_installed = dir.join("Honcha.exe").exists() || uninstall_key_exists();
    State {
        handle: None,
        page: if uninstall_mode {
            Page::UninstallConfirm
        } else if auto {
            Page::Installing
        } else {
            Page::Welcome
        },
        already_installed,
        install_dir: TextEdit::new(dir.to_string_lossy().into_owned()),
        desktop_shortcut: true,
        steps: if auto { install_steps() } else { vec![] },
        install_finished: false,
        status: String::new(),
        auto,
        auto_launch,
        auto_started: false,
    }
}

fn mark_active_failed(steps: &mut [(&'static str, StepState)]) {
    for slot in steps.iter_mut() {
        if slot.1 == StepState::Active {
            slot.1 = StepState::Failed;
        }
    }
}

fn install_steps() -> Vec<(&'static str, StepState)> {
    [
        "Copying Honcha.exe",
        "Writing documentation and licenses",
        "Creating shortcuts",
        "Registering with Windows",
    ]
    .iter()
    .map(|label| (*label, StepState::Pending))
    .collect()
}

fn uninstall_steps() -> Vec<(&'static str, StepState)> {
    [
        "Removing shortcuts",
        "Unregistering from Windows",
        "Removing installed files",
    ]
    .iter()
    .map(|label| (*label, StepState::Pending))
    .collect()
}

impl State {
    fn target_dir(&self) -> PathBuf {
        let text = self.install_dir.text.trim();
        if text.is_empty() {
            default_install_dir()
        } else {
            PathBuf::from(text)
        }
    }

    fn begin_install(&mut self, tx: &mut Tx) {
        let dir = self.target_dir();
        let desktop = self.desktop_shortcut;
        self.page = Page::Installing;
        self.steps = install_steps();
        self.install_finished = false;
        self.status = String::new();
        if rune::is_headless() {
            let mut report = |idx: usize, st: StepState| {
                if let Some(slot) = self.steps.get_mut(idx) {
                    slot.1 = st;
                }
            };
            match run_install_steps(&dir, desktop, &mut report) {
                Ok(()) => {
                    self.install_finished = true;
                    if self.auto_launch {
                        self.launch_app(tx);
                    } else {
                        self.page = Page::Done;
                    }
                }
                Err(e) => {
                    mark_active_failed(&mut self.steps);
                    self.install_finished = true;
                    self.status = e;
                }
            }
            return;
        }
        let Some(handle) = self.handle.clone() else {
            self.status = "Installer handle unavailable.".into();
            return;
        };
        let _ = rune::task::spawn("honcha-install", move || {
            let mut report = |idx: usize, st: StepState| {
                handle.update(move |s: &mut State, _tx: &mut Tx| {
                    if let Some(slot) = s.steps.get_mut(idx) {
                        slot.1 = st;
                    }
                });
            };
            let result = run_install_steps(&dir, desktop, &mut report);
            handle.update(move |s: &mut State, tx: &mut Tx| {
                s.install_finished = true;
                match result {
                    Ok(()) => {
                        if s.auto_launch {
                            s.launch_app(tx);
                        } else {
                            s.page = Page::Done;
                        }
                    }
                    Err(e) => {
                        mark_active_failed(&mut s.steps);
                        s.status = e;
                    }
                }
            });
        });
    }

    fn begin_uninstall(&mut self, _tx: &mut Tx) {
        let dir = self.target_dir();
        self.page = Page::Uninstalling;
        self.steps = uninstall_steps();
        self.install_finished = false;
        self.status = String::new();
        if rune::is_headless() {
            let mut report = |idx: usize, st: StepState| {
                if let Some(slot) = self.steps.get_mut(idx) {
                    slot.1 = st;
                }
            };
            match run_uninstall_steps(&dir, &mut report) {
                Ok(()) => {
                    self.install_finished = true;
                    self.page = Page::Uninstalled;
                }
                Err(e) => {
                    mark_active_failed(&mut self.steps);
                    self.install_finished = true;
                    self.status = e;
                }
            }
            return;
        }
        let Some(handle) = self.handle.clone() else {
            self.status = "Installer handle unavailable.".into();
            return;
        };
        let _ = rune::task::spawn("honcha-uninstall", move || {
            let mut report = |idx: usize, st: StepState| {
                handle.update(move |s: &mut State, _tx: &mut Tx| {
                    if let Some(slot) = s.steps.get_mut(idx) {
                        slot.1 = st;
                    }
                });
            };
            let result = run_uninstall_steps(&dir, &mut report);
            handle.update(move |s: &mut State, _tx: &mut Tx| {
                s.install_finished = true;
                match result {
                    Ok(()) => s.page = Page::Uninstalled,
                    Err(e) => {
                        mark_active_failed(&mut s.steps);
                        s.status = e;
                    }
                }
            });
        });
    }

    fn launch_app(&mut self, tx: &mut Tx) {
        let exe = self.target_dir().join("Honcha.exe");
        let _ = std::process::Command::new(&exe).spawn();
        tx.quit();
    }
}

// ---------------------------------------------------------------------------
// Install / uninstall steps (shared by sync headless and async task paths)
// ---------------------------------------------------------------------------

fn decompress_payload(payload: &[u8], name: &str) -> anyhow::Result<Vec<u8>> {
    use flate2::read::DeflateDecoder;
    use std::io::Read;
    let mut out = Vec::with_capacity(payload.len().saturating_mul(2));
    DeflateDecoder::new(payload)
        .read_to_end(&mut out)
        .map_err(|e| anyhow::anyhow!("Could not decompress {name}: {e}"))?;
    Ok(out)
}

fn write_with_retry(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    // The previous app instance may still be exiting (common in --auto
    // upgrades): retry briefly while the exe lock clears.
    let mut last_err = None;
    for _ in 0..20 {
        match std::fs::write(path, bytes) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        }
    }
    match last_err {
        Some(e) => Err(e.into()),
        None => Err(anyhow::anyhow!("write failed")),
    }
}

fn run_install_steps(
    dir: &Path,
    desktop_shortcut: bool,
    report: &mut impl FnMut(usize, StepState),
) -> Result<(), String> {
    report(0, StepState::Active);
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {dir:?}: {e}"))?;
    let exe_bytes = decompress_payload(PAYLOAD_EXE, "Honcha.exe").map_err(|e| e.to_string())?;
    write_with_retry(&dir.join("Honcha.exe"), &exe_bytes)
        .map_err(|e| format!("Could not write Honcha.exe: {e}"))?;
    let cli_bytes =
        decompress_payload(PAYLOAD_CLI_EXE, "honcha-cli.exe").map_err(|e| e.to_string())?;
    write_with_retry(&dir.join("honcha-cli.exe"), &cli_bytes)
        .map_err(|e| format!("Could not write honcha-cli.exe: {e}"))?;
    report(0, StepState::Done);

    report(1, StepState::Active);
    let licenses = dir.join("LICENSES");
    std::fs::create_dir_all(&licenses).map_err(|e| e.to_string())?;
    for (name, text) in LICENSE_APACHE_AND_RUNE {
        std::fs::write(licenses.join(name), text).map_err(|e| e.to_string())?;
    }
    for (name, text) in [
        ("README.md", README_TEXT),
        ("LICENSE", LICENSE_TEXT),
        ("THIRD_PARTY.md", THIRD_PARTY_TEXT),
    ] {
        std::fs::write(dir.join(name), text).map_err(|e| e.to_string())?;
    }
    report(1, StepState::Done);

    report(2, StepState::Active);
    let exe = dir.join("Honcha.exe");
    let setup_dest = dir.join("Honcha-Setup.exe");
    let self_exe = std::env::current_exe().unwrap_or_default();
    if self_exe != setup_dest {
        std::fs::copy(&self_exe, &setup_dest)
            .map_err(|e| format!("Could not copy the installer for uninstall: {e}"))?;
    }
    create_shortcuts(&exe, desktop_shortcut).map_err(|e| e.to_string())?;
    report(2, StepState::Done);

    report(3, StepState::Active);
    write_uninstall_key(dir, &setup_dest).map_err(|e| e.to_string())?;
    report(3, StepState::Done);
    Ok(())
}

const LICENSE_APACHE_AND_RUNE: [(&str, &str); 2] = [
    ("Apache-2.0.txt", LICENSE_APACHE),
    ("Rune-MIT.txt", LICENSE_RUNE),
];

fn run_uninstall_steps(
    dir: &Path,
    report: &mut impl FnMut(usize, StepState),
) -> Result<(), String> {
    report(0, StepState::Active);
    remove_shortcuts();
    report(0, StepState::Done);

    report(1, StepState::Active);
    delete_uninstall_key();
    delete_autostart_value();
    report(1, StepState::Done);

    report(2, StepState::Active);
    remove_installed_files(dir);
    report(2, StepState::Done);
    Ok(())
}

fn remove_installed_files(dir: &Path) {
    let setup_exe = dir.join("Honcha-Setup.exe");
    for name in [
        "Honcha.exe",
        "honcha-cli.exe",
        "README.md",
        "LICENSE",
        "THIRD_PARTY.md",
    ] {
        let _ = std::fs::remove_file(dir.join(name));
    }
    let _ = std::fs::remove_dir_all(dir.join("LICENSES"));
    // The running setup exe cannot delete itself; schedule cleanup.
    let self_path = std::env::current_exe().unwrap_or_default();
    let target_exe = if self_path == setup_exe {
        setup_exe.clone()
    } else {
        setup_exe
    };
    let _ = std::fs::remove_file(&target_exe);
    schedule_self_delete(&target_exe, dir);
    let _ = std::fs::remove_dir(dir);
}

fn schedule_self_delete(exe: &Path, dir: &Path) {
    use std::os::windows::process::CommandExt;
    // A .bat file avoids cmd /C quoting pitfalls with embedded paths.
    let bat = std::env::temp_dir().join(format!("oc-uninstall-{}.bat", std::process::id()));
    let script = format!(
        "@echo off\r\n:retry\r\ndel /f /q \"{}\" 2>nul\r\nif exist \"{}\" (ping 127.0.0.1 -n 2 > nul & goto retry)\r\nrmdir \"{}\"\r\ndel /f /q \"%~f0\"\r\n",
        exe.display(),
        exe.display(),
        dir.display()
    );
    if std::fs::write(&bat, script).is_err() {
        return;
    }
    let _ = std::process::Command::new("cmd")
        .args(["/C", &bat.to_string_lossy()])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

// ---------------------------------------------------------------------------
// Shortcuts (COM IShellLink) and uninstall registry entry
// ---------------------------------------------------------------------------

fn start_menu_dir() -> PathBuf {
    let appdata = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"));
    appdata
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
}

fn desktop_dir() -> PathBuf {
    let profile = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"));
    profile.join("Desktop")
}

fn shortcut_paths() -> (PathBuf, PathBuf) {
    (
        start_menu_dir().join("Honcha.lnk"),
        desktop_dir().join("Honcha.lnk"),
    )
}

fn create_shortcuts(exe: &Path, desktop: bool) -> anyhow::Result<()> {
    let (start_menu, desktop_link) = shortcut_paths();
    if let Some(parent) = start_menu.parent() {
        std::fs::create_dir_all(parent)?;
    }
    create_shortcut(&start_menu, exe)?;
    if desktop {
        if let Some(parent) = desktop_link.parent() {
            std::fs::create_dir_all(parent)?;
        }
        create_shortcut(&desktop_link, exe)?;
    }
    Ok(())
}

fn remove_shortcuts() {
    let (start_menu, desktop_link) = shortcut_paths();
    let _ = std::fs::remove_file(start_menu);
    let _ = std::fs::remove_file(desktop_link);
}

fn create_shortcut(link_path: &Path, target: &Path) -> anyhow::Result<()> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{Interface, PCWSTR};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let target_w = wide(&target.to_string_lossy());
        link.SetPath(PCWSTR(target_w.as_ptr()))?;
        if let Some(parent) = target.parent() {
            let dir_w = wide(&parent.to_string_lossy());
            link.SetWorkingDirectory(PCWSTR(dir_w.as_ptr()))?;
        }
        let persist: windows::Win32::System::Com::IPersistFile = link.cast()?;
        let link_w = wide(&link_path.to_string_lossy());
        persist.Save(PCWSTR(link_w.as_ptr()), true)?;
    }
    Ok(())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

const UNINSTALL_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Honcha";

fn uninstall_key_exists() -> bool {
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW,
    };
    unsafe {
        let sub = wide(UNINSTALL_SUBKEY);
        let mut key = windows::Win32::System::Registry::HKEY::default();
        let rc = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            windows::core::PCWSTR(sub.as_ptr()),
            Some(0),
            KEY_READ,
            &mut key,
        );
        if rc == windows::Win32::Foundation::ERROR_SUCCESS {
            let _ = RegCloseKey(key);
            true
        } else {
            false
        }
    }
}

fn read_install_location() -> Option<PathBuf> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::core::PCWSTR;
    unsafe {
        let sub = wide(UNINSTALL_SUBKEY);
        let mut key = HKEY::default();
        let rc = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            Some(0),
            KEY_READ,
            &mut key,
        );
        if rc != ERROR_SUCCESS {
            return None;
        }
        let name = wide("InstallLocation");
        let mut buf = vec![0u8; 2048];
        let mut size = buf.len() as u32;
        let rc = RegQueryValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            None,
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        );
        let _ = RegCloseKey(key);
        if rc != ERROR_SUCCESS {
            return None;
        }
        let units: Vec<u16> = buf[..size as usize]
            .chunks(2)
            .filter_map(|c| <[u8; 2]>::try_from(c).ok())
            .map(u16::from_le_bytes)
            .take_while(|u| *u != 0)
            .collect();
        let text = String::from_utf16_lossy(&units);
        if text.is_empty() {
            None
        } else {
            Some(PathBuf::from(text))
        }
    }
}

fn delete_uninstall_key() {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
    use windows::core::PCWSTR;
    unsafe {
        let sub = wide(UNINSTALL_SUBKEY);
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()));
    }
}

fn delete_autostart_value() {
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_WRITE, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    };
    use windows::core::PCWSTR;
    unsafe {
        let sub = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            None,
            KEY_WRITE,
            &mut key,
        ) == windows::Win32::Foundation::ERROR_SUCCESS
        {
            let name = wide("Honcha");
            let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
            let _ = RegCloseKey(key);
        }
    }
}

fn write_uninstall_key(dir: &Path, setup_exe: &Path) -> anyhow::Result<()> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegSetValueExW,
    };
    use windows::core::PCWSTR;
    unsafe {
        let sub = wide(UNINSTALL_SUBKEY);
        let mut key = HKEY::default();
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        );
        anyhow::ensure!(
            rc == ERROR_SUCCESS,
            "Could not create uninstall registry key"
        );
        let set_sz = |name: &str, value: String| -> anyhow::Result<()> {
            let name_w = wide(name);
            let wide: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
            let bytes: Vec<u8> = wide.iter().flat_map(|w| w.to_le_bytes()).collect();
            let rc = RegSetValueExW(key, PCWSTR(name_w.as_ptr()), None, REG_SZ, Some(&bytes));
            anyhow::ensure!(rc == ERROR_SUCCESS, "Could not set registry value {name}");
            Ok(())
        };
        let set_dword = |name: &str, value: u32| -> anyhow::Result<()> {
            let name_w = wide(name);
            let bytes = value.to_le_bytes();
            let rc = RegSetValueExW(
                key,
                PCWSTR(name_w.as_ptr()),
                None,
                windows::Win32::System::Registry::REG_DWORD,
                Some(&bytes),
            );
            anyhow::ensure!(rc == ERROR_SUCCESS, "Could not set registry value {name}");
            Ok(())
        };
        let exe = dir.join("Honcha.exe");
        set_sz("DisplayName", "Honcha".into())?;
        set_sz("DisplayVersion", VERSION.into())?;
        set_sz("Publisher", "mahammadismayilov".into())?;
        set_sz("InstallLocation", dir.to_string_lossy().into_owned())?;
        set_sz(
            "UninstallString",
            format!("\"{}\" --uninstall", setup_exe.display()),
        )?;
        set_sz("DisplayIcon", exe.to_string_lossy().into_owned())?;
        set_dword("NoModify", 1)?;
        set_dword("NoRepair", 1)?;
        let _ = RegCloseKey(key);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn window_radius(maximized: bool) -> f32 {
    if maximized { 0.0 } else { 8.0 }
}

fn primary_button(key: &'static str, label: &str) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .radius(6.0)
        .px(14.0)
        .py(7.0)
        .fill(c(ACCENT))
        .hover_fill(c("#0066d6"))
        .child(
            text(label.to_string())
                .font(type_::LABEL)
                .color(Color::WHITE),
        )
}

fn secondary_button(key: &'static str, label: &str) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .radius(6.0)
        .px(14.0)
        .py(7.0)
        .fill(c(CARD))
        .hover_fill(c("#dce1e5"))
        .child(text(label.to_string()).font(type_::LABEL).color(c(INK)))
}

fn checkbox_row(
    key: &'static str,
    label: &'static str,
    checked: bool,
    handler: impl Fn(&mut State) + 'static,
) -> El {
    let mark = if checked { "✓" } else { "" };
    row()
        .key(format!("{key}-row"))
        .gap(10.0)
        .center_y()
        .child(
            el().key(key)
                .role("button")
                .label(label)
                .size(18.0, 18.0)
                .radius(4.0)
                .border(1.0, c(ACCENT))
                .fill(if checked {
                    c(ACCENT)
                } else {
                    Color::TRANSPARENT
                })
                .center()
                .on_press(handler)
                .child(
                    text(mark)
                        .font(rune::tok::TextStyle::new(12.0, 600.0))
                        .color(Color::WHITE),
                ),
        )
        .child(text(label).font(type_::BODY).color(c(INK)))
}

fn steps_view(s: &State) -> El {
    let mut col_el = col().key("steps").w_full().gap(10.0);
    for (label, state) in &s.steps {
        let (glyph, color) = match state {
            StepState::Pending => ("○", MUTED),
            StepState::Active => ("●", ACCENT),
            StepState::Done => ("✓", ACCENT),
            StepState::Failed => ("✕", "#c05555"),
        };
        col_el = col_el.child(
            row()
                .key(format!("step-{label}"))
                .gap(10.0)
                .center_y()
                .child(
                    el().w(22.0)
                        .center()
                        .child(text(glyph).font(type_::BODY).color(c(color))),
                )
                .child(text(*label).font(type_::BODY).color(c(INK))),
        );
    }
    col_el
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let maximized = cx.is_maximized();
    let outer = window_radius(maximized);

    let mut body = col()
        .key("body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(24.0)
        .gap(14.0);
    let mut footer_buttons: Vec<El> = Vec::new();

    match s.page {
        Page::Welcome => {
            body = body
                .child(el().h(18.0))
                .child(text("Honcha").font(rune::tok::TextStyle::new(28.0, 600.0)).color(c(INK)))
                .child(
                    text(format!("Version {VERSION} — a native Windows companion for AI-assisted work."))
                        .font(type_::BODY)
                        .color(c(MUTED)),
                )
                .child(
                    text("Save useful answers, collect context, and queue the prompts you want to try next. No Electron, account, sync, or telemetry.")
                        .font(type_::BODY)
                        .color(c(MUTED))
                        .wrap()
                        .shrink(),
                );
            if s.already_installed {
                body = body.child(
                    text("Honcha is already installed on this machine.")
                        .font(type_::LABEL)
                        .color(c(ACCENT)),
                );
            }
            footer_buttons.push(
                secondary_button("cancel", "Cancel")
                    .on_press(|_s: &mut State, tx: &mut Tx| tx.quit()),
            );
            if s.already_installed {
                footer_buttons.push(secondary_button("welcome-uninstall", "Uninstall").on_press(
                    |s: &mut State| {
                        s.page = Page::UninstallConfirm;
                    },
                ));
            }
            footer_buttons.push(
                primary_button(
                    "welcome-install",
                    if s.already_installed {
                        "Reinstall"
                    } else {
                        "Install"
                    },
                )
                .on_press(|s: &mut State| {
                    s.page = Page::Options;
                }),
            );
        }
        Page::Options => {
            body = body
                .child(text("Install location").font(type_::BODY).color(c(INK)))
                .child(
                    el()
                        .key("install-dir-box")
                        .w_full()
                        .radius(6.0)
                        .fill(c(CARD))
                        .border(1.0, c(LINE))
                        .px(10.0)
                        .py(6.0)
                        .child(
                            text_input(&s.install_dir, type_::BODY)
                                .key("install-dir")
                                .label("Install location")
                                .color(c(INK))
                                .single_line()
                                .w_full()
                                .on_edit(|s: &mut State| &mut s.install_dir),
                        ),
                )
                .child(checkbox_row("opt-desktop", "Desktop shortcut", s.desktop_shortcut, |s: &mut State| {
                    s.desktop_shortcut = !s.desktop_shortcut;
                }))
                .child(
                    text("Per-user install — no administrator rights needed. Your notes stay where they are; installing never touches your data folder.")
                        .font(rune::tok::TextStyle::new(11.0, 400.0))
                        .color(c(MUTED))
                        .wrap()
                        .shrink(),
                );
            footer_buttons.push(secondary_button("options-back", "Back").on_press(
                |s: &mut State| {
                    s.page = Page::Welcome;
                },
            ));
            footer_buttons.push(
                secondary_button("cancel", "Cancel")
                    .on_press(|_s: &mut State, tx: &mut Tx| tx.quit()),
            );
            footer_buttons.push(
                primary_button("options-install", "Install")
                    .on_press(|s: &mut State, tx: &mut Tx| s.begin_install(tx)),
            );
        }
        Page::Installing => {
            body = body
                .child(text("Installing Honcha…").font(type_::BODY).color(c(INK)))
                .child(steps_view(s));
            if !s.status.is_empty() {
                body = body.child(
                    text(s.status.clone())
                        .font(type_::LABEL)
                        .color(c("#c05555")),
                );
            }
            if s.install_finished {
                footer_buttons.push(
                    primary_button("done-finish", "Finish")
                        .on_press(|_s: &mut State, tx: &mut Tx| tx.quit()),
                );
            }
        }
        Page::Done => {
            body = body
                .child(el().h(18.0))
                .child(
                    row()
                        .gap(12.0)
                        .center_y()
                        .child(
                            el().size(36.0, 36.0)
                                .radius(18.0)
                                .fill(c(ACCENT))
                                .center()
                                .child(
                                    text("✓")
                                        .font(rune::tok::TextStyle::new(18.0, 600.0))
                                        .color(Color::WHITE),
                                ),
                        )
                        .child(
                            text("Honcha installed")
                                .font(rune::tok::TextStyle::new(20.0, 600.0))
                                .color(c(INK)),
                        ),
                )
                .child(
                    text(s.target_dir().to_string_lossy().into_owned())
                        .font(type_::LABEL)
                        .color(c(MUTED)),
                );
            footer_buttons.push(
                secondary_button("done-finish", "Finish")
                    .on_press(|_s: &mut State, tx: &mut Tx| tx.quit()),
            );
            footer_buttons.push(
                primary_button("done-launch", "Launch Honcha")
                    .on_press(|s: &mut State, tx: &mut Tx| s.launch_app(tx)),
            );
        }
        Page::UninstallConfirm => {
            body = body
                .child(text("Uninstall Honcha?").font(rune::tok::TextStyle::new(20.0, 600.0)).color(c(INK)))
                .child(
                    text("This removes the app, its shortcuts, and its installer copy. Your notes and attachments in your Honcha data folder are kept.")
                        .font(type_::BODY)
                        .color(c(MUTED))
                        .wrap()
                        .shrink(),
                );
            footer_buttons.push(
                secondary_button("cancel", "Cancel")
                    .on_press(|_s: &mut State, tx: &mut Tx| tx.quit()),
            );
            footer_buttons.push(
                primary_button("uninstall-confirm", "Uninstall")
                    .on_press(|s: &mut State, tx: &mut Tx| s.begin_uninstall(tx)),
            );
        }
        Page::Uninstalling => {
            body = body
                .child(text("Uninstalling Honcha…").font(type_::BODY).color(c(INK)))
                .child(steps_view(s));
            if !s.status.is_empty() {
                body = body.child(
                    text(s.status.clone())
                        .font(type_::LABEL)
                        .color(c("#c05555")),
                );
            }
            if s.install_finished {
                footer_buttons.push(
                    primary_button("done-finish", "Finish")
                        .on_press(|_s: &mut State, tx: &mut Tx| tx.quit()),
                );
            }
        }
        Page::Uninstalled => {
            body = body
                .child(el().h(18.0))
                .child(text("Honcha uninstalled").font(rune::tok::TextStyle::new(20.0, 600.0)).color(c(INK)))
                .child(
                    text("Your notes data was not touched. You can reinstall anytime from the setup file.")
                        .font(type_::BODY)
                        .color(c(MUTED))
                        .wrap()
                        .shrink(),
                );
            footer_buttons.push(
                primary_button("done-finish", "Finish")
                    .on_press(|_s: &mut State, tx: &mut Tx| tx.quit()),
            );
        }
    }

    let mut footer = row()
        .key("footer")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().grow(1.0));
    for button in footer_buttons {
        footer = footer.child(button);
    }

    let maximized_icon = if maximized {
        ChromeIcon::Restore
    } else {
        ChromeIcon::Maximize
    };
    col()
        .key("root")
        .w_full()
        .h_full()
        .radius(outer)
        .clip_rounded(outer)
        .border(0.5, c(WINDOW_BORDER))
        .fill(c(BG))
        .child(
            row()
                .key("header")
                .window_drag()
                .w_full()
                .px(14.0)
                .py(14.0)
                .gap(10.0)
                .center_y()
                .child(text("Honcha Setup").font(type_::BODY).color(c(MUTED)))
                .child(el().grow(1.0))
                .child(
                    row()
                        .key("caption-pill")
                        .radius(15.0)
                        .clip_rounded(15.0)
                        .fill(c(CARD))
                        .child(caption_button_tx(ChromeIcon::Minimize, "Minimize", |tx| {
                            tx.minimize()
                        }))
                        .child(caption_button_tx(maximized_icon, "Maximize", |tx| {
                            tx.toggle_maximized()
                        }))
                        .child(caption_button_tx(ChromeIcon::Close, "Close", |tx| {
                            tx.quit()
                        })),
                ),
        )
        .child(body)
        .child(
            el().key("footer-wrap")
                .w_full()
                .px(24.0)
                .pb(20.0)
                .child(footer),
        )
}

#[derive(Clone, Copy)]
enum ChromeIcon {
    Minimize,
    Maximize,
    Restore,
    Close,
}

fn chrome_icon(icon: ChromeIcon) -> El {
    let stroke = c(MUTED);
    let shape = match icon {
        ChromeIcon::Minimize => {
            rune::Shape::new().line([3.0, 7.0], [11.0, 7.0], 1.2, rune::LineCap::Butt, stroke)
        }
        ChromeIcon::Maximize => rune::Shape::new().stroke(
            [
                [3.0, 3.0],
                [11.0, 3.0],
                [11.0, 11.0],
                [3.0, 11.0],
                [3.0, 3.0],
            ],
            1.2,
            stroke,
        ),
        ChromeIcon::Restore => rune::Shape::new()
            .stroke(
                [[3.0, 4.5], [9.5, 4.5], [9.5, 11.0], [3.0, 11.0], [3.0, 4.5]],
                1.2,
                stroke,
            )
            .stroke([[5.0, 2.0], [12.0, 2.0], [12.0, 9.0]], 1.2, stroke),
        ChromeIcon::Close => rune::Shape::new()
            .line([4.0, 4.0], [10.0, 10.0], 1.2, rune::LineCap::Butt, stroke)
            .line([10.0, 4.0], [4.0, 10.0], 1.2, rune::LineCap::Butt, stroke),
    };
    rune::canvas(shape.view_box(14.0, 14.0)).size(14.0, 14.0)
}

fn caption_button_tx(
    icon: ChromeIcon,
    label: &'static str,
    handler: impl Fn(&mut Tx) + 'static,
) -> El {
    el().key(label)
        .role("button")
        .label(label)
        .size(30.0, 30.0)
        .center()
        .hover_fill(c("#d5dade"))
        .on_press(move |_s: &mut State, tx: &mut Tx| handler(tx))
        .child(chrome_icon(icon))
}

fn main() {
    let spec = AppSpec {
        min_size: Some((460.0, 380.0)),
        families: ("Segoe UI", "Consolas"),
        scenes: &[
            ("welcome", |_s: &mut State| {}),
            ("options", |s: &mut State| {
                s.page = Page::Options;
            }),
        ],
        ..AppSpec::new("Honcha Setup", (520.0, 430.0), init_state, view)
    };
    let app = App::new(spec);
    let handle = app.handle();
    let ready_handle = handle.clone();
    app.titlebar(rune::Titlebar::new(58.0).controls(false))
        .window_options(
            WindowOptions::default()
                .transparent(true)
                .min_size((460.0, 380.0)),
        )
        .on_ready(move |_| {
            ready_handle.update(|s: &mut State, tx: &mut Tx| {
                if s.auto && !s.auto_started {
                    s.auto_started = true;
                    s.begin_install(tx);
                }
            });
        })
        .init(move || {
            let mut s = init_state();
            s.handle = Some(handle.clone());
            s
        })
        .run();
}
