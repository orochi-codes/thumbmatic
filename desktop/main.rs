#![windows_subsystem = "windows"]
// All window handles and drawing state live on the UI thread.
#![allow(unsafe_op_in_unsafe_fn)]
mod settings;
mod shared;
use anyhow::{Result, ensure};
use shared::*;
use std::{
    cell::RefCell,
    fs,
    ptr::{null, null_mut},
    time::Instant,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Storage::FileSystem::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const BG: u32 = 0x0c0a0b;
const SURFACE: u32 = 0x1e191b;
const INK: u32 = 0xfffafa;
const MUTED: u32 = 0xc7bbbe;
const ACCENT: u32 = 0xff5353;
const ROWS: [(&str, &str, &str, u32); 6] = [
    ("Photoshop", "PSD / PSB", "Ps", 0xff9999),
    ("Illustrator", "AI", "Ai", 0xff9999),
    ("CorelDRAW", "CDR", "Cd", 0xff9999),
    ("Figma", "FIG", "Fi", 0xff9999),
    ("PostScript", "EPS", "Ep", 0xff9999),
    ("TIFF images", "TIF / TIFF", "Ti", 0xff9999),
];
const ACTIONS: [(&str, i32, i32, i32); 4] = [
    ("Clear cache", 28, 552, 140),
    ("Apply settings", 310, 552, 170),
    ("Minimize", 392, 20, 38),
    ("Close", 441, 20, 38),
];
const WIDTH: i32 = 508;
const HEIGHT: i32 = 615;
#[derive(Default)]
struct View {
    checked: [bool; 6],
    active: bool,
    healthy: bool,
    cache: String,
    recent: String,
    hint: String,
    last_scan: Option<Instant>,
    icon: HICON,
}
thread_local! {static VIEW:RefCell<View>=RefCell::new(View::default());}
fn rgb(value: u32) -> u32 {
    value.swap_bytes() >> 8
}
unsafe fn fill(dc: HDC, rect: [i32; 4], radius: i32, color: u32) {
    let [x, y, w, h] = rect;
    let pen = SelectObject(dc, GetStockObject(NULL_PEN));
    let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
    SetDCBrushColor(dc, rgb(color));
    RoundRect(dc, x, y, x + w + 1, y + h + 1, 2 * radius, 2 * radius);
    SelectObject(dc, brush);
    SelectObject(dc, pen);
}
unsafe fn text(dc: HDC, value: &str, rect: [i32; 4], style: (i32, bool, u32), align: u32) {
    let [x, y, w, h] = rect;
    let (height, bold, color) = style;
    let font = CreateFontW(
        -height,
        0,
        0,
        0,
        if bold { 700 } else { 400 },
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        windows_sys::w!("Segoe UI"),
    );
    let previous = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, rgb(color));
    let mut area = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    DrawTextW(
        dc,
        wide(value).as_ptr(),
        -1,
        &mut area,
        align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
    SelectObject(dc, previous);
    DeleteObject(font);
}
unsafe fn paint(dc: HDC, v: &View) {
    fill(dc, [0, 0, WIDTH, HEIGHT], 0, BG);
    DrawIconEx(dc, 28, 20, v.icon, 44, 44, 0, null_mut(), DI_NORMAL);
    text(dc, "Thumbmatic", [81, 15, 290, 40], (28, true, INK), 0);
    let (label, tint) = if !v.healthy {
        ("Provider needs repair", 0xf08080)
    } else if v.active {
        ("●  Enabled in File Explorer", ACCENT)
    } else {
        ("○  Thumbnails paused", MUTED)
    };
    text(dc, label, [31, 70, 450, 25], (15, true, tint), 0);
    text(dc, &v.hint, [31, 100, 458, 24], (13, false, MUTED), 0);
    fill(dc, [24, 150, 460, 311], 16, SURFACE);
    for row in 1..6 {
        fill(dc, [46, 158 + 49 * row, 415, 1], 0, 0x403337);
    }
    text(
        dc,
        "Latest activity",
        [31, 476, 220, 24],
        (13, true, MUTED),
        0,
    );
    text(
        dc,
        &v.cache,
        [253, 476, 222, 24],
        (13, false, MUTED),
        DT_RIGHT,
    );
    text(dc, &v.recent, [31, 501, 448, 28], (13, false, INK), 0);
}
unsafe fn draw_button(item: &DRAWITEMSTRUCT, v: &View) {
    let idx = item.CtlID as usize - 100;
    let dc = item.hDC;
    let hover = item.itemState & (ODS_HOTLIGHT | ODS_SELECTED) != 0;
    let (w, h) = (item.rcItem.right, item.rcItem.bottom);
    if idx < 6 {
        let (label, suffix, mark, accent) = ROWS[idx];
        fill(dc, [0, 0, w, h], 0, if hover { 0x372326 } else { SURFACE });
        let mut tint = 0;
        for shift in [0, 8, 16] {
            tint |= ((((accent >> shift) & 255) * 36 + ((SURFACE >> shift) & 255) * 219) / 255)
                << shift;
        }
        fill(dc, [12, 8, 34, 32], 8, tint);
        text(dc, mark, [12, 8, 34, 32], (12, true, accent), DT_CENTER);
        text(dc, label, [61, 0, 190, 48], (14, false, INK), 0);
        text(dc, suffix, [248, 0, 112, 48], (12, false, MUTED), DT_RIGHT);
        let on = v.checked[idx];
        fill(
            dc,
            [384, 13, 40, 22],
            11,
            if on { ACCENT } else { 0x665b60 },
        );
        fill(
            dc,
            [if on { 405 } else { 387 }, 16, 16, 16],
            8,
            if on { BG } else { INK },
        );
    } else {
        let label = match idx {
            8 => "–",
            9 => "×",
            _ => ACTIONS[idx - 6].0,
        };
        fill(dc, [0, 0, w, h], 0, BG);
        fill(
            dc,
            [0, 0, w, h],
            10,
            match (idx == 7, hover) {
                (true, true) => 0xff8080,
                (true, false) => ACCENT,
                (false, true) => 0x48262a,
                _ => SURFACE,
            },
        );
        text(
            dc,
            label,
            [0, 0, w, h],
            (13, true, if idx == 7 { BG } else { INK }),
            DT_CENTER,
        );
    }
    if item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0 {
        DrawFocusRect(
            dc,
            &RECT {
                left: 4,
                top: 4,
                right: w - 4,
                bottom: h - 4,
            },
        );
    }
}
unsafe fn update(hwnd: HWND, force: bool) {
    if IsIconic(hwnd) != 0 {
        return;
    }
    VIEW.with_borrow_mut(|v| {
        if force {
            v.active = settings::current().contains(&true);
            v.healthy = settings::healthy();
        }
        if force
            || v.last_scan
                .is_none_or(|time| time.elapsed().as_secs() >= 10)
        {
            if let Ok(bytes) = settings::cache(false, false) {
                v.cache = format!("Cache   {:.1} MiB", bytes as f64 / 1048576.);
            }
            v.last_scan = Some(Instant::now());
        }
        if let Ok(path) = root()
            && let Ok(s) = fs::read_to_string(path.join("activity.txt"))
            && !s.is_empty()
        {
            v.recent = s;
        }
    });
    InvalidateRect(hwnd, null(), 0);
}
unsafe fn click(hwnd: HWND, idx: usize) -> Result<()> {
    match idx {
        0..=5 => {
            let on = VIEW.with_borrow_mut(|v| {
                v.checked[idx] = !v.checked[idx];
                v.checked[idx]
            });
            let ctrl = GetDlgItem(hwnd, 100 + idx as i32);
            SetWindowTextW(
                ctrl,
                wide(&format!(
                    "{} {}",
                    ROWS[idx].0,
                    if on { "on" } else { "off" }
                ))
                .as_ptr(),
            );
            InvalidateRect(ctrl, null(), 0);
        }
        6 | 7 => {
            let message = if idx == 6 {
                settings::cache(true, false)?;
                "Local previews cleared. Windows manages its own cache."
            } else {
                settings::apply(VIEW.with_borrow(|v| v.checked))?;
                "Settings saved. Reopen your folder in Large icons view."
            };
            VIEW.with_borrow_mut(|v| v.hint = message.into());
            update(hwnd, true);
        }
        8 => {
            ShowWindow(hwnd, SW_MINIMIZE);
        }
        9 => {
            DestroyWindow(hwnd);
        }
        _ => (),
    }
    Ok(())
}
unsafe extern "system" fn window(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            VIEW.with_borrow(|v| paint(dc, v));
            EndPaint(hwnd, &ps);
        }
        WM_ERASEBKGND => return 1,
        WM_DRAWITEM if (100..110).contains(&w) && l != 0 => {
            VIEW.with_borrow(|v| draw_button(&*(l as *const DRAWITEMSTRUCT), v));
            return 1;
        }
        WM_LBUTTONDOWN => {
            ReleaseCapture();
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, l);
        }
        WM_COMMAND if (100..110).contains(&w) => {
            if let Err(e) = click(hwnd, w - 100) {
                error(e)
            }
        }
        WM_ACTIVATE if w & 65535 != 0 => update(hwnd, true),
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}
unsafe fn show() -> Result<()> {
    let instance = GetModuleHandleW(null());
    let class = windows_sys::w!("ThumbmaticSettings");
    let icon = LoadImageW(instance, 1usize as _, IMAGE_ICON, 64, 64, LR_SHARED) as HICON;
    VIEW.with_borrow_mut(|v| {
        v.icon = icon;
        v.checked = settings::current();
        v.hint = "Explorer loads thumbnails even when this window is closed.".into();
        v.recent = "Waiting for your first thumbnail.".into();
    });
    let wc = WNDCLASSW {
        lpfnWndProc: Some(window),
        lpszClassName: class,
        hInstance: instance,
        hIcon: icon,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..Default::default()
    };
    ensure!(RegisterClassW(&wc) != 0, "Cannot register settings window");
    let hwnd = CreateWindowExW(
        WS_EX_APPWINDOW,
        class,
        windows_sys::w!("Thumbmatic  ·  Explorer thumbnails"),
        WS_POPUP | WS_MINIMIZEBOX | WS_CLIPCHILDREN | WS_SYSMENU,
        (GetSystemMetrics(SM_CXSCREEN) - WIDTH) / 2,
        (GetSystemMetrics(SM_CYSCREEN) - HEIGHT) / 2,
        WIDTH,
        HEIGHT,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    ensure!(!hwnd.is_null(), "Cannot open settings window");
    SetWindowRgn(
        hwnd,
        CreateRoundRectRgn(0, 0, WIDTH + 1, HEIGHT + 1, 44, 44),
        0,
    );
    for i in 0..10 {
        let (name, x, y, w, h) = if i < 6 {
            (ROWS[i].0, 34, 159 + 49 * i as i32, 440, 48)
        } else {
            let (name, x, y, w) = ACTIONS[i - 6];
            (name, x, y, w, 38)
        };
        let child = CreateWindowExW(
            0,
            windows_sys::w!("BUTTON"),
            wide(name).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
            x,
            y,
            w,
            h,
            hwnd,
            (100 + i) as HMENU,
            instance,
            null(),
        );
        ensure!(!child.is_null(), "Cannot create {name}");
    }
    update(hwnd, true);
    ShowWindow(hwnd, SW_SHOW);
    let watch = FindFirstChangeNotificationW(
        wide(&root()?.to_string_lossy()).as_ptr(),
        0,
        FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME,
    );
    let count = u32::from(watch != INVALID_HANDLE_VALUE);
    let mut msg = MSG::default();
    'events: loop {
        let wake =
            MsgWaitForMultipleObjectsEx(count, &watch, u32::MAX, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        if wake == WAIT_FAILED {
            break;
        }
        if count == 1 && wake == WAIT_OBJECT_0 {
            if FindNextChangeNotification(watch) == 0 {
                break;
            }
            update(hwnd, false);
        }
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_QUIT {
                break 'events;
            }
            if msg.message == WM_KEYDOWN {
                match msg.wParam as u16 {
                    VK_ESCAPE => {
                        DestroyWindow(hwnd);
                        continue;
                    }
                    VK_RETURN => {
                        click(hwnd, 7)?;
                        continue;
                    }
                    VK_TAB => {
                        let next = GetNextDlgTabItem(
                            hwnd,
                            GetFocus(),
                            (GetKeyState(VK_SHIFT as i32) < 0) as i32,
                        );
                        SetFocus(next);
                        continue;
                    }
                    _ => (),
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if count != 0 {
        FindCloseChangeNotification(watch);
    }
    Ok(())
}
fn run() -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let mode = std::env::args().nth(1).unwrap_or_default();
    let result =
        settings::prepare(&mode).and_then(|open| if open { unsafe { show() } } else { Ok(()) });
    unsafe {
        CoUninitialize();
    }
    result
}
fn main() {
    if let Err(e) = run() {
        error(e);
        std::process::exit(1)
    }
}
