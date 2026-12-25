//! Visibility and focus handoff. No GPUI callbacks or provider calls here.
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::HWND, System::Threading::GetCurrentProcessId, UI::WindowsAndMessaging::*,
};
#[derive(Clone, Copy)]
struct Target {
    handle: isize,
    pid: u32,
}
impl Target {
    fn hwnd(self) -> HWND {
        HWND(self.handle as *mut _)
    }
    fn external(hwnd: HWND) -> Option<Self> {
        let mut pid = 0;
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                return None;
            }
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            (pid != 0 && pid != GetCurrentProcessId()).then_some(Self {
                handle: hwnd.0 as isize,
                pid,
            })
        }
    }
    fn valid(self) -> bool {
        Self::external(self.hwnd()).is_some_and(|current| current.pid == self.pid)
    }
}
static RETURN_TO: Mutex<Option<Target>> = Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);
// Track intentional key/button/wheel input rather than LASTINPUTINFO: native
// visibility/z-order changes can synthesize mouse motion and change its time.
static INPUT_GENERATION: AtomicU64 = AtomicU64::new(0);
static RESTORE_ENABLED: AtomicBool = AtomicBool::new(true);
pub fn input_changed() {
    INPUT_GENERATION.fetch_add(1, Ordering::SeqCst);
}
pub fn disable_restore() {
    RESTORE_ENABLED.store(false, Ordering::Relaxed);
}
pub fn is_focused(hwnd: HWND) -> bool {
    unsafe {
        !hwnd.0.is_null()
            && IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
            && GetForegroundWindow() == hwnd
    }
}
pub fn show(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Some(target) = Target::external(unsafe { GetForegroundWindow() })
        && let Ok(mut previous) = RETURN_TO.lock()
    {
        *previous = Some(target);
    }
    unsafe {
        let _ = ShowWindowAsync(
            hwnd,
            if IsIconic(hwnd).as_bool() {
                SW_RESTORE
            } else {
                SW_SHOWNOACTIVATE
            },
        );
    }
}
pub fn hide_silent(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    GENERATION.fetch_add(1, Ordering::SeqCst);
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_HIDE);
    }
}
pub fn hide(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let restore = is_focused(hwnd);
    let input = INPUT_GENERATION.load(Ordering::SeqCst);
    let target = RETURN_TO.lock().ok().and_then(|target| *target);
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_HIDE);
    }
    if !restore || !RESTORE_ENABLED.load(Ordering::Relaxed) {
        return;
    } // Hiding an unfocused panel must not change focus.
    let Some(target) = target.filter(|target| target.valid()) else {
        return;
    };
    let handle = hwnd.0 as isize;
    let _ = std::thread::Builder::new()
        .name("panel-focus-return".into())
        .spawn(move || {
            let hwnd = HWND(handle as *mut _);
            let started = Instant::now();
            loop {
                if GENERATION.load(Ordering::SeqCst) != generation {
                    return;
                }
                if !unsafe { IsWindowVisible(hwnd).as_bool() } {
                    break;
                }
                if started.elapsed() > Duration::from_millis(500) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            // A newer user input or summon supersedes this focus handoff. Windows
            // may choose another window automatically on hide; restore our target
            // only while the original user action is still current.
            if input != INPUT_GENERATION.load(Ordering::SeqCst)
                || !target.valid()
                || GENERATION.load(Ordering::SeqCst) != generation
            {
                return;
            }
            unsafe {
                if GetForegroundWindow() != target.hwnd() {
                    let _ = SetForegroundWindow(target.hwnd());
                }
            }
        });
}
