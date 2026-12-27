#[cfg(any(windows, test))]
mod keyboard;
#[cfg(windows)]
mod panel;
pub mod snip;
pub use snip::SnipImage;
use std::sync::mpsc::{self, Receiver};

#[derive(Debug)]
pub enum NativeEvent {
    Captured(String, String),
    Show,
    Toggle,
    Quit,
    CaptureRequest(isize),
    Status(String),
    Attention(String),
}
#[derive(Clone, Copy, Debug)]
pub enum WindowAction {
    Minimize,
    ToggleMaximize,
    Close,
    Move,
}
pub struct Native {
    pub events: Receiver<NativeEvent>,
}
impl Native {
    /// Helper mode returns before opening the note store, instance lock, or UI.
    pub fn run_capture_helper() -> bool {
        #[cfg(windows)]
        {
            windows_impl::run_capture_helper()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
    pub fn start() -> Self {
        let (sender, events) = mpsc::channel();
        #[cfg(windows)]
        windows_impl::start(sender);
        #[cfg(not(windows))]
        let _ = sender;
        Self { events }
    }
    /// Registers a callback invoked after every queued `NativeEvent` so a sleeping
    /// UI event loop (for example while the window is hidden in the tray) wakes to
    /// drain the event channel. Also calls `waker` once immediately to flush any
    /// event queued during startup before the callback was installed.
    pub fn set_waker(waker: impl Fn() + Send + Sync + 'static) {
        #[cfg(windows)]
        windows_impl::set_waker(waker);
        #[cfg(not(windows))]
        let _ = waker;
    }
    pub fn gestures(&self, settings: &crate::model::Settings) {
        #[cfg(windows)]
        windows_impl::configure_gestures(settings);
        #[cfg(not(windows))]
        let _ = settings;
    }
    pub fn capture(&self, source: isize) {
        #[cfg(windows)]
        windows_impl::capture_async(source);
        #[cfg(not(windows))]
        let _ = source;
    }
    pub fn is_focused(&self) -> bool {
        #[cfg(windows)]
        {
            windows_impl::is_focused()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
    pub fn paste(&self) {
        #[cfg(windows)]
        windows_impl::paste();
    }
    pub fn hide(&self) {
        #[cfg(windows)]
        windows_impl::hide();
    }
    /// Hides the main window without spawning focus-return to the previous app
    /// (used right before showing our own topmost screen-snip overlay).
    pub fn hide_silent(&self) {
        #[cfg(windows)]
        windows_impl::hide_silent();
    }
    pub fn show(&self) {
        #[cfg(windows)]
        windows_impl::show();
    }
    pub fn show_current() {
        #[cfg(windows)]
        windows_impl::show();
    }
    pub fn hide_current() {
        #[cfg(windows)]
        windows_impl::hide();
    }
    pub fn pin(&self, enabled: bool) {
        #[cfg(windows)]
        windows_impl::pin(enabled);
        #[cfg(not(windows))]
        let _ = enabled;
    }
    /// Records the configured global chords before the hotkey thread starts.
    pub fn configure_hotkeys(settings: &crate::model::Settings) {
        #[cfg(windows)]
        windows_impl::configure_hotkeys(settings);
        #[cfg(not(windows))]
        let _ = settings;
    }
    /// Re-registers one global chord (id 1 capture, 2 summon), restoring `old` on failure.
    pub fn set_hotkey(
        id: i32,
        new: crate::model::Hotkey,
        old: crate::model::Hotkey,
    ) -> anyhow::Result<()> {
        #[cfg(windows)]
        {
            windows_impl::apply_hotkey(id, new, old)
        }
        #[cfg(not(windows))]
        {
            let _ = (id, new, old);
            Ok(())
        }
    }
    /// Registers or removes the per-user Run entry that launches this executable at login.
    pub fn set_autostart(enabled: bool) -> anyhow::Result<()> {
        #[cfg(windows)]
        {
            windows_impl::set_autostart(enabled)
        }
        #[cfg(not(windows))]
        {
            let _ = enabled;
            Ok(())
        }
    }
    #[cfg(windows)]
    pub fn window_action(handle: isize, action: WindowAction) -> anyhow::Result<()> {
        windows_impl::window_action(handle, action)
    }
    #[cfg(windows)]
    pub fn capture_from_window(
        executable: &std::path::Path,
        handle: isize,
        timeout: std::time::Duration,
    ) -> anyhow::Result<(String, String)> {
        windows_impl::capture_worker(
            executable,
            windows::Win32::Foundation::HWND(handle as *mut _),
            timeout,
        )
    }
    pub fn animations_enabled() -> bool {
        #[cfg(windows)]
        {
            use windows::{Win32::UI::WindowsAndMessaging::*, core::BOOL};
            let mut enabled = BOOL(1);
            unsafe {
                let _ = SystemParametersInfoW(
                    SPI_GETCLIENTAREAANIMATION,
                    0,
                    Some((&mut enabled as *mut BOOL).cast()),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                );
            }
            enabled.as_bool()
        }
        #[cfg(not(windows))]
        true
    }
    /// Reads Windows app theme preference (read-only). Returns `false` on non-Windows or error.
    pub fn system_dark_mode() -> bool {
        #[cfg(windows)]
        {
            windows_impl::system_dark_mode()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
    /// Launches an interactive region snip overlay across the virtual screen.
    pub fn snip_region() -> anyhow::Result<Option<SnipImage>> {
        snip::snip_region()
    }
    #[cfg(windows)]
    pub fn bind_window(handle: isize) {
        windows_impl::bind_window(handle);
    }
    /// Disables DWM's native non-client frame so transparent custom-frame windows
    /// do not draw a stray Win11 8 px border/shadow outside Rune's own clipped shell.
    #[cfg(windows)]
    pub fn disable_native_frame(handle: isize) {
        windows_impl::disable_native_frame(handle);
    }
    /// Whether the window's Win32 rectangle currently fills its monitor's work
    /// area. Used instead of Rune's cached maximize flag so a stale fullscreen
    /// transition cannot leave a normal window square or mislabel its button.
    #[cfg(windows)]
    pub fn window_fills_work_area(handle: isize) -> bool {
        windows_impl::window_fills_work_area(handle)
    }
    #[cfg(windows)]
    pub fn set_panel_owner(handle: isize) -> anyhow::Result<()> {
        windows_impl::set_panel_owner(handle)
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::{
        NativeEvent, WindowAction,
        keyboard::{ShiftSide, TapDetector},
        panel,
    };
    use anyhow::{Context, Result, bail, ensure};
    use std::{
        io::Read,
        os::windows::process::CommandExt,
        path::Path,
        process::{Command, Stdio},
        sync::{
            Mutex, OnceLock,
            atomic::{AtomicBool, AtomicIsize, Ordering},
            mpsc::Sender,
        },
        thread,
        time::{Duration, Instant},
    };
    use windows::{
        Win32::{
            Foundation::{
                GlobalFree, HANDLE, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
            },
            Graphics::Dwm::{
                DWM_WINDOW_CORNER_PREFERENCE, DWMNCRENDERINGPOLICY, DWMNCRP_DISABLED,
                DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
                DwmSetWindowAttribute,
            },
            Graphics::Gdi::{
                BITMAP, CopyEnhMetaFileW, CopyMetaFileW, CreateBitmap, CreatePalette,
                DeleteEnhMetaFile, DeleteMetaFile, DeleteObject, GetBitmapBits, GetEnhMetaFileBits,
                GetMetaFileBitsEx, GetMonitorInfoW, GetObjectW, GetPaletteEntries, HBITMAP,
                HENHMETAFILE, HGDIOBJ, HPALETTE, LOGPALETTE, MONITOR_DEFAULTTONEAREST, MONITORINFO,
                MonitorFromWindow, PALETTEENTRY,
            },
            System::{
                Com::{
                    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                    CoUninitialize,
                },
                DataExchange::{
                    CloseClipboard, CountClipboardFormats, EmptyClipboard, EnumClipboardFormats,
                    GetClipboardData, GetClipboardSequenceNumber, METAFILEPICT, OpenClipboard,
                    SetClipboardData,
                },
                Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode},
                LibraryLoader::GetModuleHandleW,
                Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
                Registry::{
                    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD,
                    REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW,
                    RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
                },
                Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId},
            },
            UI::{
                Accessibility::{
                    CUIAutomation, HWINEVENTHOOK, IUIAutomation, IUIAutomationTextPattern,
                    SetWinEventHook, UIA_TextPatternId, UnhookWinEvent,
                },
                Input::KeyboardAndMouse::{
                    GetAsyncKeyState, HOT_KEY_MODIFIERS, INPUT, INPUT_0, INPUT_KEYBOARD,
                    KEYBDINPUT, KEYEVENTF_KEYUP, RegisterHotKey, ReleaseCapture, SendInput,
                    UnregisterHotKey, VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_SHIFT,
                },
                Shell::{
                    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
                    Shell_NotifyIconW,
                },
                WindowsAndMessaging::*,
            },
        },
        core::{Interface, PCWSTR, w},
    };
    static SENDER: OnceLock<Sender<NativeEvent>> = OnceLock::new();
    static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
    static PREVIOUS: AtomicIsize = AtomicIsize::new(0);
    static APP_WINDOW: AtomicIsize = AtomicIsize::new(0);
    static TRAY_WINDOW: AtomicIsize = AtomicIsize::new(0);
    static HOTKEY_CONFIG: Mutex<Option<(crate::model::Hotkey, crate::model::Hotkey)>> =
        Mutex::new(None);
    static BUSY: AtomicBool = AtomicBool::new(false);
    fn covers_work_area(rect: RECT, work: RECT) -> bool {
        let tol = 2;
        rect.left <= work.left + tol
            && rect.top <= work.top + tol
            && rect.right >= work.right - tol
            && rect.bottom >= work.bottom - tol
    }
    fn fills_work_area(hwnd: HWND) -> bool {
        if !own(hwnd) {
            return false;
        }
        unsafe {
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return false;
            }
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if monitor.0.is_null() {
                return false;
            }
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return false;
            }
            covers_work_area(rect, info.rcWork)
        }
    }
    pub fn window_fills_work_area(handle: isize) -> bool {
        fills_work_area(HWND(handle as *mut _))
    }
    pub fn window_action(handle: isize, action: WindowAction) -> Result<()> {
        let hwnd = HWND(handle as *mut _);
        ensure!(own(hwnd), "Window does not belong to Honcha");
        unsafe {
            let command = match action {
                WindowAction::Minimize => SC_MINIMIZE,
                WindowAction::ToggleMaximize => {
                    // A stale maximize style after leaving fullscreen reports
                    // IsZoomed with a small rect; treat only a window covering
                    // its work area as maximized so the click still maximizes.
                    if IsZoomed(hwnd).as_bool() && fills_work_area(hwnd) {
                        SC_RESTORE
                    } else {
                        SC_MAXIMIZE
                    }
                }
                WindowAction::Close => SC_CLOSE,
                WindowAction::Move => {
                    // GPUI's client mouse handler may have captured the pointer.
                    // Let Windows own the move loop after this event returns.
                    let _ = ReleaseCapture();
                    SC_MOVE | HTCAPTION
                }
            };
            PostMessageW(
                Some(hwnd),
                WM_SYSCOMMAND,
                WPARAM(command as usize),
                LPARAM(0),
            )?;
        }
        Ok(())
    }
    fn apply_window_icon(hwnd: HWND) {
        unsafe {
            let module = GetModuleHandleW(None).unwrap_or_default();
            let instance = HINSTANCE(module.0);
            let small_w = GetSystemMetrics(SM_CXSMICON);
            let small_h = GetSystemMetrics(SM_CYSMICON);
            if let Ok(small) = LoadImageW(
                Some(instance),
                PCWSTR(1 as _),
                IMAGE_ICON,
                small_w,
                small_h,
                LR_SHARED,
            ) {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_SMALL as usize)),
                    Some(LPARAM(small.0 as isize)),
                );
            }
            let big_w = GetSystemMetrics(SM_CXICON);
            let big_h = GetSystemMetrics(SM_CYICON);
            if let Ok(big) = LoadImageW(
                Some(instance),
                PCWSTR(1 as _),
                IMAGE_ICON,
                big_w,
                big_h,
                LR_SHARED,
            ) {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_BIG as usize)),
                    Some(LPARAM(big.0 as isize)),
                );
            }
        }
    }
    pub fn disable_native_frame(handle: isize) {
        let hwnd = HWND(handle as *mut _);
        if !own(hwnd) {
            return;
        }
        apply_window_icon(hwnd);
        let policy = DWMNCRP_DISABLED;
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_NCRENDERING_POLICY,
                (&policy as *const DWMNCRENDERINGPOLICY).cast(),
                std::mem::size_of::<DWMNCRENDERINGPOLICY>() as u32,
            )
        };
        let corner = DWMWCP_DONOTROUND;
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            )
        };
    }
    pub fn bind_window(handle: isize) {
        let hwnd = HWND(handle as *mut _);
        if !own(hwnd) {
            return;
        }
        APP_WINDOW.store(handle, Ordering::Relaxed);
        // The Rune window is created as a layered tool window, which keeps it off
        // the taskbar entirely. Give it a taskbar button (WS_EX_APPWINDOW) so the
        // taskbar icon's right-click system menu works like the GPUI build.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let next = (ex & !WS_EX_TOOLWINDOW.0) | WS_EX_APPWINDOW.0;
            if next != ex {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next as isize);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                );
            }
        }
        // DirectComposition owns the visible shape through premultiplied alpha.
        // A GDI window region would add a separate integer-coordinate mask.
    }
    pub fn set_panel_owner(handle: isize) -> Result<()> {
        let hwnd = HWND(handle as *mut _);
        let panel = HWND(APP_WINDOW.load(Ordering::Relaxed) as *mut _);
        ensure!(
            own(hwnd) && own(panel) && hwnd != panel,
            "Invalid owned window"
        );
        unsafe {
            // A Win32 owned window stays above its owner, including a pinned
            // notes panel. This does not replace the root panel's HWND.
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, panel.0 as isize);
            ensure!(
                GetWindow(hwnd, GW_OWNER)? == panel,
                "Could not set window owner"
            );
        }
        Ok(())
    }
    static TAPS: OnceLock<Mutex<TapDetector>> = OnceLock::new();
    pub fn set_waker(waker: impl Fn() + Send + Sync + 'static) {
        let _ = WAKER.set(Box::new(waker));
        if let Some(wake) = WAKER.get() {
            wake();
        }
    }
    fn dispatch_event(
        sender: Option<&Sender<NativeEvent>>,
        waker: Option<&dyn Fn()>,
        event: NativeEvent,
    ) {
        if let Some(sender) = sender {
            let _ = sender.send(event);
        }
        if let Some(wake) = waker {
            wake();
        }
    }
    fn output(event: NativeEvent) {
        dispatch_event(SENDER.get(), WAKER.get().map(|w| &**w as &dyn Fn()), event);
    }
    fn own(hwnd: HWND) -> bool {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            pid == GetCurrentProcessId()
        }
    }
    fn pressed(key: VIRTUAL_KEY) -> bool {
        unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
    }
    fn wait_modifiers() -> Result<()> {
        for _ in 0..35 {
            if !pressed(VK_CONTROL) && !pressed(VK_SHIFT) && !pressed(VK_MENU) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(30));
        }
        bail!("Release Ctrl, Alt, and Shift and try again")
    }
    unsafe extern "system" fn foreground(
        _: HWINEVENTHOOK,
        _: u32,
        hwnd: HWND,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        // Observe only. Changing z-order inside a foreground hook can reenter
        // GPUI while it is updating/activating a window. SetWindowPos in pin()
        // already maintains the panel's topmost state; owned settings follows it.
        if !hwnd.0.is_null() && !own(hwnd) {
            PREVIOUS.store(hwnd.0 as isize, Ordering::Relaxed);
        }
    }
    unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if code >= 0 {
            let event = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
            let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            if down {
                panel::input_changed();
            }
            if event.flags.0 & 0x10 == 0 {
                let up = matches!(wp.0 as u32, WM_KEYUP | WM_SYSKEYUP);
                if (down || up)
                    && let Some(taps) = TAPS.get()
                {
                    let side = match event.vkCode {
                        0xa0 => Some(ShiftSide::Left),
                        0xa1 => Some(ShiftSide::Right),
                        _ => None,
                    };
                    let gesture = taps.try_lock().ok().and_then(|mut taps| {
                        taps.key(
                            side,
                            down,
                            pressed(VK_CONTROL) || pressed(VK_MENU),
                            Instant::now(),
                        )
                    });
                    match gesture {
                        Some(ShiftSide::Left) => {
                            let source = unsafe { GetForegroundWindow() };
                            if !own(source) {
                                output(NativeEvent::CaptureRequest(source.0 as isize));
                            }
                        }
                        Some(ShiftSide::Right) => output(NativeEvent::Toggle),
                        None => {}
                    }
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wp, lp) }
    }
    unsafe extern "system" fn mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if code >= 0
            && matches!(
                wp.0 as u32,
                WM_LBUTTONDOWN
                    | WM_RBUTTONDOWN
                    | WM_MBUTTONDOWN
                    | WM_XBUTTONDOWN
                    | WM_MOUSEWHEEL
                    | WM_MOUSEHWHEEL
            )
        {
            panel::input_changed();
        }
        unsafe { CallNextHookEx(None, code, wp, lp) }
    }
    fn send_control(key: u16) -> Result<()> {
        let input: Vec<INPUT> = [
            (VK_CONTROL.0, false),
            (key, false),
            (key, true),
            (VK_CONTROL.0, true),
        ]
        .into_iter()
        .map(|(vk, up)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        Default::default()
                    },
                    ..Default::default()
                },
            },
        })
        .collect();
        ensure!(
            unsafe { SendInput(&input, std::mem::size_of::<INPUT>() as i32) } == 4,
            "Windows blocked input. Use clipboard capture for administrator apps"
        );
        Ok(())
    }
    fn send_control_shift(key: u16) -> Result<()> {
        let input: Vec<INPUT> = [
            (VK_CONTROL.0, false),
            (VK_SHIFT.0, false),
            (key, false),
            (key, true),
            (VK_SHIFT.0, true),
            (VK_CONTROL.0, true),
        ]
        .into_iter()
        .map(|(vk, up)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        Default::default()
                    },
                    ..Default::default()
                },
            },
        })
        .collect();
        ensure!(
            unsafe { SendInput(&input, std::mem::size_of::<INPUT>() as i32) } == 6,
            "Windows blocked input. Use clipboard capture for administrator apps"
        );
        Ok(())
    }
    fn window_class(hwnd: HWND) -> String {
        let mut buf = [0u16; 256];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..len.max(0) as usize])
    }
    fn is_terminal(hwnd: HWND) -> bool {
        let class = window_class(hwnd);
        class == "CASCADIA_HOSTING_WINDOW_CLASS"
            || class == "ConsoleWindowClass"
            || class == "PseudoConsoleWindow"
            || class.contains("CASCADIA")
            || class.contains("Console")
    }
    fn focused_in(source: HWND) -> HWND {
        let thread = unsafe { GetWindowThreadProcessId(source, None) };
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(thread, &mut info) }.is_ok() && !info.hwndFocus.0.is_null() {
            info.hwndFocus
        } else {
            source
        }
    }
    fn focus_source(source: HWND) {
        let mut pid = 0;
        let target = unsafe { GetWindowThreadProcessId(source, Some(&mut pid)) };
        let self_thread = unsafe { GetCurrentThreadId() };
        unsafe {
            let _ = AttachThreadInput(self_thread, target, true);
            let _ = ShowWindow(source, SW_SHOW);
            let _ = BringWindowToTop(source);
            let _ = SetForegroundWindow(source);
            SwitchToThisWindow(source, true);
            let _ = AttachThreadInput(self_thread, target, false);
        }
    }
    fn wait_clipboard_change(before: u32) {
        for _ in 0..35 {
            thread::sleep(Duration::from_millis(25));
            if unsafe { GetClipboardSequenceNumber() } != before {
                break;
            }
        }
    }
    fn copy_selection(source: HWND) -> Result<()> {
        let target = focused_in(source);
        unsafe {
            let _ = SendMessageW(target, WM_COPY, Some(WPARAM(0)), Some(LPARAM(0)));
            if target != source {
                let _ = SendMessageW(source, WM_COPY, Some(WPARAM(0)), Some(LPARAM(0)));
            }
        }
        Ok(())
    }
    fn clipboard_text() -> Result<String> {
        unsafe {
            OpenClipboard(None)?;
            let result = (|| {
                let handle = GetClipboardData(13)?;
                let global = HGLOBAL(handle.0);
                let ptr = GlobalLock(global) as *const u16;
                ensure!(!ptr.is_null(), "Clipboard is unavailable");
                let count = (GlobalSize(global) / 2).min(200001);
                let bytes = std::slice::from_raw_parts(ptr, count);
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(count);
                let text = String::from_utf16_lossy(&bytes[..end]);
                let _ = GlobalUnlock(global);
                Ok(text)
            })();
            let _ = CloseClipboard();
            result
        }
    }
    struct ClipboardLock;
    impl ClipboardLock {
        fn open(owner: Option<HWND>) -> Result<Self> {
            for _ in 0..20 {
                if unsafe { OpenClipboard(owner) }.is_ok() {
                    return Ok(Self);
                }
                thread::sleep(Duration::from_millis(15));
            }
            bail!("Clipboard is busy; try capturing again")
        }
    }
    impl Drop for ClipboardLock {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }
    struct ClipboardData {
        format: u32,
        handle: HANDLE,
    }
    impl Drop for ClipboardData {
        fn drop(&mut self) {
            if self.handle.0.is_null() {
                return;
            }
            unsafe {
                match self.format {
                    2 | 9 | 130 => {
                        let _ = DeleteObject(HGDIOBJ(self.handle.0));
                    }
                    14 | 142 => {
                        let _ = DeleteEnhMetaFile(Some(HENHMETAFILE(self.handle.0)));
                    }
                    3 | 131 => {
                        let global = HGLOBAL(self.handle.0);
                        let picture = GlobalLock(global) as *const METAFILEPICT;
                        if !picture.is_null() {
                            let _ = DeleteMetaFile((*picture).hMF);
                            let _ = GlobalUnlock(global);
                        }
                        let _ = GlobalFree(Some(global));
                    }
                    _ => {
                        let _ = GlobalFree(Some(HGLOBAL(self.handle.0)));
                    }
                }
            }
        }
    }
    fn duplicate_memory(original: HANDLE, limit: usize) -> Result<(HANDLE, usize)> {
        unsafe {
            let global = HGLOBAL(original.0);
            let length = GlobalSize(global);
            ensure!(
                length > 0 && length <= limit,
                "Clipboard allocation is unavailable or too large"
            );
            let source = GlobalLock(global);
            ensure!(!source.is_null(), "Clipboard allocation cannot be read");
            let copied = (|| {
                let copy = GlobalAlloc(GMEM_MOVEABLE, length)?;
                let target = GlobalLock(copy);
                if target.is_null() {
                    let _ = GlobalFree(Some(copy));
                    bail!("Clipboard backup allocation cannot be written");
                }
                std::ptr::copy_nonoverlapping(source.cast::<u8>(), target.cast::<u8>(), length);
                let _ = GlobalUnlock(copy);
                Ok((HANDLE(copy.0), length))
            })();
            let _ = GlobalUnlock(global);
            copied
        }
    }
    fn duplicate_clipboard_data(
        format: u32,
        original: HANDLE,
        limit: usize,
    ) -> Result<(ClipboardData, usize)> {
        // Clipboard formats are not interchangeable handles. Follow Win32's
        // memory ownership rules and copy GDI objects using their own APIs.
        ensure!(
            !(0x0200..=0x02ff).contains(&format) && format != 128,
            "This clipboard contains application-owned data; use Capture clipboard instead"
        );
        let (handle, bytes) = unsafe {
            match format {
                2 | 130 => {
                    let mut bitmap = BITMAP::default();
                    ensure!(
                        GetObjectW(
                            HGDIOBJ(original.0),
                            std::mem::size_of::<BITMAP>() as i32,
                            Some((&mut bitmap as *mut BITMAP).cast())
                        ) != 0,
                        "Could not read clipboard bitmap"
                    );
                    let bytes = (bitmap.bmWidth.unsigned_abs() as usize)
                        .saturating_mul(bitmap.bmHeight.unsigned_abs() as usize)
                        .saturating_mul(4);
                    ensure!(bytes <= limit, "Clipboard bitmap is too large");
                    let mut bits = vec![0u8; bytes];
                    ensure!(
                        GetBitmapBits(HBITMAP(original.0), bytes as i32, bits.as_mut_ptr().cast())
                            == bytes as i32,
                        "Could not copy clipboard bitmap"
                    );
                    let copy = CreateBitmap(
                        bitmap.bmWidth,
                        bitmap.bmHeight,
                        u32::from(bitmap.bmPlanes),
                        u32::from(bitmap.bmBitsPixel),
                        Some(bits.as_ptr().cast()),
                    );
                    ensure!(!copy.0.is_null(), "Could not back up clipboard bitmap");
                    (HANDLE(copy.0), bytes)
                }
                9 => {
                    let palette = HPALETTE(original.0);
                    let count = GetPaletteEntries(palette, 0, None) as usize;
                    let bytes = 4 + count.saturating_mul(std::mem::size_of::<PALETTEENTRY>());
                    ensure!(
                        (1..=65535).contains(&count) && bytes <= limit,
                        "Clipboard palette is unavailable or too large"
                    );
                    let mut memory = vec![0u32; bytes.div_ceil(4)];
                    let description = memory.as_mut_ptr().cast::<LOGPALETTE>();
                    (*description).palVersion = 0x300;
                    (*description).palNumEntries = count as u16;
                    let entries = std::slice::from_raw_parts_mut(
                        std::ptr::addr_of_mut!((*description).palPalEntry).cast::<PALETTEENTRY>(),
                        count,
                    );
                    ensure!(
                        GetPaletteEntries(palette, 0, Some(entries)) as usize == count,
                        "Could not read clipboard palette"
                    );
                    let copy = CreatePalette(description);
                    ensure!(!copy.0.is_null(), "Could not back up clipboard palette");
                    (HANDLE(copy.0), bytes)
                }
                14 | 142 => {
                    let original = HENHMETAFILE(original.0);
                    let bytes = GetEnhMetaFileBits(original, None) as usize;
                    ensure!(
                        bytes > 0 && bytes <= limit,
                        "Clipboard metafile is unavailable or too large"
                    );
                    let copy = CopyEnhMetaFileW(original, None);
                    ensure!(!copy.0.is_null(), "Could not back up clipboard metafile");
                    (HANDLE(copy.0), bytes)
                }
                3 | 131 => {
                    let (handle, length) = duplicate_memory(original, limit)?;
                    let global = HGLOBAL(handle.0);
                    let result = (|| {
                        ensure!(
                            length >= std::mem::size_of::<METAFILEPICT>(),
                            "Invalid clipboard metafile"
                        );
                        let picture = GlobalLock(global).cast::<METAFILEPICT>();
                        ensure!(!picture.is_null(), "Could not lock clipboard metafile");
                        let copied = (|| {
                            let bytes = GetMetaFileBitsEx((*picture).hMF, 0, None) as usize;
                            ensure!(
                                bytes > 0 && bytes <= limit - length,
                                "Clipboard metafile is unavailable or too large"
                            );
                            let copy = CopyMetaFileW((*picture).hMF, None);
                            ensure!(!copy.0.is_null(), "Could not back up clipboard metafile");
                            (*picture).hMF = copy;
                            Ok((handle, length + bytes))
                        })();
                        let _ = GlobalUnlock(global);
                        copied
                    })();
                    if result.is_err() {
                        let _ = GlobalFree(Some(global));
                    }
                    result?
                }
                _ => duplicate_memory(original, limit)?,
            }
        };
        Ok((ClipboardData { format, handle }, bytes))
    }
    struct ClipboardSnapshot {
        entries: Vec<ClipboardData>,
        owner: HWND,
    }
    impl ClipboardSnapshot {
        fn take() -> Result<Self> {
            let owner = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!(""),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    None,
                    None,
                )?
            };
            let mut snapshot = Self {
                entries: vec![],
                owner,
            };
            let _clipboard = ClipboardLock::open(None)?;
            ensure!(
                unsafe { CountClipboardFormats() } <= 128,
                "Too many clipboard formats to back up safely"
            );
            let mut format = 0;
            let mut size = 0usize;
            loop {
                format = unsafe { EnumClipboardFormats(format) };
                if format == 0 {
                    break;
                }
                eprintln!("capture: backing up clipboard format {format}");
                let original = unsafe { GetClipboardData(format)? };
                let (copy, bytes) =
                    duplicate_clipboard_data(format, original, 64 * 1024 * 1024 - size)?;
                size += bytes;
                snapshot.entries.push(copy);
            }
            Ok(snapshot)
        }
        fn restore(&mut self, expected_sequence: u32) -> Result<()> {
            let _clipboard = ClipboardLock::open(Some(self.owner))?;
            // Never replace a newer clipboard update made by the user.
            if unsafe { GetClipboardSequenceNumber() } != expected_sequence {
                return Ok(());
            }
            unsafe {
                EmptyClipboard()?;
            }
            for entry in &mut self.entries {
                unsafe {
                    SetClipboardData(entry.format, Some(entry.handle))?;
                }
                // Windows owns the allocation after SetClipboardData succeeds.
                entry.handle = HANDLE::default();
            }
            Ok(())
        }
    }
    impl Drop for ClipboardSnapshot {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.owner);
            }
        }
    }
    const MAX_CAPTURE_BYTES: usize = 800000;
    const MAX_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;
    #[derive(serde::Serialize, serde::Deserialize)]
    #[serde(tag = "status", rename_all = "snake_case")]
    enum CaptureResponse {
        Captured { text: String, source: String },
        Unavailable,
        Error { message: String },
    }
    struct AutomationSelection {
        password: bool,
        text: Option<String>,
    }
    fn automation_selection() -> Result<AutomationSelection> {
        // UI Automation clients should use a dedicated MTA apartment.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        let result = (|| unsafe {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let element = automation.GetFocusedElement()?;
            if element.CurrentIsPassword()?.as_bool() {
                return Ok(AutomationSelection {
                    password: true,
                    text: None,
                });
            }
            let pattern = match element
                .GetCurrentPattern(UIA_TextPatternId)
                .and_then(|p| p.cast::<IUIAutomationTextPattern>())
            {
                Ok(pattern) => pattern,
                Err(_) => {
                    return Ok(AutomationSelection {
                        password: false,
                        text: None,
                    });
                }
            };
            let ranges = pattern.GetSelection()?;
            let count = ranges.Length()?;
            ensure!((0..=64).contains(&count), "Too many selected text ranges");
            let mut text = String::new();
            for i in 0..count {
                let value = ranges.GetElement(i)?.GetText(200000)?.to_string();
                if !value.trim().is_empty() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&value);
                    ensure!(
                        text.len() <= MAX_CAPTURE_BYTES,
                        "Selected text is too large"
                    );
                }
            }
            Ok(AutomationSelection {
                password: false,
                text: (!text.is_empty()).then_some(text),
            })
        })();
        // All UIA interfaces drop before their apartment is uninitialized.
        unsafe {
            CoUninitialize();
        }
        result
    }
    fn capture(
        source: HWND,
        source_pid: u32,
        parent_pid: u32,
        clipboard: bool,
    ) -> Result<Option<(String, String)>> {
        wait_modifiers()?;
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(source, Some(&mut pid));
        }
        ensure!(
            pid == source_pid && pid != parent_pid && !own(source),
            "Select text in another app first"
        );
        if unsafe { GetForegroundWindow() } != source {
            focus_source(source);
            thread::sleep(Duration::from_millis(40));
        }
        let foreground = unsafe { GetForegroundWindow() } == source;
        let mut title = [0u16; 512];
        let len = unsafe { GetWindowTextW(source, &mut title) };
        let title = String::from_utf16_lossy(&title[..len.max(0) as usize]);
        if !clipboard {
            if !foreground {
                eprintln!("capture: UI Automation unavailable");
                return Ok(None);
            }
            eprintln!("capture: UI Automation query");
            if let Ok(selection) = automation_selection() {
                ensure!(!selection.password, "Password fields are not captured");
                if let Some(text) = selection.text {
                    ensure!(
                        unsafe { GetForegroundWindow() } == source,
                        "The source app changed; capture again"
                    );
                    return Ok(Some((text, title)));
                }
            }
            // The parent starts a fresh helper for Win32 clipboard fallback.
            // Never reuse a process that loaded a UI Automation provider.
            eprintln!("capture: UI Automation unavailable");
            return Ok(None);
        }
        eprintln!("capture: clipboard fallback in fresh helper");
        let result = (|| -> Result<String> {
            eprintln!("capture: clipboard backup");
            let mut previous = ClipboardSnapshot::take()?;
            eprintln!("capture: clipboard backup complete");
            let before = unsafe { GetClipboardSequenceNumber() };
            eprintln!("capture: copying selection");
            copy_selection(source)?;
            wait_clipboard_change(before);
            if unsafe { GetClipboardSequenceNumber() } == before {
                if unsafe { GetForegroundWindow() } != source {
                    focus_source(source);
                    thread::sleep(Duration::from_millis(40));
                }
                ensure!(
                    unsafe { GetForegroundWindow() } == source,
                    "The source app changed; capture again"
                );
                if is_terminal(source) {
                    eprintln!("capture: sending Ctrl+Shift+C");
                    send_control_shift(0x43)?;
                } else {
                    eprintln!("capture: sending Ctrl+C");
                    send_control(0x43)?;
                }
                wait_clipboard_change(before);
            }
            let after = unsafe { GetClipboardSequenceNumber() };
            ensure!(
                after != before,
                "No selected text found. Copy it first, then use Capture clipboard"
            );
            eprintln!("capture: reading copied text");
            let text = clipboard_text();
            eprintln!("capture: clipboard restoration");
            previous.restore(after)?;
            let text = text?;
            ensure!(!text.trim().is_empty(), "No text found in selection");
            ensure!(
                text.len() <= MAX_CAPTURE_BYTES,
                "Selected text is too large"
            );
            Ok(text)
        })();
        result.map(|text| Some((text, title)))
    }
    pub fn run_capture_helper() -> bool {
        let args: Vec<_> = std::env::args_os().collect();
        let clipboard = match args.get(1).and_then(|arg| arg.to_str()) {
            Some("--capture-selection") => false,
            Some("--capture-clipboard-selection") => true,
            _ => return false,
        };
        unsafe {
            SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        }
        let result = (|| -> Result<()> {
            ensure!(args.len() == 6, "Invalid capture helper arguments");
            let handle: isize = args[2].to_str().context("Invalid source window")?.parse()?;
            let source_pid: u32 = args[3]
                .to_str()
                .context("Invalid source process")?
                .parse()?;
            let parent_pid: u32 = args[4].to_str().context("Invalid app process")?.parse()?;
            let response = match capture(HWND(handle as *mut _), source_pid, parent_pid, clipboard)
            {
                Ok(Some((text, source))) => CaptureResponse::Captured { text, source },
                Ok(None) => CaptureResponse::Unavailable,
                Err(error) => CaptureResponse::Error {
                    message: error.to_string(),
                },
            };
            std::fs::write(&args[5], serde_json::to_vec(&response)?)?;
            Ok(())
        })();
        if result.is_err() {
            std::process::exit(1);
        }
        true
    }
    pub(super) fn capture_worker(
        executable: &Path,
        source: HWND,
        timeout: Duration,
    ) -> Result<(String, String)> {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(source, Some(&mut pid));
        }
        ensure!(pid != 0 && !own(source), "Select text in another app first");
        let temporary = tempfile::tempdir()?;
        let deadline = Instant::now() + timeout;
        for clipboard in [false, true] {
            let remaining = deadline.saturating_duration_since(Instant::now());
            ensure!(
                !remaining.is_zero(),
                "Selection capture timed out. Copy the text manually and use Capture clipboard."
            );
            let budget = if clipboard {
                remaining
            } else {
                remaining.min(Duration::from_secs(3))
            };
            match capture_stage(executable, source, pid, clipboard, temporary.path(), budget)? {
                WorkerOutcome::Response(CaptureResponse::Captured { text, source }) => {
                    ensure!(
                        !text.trim().is_empty() && text.len() <= MAX_CAPTURE_BYTES,
                        "Invalid capture response"
                    );
                    return Ok((text, source));
                }
                WorkerOutcome::Response(CaptureResponse::Unavailable) if !clipboard => continue,
                WorkerOutcome::Response(CaptureResponse::Error { message }) => bail!("{message}"),
                WorkerOutcome::Fault(status)
                    if !clipboard
                        && matches!(
                            status.code().map(|code| code as u32),
                            Some(0xc0000374 | 0xc0000005 | 0xc0000409)
                        ) => {}
                WorkerOutcome::TimedOut if !clipboard && Instant::now() < deadline => {}
                WorkerOutcome::TimedOut => bail!(
                    "Selection capture timed out. Copy the text manually and use Capture clipboard."
                ),
                WorkerOutcome::Fault(status) => bail!(
                    "Windows {} capture failed ({status}). Copy the text manually and use Capture clipboard.",
                    if clipboard { "clipboard" } else { "selection" }
                ),
                WorkerOutcome::Response(CaptureResponse::Unavailable) => {
                    bail!("Clipboard capture is unavailable")
                }
            }
        }
        bail!("Selection capture failed")
    }
    enum WorkerOutcome {
        Response(CaptureResponse),
        Fault(std::process::ExitStatus),
        TimedOut,
    }
    fn capture_stage(
        executable: &Path,
        source: HWND,
        pid: u32,
        clipboard: bool,
        directory: &Path,
        budget: Duration,
    ) -> Result<WorkerOutcome> {
        let phase = if clipboard { "clipboard" } else { "uia" };
        let result_path = directory.join(format!("{phase}.json"));
        let diagnostics = directory.join(format!("{phase}.log"));
        let deadline = Instant::now() + budget;
        let mut child = Command::new(executable)
            .arg(if clipboard {
                "--capture-clipboard-selection"
            } else {
                "--capture-selection"
            })
            .arg((source.0 as isize).to_string())
            .arg(pid.to_string())
            .arg(unsafe { GetCurrentProcessId() }.to_string())
            .arg(&result_path)
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(std::fs::File::create(&diagnostics)?))
            .spawn()?;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
                outcome => {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Err(error) = outcome {
                        return Err(error.into());
                    }
                    return Ok(WorkerOutcome::TimedOut);
                }
            }
        };
        if !status.success() {
            return Ok(WorkerOutcome::Fault(status));
        }
        let mut bytes = Vec::new();
        std::fs::File::open(result_path)?
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_RESPONSE_BYTES,
            "Capture response is too large"
        );
        Ok(WorkerOutcome::Response(serde_json::from_slice(&bytes)?))
    }
    struct BusyCapture;
    impl Drop for BusyCapture {
        fn drop(&mut self) {
            BUSY.store(false, Ordering::SeqCst);
        }
    }
    pub fn capture_async(source: isize) {
        if BUSY.swap(true, Ordering::SeqCst) {
            return;
        }
        let launched = thread::Builder::new()
            .name("selection-capture".into())
            .spawn(move || {
                let _busy = BusyCapture;
                let result = std::panic::catch_unwind(|| {
                    let executable = std::env::current_exe()?;
                    capture_worker(&executable, HWND(source as *mut _), Duration::from_secs(8))
                });
                match result {
                    Ok(Ok((text, source))) => output(NativeEvent::Captured(text, source)),
                    Ok(Err(error)) => output(NativeEvent::Attention(error.to_string())),
                    Err(_) => output(NativeEvent::Attention(
                        "Selection capture failed; your notes are unchanged.".into(),
                    )),
                }
            });
        if launched.is_err() {
            BUSY.store(false, Ordering::SeqCst);
            output(NativeEvent::Attention(
                "Could not start selection capture.".into(),
            ));
        }
    }
    const TRAY_MESSAGE: u32 = WM_APP + 1;
    const TRAY_CMD_SHOW: usize = (WM_APP + 2) as usize;
    const TRAY_CMD_QUIT: usize = (WM_APP + 3) as usize;
    unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == TRAY_MESSAGE {
            match lp.0 as u32 {
                WM_LBUTTONUP => {
                    output(NativeEvent::Show);
                    return LRESULT(0);
                }
                WM_RBUTTONUP => {
                    unsafe { show_tray_menu(hwnd) };
                    return LRESULT(0);
                }
                _ => {}
            }
        }
        if msg == WM_COMMAND {
            match wp.0 {
                TRAY_CMD_SHOW => output(NativeEvent::Show),
                TRAY_CMD_QUIT => output(NativeEvent::Quit),
                _ => {}
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }
    unsafe fn show_tray_menu(hwnd: HWND) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let _ = AppendMenuW(menu, MF_STRING, TRAY_CMD_SHOW, w!("Show Honcha"));
            let _ = AppendMenuW(menu, MF_STRING, TRAY_CMD_QUIT, w!("Quit Honcha"));
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            // Required so TrackPopupMenu dismisses on click-away and the command
            // is delivered to this window.
            let _ = SetForegroundWindow(hwnd);
            let _ = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN,
                pt.x,
                pt.y,
                None,
                hwnd,
                None,
            );
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
        }
    }
    pub fn configure_hotkeys(settings: &crate::model::Settings) {
        let fallback = || {
            (
                crate::model::Hotkey::parse("Ctrl+Shift+Space").unwrap(),
                crate::model::Hotkey::parse("Ctrl+Alt+Space").unwrap(),
            )
        };
        let pair = match (
            crate::model::Hotkey::parse(&settings.capture_hotkey),
            crate::model::Hotkey::parse(&settings.summon_hotkey),
        ) {
            (Ok(capture), Ok(summon)) => (capture, summon),
            _ => fallback(),
        };
        if let Ok(mut config) = HOTKEY_CONFIG.lock() {
            *config = Some(pair);
        }
    }
    fn tray_hwnd() -> HWND {
        HWND(TRAY_WINDOW.load(Ordering::Relaxed) as *mut _)
    }
    /// Swap one registered chord; on conflict the previous chord is restored.
    pub fn apply_hotkey(
        id: i32,
        new: crate::model::Hotkey,
        old: crate::model::Hotkey,
    ) -> Result<()> {
        let hwnd = tray_hwnd();
        ensure!(!hwnd.0.is_null(), "Shortcut thread is unavailable");
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), id);
            if RegisterHotKey(
                Some(hwnd),
                id,
                HOT_KEY_MODIFIERS(new.win32_mods()),
                new.vk as u32,
            )
            .is_err()
            {
                let _ = RegisterHotKey(
                    Some(hwnd),
                    id,
                    HOT_KEY_MODIFIERS(old.win32_mods()),
                    old.vk as u32,
                );
                bail!("{} is in use by another app", new.label());
            }
        }
        if let Ok(mut config) = HOTKEY_CONFIG.lock()
            && let Some(pair) = config.as_mut()
        {
            if id == 1 {
                pair.0 = new;
            } else {
                pair.1 = new;
            }
        }
        Ok(())
    }
    pub fn configure_gestures(settings: &crate::model::Settings) {
        if let Ok(mut taps) = TAPS
            .get_or_init(|| Mutex::new(TapDetector::default()))
            .lock()
        {
            taps.configure(
                settings.double_shift,
                settings.right_shift_toggle,
                settings.shift_tap_interval_ms,
                settings.shift_hold_limit_ms,
            );
        }
    }
    pub fn start(sender: Sender<NativeEvent>) {
        let _ = SENDER.set(sender);
        TAPS.get_or_init(|| Mutex::new(TapDetector::default()));
        thread::spawn(|| unsafe {
            let initial = GetForegroundWindow();
            if !own(initial) {
                PREVIOUS.store(initial.0 as isize, Ordering::Relaxed);
            }
            let module = GetModuleHandleW(None).unwrap_or_default();
            let class = WNDCLASSW {
                lpfnWndProc: Some(tray_proc),
                hInstance: HINSTANCE(module.0),
                lpszClassName: w!("HonchaTray"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let tray_window = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("HonchaTray"),
                w!("Honcha tray"),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(HINSTANCE(module.0)),
                None,
            )
            .ok();
            let mut tray = NOTIFYICONDATAW::default();
            if let Some(hwnd) = tray_window {
                TRAY_WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
                tray.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                tray.hWnd = hwnd;
                tray.uID = 1;
                tray.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                tray.uCallbackMessage = TRAY_MESSAGE;
                tray.hIcon = LoadIconW(Some(HINSTANCE(module.0)), PCWSTR(1 as _))
                    .or_else(|_| LoadIconW(None, IDI_APPLICATION))
                    .unwrap_or_default();
                let tip: Vec<u16> = "Honcha — click to open".encode_utf16().collect();
                tray.szTip[..tip.len()].copy_from_slice(&tip);
                let _ = Shell_NotifyIconW(NIM_ADD, &tray);
            }
            let (capture_hk, summon_hk) = HOTKEY_CONFIG
                .lock()
                .ok()
                .and_then(|config| *config)
                .unwrap_or_else(|| {
                    (
                        crate::model::Hotkey::parse("Ctrl+Shift+Space").unwrap(),
                        crate::model::Hotkey::parse("Ctrl+Alt+Space").unwrap(),
                    )
                });
            let hook =
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(HINSTANCE(module.0)), 0);
            if hook.is_err() {
                panel::disable_restore();
                output(NativeEvent::Status(format!(
                    "Double Shift is unavailable; use {}",
                    capture_hk.label()
                )));
            }
            let mouse_hook =
                SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), Some(HINSTANCE(module.0)), 0);
            if mouse_hook.is_err() {
                panel::disable_restore();
                output(NativeEvent::Status(
                    "Focus return is unavailable; switch apps manually".into(),
                ));
            }
            let foreground_hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            let tray_hwnd = tray_hwnd();
            let hotkey_target = if tray_hwnd.0.is_null() {
                None
            } else {
                Some(tray_hwnd)
            };
            if RegisterHotKey(
                hotkey_target,
                1,
                HOT_KEY_MODIFIERS(capture_hk.win32_mods()),
                capture_hk.vk as u32,
            )
            .is_err()
            {
                output(NativeEvent::Status(format!(
                    "{} is in use by another app",
                    capture_hk.label()
                )));
            }
            if RegisterHotKey(
                hotkey_target,
                2,
                HOT_KEY_MODIFIERS(summon_hk.win32_mods()),
                summon_hk.vk as u32,
            )
            .is_err()
            {
                output(NativeEvent::Status(format!(
                    "{} is in use by another app",
                    summon_hk.label()
                )));
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_HOTKEY {
                    if msg.wParam.0 == 1 {
                        output(NativeEvent::CaptureRequest(
                            GetForegroundWindow().0 as isize,
                        ));
                    } else {
                        output(NativeEvent::Show);
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Ok(hook) = hook {
                let _ = UnhookWindowsHookEx(hook);
            }
            if let Ok(hook) = mouse_hook {
                let _ = UnhookWindowsHookEx(hook);
            }
            let _ = UnhookWinEvent(foreground_hook);
            let _ = Shell_NotifyIconW(NIM_DELETE, &tray);
        });
    }
    pub fn is_focused() -> bool {
        panel::is_focused(HWND(APP_WINDOW.load(Ordering::Relaxed) as *mut _))
    }
    pub fn hide() {
        panel::hide(HWND(APP_WINDOW.load(Ordering::Relaxed) as *mut _));
    }
    pub fn hide_silent() {
        panel::hide_silent(HWND(APP_WINDOW.load(Ordering::Relaxed) as *mut _));
    }
    pub fn show() {
        panel::show(HWND(APP_WINDOW.load(Ordering::Relaxed) as *mut _));
    }
    pub fn system_dark_mode() -> bool {
        unsafe {
            let mut key = HKEY::default();
            let rc = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                None,
                KEY_READ,
                &mut key,
            );
            if rc != windows::Win32::Foundation::ERROR_SUCCESS {
                return false;
            }
            let mut value: u32 = 1;
            let mut size = std::mem::size_of::<u32>() as u32;
            let mut kind = REG_VALUE_TYPE::default();
            let rc = RegQueryValueExW(
                key,
                w!("AppsUseLightTheme"),
                None,
                Some(&mut kind),
                Some((&mut value as *mut u32).cast::<u8>()),
                Some(&mut size),
            );
            let _ = RegCloseKey(key);
            rc == windows::Win32::Foundation::ERROR_SUCCESS && kind == REG_DWORD && value == 0
        }
    }
    pub fn set_autostart(enabled: bool) -> Result<()> {
        const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
        const VALUE: &str = "Honcha";
        fn wide(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(Some(0)).collect()
        }
        unsafe {
            let sub = wide(RUN_KEY);
            let mut key = HKEY::default();
            let rc = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                windows::core::PCWSTR(sub.as_ptr()),
                None,
                windows::core::PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut key,
                None,
            );
            ensure!(
                rc == windows::Win32::Foundation::ERROR_SUCCESS,
                "Could not open the Windows startup list"
            );
            let name = wide(VALUE);
            let result = if enabled {
                let exe = std::env::current_exe().context("Could not find Honcha.exe")?;
                let command = format!("\"{}\"", exe.display());
                let data = wide(&command);
                let bytes: Vec<u8> = data.iter().flat_map(|w| w.to_le_bytes()).collect();
                let rc = RegSetValueExW(
                    key,
                    windows::core::PCWSTR(name.as_ptr()),
                    None,
                    REG_SZ,
                    Some(&bytes),
                );
                ensure!(
                    rc == windows::Win32::Foundation::ERROR_SUCCESS,
                    "Could not add Honcha to Windows startup"
                );
                Ok(())
            } else {
                let rc = RegDeleteValueW(key, windows::core::PCWSTR(name.as_ptr()));
                if rc == windows::Win32::Foundation::ERROR_SUCCESS
                    || rc == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND
                {
                    Ok(())
                } else {
                    bail!("Could not remove Honcha from Windows startup");
                }
            };
            let _ = RegCloseKey(key);
            result
        }
    }
    pub fn pin(enabled: bool) {
        let hwnd = HWND(APP_WINDOW.load(Ordering::Relaxed) as *mut _);
        if !hwnd.0.is_null() {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(if enabled {
                        HWND_TOPMOST
                    } else {
                        HWND_NOTOPMOST
                    }),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
    pub fn paste() {
        thread::spawn(|| {
            let result = (|| -> Result<()> {
                wait_modifiers()?;
                let hwnd = HWND(PREVIOUS.load(Ordering::Relaxed) as *mut _);
                ensure!(
                    !hwnd.0.is_null() && unsafe { IsWindow(Some(hwnd)) }.as_bool() && !own(hwnd),
                    "No previous app. Your note is copied; paste manually"
                );
                unsafe {
                    let _ = SetForegroundWindow(hwnd);
                }
                thread::sleep(Duration::from_millis(150));
                ensure!(
                    unsafe { GetForegroundWindow() } == hwnd,
                    "Switch apps and paste manually; Windows blocked the focus change"
                );
                send_control(0x56)
            })();
            output(NativeEvent::Status(match result {
                Ok(()) => "Pasted into your previous app".into(),
                Err(e) => e.to_string(),
            }));
        });
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Gdi::{
            CloseEnhMetaFile, CreateBitmap, CreateEnhMetaFileW, GetBitmapBits, Rectangle,
        };
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
        };
        #[test]
        fn system_dark_mode_reads_without_panicking() {
            let _dark: bool = super::super::Native::system_dark_mode();
        }
        #[test]
        fn work_area_cover_check_distinguishes_maximized_from_restored() {
            let work = RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            };
            let maximized = RECT {
                left: -2,
                top: -2,
                right: 1922,
                bottom: 1042,
            };
            let restored = RECT {
                left: 200,
                top: 150,
                right: 560,
                bottom: 790,
            };
            assert!(covers_work_area(maximized, work));
            assert!(!covers_work_area(restored, work));
        }
        #[test]
        fn clipboard_objects_are_independent_and_bounded() {
            unsafe {
                let pixels = [0x00332211u32; 4];
                let bitmap = CreateBitmap(2, 2, 1, 32, Some(pixels.as_ptr().cast()));
                assert!(!bitmap.0.is_null());
                let original = ClipboardData {
                    format: 2,
                    handle: HANDLE(bitmap.0),
                };
                let (copied, _) = duplicate_clipboard_data(2, original.handle, 1024).unwrap();
                assert_ne!(copied.handle, original.handle);
                let mut values = [0u32; 4];
                assert_eq!(
                    GetBitmapBits(
                        windows::Win32::Graphics::Gdi::HBITMAP(copied.handle.0),
                        16,
                        values.as_mut_ptr().cast()
                    ),
                    16
                );
                assert!(values.iter().all(|value| value & 0x00ffffff == 0x00332211));
                assert!(duplicate_clipboard_data(2, original.handle, 1).is_err());

                let palette = LOGPALETTE {
                    palVersion: 0x300,
                    palNumEntries: 1,
                    palPalEntry: [PALETTEENTRY {
                        peRed: 23,
                        peGreen: 45,
                        peBlue: 67,
                        peFlags: 0,
                    }],
                };
                let palette = CreatePalette(&palette);
                assert!(!palette.0.is_null());
                let original = ClipboardData {
                    format: 9,
                    handle: HANDLE(palette.0),
                };
                let (copied, _) = duplicate_clipboard_data(9, original.handle, 1024).unwrap();
                assert_ne!(copied.handle, original.handle);
                let mut entries = [PALETTEENTRY::default()];
                assert_eq!(
                    GetPaletteEntries(HPALETTE(copied.handle.0), 0, Some(&mut entries)),
                    1
                );
                assert_eq!(
                    (entries[0].peRed, entries[0].peGreen, entries[0].peBlue),
                    (23, 45, 67)
                );

                let dc = CreateEnhMetaFileW(None, None, None, None);
                assert!(!dc.0.is_null());
                assert!(Rectangle(dc, 1, 1, 10, 10).as_bool());
                let metafile = CloseEnhMetaFile(dc);
                assert!(!metafile.0.is_null());
                let original = ClipboardData {
                    format: 14,
                    handle: HANDLE(metafile.0),
                };
                let (copied, _) = duplicate_clipboard_data(14, original.handle, 64 * 1024).unwrap();
                assert_ne!(copied.handle, original.handle);
                let mut a = vec![0; GetEnhMetaFileBits(metafile, None) as usize];
                let mut b =
                    vec![0; GetEnhMetaFileBits(HENHMETAFILE(copied.handle.0), None) as usize];
                GetEnhMetaFileBits(metafile, Some(&mut a));
                GetEnhMetaFileBits(HENHMETAFILE(copied.handle.0), Some(&mut b));
                assert_eq!(a, b);
            }
        }
        unsafe extern "system" fn procedure(
            hwnd: HWND,
            msg: u32,
            wp: WPARAM,
            lp: LPARAM,
        ) -> LRESULT {
            // Match the app's borderless client area and close-to-tray policy.
            match msg {
                WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0),
                WM_CLOSE => {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                    LRESULT(0)
                }
                _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
            }
        }
        fn pump_until(mut condition: impl FnMut() -> bool) {
            let started = Instant::now();
            unsafe {
                while !condition() && started.elapsed() < Duration::from_secs(5) {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    thread::sleep(Duration::from_millis(10));
                }
            }
            assert!(condition(), "Native window action did not complete");
        }
        unsafe fn mouse_button(up: bool) {
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dwFlags: if up {
                            MOUSEEVENTF_LEFTUP
                        } else {
                            MOUSEEVENTF_LEFTDOWN
                        },
                        ..Default::default()
                    },
                },
            };
            assert_eq!(
                unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) },
                1
            );
        }
        // Injects real mouse input at a window: needs an interactive desktop.
        // Run explicitly on one with `cargo test -- --ignored`.
        #[test]
        #[ignore = "requires an interactive Windows desktop"]
        fn native_window_commands_minimize_restore_move_and_close() {
            unsafe {
                let instance = GetModuleHandleW(None).unwrap();
                let class = w!("HonchaWindowActionCheck");
                assert_ne!(
                    RegisterClassW(&WNDCLASSW {
                        hInstance: instance.into(),
                        lpszClassName: class,
                        lpfnWndProc: Some(procedure),
                        ..Default::default()
                    }),
                    0
                );
                let hwnd = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    w!("Honcha window check"),
                    WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX,
                    100,
                    100,
                    360,
                    640,
                    None,
                    None,
                    Some(instance.into()),
                    None,
                )
                .unwrap();
                let _ = ShowWindow(hwnd, SW_SHOW);
                let handle = hwnd.0 as isize;
                window_action(handle, WindowAction::Minimize).unwrap();
                pump_until(|| IsIconic(hwnd).as_bool());
                let _ = ShowWindow(hwnd, SW_RESTORE);
                window_action(handle, WindowAction::ToggleMaximize).unwrap();
                pump_until(|| IsZoomed(hwnd).as_bool());
                window_action(handle, WindowAction::ToggleMaximize).unwrap();
                pump_until(|| !IsZoomed(hwnd).as_bool());
                let mut before = RECT::default();
                GetWindowRect(hwnd, &mut before).unwrap();
                SetCursorPos(before.left + 100, before.top + 15).unwrap();
                mouse_button(false);
                window_action(handle, WindowAction::Move).unwrap();
                let left = before.left;
                let top = before.top;
                let driver = thread::spawn(move || {
                    thread::sleep(Duration::from_millis(150));
                    SetCursorPos(left + 180, top + 65).unwrap();
                    thread::sleep(Duration::from_millis(100));
                    mouse_button(true);
                });
                pump_until(|| {
                    let mut after = RECT::default();
                    GetWindowRect(hwnd, &mut after).unwrap();
                    after.left != before.left || after.top != before.top
                });
                driver.join().unwrap();
                window_action(handle, WindowAction::Close).unwrap();
                pump_until(|| !IsWindowVisible(hwnd).as_bool());
                DestroyWindow(hwnd).unwrap();
                UnregisterClassW(class, Some(instance.into())).unwrap();
            }
        }
        #[test]
        fn dispatch_event_sends_before_waking_loop() {
            use std::sync::{
                atomic::{AtomicBool, Ordering},
                mpsc,
            };
            let (tx, rx) = mpsc::channel();
            let saw_event_in_waker = AtomicBool::new(false);
            dispatch_event(
                Some(&tx),
                Some(&|| {
                    if matches!(rx.try_recv(), Ok(NativeEvent::Quit)) {
                        saw_event_in_waker.store(true, Ordering::SeqCst);
                    }
                }),
                NativeEvent::Quit,
            );
            assert!(
                saw_event_in_waker.load(Ordering::SeqCst),
                "event must be queued before the event-loop waker fires"
            );
        }
    }
}
