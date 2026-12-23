#[cfg(not(windows))]
fn main() {
    println!("SKIP: Windows capture integration check requires an interactive Windows desktop.");
}
#[cfg(windows)]
fn main() {
    use opencopper::native::Native;
    let args: Vec<_> = std::env::args().collect();
    if args
        .get(1)
        .is_some_and(|arg| arg == "--capture-selection" || arg == "--capture-clipboard-selection")
    {
        let uia = args[1] == "--capture-selection";
        match std::env::var("OPENCOPPER_CAPTURE_TEST_FAILURE").as_deref() {
            Ok("crash") if uia => std::process::exit(123),
            Ok("hang") if uia => std::thread::sleep(std::time::Duration::from_secs(30)),
            Ok("heap") if uia => unsafe {
                windows::Win32::System::Threading::ExitProcess(0xc0000374)
            },
            Ok("both_heap") => unsafe {
                windows::Win32::System::Threading::ExitProcess(0xc0000374)
            },
            _ => {}
        }
    }
    if Native::run_capture_helper() {
        return;
    }
    if args.get(1).is_some_and(|arg| arg == "--fixture") {
        fixture::run(&args[2]);
        return;
    }
    if std::env::var_os("OPENCOPPER_INTERACTIVE_TESTS").is_none() {
        println!(
            "SKIP: set OPENCOPPER_INTERACTIVE_TESTS=1 on an interactive Windows desktop to run."
        );
        return;
    }
    fixture::check();
}
#[cfg(windows)]
mod fixture {
    use opencopper::native::Native;
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    use windows::{
        Win32::{
            Foundation::{HANDLE, HGLOBAL, HWND, LPARAM, WPARAM},
            Graphics::Gdi::{BITMAP, CreateBitmap, GetBitmapBits, GetObjectW, HBITMAP, HGDIOBJ},
            System::{
                Com::IDataObject, DataExchange::*, Memory::*, Ole::*,
                Threading::GetCurrentProcessId,
            },
            UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
        },
        core::w,
    };
    const SAMPLE: &str = "Selected text — café 🦀";
    pub fn run(path: &str) {
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                w!("Selected text — café 🦀"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE | WINDOW_STYLE(0x0004), // ES_MULTILINE
                100,
                100,
                420,
                220,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let _ = SetForegroundWindow(hwnd);
            SetFocus(Some(hwnd)).unwrap();
            SendMessageW(hwnd, 0x00B1, Some(WPARAM(0)), Some(LPARAM(-1))); // EM_SETSEL
            std::fs::write(
                path,
                format!("{} {}", hwnd.0 as isize, GetCurrentProcessId()),
            )
            .unwrap();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    struct ClipboardRestore(Option<IDataObject>);
    impl Drop for ClipboardRestore {
        fn drop(&mut self) {
            unsafe {
                if let Some(previous) = self.0.take() {
                    let _ = OleSetClipboard(&previous);
                    let _ = OleFlushClipboard();
                    drop(previous);
                }
                OleUninitialize();
            }
        }
    }
    fn set_text(hwnd: HWND, text: &str) {
        unsafe {
            OpenClipboard(Some(hwnd)).unwrap();
            EmptyClipboard().unwrap();
            let wide: Vec<_> = text.encode_utf16().chain(Some(0)).collect();
            let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).unwrap();
            let pointer = GlobalLock(memory) as *mut u16;
            assert!(!pointer.is_null());
            std::ptr::copy_nonoverlapping(wide.as_ptr(), pointer, wide.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(13, Some(HANDLE(memory.0))).unwrap();
            CloseClipboard().unwrap();
        }
    }
    fn text() -> String {
        unsafe {
            OpenClipboard(None).unwrap();
            let memory = HGLOBAL(GetClipboardData(13).unwrap().0);
            let pointer = GlobalLock(memory) as *const u16;
            assert!(!pointer.is_null());
            let wide = std::slice::from_raw_parts(pointer, GlobalSize(memory) / 2);
            let length = wide.iter().position(|&c| c == 0).unwrap();
            let result = String::from_utf16(wide.get(..length).unwrap()).unwrap();
            let _ = GlobalUnlock(memory);
            CloseClipboard().unwrap();
            result
        }
    }
    fn set_rich_clipboard(hwnd: HWND) -> u32 {
        set_text(hwnd, "clipboard sentinel");
        unsafe {
            OpenClipboard(Some(hwnd)).unwrap();
            let format = RegisterClipboardFormatW(w!("HTML Format"));
            let sample = b"<html><body>Rich clipboard sentinel</body></html>\0";
            let memory = GlobalAlloc(GMEM_MOVEABLE, sample.len()).unwrap();
            let pointer = GlobalLock(memory).cast::<u8>();
            assert!(!pointer.is_null());
            std::ptr::copy_nonoverlapping(sample.as_ptr(), pointer, sample.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(format, Some(HANDLE(memory.0))).unwrap();
            let pixels = [0x00332211u32; 4];
            let bitmap = CreateBitmap(2, 2, 1, 32, Some(pixels.as_ptr().cast()));
            assert!(!bitmap.0.is_null());
            SetClipboardData(2, Some(HANDLE(bitmap.0))).unwrap();
            CloseClipboard().unwrap();
            format
        }
    }
    fn check_rich_clipboard(format: u32) {
        assert_eq!(text(), "clipboard sentinel");
        unsafe {
            OpenClipboard(None).unwrap();
            let memory = HGLOBAL(GetClipboardData(format).unwrap().0);
            let pointer = GlobalLock(memory).cast::<u8>();
            assert!(!pointer.is_null());
            let sample = std::slice::from_raw_parts(pointer, GlobalSize(memory));
            assert!(sample.starts_with(b"<html><body>Rich clipboard sentinel</body></html>\0"));
            let _ = GlobalUnlock(memory);
            let bitmap = HBITMAP(GetClipboardData(2).unwrap().0);
            let mut pixels = [0u32; 4];
            let mut description = BITMAP::default();
            let object = GetObjectW(
                HGDIOBJ(bitmap.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut description as *mut BITMAP).cast()),
            );
            let length = GetBitmapBits(bitmap, 16, pixels.as_mut_ptr().cast());
            assert_eq!(
                length,
                16,
                "bitmap {:?}, object {}, {}x{} {} bits, error {:?}",
                bitmap,
                object,
                description.bmWidth,
                description.bmHeight,
                description.bmBitsPixel,
                windows::Win32::Foundation::GetLastError()
            );
            assert!(pixels.iter().all(|value| value & 0x00ffffff == 0x00332211));
            CloseClipboard().unwrap();
        }
    }
    pub fn check() {
        let temporary = tempfile::tempdir().unwrap();
        let metadata = temporary.path().join("source.txt");
        let exe = std::env::current_exe().unwrap();
        let app_exe = std::env::var_os("OPENCOPPER_CAPTURE_APP_EXE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| exe.clone());
        let mut source = Command::new(&exe)
            .arg("--fixture")
            .arg(&metadata)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let result = std::panic::catch_unwind(|| unsafe {
            let started = Instant::now();
            while !metadata.exists() && started.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let metadata = std::fs::read_to_string(&metadata).unwrap();
            let handle: isize = metadata.split_whitespace().next().unwrap().parse().unwrap();
            let hwnd = HWND(handle as *mut _);
            OleInitialize(None).unwrap();
            let _clipboard = ClipboardRestore(OleGetClipboard().ok());
            let clipboard_owner = CreateWindowExW(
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
            )
            .unwrap();
            let rich_format = set_rich_clipboard(clipboard_owner);
            check_rich_clipboard(rich_format);
            let captured =
                Native::capture_from_window(&app_exe, handle, Duration::from_secs(8)).unwrap();
            assert_eq!(captured.0, SAMPLE);
            assert_eq!(text(), "clipboard sentinel");
            check_rich_clipboard(rich_format);
            println!(
                "PASS: separate-process Unicode selection capture and original clipboard restoration"
            );
            SendMessageW(hwnd, 0x00B1, Some(WPARAM(0)), Some(LPARAM(0)));
            assert!(Native::capture_from_window(&app_exe, handle, Duration::from_secs(8)).is_err());
            assert_eq!(text(), "clipboard sentinel");
            println!("PASS: empty selection reports an error without replacing the clipboard");
            std::env::set_var("OPENCOPPER_CAPTURE_TEST_FAILURE", "crash");
            assert!(Native::capture_from_window(&exe, handle, Duration::from_secs(8)).is_err());
            println!("PASS: worker process failure is contained by the parent");
            std::env::set_var("OPENCOPPER_CAPTURE_TEST_FAILURE", "hang");
            let started = Instant::now();
            assert!(Native::capture_from_window(&exe, handle, Duration::from_millis(150)).is_err());
            assert!(started.elapsed() < Duration::from_secs(5));
            println!("PASS: hung worker is terminated within the capture timeout");
            std::env::remove_var("OPENCOPPER_CAPTURE_TEST_FAILURE");
            SendMessageW(hwnd, 0x00B1, Some(WPARAM(0)), Some(LPARAM(-1)));
            assert_eq!(
                Native::capture_from_window(&app_exe, handle, Duration::from_secs(8))
                    .unwrap()
                    .0,
                SAMPLE
            );
            println!("PASS: another capture succeeds after worker failure and timeout");
            std::env::set_var("OPENCOPPER_CAPTURE_TEST_FAILURE", "heap");
            assert_eq!(
                Native::capture_from_window(&exe, handle, Duration::from_secs(8))
                    .unwrap()
                    .0,
                SAMPLE
            );
            check_rich_clipboard(rich_format);
            println!(
                "PASS: UI Automation heap fault recovers in a fresh clipboard helper with rich formats restored"
            );
            std::env::set_var("OPENCOPPER_CAPTURE_TEST_FAILURE", "both_heap");
            let error =
                Native::capture_from_window(&exe, handle, Duration::from_secs(8)).unwrap_err();
            assert!(error.to_string().contains("clipboard capture failed"));
            check_rich_clipboard(rich_format);
            println!(
                "PASS: a clipboard helper fault is contained without retrying or altering the clipboard"
            );
            std::env::set_var("OPENCOPPER_CAPTURE_TEST_FAILURE", "hang");
            let started = Instant::now();
            assert_eq!(
                Native::capture_from_window(&exe, handle, Duration::from_secs(8))
                    .unwrap()
                    .0,
                SAMPLE
            );
            assert!(started.elapsed() < Duration::from_secs(8));
            check_rich_clipboard(rich_format);
            std::env::remove_var("OPENCOPPER_CAPTURE_TEST_FAILURE");
            println!("PASS: a stalled UI Automation query falls back within the overall timeout");
        });
        let _ = source.kill();
        let _ = source.wait();
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    }
}
