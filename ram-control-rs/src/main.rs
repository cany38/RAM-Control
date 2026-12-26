#![cfg_attr(debug_assertions, windows_subsystem = "console")]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod data;
mod draw;
mod i18n;
mod metrics;
mod system_pages;
mod trace;
mod ui;

use std::ffi::c_void;
use std::io::Write;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{CreateMutexW, OpenProcess, WaitForSingleObject};
use windows_sys::Win32::UI::Controls::{IsDlgButtonChecked, WM_MOUSELEAVE};
use windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use data::wide;
use ui::{AppState, Command, WM_APP_CLOSE, WM_APP_SNAPSHOT, WM_APP_WORKSPACE};

fn main() {
    install_panic_hook();
    i18n::load();
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|arg| arg == "--probe-trace") {
        if let Some(out) = args.get(pos + 1) {
            trace::run_probe(out);
        }
        return;
    }
    // An elevated relaunch waits for the instance that launched it to exit first.
    if let Some(pos) = args.iter().position(|arg| arg == "--wait-pid") {
        let pid = args
            .get(pos + 1)
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(0);
        if pid != 0 {
            unsafe {
                let handle =
                    OpenProcess(windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE, 0, pid);
                if !handle.is_null() {
                    WaitForSingleObject(handle, 8000);
                    CloseHandle(handle);
                }
            }
        }
    }
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // One RAM Control at a time: a second launch focuses the existing window and exits.
        let mutex_name = wide("Local\\RamControlNativeInstance");
        if CreateMutexW(null(), 0, mutex_name.as_ptr()).is_null() {
            return;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            focus_existing_window(&wide("RamControlNative"));
            return;
        }
        let instance = GetModuleHandleW(null());
        let class_name = wide("RamControlNative");
        let window_title = wide("RAM Control");
        let cursor = LoadCursorW(null_mut(), IDC_ARROW);
        let embedded = LoadIconW(instance, 1usize as *const u16);
        let icon = if embedded.is_null() {
            make_app_icon(instance)
        } else {
            embedded
        };

        let window_class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: icon,
            hCursor: cursor,
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
        };
        if RegisterClassW(&window_class) == 0 {
            eprintln!("RegisterClassW failed");
            return;
        }

        let dpi = GetDpiForSystem().max(96);
        let scale = dpi as f32 / 96.0;
        let mut work = std::mem::zeroed::<RECT>();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut RECT as *mut c_void, 0);
        let work_w = (work.right - work.left).max(800);
        let work_h = (work.bottom - work.top).max(600);
        // First launch: a Task Manager-sized window centered on the primary work area.
        let mut client_w = (900.0 * scale).round() as i32;
        let mut client_h = (600.0 * scale).round() as i32;
        client_w = client_w
            .min(work_w - 24)
            .max((860.0 * scale).round() as i32);
        client_h = client_h
            .min(work_h - 24)
            .max((560.0 * scale).round() as i32);

        let mut rect = RECT {
            left: 0,
            top: 0,
            right: client_w,
            bottom: client_h,
        };
        AdjustWindowRectExForDpi(&mut rect, WS_OVERLAPPEDWINDOW, 0, WS_EX_APPWINDOW, dpi);
        let mut window_w = rect.right - rect.left;
        let mut window_h = rect.bottom - rect.top;
        let mut x = work.left + (work_w - window_w) / 2;
        let mut y = work.top + (work_h - window_h) / 2;
        // Later launches: reopen where and how the window was closed (size, position, maximized).
        let mut maximized = false;
        if let Some((saved, was_maximized)) = saved_window_placement(scale) {
            x = saved.left;
            y = saved.top;
            window_w = saved.right - saved.left;
            window_h = saved.bottom - saved.top;
            maximized = was_maximized;
        }

        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            class_name.as_ptr(),
            window_title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            window_w,
            window_h,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            eprintln!("CreateWindowExW failed");
            return;
        }

        let state = Box::into_raw(Box::new(AppState::new()));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
        (*state).on_create(hwnd);
        (*state).apply_topmost();

        let dark: i32 = 1;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark as *const i32 as *const c_void,
            4,
        );
        let corner: i32 = 2;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner as *const i32 as *const c_void,
            4,
        );

        ShowWindow(hwnd, if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
        UpdateWindow(hwnd);

        let mut message = std::mem::zeroed::<MSG>();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState };
    match message {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut paint = unsafe { std::mem::zeroed::<PAINTSTRUCT>() };
            let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
            if !state.is_null() {
                unsafe { (*state).on_paint(hdc) };
            }
            unsafe { EndPaint(hwnd, &paint) };
            0
        }
        WM_SIZE => {
            if !state.is_null() {
                unsafe { (*state).invalidate() };
            }
            0
        }
        WM_TIMER | WM_APP_SNAPSHOT | WM_APP_CLOSE => {
            if !state.is_null() {
                unsafe { (*state).on_timer() };
            }
            0
        }
        WM_APP_WORKSPACE => {
            if !state.is_null() {
                let command = unsafe { (*state).take_command() };
                if let Some(command) = command {
                    workspace_command(hwnd, command);
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            if !state.is_null() {
                let x = (lparam as u32 & 0xFFFF) as i16 as i32;
                let y = ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32;
                unsafe { (*state).on_mouse_move(x, y) };
            }
            0
        }
        WM_MOUSELEAVE => {
            if !state.is_null() {
                unsafe { (*state).on_mouse_leave() };
            }
            0
        }
        WM_LBUTTONDOWN => {
            if !state.is_null() {
                let x = (lparam as u32 & 0xFFFF) as i16 as i32;
                let y = ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32;
                unsafe { (*state).on_mouse_down(x, y) };
            }
            0
        }
        WM_LBUTTONUP => {
            if !state.is_null() {
                let x = (lparam as u32 & 0xFFFF) as i16 as i32;
                let y = ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32;
                unsafe { (*state).on_mouse_up(x, y) };
            }
            0
        }
        WM_RBUTTONDOWN => {
            if !state.is_null() {
                let x = (lparam as u32 & 0xFFFF) as i16 as i32;
                let y = ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32;
                unsafe { (*state).on_rbutton_down(x, y) };
            }
            0
        }
        WM_RBUTTONUP => {
            if !state.is_null() {
                let x = (lparam as u32 & 0xFFFF) as i16 as i32;
                let y = ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32;
                unsafe { (*state).on_rbutton_up(x, y) };
            }
            0
        }
        WM_MOUSEWHEEL => {
            if !state.is_null() {
                let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
                let mut point = POINT {
                    x: lparam as i16 as i32,
                    y: (lparam >> 16) as i16 as i32,
                };
                unsafe {
                    ScreenToClient(hwnd, &mut point);
                    (*state).on_wheel(delta, point.x, point.y);
                }
            }
            0
        }
        WM_KEYDOWN => {
            if !state.is_null() {
                unsafe { (*state).on_key(wparam as u32) };
            }
            0
        }
        WM_CHAR => {
            if !state.is_null() {
                unsafe { (*state).on_char(wparam as u32) };
            }
            0
        }
        WM_SETCURSOR => {
            if (lparam as u32 & 0xFFFF) == HTCLIENT {
                if !state.is_null() {
                    unsafe { SetCursor((*state).cursor_for()) };
                }
                return 1;
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        WM_GETMINMAXINFO => {
            if !state.is_null() {
                let (min_w, min_h) = unsafe { (*state).min_size() };
                let info = lparam as *mut MINMAXINFO;
                if !info.is_null() {
                    unsafe {
                        (*info).ptMinTrackSize.x = min_w;
                        (*info).ptMinTrackSize.y = min_h;
                    }
                }
            }
            0
        }
        WM_DPICHANGED => {
            if !state.is_null() {
                let dpi = (wparam & 0xFFFF) as u32;
                unsafe { (*state).on_dpi_changed(dpi) };
                let suggested = lparam as *const RECT;
                if !suggested.is_null() {
                    let r = unsafe { *suggested };
                    unsafe {
                        SetWindowPos(
                            hwnd,
                            null_mut(),
                            r.left,
                            r.top,
                            r.right - r.left,
                            r.bottom - r.top,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
            }
            0
        }
        WM_CLOSE => {
            // Iconic windows report the window's last visible placement, so minimize -> close keeps it.
            save_window_placement(hwnd);
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_ENDSESSION => {
            if wparam != 0 {
                save_window_placement(hwnd);
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            0
        }
        WM_NCDESTROY => {
            if !state.is_null() {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    (*state).stop_sampling();
                    drop(Box::from_raw(state));
                }
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn focus_existing_window(class_name: &[u16]) {
    unsafe {
        let hwnd = FindWindowW(class_name.as_ptr(), null());
        if hwnd.is_null() {
            return;
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
        BringWindowToTop(hwnd);
    }
}

/// Remembers the window rectangle and maximized state so the next launch reopens the same way.
fn save_window_placement(hwnd: HWND) {
    unsafe {
        let mut placement: WINDOWPLACEMENT = std::mem::zeroed();
        placement.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(hwnd, &mut placement) == 0 {
            return;
        }
        let maximized = placement.showCmd as i32 == SW_SHOWMAXIMIZED;
        let r = placement.rcNormalPosition;
        let _ = system_pages::write_local(
            "window.txt",
            &format!(
                "{}\n{}\n{}\n{}\n{}\n",
                maximized as u8, r.left, r.top, r.right, r.bottom
            ),
        );
    }
}

/// Returns the saved window rectangle (validated against the current monitors) and maximized flag.
fn saved_window_placement(scale: f32) -> Option<(RECT, bool)> {
    let text = std::fs::read_to_string(system_pages::local_dir().join("window.txt")).ok()?;
    let mut lines = text.lines();
    let maximized = lines.next()? == "1";
    let left: i32 = lines.next()?.parse().ok()?;
    let top: i32 = lines.next()?.parse().ok()?;
    let right: i32 = lines.next()?.parse().ok()?;
    let bottom: i32 = lines.next()?.parse().ok()?;
    let min_w = (860.0 * scale).round() as i32;
    let min_h = (560.0 * scale).round() as i32;
    let w = (right - left).max(min_w);
    let h = (bottom - top).max(min_h);
    let mut rect = RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    };
    unsafe {
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONULL);
        if monitor.is_null() {
            return None;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let wa = info.rcWork;
        let grab_w = (160.0 * scale).round() as i32;
        let grab_h = (48.0 * scale).round() as i32;
        // Keep the title bar reachable: move the window only when it would sit off-screen.
        if rect.right < wa.left + grab_w || rect.left > wa.right - grab_w {
            rect.left = wa.left + (wa.right - wa.left - w) / 2;
        } else {
            rect.left = rect.left.min(wa.right - grab_w).max(wa.left - (w - grab_w));
        }
        rect.right = rect.left + w;
        if rect.bottom < wa.top + grab_h || rect.top > wa.bottom - grab_h {
            rect.top = wa.top + (wa.bottom - wa.top - h) / 2;
        } else {
            rect.top = rect.top.min(wa.bottom - grab_h).max(wa.top);
        }
        rect.bottom = rect.top + h;
        Some((rect, maximized))
    }
}

fn workspace_command(hwnd: HWND, command: Command) {
    let prompt = match &command {
        Command::NewTask => {
            unsafe {
                DialogBoxParamW(
                    GetModuleHandleW(null()),
                    101usize as *const u16,
                    hwnd,
                    Some(run_task_dialog),
                    0,
                );
            }
            return;
        }
        Command::Elevate => {
            restart_elevated(hwnd);
            return;
        }
        Command::Service(name, action) => {
            let question = match action {
                system_pages::ServiceAction::Start => i18n::localize("Start service \"{name}\"?"),
                system_pages::ServiceAction::Stop => i18n::localize("Stop service \"{name}\"?"),
                system_pages::ServiceAction::Restart => {
                    i18n::localize("Restart service \"{name}\"?")
                }
            };
            question.replace("{name}", &name)
        }
        Command::Disconnect(_) => i18n::localize("Disconnect the selected session?").to_owned(),
        Command::ClearHistory => {
            i18n::localize("Clear usage history recorded by RAM Control?").to_owned()
        }
    };
    unsafe {
        if MessageBoxW(
            hwnd,
            wide(&prompt).as_ptr(),
            wide("RAM Control").as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) == IDYES
        {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
            if !state.is_null() {
                (*state).finish_command(command);
            }
        }
    }
}

/// Opens an administrator instance that waits for this one, then closes this window. Nothing
/// changes when the user declines the UAC prompt.
fn restart_elevated(hwnd: HWND) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let args = format!("--wait-pid {}", std::process::id());
    unsafe {
        let result = ShellExecuteW(
            hwnd,
            wide("runas").as_ptr(),
            wide(&exe.to_string_lossy()).as_ptr(),
            wide(&args).as_ptr(),
            null(),
            SW_SHOWNORMAL,
        );
        if result as usize > 32 {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}

unsafe extern "system" fn run_task_dialog(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    _: LPARAM,
) -> isize {
    unsafe {
        match message {
            WM_INITDIALOG => {
                use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
                // The embedded dialog template is English; retitle its controls for other languages.
                if i18n::lang() != i18n::Lang::En {
                    let title = wide(i18n::localize("Run new task"));
                    let prompt = wide(i18n::localize("Enter the program name or path:"));
                    let admin = wide(i18n::localize("Create this task with admin rights"));
                    let ok = wide(i18n::localize("OK"));
                    let cancel = wide(i18n::localize("Cancel"));
                    SetWindowTextW(hwnd, title.as_ptr());
                    SetDlgItemTextW(hwnd, 1000, prompt.as_ptr());
                    SetDlgItemTextW(hwnd, 1002, admin.as_ptr());
                    SetDlgItemTextW(hwnd, 1, ok.as_ptr());
                    SetDlgItemTextW(hwnd, 2, cancel.as_ptr());
                }
                SetFocus(GetDlgItem(hwnd, 1001));
                0
            }
            WM_CLOSE => {
                EndDialog(hwnd, 0);
                1
            }
            WM_COMMAND => match (wparam & 0xffff) as i32 {
                IDCANCEL => {
                    EndDialog(hwnd, 0);
                    1
                }
                IDOK => {
                    let mut buffer = [0u16; 2048];
                    let len = GetDlgItemTextW(hwnd, 1001, buffer.as_mut_ptr(), buffer.len() as i32)
                        as usize;
                    let value = String::from_utf16_lossy(&buffer[..len]);
                    let value = value.trim();
                    if value.is_empty() {
                        return 1;
                    }
                    let (file, args) = if std::path::Path::new(value).is_file() {
                        (value, "")
                    } else if let Some(quoted) = value.strip_prefix('"') {
                        quoted.split_once('"').unwrap_or((quoted, ""))
                    } else {
                        value.split_once(char::is_whitespace).unwrap_or((value, ""))
                    };
                    let verb = if IsDlgButtonChecked(hwnd, 1002) == 1 {
                        "runas"
                    } else {
                        "open"
                    };
                    let result = ShellExecuteW(
                        hwnd,
                        wide(verb).as_ptr(),
                        wide(file).as_ptr(),
                        wide(args.trim()).as_ptr(),
                        null(),
                        SW_SHOWNORMAL,
                    );
                    if result as usize > 32 {
                        EndDialog(hwnd, 1);
                    } else {
                        MessageBoxW(
                            hwnd,
                            wide(i18n::localize(
                                "Could not start the program. Check the name, path and permissions.",
                            ))
                            .as_ptr(),
                            wide(i18n::localize("Run new task")).as_ptr(),
                            MB_OK | MB_ICONERROR,
                        );
                    }
                    1
                }
                _ => 0,
            },
            _ => 0,
        }
    }
}

fn make_app_icon(instance: HINSTANCE) -> HICON {
    const SIZE: usize = 32;
    let mut xor = vec![0u8; SIZE * SIZE * 4];
    let mut and_mask = vec![0u8; (SIZE * SIZE) / 8];
    let rounded = |x: i32, y: i32| -> bool {
        let (l, t, r, b, radius) = (2, 2, 29, 29, 7);
        if x < l || y < t || x > r || y > b {
            return false;
        }
        if (x < l + radius || x > r - radius) && (y < t + radius || y > b - radius) {
            let cx = if x < l + radius {
                l + radius
            } else {
                r - radius
            };
            let cy = if y < t + radius {
                t + radius
            } else {
                b - radius
            };
            let dx = x - cx;
            let dy = y - cy;
            return dx * dx + dy * dy <= radius * radius;
        }
        true
    };
    for y in 0..SIZE {
        for x in 0..SIZE {
            let inside = rounded(x as i32, y as i32);
            let index = (y * SIZE + x) * 4;
            if inside {
                xor[index] = 246;
                xor[index + 1] = 130;
                xor[index + 2] = 59;
                xor[index + 3] = 255;
            } else {
                let bit = y * SIZE + x;
                and_mask[bit / 8] |= 0x80 >> (bit % 8);
            }
        }
    }
    let bars = [
        (9, 13, 3, 23),
        (14, 9, 3, 23),
        (19, 17, 3, 23),
        (24, 12, 3, 23),
    ];
    for (x, top, width, bottom) in bars {
        for y in top..bottom {
            for px in x..x + width {
                let index = (y as usize * SIZE + px as usize) * 4;
                xor[index] = 255;
                xor[index + 1] = 255;
                xor[index + 2] = 255;
                xor[index + 3] = 255;
            }
        }
    }
    let icon = unsafe {
        CreateIcon(
            instance,
            SIZE as i32,
            SIZE as i32,
            1,
            32,
            and_mask.as_ptr(),
            xor.as_ptr(),
        )
    };
    if icon.is_null() {
        unsafe { LoadIconW(null_mut(), IDI_APPLICATION) }
    } else {
        icon
    }
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let dir = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
        let path = format!("{dir}\\RamControl");
        let _ = std::fs::create_dir_all(&path);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(format!("{path}\\error.log"))
        {
            let _ = writeln!(file, "--- panic ---\n{info}");
        }
    }));
}
