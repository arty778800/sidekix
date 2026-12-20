//! Windows-only resize cover for transparent WebView2 mode transitions (`orb <-> chat`).
//!
//! When a transparent WebView2 HWND grows upward by ~800 px (orb -> chat), DWM immediately
//! composites the old 192x162 DirectComposition surface at the new HWND's top-left corner
//! (way above the chat panel) until WebView2 commits its first resized frame. Shrinking back
//! (chat -> orb) does the reverse: DWM composites the empty transparent top-left of the old
//! tall surface at the bottom, making the companion blink out and back in.
//!
//! Fix: before `SetWindowPos`, snapshot the companion's current screen rectangle onto a tiny
//! topmost click-through layered cover HWND, flush DWM so the cover is on screen, and cloak
//! the main HWND with `DWMWA_CLOAK = 1` (so it stays visible and WebView2 still resizes and
//! paints normally, while DWM hides the stale surface). Once the page confirms the resized
//! frame has painted, `reveal()` uncloaks the main HWND, flushes DWM, and hides the cover.
//! A 350 ms safety timer guarantees the window can never remain cloaked.

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{mpsc, OnceLock};
    use std::time::Duration;
    use tauri::WebviewWindow;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
    use windows::Win32::Graphics::Dwm::{DwmFlush, DwmSetWindowAttribute, DWMWA_CLOAK};
    use windows::Win32::Graphics::Gdi::{
        AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BitBlt,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
        HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HTTRANSPARENT,
        HWND_TOPMOST, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, RegisterClassExW,
        SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, SetWindowPos, ShowWindow,
        TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WM_APP, WM_NCHITTEST, WM_USER,
        WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT, WS_POPUP,
    };
    use windows::core::w;

    const WAKE: u32 = WM_APP + 47;
    const SAFETY_MS: u64 = 350;

    enum Cmd {
        Show { x: i32, y: i32, w: i32, h: i32, ack: mpsc::SyncSender<()> },
        Hide { ack: mpsc::SyncSender<()> },
    }

    static TX: OnceLock<(u32, mpsc::Sender<Cmd>)> = OnceLock::new();
    static CLOAKED: AtomicBool = AtomicBool::new(false);
    static GEN: AtomicU64 = AtomicU64::new(0);

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if msg == WM_NCHITTEST {
            return LRESULT(HTTRANSPARENT as isize);
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn start_thread() -> (u32, mpsc::Sender<Cmd>) {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (id_tx, id_rx) = mpsc::sync_channel::<u32>(1);
        let _ = std::thread::Builder::new()
            .name("sidekix-resize-cover".into())
            .spawn(move || unsafe {
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
                let _ = id_tx.send(GetCurrentThreadId());

                let Ok(instance) = GetModuleHandleW(None) else { return };
                let cls = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(wndproc),
                    hInstance: instance.into(),
                    lpszClassName: w!("SidekixResizeCover"),
                    ..Default::default()
                };
                RegisterClassExW(&cls);

                let Ok(cover) = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                    w!("SidekixResizeCover"),
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    None,
                    None,
                    Some(instance.into()),
                    None,
                ) else {
                    return;
                };

                let handle = |cmd: Cmd| match cmd {
                    Cmd::Show { x, y, w, h, ack } => {
                        if w > 0 && h > 0 {
                            let screen = GetDC(None);
                            let mem_dc = CreateCompatibleDC(Some(screen));
                            let mut info = BITMAPINFO::default();
                            info.bmiHeader = BITMAPINFOHEADER {
                                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                                biWidth: w,
                                biHeight: -h,
                                biPlanes: 1,
                                biBitCount: 32,
                                biCompression: BI_RGB.0,
                                ..Default::default()
                            };
                            let mut bits = std::ptr::null_mut();
                            if let Ok(bmp) = CreateDIBSection(Some(mem_dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                                let old = SelectObject(mem_dc, HGDIOBJ(bmp.0));
                                let _ = BitBlt(mem_dc, 0, 0, w, h, Some(screen), x, y, SRCCOPY);
                                // Opaque per-window alpha (AlphaFormat = 0): displays the exact BitBlt RGB pixels.
                                let blend = BLENDFUNCTION {
                                    BlendOp: AC_SRC_OVER as u8,
                                    BlendFlags: 0,
                                    SourceConstantAlpha: 255,
                                    AlphaFormat: 0,
                                };
                                let pos = POINT { x, y };
                                let size = SIZE { cx: w, cy: h };
                                let src = POINT { x: 0, y: 0 };
                                let _ = UpdateLayeredWindow(
                                    cover,
                                    Some(screen),
                                    Some(&pos),
                                    Some(&size),
                                    Some(mem_dc),
                                    Some(&src),
                                    COLORREF(0),
                                    Some(&blend),
                                    ULW_ALPHA,
                                );
                                let _ = ShowWindow(cover, SW_SHOWNOACTIVATE);
                                let _ = SetWindowPos(
                                    cover,
                                    Some(HWND_TOPMOST),
                                    x,
                                    y,
                                    w,
                                    h,
                                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                                );
                                SelectObject(mem_dc, old);
                                let _ = DeleteObject(HGDIOBJ(bmp.0));
                            }
                            let _ = DeleteDC(mem_dc);
                            ReleaseDC(None, screen);
                            let _ = DwmFlush();
                        }
                        let _ = ack.send(());
                    }
                    Cmd::Hide { ack } => {
                        let _ = ShowWindow(cover, SW_HIDE);
                        let _ = ack.send(());
                    }
                };

                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WAKE {
                        while let Ok(cmd) = rx.try_recv() {
                            handle(cmd);
                        }
                    } else {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            });
        (id_rx.recv().unwrap_or(0), tx)
    }

    fn send(cmd: Cmd) {
        let (tid, tx) = TX.get_or_init(start_thread);
        if *tid == 0 {
            return;
        }
        let _ = tx.send(cmd);
        unsafe {
            let _ = PostThreadMessageW(*tid, WAKE, WPARAM(0), LPARAM(0));
        }
    }

    fn set_cloak(hwnd_raw: isize, cloak: bool) {
        let val: u32 = if cloak { 1 } else { 0 };
        unsafe {
            let _ = DwmSetWindowAttribute(
                HWND(hwnd_raw as *mut core::ffi::c_void),
                DWMWA_CLOAK,
                &val as *const u32 as *const core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    pub fn begin(window: &WebviewWindow, x: i32, y: i32, w: i32, h: i32) {
        let Ok(hwnd) = window.hwnd() else { return };
        let raw = hwnd.0 as isize;
        let seq = GEN.fetch_add(1, Ordering::SeqCst) + 1;
        // If already cloaked (rapid double toggle), keep the existing cover and extend the safety timer.
        if !CLOAKED.swap(true, Ordering::SeqCst) {
            let (ack_tx, ack_rx) = mpsc::sync_channel(1);
            send(Cmd::Show { x, y, w, h, ack: ack_tx });
            let _ = ack_rx.recv_timeout(Duration::from_millis(80));
            set_cloak(raw, true);
        }
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(SAFETY_MS));
            if GEN.load(Ordering::SeqCst) == seq && CLOAKED.swap(false, Ordering::SeqCst) {
                set_cloak(raw, false);
                unsafe {
                    let _ = DwmFlush();
                }
                let (ack_tx, ack_rx) = mpsc::sync_channel(1);
                send(Cmd::Hide { ack: ack_tx });
                let _ = ack_rx.recv_timeout(Duration::from_millis(80));
            }
        });
    }

    pub fn reveal(window: &WebviewWindow) {
        GEN.fetch_add(1, Ordering::SeqCst);
        if !CLOAKED.swap(false, Ordering::SeqCst) {
            return;
        }
        if let Ok(hwnd) = window.hwnd() {
            set_cloak(hwnd.0 as isize, false);
            unsafe {
                let _ = DwmFlush();
            }
        }
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        send(Cmd::Hide { ack: ack_tx });
        let _ = ack_rx.recv_timeout(Duration::from_millis(80));
    }
}

#[cfg(not(windows))]
mod imp {
    use tauri::WebviewWindow;
    pub fn begin(_window: &WebviewWindow, _x: i32, _y: i32, _w: i32, _h: i32) {}
    pub fn reveal(_window: &WebviewWindow) {}
}

pub use imp::{begin, reveal};
