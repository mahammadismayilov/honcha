#[cfg(not(windows))]
fn main() {
    println!("SKIP: panel integration requires an interactive Windows desktop.");
}
#[cfg(windows)]
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--fixture") {
        fixture::source(&std::env::args().nth(2).unwrap());
    } else if std::env::var_os("OPENCOPPER_INTERACTIVE_TESTS").is_none() {
        println!(
            "SKIP: set OPENCOPPER_INTERACTIVE_TESTS=1 on an interactive Windows desktop to run."
        );
    } else {
        fixture::check();
    }
}
#[cfg(windows)]
mod fixture {
    use opencopper::native::{Native, NativeEvent, WindowAction};
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, WPARAM},
            Graphics::Gdi::{CreateRectRgn, DeleteObject, ERROR, GetWindowRgn},
            UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
        },
        core::w,
    };
    unsafe extern "system" fn procedure(
        hwnd: HWND,
        message: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> LRESULT {
        if message == WM_CLOSE {
            Native::hide_current();
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, message, wp, lp) }
    }
    fn pump() {
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    #[track_caller]
    fn wait(mut condition: impl FnMut() -> bool) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            pump();
            if condition() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("Native panel condition did not complete");
    }
    pub fn source(path: &str) {
        unsafe {
            let source = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("OpenCopper external focus fixture"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                60,
                60,
                300,
                200,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let decoy = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("OpenCopper unrelated focus fixture"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                500,
                60,
                300,
                200,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let _ = SetForegroundWindow(source);
            std::fs::write(path, format!("{} {}", source.0 as isize, decoy.0 as isize)).unwrap();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    fn chord(alt: bool) {
        let modifier = if alt { VK_MENU } else { VK_SHIFT };
        let input: Vec<INPUT> = [
            (VK_CONTROL, false),
            (modifier, false),
            (VK_SPACE, false),
            (VK_SPACE, true),
            (modifier, true),
            (VK_CONTROL, true),
        ]
        .into_iter()
        .map(|(key, up)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        KEYBD_EVENT_FLAGS(0)
                    },
                    ..Default::default()
                },
            },
        })
        .collect();
        assert_eq!(
            unsafe { SendInput(&input, std::mem::size_of::<INPUT>() as i32) },
            6
        );
    }
    fn event(native: &Native, show: bool, source: HWND) {
        wait(|| {
            while let Ok(event) = native.events.try_recv() {
                match event {
                    NativeEvent::Show if show => return true,
                    NativeEvent::CaptureRequest(handle) if !show => {
                        assert_eq!(handle, source.0 as isize);
                        return true;
                    }
                    _ => {}
                }
            }
            false
        });
    }
    pub fn check() {
        let data = tempfile::tempdir().unwrap();
        let metadata = data.path().join("source.txt");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--fixture")
            .arg(&metadata)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let result = std::panic::catch_unwind(|| unsafe {
            wait(|| metadata.exists());
            let handles: Vec<isize> = std::fs::read_to_string(&metadata)
                .unwrap()
                .split_whitespace()
                .map(|s| s.parse().unwrap())
                .collect();
            let source = HWND(handles[0] as *mut _);
            let decoy = HWND(handles[1] as *mut _);
            RegisterClassW(&WNDCLASSW {
                lpszClassName: w!("OpenCopperPanelCheck"),
                lpfnWndProc: Some(procedure),
                ..Default::default()
            });
            let panel = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("OpenCopperPanelCheck"),
                w!("OpenCopper panel check"),
                WS_OVERLAPPEDWINDOW,
                200,
                300,
                360,
                640,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            Native::bind_window(panel.0 as isize);
            let region = CreateRectRgn(0, 0, 0, 0);
            assert!(!region.0.is_null());
            assert_eq!(
                GetWindowRgn(panel, region).0,
                ERROR,
                "No GDI mask may clip the alpha surface"
            );
            let _ = DeleteObject(region.into());
            println!("PASS: panel binding leaves the composition surface free of a GDI region");
            let settings = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("OpenCopper owned settings fixture"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                480,
                620,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            Native::set_panel_owner(settings.0 as isize).unwrap();
            assert_eq!(GetWindow(settings, GW_OWNER).unwrap(), panel);
            DestroyWindow(settings).unwrap();
            assert!(IsWindow(Some(panel)).as_bool());
            println!("PASS: settings ownership and closing preserve the root notes window");
            let native = Native::start();
            std::thread::sleep(Duration::from_millis(500));
            let _ = SetForegroundWindow(source);
            wait(|| GetForegroundWindow() == source);
            chord(false);
            event(&native, false, source);
            assert_eq!(GetForegroundWindow(), source);
            println!("PASS: capture chord queues the original source without activating the panel");
            let external_gestures =
                std::env::var("OPENCOPPER_PANEL_EXTERNAL_GESTURES").as_deref() == Ok("1");
            if external_gestures {
                println!("INPUT: left Shift");
                event(&native, false, source);
                assert_eq!(GetForegroundWindow(), source);
                println!("PASS: real left Shift hook queues capture without taking focus");
                println!("INPUT: right Shift");
                wait(|| {
                    native
                        .events
                        .try_recv()
                        .is_ok_and(|event| matches!(event, NativeEvent::Toggle))
                });
                println!("PASS: real right Shift hook queues panel toggle");
            }
            println!("STEP: summon chord");
            chord(true);
            event(&native, true, source);
            println!("STEP: showing panel");
            native.show();
            wait(|| IsWindowVisible(panel).as_bool());
            println!("STEP: activating panel");
            let _ = SetForegroundWindow(panel);
            wait(|| native.is_focused());
            SetWindowPos(
                decoy,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .unwrap();
            if external_gestures {
                println!("INPUT: right Shift focused");
                wait(|| {
                    native
                        .events
                        .try_recv()
                        .is_ok_and(|event| matches!(event, NativeEvent::Toggle))
                });
                println!("PASS: right Shift toggles while the panel has focus");
            }
            println!("STEP: hiding panel and restoring source");
            native.hide();
            wait(|| !IsWindowVisible(panel).as_bool() && GetForegroundWindow() == source);
            println!(
                "PASS: summon/hide restores the external app with another window in the stack"
            );
            native.show();
            wait(|| IsWindowVisible(panel).as_bool());
            let _ = SetForegroundWindow(panel);
            wait(|| native.is_focused());
            let _ = SetForegroundWindow(decoy);
            wait(|| GetForegroundWindow() == decoy);
            native.hide();
            wait(|| !IsWindowVisible(panel).as_bool());
            assert_eq!(GetForegroundWindow(), decoy);
            println!("PASS: hiding an unfocused panel preserves the user's new app");
            let _ = SetForegroundWindow(source);
            wait(|| GetForegroundWindow() == source);
            native.show();
            wait(|| IsWindowVisible(panel).as_bool());
            let _ = SetForegroundWindow(panel);
            wait(|| native.is_focused());
            native.hide();
            native.show();
            wait(|| IsWindowVisible(panel).as_bool());
            let _ = SetForegroundWindow(panel);
            std::thread::sleep(Duration::from_millis(100));
            pump();
            assert!(native.is_focused());
            println!("PASS: a newer summon cancels a stale focus-return request");
            // Hide and re-summon from the source before exercising the close callback.
            native.hide();
            wait(|| !IsWindowVisible(panel).as_bool());
            let _ = SetForegroundWindow(source);
            wait(|| GetForegroundWindow() == source);
            native.show();
            wait(|| IsWindowVisible(panel).as_bool());
            let _ = SetForegroundWindow(panel);
            wait(|| native.is_focused());
            Native::window_action(panel.0 as isize, WindowAction::Close).unwrap();
            wait(|| !IsWindowVisible(panel).as_bool() && GetForegroundWindow() == source);
            println!("PASS: native close callback hides and restores focus");
            native.show();
            wait(|| IsWindowVisible(panel).as_bool());
            let _ = SetForegroundWindow(panel);
            wait(|| native.is_focused());
            PostMessageW(Some(source), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
            wait(|| !IsWindow(Some(source)).as_bool());
            native.hide();
            wait(|| !IsWindowVisible(panel).as_bool());
            println!("PASS: destroyed previous windows are rejected without a crash");
            DestroyWindow(panel).unwrap();
        });
        let _ = child.kill();
        let _ = child.wait();
        if let Err(error) = result {
            std::panic::resume_unwind(error);
        }
    }
}
