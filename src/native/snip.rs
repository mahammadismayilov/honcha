use anyhow::{Result, ensure};

/// Cropped screen region stored as tightly packed RGBA8 pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnipImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Converts a BGRA32 buffer to RGBA32, forcing alpha to 255.
/// Any trailing bytes that do not form a complete 4-byte pixel are ignored.
pub fn bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let (pixels, _) = bgra.as_chunks::<4>();
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for px in pixels {
        rgba.push(px[2]);
        rgba.push(px[1]);
        rgba.push(px[0]);
        rgba.push(255);
    }
    rgba
}

/// Normalizes a drag rectangle defined by two endpoints into `(x, y, width, height)`,
/// clamped to `[0, max_w] x [0, max_h]`. Handles reverse drags and returns `None`
/// when either dimension is smaller than 4 pixels.
pub fn normalize_rect(
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    max_w: u32,
    max_h: u32,
) -> Option<(u32, u32, u32, u32)> {
    let max_w_i = i64::from(max_w);
    let max_h_i = i64::from(max_h);
    let left = i64::from(x0.min(x1)).clamp(0, max_w_i);
    let right = i64::from(x0.max(x1)).clamp(0, max_w_i);
    let top = i64::from(y0.min(y1)).clamp(0, max_h_i);
    let bottom = i64::from(y0.max(y1)).clamp(0, max_h_i);
    let width = right - left;
    let height = bottom - top;
    if width < 4 || height < 4 {
        return None;
    }
    Some((left as u32, top as u32, width as u32, height as u32))
}

/// Crops `rect = (x, y, width, height)` out of a tightly packed RGBA8 buffer.
pub fn crop_rgba(
    src_w: u32,
    src_h: u32,
    src_rgba: &[u8],
    rect: (u32, u32, u32, u32),
) -> Result<SnipImage> {
    let (x, y, w, h) = rect;
    let expected = (src_w as usize)
        .checked_mul(src_h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| anyhow::anyhow!("Source image dimensions overflow"))?;
    ensure!(
        src_rgba.len() == expected,
        "Source image buffer size mismatch: expected {expected} bytes, got {}",
        src_rgba.len()
    );
    ensure!(w > 0 && h > 0, "Crop dimensions must be positive");
    let right = x
        .checked_add(w)
        .ok_or_else(|| anyhow::anyhow!("Crop rectangle overflows width"))?;
    let bottom = y
        .checked_add(h)
        .ok_or_else(|| anyhow::anyhow!("Crop rectangle overflows height"))?;
    ensure!(
        right <= src_w && bottom <= src_h,
        "Crop rectangle ({x}, {y}, {w}x{h}) exceeds source bounds ({src_w}x{src_h})"
    );
    let out_len = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| anyhow::anyhow!("Output image dimensions overflow"))?;
    let mut rgba = Vec::with_capacity(out_len);
    let src_stride = src_w as usize * 4;
    let row_bytes = w as usize * 4;
    let x_off = x as usize * 4;
    for row in y as usize..bottom as usize {
        let start = row * src_stride + x_off;
        rgba.extend_from_slice(&src_rgba[start..start + row_bytes]);
    }
    Ok(SnipImage {
        width: w,
        height: h,
        rgba,
    })
}

/// Interactive region snip across the virtual screen.
/// Returns `Ok(None)` when cancelled or on non-Windows platforms.
pub fn snip_region() -> Result<Option<SnipImage>> {
    #[cfg(windows)]
    {
        windows_snip::snip_region()
    }
    #[cfg(not(windows))]
    {
        Ok(None)
    }
}

#[cfg(windows)]
mod windows_snip {
    use super::{SnipImage, bgra_to_rgba, crop_rgba, normalize_rect};
    use anyhow::{Context, Result, bail, ensure};
    use std::sync::atomic::{AtomicU64, Ordering};
    use windows::{
        Win32::{
            Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
            Graphics::Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CAPTUREBLT,
                CLEARTYPE_QUALITY, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
                CreatePen, CreateSolidBrush, DIB_RGB_COLORS, DT_CENTER, DT_NOCLIP, DT_SINGLELINE,
                DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint, FONT_CHARSET,
                FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FW_SEMIBOLD, GetDC, GetDIBits,
                GetStockObject, HBITMAP, HBRUSH, HDC, HFONT, HGDIOBJ, HPEN, InvalidateRect,
                NULL_BRUSH, PAINTSTRUCT, PS_SOLID, ReleaseDC, RoundRect, SRCCOPY, SelectObject,
                SetBkMode, SetDIBitsToDevice, SetTextColor, TRANSPARENT,
            },
            System::LibraryLoader::GetModuleHandleW,
            UI::{
                Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE},
                WindowsAndMessaging::{
                    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
                    GWLP_USERDATA, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, IDC_CROSS,
                    LoadCursorW, MSG, RegisterClassW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
                    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetCursor, SetForegroundWindow,
                    SetWindowLongPtrW, TranslateMessage, UnregisterClassW, WM_CAPTURECHANGED,
                    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
                    WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSKEYDOWN, WNDCLASSW,
                    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
                },
            },
        },
        core::{PCWSTR, w},
    };

    static CLASS_SEQ: AtomicU64 = AtomicU64::new(1);

    struct ScreenDc(HDC);
    impl Drop for ScreenDc {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = ReleaseDC(None, self.0);
                }
            }
        }
    }

    struct MemDc(HDC);
    impl Drop for MemDc {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = DeleteDC(self.0);
                }
            }
        }
    }

    struct OwnedBitmap(HBITMAP);
    impl Drop for OwnedBitmap {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(self.0.0));
                }
            }
        }
    }

    struct OwnedPen(HPEN);
    impl Drop for OwnedPen {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(self.0.0));
                }
            }
        }
    }

    struct OwnedBrush(HBRUSH);
    impl Drop for OwnedBrush {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(self.0.0));
                }
            }
        }
    }

    struct OwnedFont(HFONT);
    impl Drop for OwnedFont {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(self.0.0));
                }
            }
        }
    }

    struct SelectGuard {
        dc: HDC,
        prev: HGDIOBJ,
    }
    impl Drop for SelectGuard {
        fn drop(&mut self) {
            if !self.dc.0.is_null() && !self.prev.0.is_null() {
                unsafe {
                    let _ = SelectObject(self.dc, self.prev);
                }
            }
        }
    }

    struct WindowGuard(HWND);
    impl Drop for WindowGuard {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    struct ClassGuard {
        instance: HINSTANCE,
        name: Vec<u16>,
    }
    impl Drop for ClassGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = UnregisterClassW(PCWSTR(self.name.as_ptr()), Some(self.instance));
            }
        }
    }

    struct SnipState {
        width: u32,
        height: u32,
        bright_dc: HDC,
        dim_dc: HDC,
        back_dc: HDC,
        dragging: bool,
        start_x: i32,
        start_y: i32,
        cur_x: i32,
        cur_y: i32,
        selection: Option<(u32, u32, u32, u32)>,
        cancelled: bool,
        done: bool,
    }

    fn client_xy(lp: LPARAM) -> (i32, i32) {
        let x = (lp.0 & 0xffff) as i16 as i32;
        let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
        (x, y)
    }

    fn top_down_bmi(width: u32, height: u32) -> BITMAPINFO {
        BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn dim_buffer(bright_bgra: &[u8]) -> Vec<u8> {
        let (pixels, _) = bright_bgra.as_chunks::<4>();
        let mut dim = Vec::with_capacity(pixels.len() * 4);
        for px in pixels {
            // ~45% dark blend (keep ~55% of original luminance).
            dim.push(((u16::from(px[0]) * 140) >> 8) as u8);
            dim.push(((u16::from(px[1]) * 140) >> 8) as u8);
            dim.push(((u16::from(px[2]) * 140) >> 8) as u8);
            dim.push(255);
        }
        dim
    }

    unsafe fn paint(hwnd: HWND, state: &SnipState) {
        let mut ps = PAINTSTRUCT::default();
        let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
        if hdc.0.is_null() {
            return;
        }
        let w = state.width as i32;
        let h = state.height as i32;

        unsafe {
            let _ = BitBlt(
                hdc_or_back(state),
                0,
                0,
                w,
                h,
                Some(state.dim_dc),
                0,
                0,
                SRCCOPY,
            );
            if let Some((sx, sy, sw, sh)) = state
                .dragging
                .then(|| {
                    normalize_rect(
                        state.start_x,
                        state.start_y,
                        state.cur_x,
                        state.cur_y,
                        state.width,
                        state.height,
                    )
                })
                .flatten()
            {
                let target = state.back_dc;
                let _ = BitBlt(
                    target,
                    sx as i32,
                    sy as i32,
                    sw as i32,
                    sh as i32,
                    Some(state.bright_dc),
                    sx as i32,
                    sy as i32,
                    SRCCOPY,
                );

                // Crisp 2px #007aff border (COLORREF is 0x00BBGGRR).
                let pen = OwnedPen(CreatePen(PS_SOLID, 2, COLORREF(0x00ff_7a00)));
                if !pen.0.0.is_null() {
                    let _pen_guard = SelectGuard {
                        dc: target,
                        prev: SelectObject(target, HGDIOBJ(pen.0.0)),
                    };
                    let null_brush = GetStockObject(NULL_BRUSH);
                    let _brush_guard = SelectGuard {
                        dc: target,
                        prev: SelectObject(target, null_brush),
                    };
                    let _ = windows::Win32::Graphics::Gdi::Rectangle(
                        target,
                        sx as i32,
                        sy as i32,
                        (sx + sw) as i32,
                        (sy + sh) as i32,
                    );
                }

                // Compact "W x H" dimension pill.
                let label = format!("{sw} x {sh}");
                let mut wide: Vec<u16> = label.encode_utf16().collect();
                let pill_w = (label.len() as i32 * 8 + 18).max(66);
                let pill_h = 24;
                let pill_x = (sx as i32).clamp(4, (w - pill_w - 4).max(4));
                let pill_y = if sy as i32 >= pill_h + 10 {
                    sy as i32 - pill_h - 6
                } else {
                    ((sy + sh) as i32 + 6).min((h - pill_h - 4).max(4))
                };
                let pill_brush = OwnedBrush(CreateSolidBrush(COLORREF(0x0024_1d1a)));
                let pill_pen = OwnedPen(CreatePen(PS_SOLID, 1, COLORREF(0x0048_3f3a)));
                if !pill_brush.0.0.is_null() && !pill_pen.0.0.is_null() {
                    let _b = SelectGuard {
                        dc: target,
                        prev: SelectObject(target, HGDIOBJ(pill_brush.0.0)),
                    };
                    let _p = SelectGuard {
                        dc: target,
                        prev: SelectObject(target, HGDIOBJ(pill_pen.0.0)),
                    };
                    let _ = RoundRect(
                        target,
                        pill_x,
                        pill_y,
                        pill_x + pill_w,
                        pill_y + pill_h,
                        8,
                        8,
                    );
                }
                let font = OwnedFont(CreateFontW(
                    -12,
                    0,
                    0,
                    0,
                    FW_SEMIBOLD.0 as i32,
                    0,
                    0,
                    0,
                    FONT_CHARSET(0),
                    FONT_OUTPUT_PRECISION(0),
                    FONT_CLIP_PRECISION(0),
                    CLEARTYPE_QUALITY,
                    0,
                    w!("Segoe UI"),
                ));
                let _font_guard = if !font.0.0.is_null() {
                    Some(SelectGuard {
                        dc: target,
                        prev: SelectObject(target, HGDIOBJ(font.0.0)),
                    })
                } else {
                    None
                };
                let _ = SetBkMode(target, TRANSPARENT);
                let _ = SetTextColor(target, COLORREF(0x00ff_ffff));
                let mut text_rect = RECT {
                    left: pill_x,
                    top: pill_y,
                    right: pill_x + pill_w,
                    bottom: pill_y + pill_h,
                };
                let _ = DrawTextW(
                    target,
                    &mut wide,
                    &mut text_rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP,
                );
            }
            let _ = BitBlt(hdc, 0, 0, w, h, Some(state.back_dc), 0, 0, SRCCOPY);
            let _ = EndPaint(hwnd, &ps);
        }
    }

    #[inline]
    fn hdc_or_back(state: &SnipState) -> HDC {
        state.back_dc
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SnipState;
        if ptr.is_null() {
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        }
        let state = unsafe { &mut *ptr };
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_SETCURSOR => {
                unsafe {
                    if let Ok(cursor) = LoadCursorW(None, IDC_CROSS) {
                        let _ = SetCursor(Some(cursor));
                    }
                }
                LRESULT(1)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if wp.0 as u16 == VK_ESCAPE.0 {
                    if state.dragging {
                        unsafe {
                            let _ = ReleaseCapture();
                        }
                        state.dragging = false;
                    }
                    state.cancelled = true;
                    state.done = true;
                }
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                if state.dragging {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    state.dragging = false;
                }
                state.cancelled = true;
                state.done = true;
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = client_xy(lp);
                state.dragging = true;
                state.start_x = x;
                state.start_y = y;
                state.cur_x = x;
                state.cur_y = y;
                unsafe {
                    let _ = SetCapture(hwnd);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                if state.dragging {
                    let (x, y) = client_xy(lp);
                    state.cur_x = x;
                    state.cur_y = y;
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if state.dragging {
                    let (x, y) = client_xy(lp);
                    state.dragging = false;
                    state.cur_x = x;
                    state.cur_y = y;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    state.selection = normalize_rect(
                        state.start_x,
                        state.start_y,
                        state.cur_x,
                        state.cur_y,
                        state.width,
                        state.height,
                    );
                    if state.selection.is_none() {
                        state.cancelled = true;
                    }
                    state.done = true;
                }
                LRESULT(0)
            }
            WM_PAINT => {
                unsafe {
                    paint(hwnd, state);
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                if state.dragging {
                    state.dragging = false;
                    state.cancelled = true;
                    state.done = true;
                }
                LRESULT(0)
            }
            WM_CLOSE | WM_DESTROY => {
                state.dragging = false;
                state.cancelled = true;
                state.done = true;
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    pub fn snip_region() -> Result<Option<SnipImage>> {
        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
        ensure!(vw > 0 && vh > 0, "Virtual screen dimensions are invalid");
        let width = vw as u32;
        let height = vh as u32;

        let screen_dc = ScreenDc(unsafe { GetDC(None) });
        ensure!(!screen_dc.0.0.is_null(), "Could not acquire screen DC");

        let bright_dc = MemDc(unsafe { CreateCompatibleDC(Some(screen_dc.0)) });
        ensure!(!bright_dc.0.0.is_null(), "Could not create capture DC");
        let bright_bmp = OwnedBitmap(unsafe { CreateCompatibleBitmap(screen_dc.0, vw, vh) });
        ensure!(!bright_bmp.0.0.is_null(), "Could not create capture bitmap");

        {
            let _sel = SelectGuard {
                dc: bright_dc.0,
                prev: unsafe { SelectObject(bright_dc.0, HGDIOBJ(bright_bmp.0.0)) },
            };
            unsafe {
                BitBlt(
                    bright_dc.0,
                    0,
                    0,
                    vw,
                    vh,
                    Some(screen_dc.0),
                    vx,
                    vy,
                    SRCCOPY | CAPTUREBLT,
                )
                .context("Screen capture BitBlt failed")?;
            }
        }

        let byte_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| anyhow::anyhow!("Screen buffer size overflow"))?;
        let mut bright_bgra = vec![0u8; byte_len];
        let mut bmi = top_down_bmi(width, height);
        let rows = unsafe {
            GetDIBits(
                bright_dc.0,
                bright_bmp.0,
                0,
                height,
                Some(bright_bgra.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        ensure!(rows == vh, "Could not read screen pixels");

        let dim_bgra = dim_buffer(&bright_bgra);
        let dim_dc = MemDc(unsafe { CreateCompatibleDC(Some(screen_dc.0)) });
        ensure!(!dim_dc.0.0.is_null(), "Could not create dim backdrop DC");
        let dim_bmp = OwnedBitmap(unsafe { CreateCompatibleBitmap(screen_dc.0, vw, vh) });
        ensure!(
            !dim_bmp.0.0.is_null(),
            "Could not create dim backdrop bitmap"
        );

        let _bright_sel = SelectGuard {
            dc: bright_dc.0,
            prev: unsafe { SelectObject(bright_dc.0, HGDIOBJ(bright_bmp.0.0)) },
        };
        let _dim_sel = SelectGuard {
            dc: dim_dc.0,
            prev: unsafe { SelectObject(dim_dc.0, HGDIOBJ(dim_bmp.0.0)) },
        };
        let painted = unsafe {
            SetDIBitsToDevice(
                dim_dc.0,
                0,
                0,
                width,
                height,
                0,
                0,
                0,
                height,
                dim_bgra.as_ptr().cast(),
                &bmi,
                DIB_RGB_COLORS,
            )
        };
        ensure!(painted > 0, "Could not prepare dimmed backdrop");
        drop(dim_bgra);

        let back_dc = MemDc(unsafe { CreateCompatibleDC(Some(screen_dc.0)) });
        ensure!(!back_dc.0.0.is_null(), "Could not create backbuffer DC");
        let back_bmp = OwnedBitmap(unsafe { CreateCompatibleBitmap(screen_dc.0, vw, vh) });
        ensure!(
            !back_bmp.0.0.is_null(),
            "Could not create backbuffer bitmap"
        );
        let _back_sel = SelectGuard {
            dc: back_dc.0,
            prev: unsafe { SelectObject(back_dc.0, HGDIOBJ(back_bmp.0.0)) },
        };

        let module = unsafe { GetModuleHandleW(None) }.context("Could not get module handle")?;
        let instance = HINSTANCE(module.0);
        let seq = CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name: Vec<u16> = format!("OpenCopperSnipOverlay_{seq}\0")
            .encode_utf16()
            .collect();
        let cursor = unsafe { LoadCursorW(None, IDC_CROSS) }.ok();
        let wnd_class = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            hCursor: cursor.unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&wnd_class) } == 0 {
            bail!("Could not register snip overlay window class");
        }
        let _class_guard = ClassGuard {
            instance,
            name: class_name.clone(),
        };

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                PCWSTR(class_name.as_ptr()),
                w!("OpenCopper Snip"),
                WS_POPUP | WS_VISIBLE,
                vx,
                vy,
                vw,
                vh,
                None,
                None,
                Some(instance),
                None,
            )
            .context("Could not create snip overlay window")?
        };
        let _window_guard = WindowGuard(hwnd);

        let mut state = SnipState {
            width,
            height,
            bright_dc: bright_dc.0,
            dim_dc: dim_dc.0,
            back_dc: back_dc.0,
            dragging: false,
            start_x: 0,
            start_y: 0,
            cur_x: 0,
            cur_y: 0,
            selection: None,
            cancelled: false,
            done: false,
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut state as *mut SnipState) as isize);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
            let _ = InvalidateRect(Some(hwnd), None, false);
        }

        let mut msg = MSG::default();
        while !state.done {
            let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if ret.0 <= 0 {
                state.cancelled = true;
                break;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }

        if state.cancelled {
            return Ok(None);
        }
        let Some(rect) = state.selection else {
            return Ok(None);
        };
        let full_rgba = bgra_to_rgba(&bright_bgra);
        Ok(Some(crop_rgba(width, height, &full_rgba, rect)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_to_rgba_swaps_channels_and_forces_opaque_alpha() {
        let bgra = [10u8, 20, 30, 0, 200, 150, 100, 128];
        assert_eq!(bgra_to_rgba(&bgra), [30, 20, 10, 255, 100, 150, 200, 255]);
        // Incomplete trailing bytes are safely ignored.
        assert_eq!(bgra_to_rgba(&[1, 2, 3, 4, 99, 88]), [3, 2, 1, 255]);
    }

    #[test]
    fn normalize_rect_handles_reverse_drag_clamping_and_min_size() {
        assert_eq!(
            normalize_rect(10, 20, 50, 80, 100, 100),
            Some((10, 20, 40, 60))
        );
        assert_eq!(
            normalize_rect(50, 80, 10, 20, 100, 100),
            Some((10, 20, 40, 60))
        );
        assert_eq!(
            normalize_rect(-20, -10, 150, 120, 100, 80),
            Some((0, 0, 100, 80))
        );
        // Width or height < 4 must return None.
        assert_eq!(normalize_rect(10, 10, 13, 30, 100, 100), None);
        assert_eq!(normalize_rect(10, 10, 30, 13, 100, 100), None);
        assert_eq!(
            normalize_rect(10, 10, 14, 14, 100, 100),
            Some((10, 10, 4, 4))
        );
    }

    #[test]
    fn crop_rgba_extracts_exact_pixels_and_validates_bounds() {
        // 4x3 image where pixel (x, y) is (x, y, x+y, 255).
        let mut src = Vec::new();
        for y in 0u8..3 {
            for x in 0u8..4 {
                src.extend_from_slice(&[x, y, x + y, 255]);
            }
        }
        let cropped = crop_rgba(4, 3, &src, (1, 1, 2, 2)).unwrap();
        assert_eq!(cropped.width, 2);
        assert_eq!(cropped.height, 2);
        assert_eq!(
            cropped.rgba,
            vec![
                1, 1, 2, 255, // (1, 1)
                2, 1, 3, 255, // (2, 1)
                1, 2, 3, 255, // (1, 2)
                2, 2, 4, 255, // (2, 2)
            ]
        );
        assert!(crop_rgba(4, 3, &src, (3, 0, 2, 1)).is_err());
        assert!(crop_rgba(4, 3, &src, (0, 2, 1, 2)).is_err());
        assert!(crop_rgba(4, 3, &src, (0, 0, 0, 2)).is_err());
        assert!(crop_rgba(4, 3, &src[..10], (0, 0, 1, 1)).is_err());
    }
}
