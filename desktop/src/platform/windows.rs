//! Windows: windows and input through Win32, the picture through GDI, controls through UI Automation.
use super::{App, Button, Element, Key, Modifier, Rect, Stroke, Window, same_app};
use crate::base::*;
use crate::policy::normal_id;
use image::RgbImage;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmGetWindowAttribute, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::StationsAndDesktops::{CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_SWITCHDESKTOP, OpenInputDesktop};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::{VARIANT, VT_BSTR};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};

fn handle(id: u64) -> HWND { HWND(id as usize as *mut _) }
fn id(window: HWND) -> u64 { window.0 as usize as u64 }
fn area(r: RECT) -> Rect { Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top } }

// MARK: Start

/// Without this, Windows reports scaled coordinates and clicks land beside their target.
pub fn start() { unsafe { let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); } }
pub fn ready() -> Res<()> { Ok(()) }

/// While the screen is locked or asks for elevation, another desktop takes the input and this one cannot be opened.
pub fn is_locked() -> bool {
    unsafe {
        match OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_SWITCHDESKTOP) {
            Ok(desktop) => { let _ = CloseDesktop(desktop); false }
            Err(_) => true,
        }
    }
}

// MARK: Windows

pub fn active_window() -> Option<u64> { Some(id(unsafe { GetForegroundWindow() })).filter(|w| *w != 0) }

/// Visible windows from front to back.
pub fn windows() -> Vec<Window> {
    unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(window) };
        true.into()
    }
    let mut handles: Vec<HWND> = Vec::new();
    unsafe { let _ = EnumWindows(Some(collect), LPARAM(&mut handles as *mut _ as isize)); }
    handles.into_iter().filter_map(describe).collect()
}

fn describe(window: HWND) -> Option<Window> {
    if !unsafe { IsWindowVisible(window) }.as_bool() || is_ghost(window) { return None }
    let class = class(window);
    // The wallpaper is the desktop, not an app.
    if class == "Progman" || class == "WorkerW" { return None }
    let rect = frame(window)?;
    let pid = app_pid(window, &class);
    let own = pid == std::process::id();
    let program = program(pid);
    let stem = program.as_deref().and_then(|p| Path::new(p).file_name()).map_or("unknown".into(), |n| normal_id(&n.to_string_lossy()));
    let name = program.as_deref().map(|p| description(p, &stem)).unwrap_or_else(|| stem.clone());
    Some(Window { id: id(window), pid, ids: vec![stem], name, title: title(window), rect, own })
}
/// Hidden by the system (another desktop, a sleeping store app), or a layer that lets every click through.
fn is_ghost(window: HWND) -> bool {
    let mut cloaked = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4) };
    let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    cloaked != 0 || unsafe { IsIconic(window) }.as_bool() || style & (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) == WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0
}
/// Without the invisible border that Windows adds for resizing.
fn frame(window: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    let size = std::mem::size_of::<RECT>() as u32;
    let exact = unsafe { DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, &mut rect as *mut _ as *mut _, size) };
    if exact.is_err() { unsafe { GetWindowRect(window, &mut rect) }.ok()? }
    Some(area(rect)).filter(|r| r.w > 1 && r.h > 1)
}
fn class(window: HWND) -> String { let mut buffer = [0u16; 256]; let count = unsafe { GetClassNameW(window, &mut buffer) }; String::from_utf16_lossy(&buffer[..count.max(0) as usize]) }
fn title(window: HWND) -> String { let mut buffer = [0u16; 512]; let count = unsafe { GetWindowTextW(window, &mut buffer) }; String::from_utf16_lossy(&buffer[..count.max(0) as usize]) }
fn pid(window: HWND) -> u32 { let mut pid = 0; unsafe { GetWindowThreadProcessId(window, Some(&mut pid)); } pid }

/// Store apps show their window through a shared host. The app itself owns a child of it.
fn app_pid(window: HWND, class: &str) -> u32 {
    let host = pid(window);
    if class != "ApplicationFrameWindow" { return host }
    unsafe extern "system" fn find(child: HWND, found: LPARAM) -> BOOL {
        let found = unsafe { &mut *(found.0 as *mut (u32, u32)) };
        let owner = pid(child);
        if owner != found.0 && owner != 0 { found.1 = owner }
        (found.1 == 0).into()
    }
    let mut found = (host, 0u32);
    unsafe { let _ = EnumChildWindows(Some(window), Some(find), LPARAM(&mut found as *mut _ as isize)); }
    if found.1 == 0 { host } else { found.1 }
}

fn program(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut size);
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&buffer[..size as usize]))
    }
}

/// The name an app gives itself, such as "Notepad" for notepad.exe.
fn description(program: &str, stem: &str) -> String {
    static KNOWN: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
    if let Some(name) = lock(&KNOWN).get_or_insert_default().get(program) { return name.clone() }
    let name = read_description(program).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| stem.into());
    lock(&KNOWN).get_or_insert_default().insert(program.into(), name.clone());
    name
}
fn read_description(program: &str) -> Option<String> {
    let path = HSTRING::from(program);
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 { return None }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr() as *mut _).ok()?;
        let query = |key: &str| -> Option<(*mut std::ffi::c_void, u32)> {
            let (mut value, mut length) = (std::ptr::null_mut(), 0u32);
            VerQueryValueW(data.as_ptr() as *const _, &HSTRING::from(key), &mut value, &mut length).as_bool().then_some((value, length)).filter(|(_, l)| *l > 0)
        };
        let (language, _) = query("\\VarFileInfo\\Translation")?;
        let codes = std::slice::from_raw_parts(language as *const u16, 2);
        let (text, length) = query(&format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", codes[0], codes[1]))?;
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(text as *const u16, length as usize)).trim_end_matches('\0').trim_end_matches(".exe").to_string())
    }
}

/// Windows lets a program take the front only in some cases. A key press of our own is one of them.
pub fn activate(window: &Window) {
    let window = handle(window.id);
    unsafe {
        if IsIconic(window).as_bool() { let _ = ShowWindow(window, SW_RESTORE); }
        if SetForegroundWindow(window).as_bool() && GetForegroundWindow() == window { return }
        send(&[key_event(VK_MENU, 0, KEYBD_EVENT_FLAGS(0)), key_event(VK_MENU, 0, KEYEVENTF_KEYUP)]);
        let _ = SetForegroundWindow(window);
        let _ = BringWindowToTop(window);
    }
}
pub fn close(window: &Window) { unsafe { let _ = PostMessageW(Some(handle(window.id)), WM_CLOSE, WPARAM(0), LPARAM(0)); } }
pub fn kill(pid: u32) { unsafe { if let Ok(process) = OpenProcess(PROCESS_TERMINATE, false, pid) { let _ = TerminateProcess(process, 1); let _ = CloseHandle(process); } } }

// MARK: Our own box

fn own_box() -> Option<HWND> {
    unsafe extern "system" fn find(window: HWND, found: LPARAM) -> BOOL {
        let mine = pid(window) == std::process::id() && title(window) == "UseComputer";
        if mine { unsafe { *(found.0 as *mut HWND) = window } }
        (!mine).into()
    }
    let mut found = HWND::default();
    unsafe { let _ = EnumWindows(Some(find), LPARAM(&mut found as *mut _ as isize)); }
    (!found.is_invalid()).then_some(found)
}
pub fn show_box(visible: bool) { if let Some(window) = own_box() { unsafe { let _ = ShowWindowAsync(window, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE }); } } }

/// Windows keeps a topmost window on top by itself. Windows 11 rounds its corners when asked.
pub fn keep_above() {
    let round = DWMWCP_ROUND;
    if let Some(window) = own_box() { unsafe { let _ = DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as *const _, 4); } }
}

/// While the agent uses the mouse, the box steps aside if it covers something, so the click lands on the app beneath it.
pub fn pass_through(on: bool) {
    static MOVED: Mutex<bool> = Mutex::new(false);
    let mut moved = lock(&MOVED);
    let Some(window) = own_box() else { return };
    if on == *moved || (on && !unsafe { IsWindowVisible(window) }.as_bool()) { return }
    unsafe { let _ = ShowWindow(window, if on { SW_HIDE } else { SW_SHOWNOACTIVATE }); }
    *moved = on;
}

// MARK: Picture

pub fn displays() -> Vec<Rect> {
    unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() { unsafe { (*(list.0 as *mut Vec<(bool, Rect)>)).push((info.dwFlags & 1 == 0, area(info.rcMonitor))) } }
        true.into()
    }
    let mut found: Vec<(bool, Rect)> = Vec::new();
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut found as *mut _ as isize)); }
    found.sort_by_key(|(second, _)| *second);
    found.into_iter().map(|(_, rect)| rect).collect()
}

/// The system leaves our box out of the picture, so what is beneath it shows.
pub fn capture(part: Rect, _own: Option<Rect>) -> Res<RgbImage> {
    if let Some(window) = own_box() { unsafe { let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE); } }
    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: part.w, biHeight: -part.h, biPlanes: 1, biBitCount: 32, ..Default::default() };
    let mut pixels = vec![0u8; (part.w * part.h * 4) as usize];
    let copied = unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, part.w, part.h);
        let before = SelectObject(memory, bitmap.into());
        let copied = BitBlt(memory, 0, 0, part.w, part.h, Some(screen), part.x, part.y, ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0)).is_ok();
        SelectObject(memory, before);
        let lines = GetDIBits(memory, bitmap, 0, part.h as u32, Some(pixels.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        copied && lines == part.h
    };
    if !copied { return Err("The screen could not be read.".into()) }
    let rgb = pixels.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    RgbImage::from_raw(part.w as u32, part.h as u32, rgb).ok_or_else(|| "The screen could not be read.".into())
}

// MARK: Mouse and keyboard

fn send(events: &[INPUT]) { unsafe { SendInput(events, std::mem::size_of::<INPUT>() as i32); } }
fn mouse_event(flags: MOUSE_EVENT_FLAGS, data: i32, dx: i32, dy: i32) {
    send(&[INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, ..Default::default() } } }]);
}
fn key_event(key: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, wScan: scan, dwFlags: flags, ..Default::default() } } }
}

pub fn move_pointer(x: i32, y: i32) {
    unsafe {
        let _ = SetCursorPos(x, y);
        // SetCursorPos alone sends no event, so menus and drags would not notice the move.
        let mut at = POINT::default();
        if GetCursorPos(&mut at).is_ok() { mouse_event(MOUSEEVENTF_MOVE, 0, 0, 0) }
    }
}
pub fn button(button: Button, down: bool) {
    // People who swapped the buttons get the swap applied to our events too, so it is undone here.
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let (press, release) = match button {
        Button::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        Button::Left if !swapped => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        Button::Right if swapped => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        _ => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
    };
    mouse_event(if down { press } else { release }, 0, 0, 0);
}
pub fn wheel(dx: i32, dy: i32) { if dy != 0 { mouse_event(MOUSEEVENTF_WHEEL, dy * 120, 0, 0) } else { mouse_event(MOUSEEVENTF_HWHEEL, dx * 120, 0, 0) } }

fn named_key(name: &str) -> VIRTUAL_KEY {
    const NAMES: [(&str, VIRTUAL_KEY); 15] = [("return", VK_RETURN), ("tab", VK_TAB), ("space", VK_SPACE), ("backspace", VK_BACK), ("delete", VK_DELETE), ("insert", VK_INSERT),
        ("esc", VK_ESCAPE), ("left", VK_LEFT), ("up", VK_UP), ("right", VK_RIGHT), ("down", VK_DOWN), ("home", VK_HOME), ("end", VK_END), ("pageup", VK_PRIOR), ("pagedown", VK_NEXT)];
    NAMES.iter().find(|(n, _)| *n == name).map(|(_, key)| *key).unwrap_or_else(|| VIRTUAL_KEY(VK_F1.0 - 1 + name[1..].parse::<u16>().unwrap_or(1)))
}
fn is_extended(key: VIRTUAL_KEY) -> bool { [VK_DELETE, VK_INSERT, VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_LWIN].contains(&key) }
fn stroke(key: VIRTUAL_KEY, down: bool) {
    let scan = unsafe { MapVirtualKeyW(key.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut flags = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
    if is_extended(key) { flags |= KEYEVENTF_EXTENDEDKEY }
    send(&[key_event(key, scan, flags)]);
}
pub fn hold(modifier: Modifier, down: bool) {
    stroke(match modifier { Modifier::Ctrl => VK_CONTROL, Modifier::Shift => VK_SHIFT, Modifier::Alt => VK_MENU, Modifier::Super => VK_LWIN }, down)
}

pub fn press(wanted: &Stroke) -> Res<()> {
    let mut modifiers = wanted.modifiers.clone();
    let key = match &wanted.key {
        Key::Named(name) => named_key(name),
        Key::Char(character) => {
            // The layout of the app in front decides which key carries the character.
            let layout = unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None)) };
            let found = u16::try_from(*character as u32).map_or(-1, |c| unsafe { VkKeyScanExW(c, layout) });
            if found == -1 { return Err("That key is not on this keyboard layout. Use `type` for text.".into()) }
            for (bit, modifier) in [(1, Modifier::Shift), (2, Modifier::Ctrl), (4, Modifier::Alt)] { if (found >> 8) & bit != 0 && !modifiers.contains(&modifier) { modifiers.push(modifier) } }
            VIRTUAL_KEY(found as u16 & 0xff)
        }
    };
    for m in &modifiers { hold(*m, true) }
    stroke(key, true);
    pause(0.03);
    stroke(key, false);
    for m in modifiers.iter().rev() { hold(*m, false) }
    Ok(())
}

/// Types each character by its Unicode value, so the active keyboard layout does not matter.
pub fn type_text(text: &str, check: impl Fn(usize) -> Res<()>) -> Res<()> {
    for (index, character) in text.chars().enumerate() {
        check(index)?;
        match character {
            '\n' | '\t' => for down in [true, false] { stroke(if character == '\n' { VK_RETURN } else { VK_TAB }, down) },
            _ => {
                let mut units = [0u16; 2];
                let units = character.encode_utf16(&mut units);
                for up in [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP] { send(&units.iter().map(|u| key_event(VIRTUAL_KEY(0), *u, KEYEVENTF_UNICODE | up)).collect::<Vec<_>>()) }
            }
        }
        pause(0.012);
    }
    Ok(())
}

/// The active window is the box itself then, so nobody knows.
pub fn behind_box() -> Option<u64> { None }
/// The stacking order of Windows is exact.
pub fn is_clear(_: i32, _: i32) -> bool { true }
pub fn idle_seconds() -> f64 {
    let mut last = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if !unsafe { GetLastInputInfo(&mut last) }.as_bool() { return 10.0 }
    unsafe { GetTickCount() }.wrapping_sub(last.dwTime) as f64 / 1000.0
}

/// Only a real keyboard stops the agent. Windows marks the keys that programs send.
pub fn watch_escape(stop: impl Fn() + Send + Sync + 'static) {
    static STOP: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
    unsafe extern "system" fn hook(code: i32, kind: WPARAM, data: LPARAM) -> LRESULT {
        if code >= 0 && kind.0 as u32 == WM_KEYDOWN {
            let key = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
            // The hook must answer fast, or Windows removes it. So the work happens elsewhere.
            if key.vkCode == VK_ESCAPE.0 as u32 && !key.flags.contains(LLKHF_INJECTED) { std::thread::spawn(|| if let Some(stop) = STOP.get() { stop() }); }
        }
        unsafe { CallNextHookEx(None, code, kind, data) }
    }
    let _ = STOP.set(Box::new(stop));
    std::thread::spawn(|| unsafe {
        if SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0).is_err() { return }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {}
    });
}

// MARK: Installed apps

/// The start menu knows every app by the name the user sees. Reading it takes a second, so it is kept for a minute.
fn start_menu() -> Vec<App> {
    static KNOWN: Mutex<Option<(Instant, Vec<App>)>> = Mutex::new(None);
    let mut known = lock(&KNOWN);
    if let Some((read, apps)) = known.as_ref() { if read.elapsed() < Duration::from_secs(60) { return apps.clone() } }
    let script = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-StartApps | ForEach-Object { $_.Name + \"`t\" + $_.AppID }";
    let output = crate::shell::quiet(std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", script])).output();
    let text = output.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let apps: Vec<App> = text.lines().filter_map(|line| line.trim().split_once('\t')).map(|(name, app)| start_entry(name, app)).collect();
    if !apps.is_empty() { *known = Some((Instant::now(), apps.clone())) }
    apps
}
/// The policy knows programs, so the program is read from the entry where it names one.
fn start_entry(name: &str, app: &str) -> App {
    let program = app.rsplit(['\\', '!']).next().filter(|last| last.to_lowercase().ends_with(".exe"));
    let ids = program.map(normal_id).into_iter().chain([normal_id(name)]).collect();
    App { ids, name: name.into(), launch: format!("shell:AppsFolder\\{app}") }
}

pub fn find_app(name: &str) -> Option<App> {
    if let Some(app) = start_menu().into_iter().find(|a| same_app(&a.ids, &a.name, name)) { return Some(app) }
    // Programs without a start menu entry, such as notepad on some systems.
    let file = if name.to_lowercase().ends_with(".exe") { name.to_string() } else { format!("{name}.exe") };
    if file.contains(['/', '\\', '"']) { return None }
    let path = std::env::var_os("PATH")?;
    let program = std::env::split_paths(&path).map(|folder| folder.join(&file)).find(|p| p.is_file())?.to_string_lossy().into_owned();
    let stem = normal_id(&file);
    Some(App { name: description(&program, &stem), ids: vec![stem], launch: program })
}

pub fn launch(app: &App, target: Option<&str>) -> Res<()> {
    let started = match target {
        None => execute(&app.launch, None),
        // An entry of the start menu takes no file, but its program does.
        Some(target) => {
            let quoted = format!("\"{}\"", target.replace('"', ""));
            let program = if app.launch.starts_with("shell:") { app.ids.first().map(|id| format!("{id}.exe")).unwrap_or_default() } else { app.launch.clone() };
            execute(&program, Some(&quoted))
        }
    };
    if started { Ok(()) } else if target.is_some() { Err(format!("{} does not take a file or link this way. Open it first, then use its own Open dialog.", app.name)) } else { Err(format!("{} did not start.", app.name)) }
}
fn execute(file: &str, arguments: Option<&str>) -> bool {
    let (file, arguments) = (HSTRING::from(file), arguments.map(HSTRING::from));
    let folder = HSTRING::from(user_home().as_os_str());
    let parameters = arguments.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr()));
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); ShellExecuteW(None, PCWSTR::null(), &file, parameters, &folder, SW_SHOWNORMAL).0 as isize > 32 }
}

// MARK: Controls

fn automation() -> windows::core::Result<IUIAutomation> {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
}

pub fn read_ui(window: &Window, query: Option<&str>, limit: usize) -> Res<Vec<Element>> { controls(window, query, limit).map_err(|e| format!("The controls could not be read: {}", e.message())) }

fn controls(window: &Window, query: Option<&str>, limit: usize) -> windows::core::Result<Vec<Element>> {
    let end = Instant::now() + Duration::from_secs(4);
    let all = tree(window)?;
    let count = unsafe { all.Length()? };
    Ok((0..count).take_while(|_| Instant::now() < end).filter_map(|index| unsafe { all.GetElement(index) }.ok())
        .filter_map(|node| element(&node)).filter(|e| e.fits(query)).take(limit).collect())
}
/// One request brings all properties, because a request per control would take seconds.
fn tree(window: &Window) -> windows::core::Result<IUIAutomationElementArray> {
    const PROPERTIES: [UIA_PROPERTY_ID; 7] = [UIA_NamePropertyId, UIA_LocalizedControlTypePropertyId, UIA_BoundingRectanglePropertyId, UIA_IsPasswordPropertyId,
        UIA_HasKeyboardFocusPropertyId, UIA_ValueValuePropertyId, UIA_IsOffscreenPropertyId];
    unsafe {
        let automation = automation()?;
        let request = automation.CreateCacheRequest()?;
        for property in PROPERTIES { request.AddProperty(property)? }
        automation.ElementFromHandle(handle(window.id))?.FindAllBuildCache(TreeScope_Subtree, &automation.ControlViewCondition()?, &request)
    }
}
/// The text in a variant, if it holds text.
unsafe fn words(value: &VARIANT) -> String {
    let inner = unsafe { &value.Anonymous.Anonymous };
    if inner.vt == VT_BSTR { unsafe { inner.Anonymous.bstrVal.to_string() } } else { String::new() }
}
fn element(node: &IUIAutomationElement) -> Option<Element> {
    unsafe {
        let rect = area(node.CachedBoundingRectangle().ok()?);
        if rect.w <= 1 || rect.h <= 1 || node.CachedIsOffscreen().is_ok_and(|off| off.as_bool()) { return None }
        let secret = node.CachedIsPassword().is_ok_and(|p| p.as_bool());
        let label = node.CachedName().map(|n| n.to_string()).unwrap_or_default();
        let value = if secret { "<hidden>".into() } else { node.GetCachedPropertyValue(UIA_ValueValuePropertyId).map(|v| words(&v)).unwrap_or_default() };
        if label.is_empty() && value.is_empty() { return None }
        let role = node.CachedLocalizedControlType().map(|r| r.to_string()).unwrap_or_default();
        let focused = node.CachedHasKeyboardFocus().is_ok_and(|f| f.as_bool());
        Some(Element { role, label: first(&label, 200), value: if value == label { String::new() } else { first(&value, 300) }, rect, focused })
    }
}

pub fn password_focused(_: &Window) -> bool {
    let focused = automation().and_then(|a| unsafe { a.GetFocusedElement() });
    focused.and_then(|f| unsafe { f.CurrentIsPassword() }).is_ok_and(|p| p.as_bool())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn reads_start_menu_entries() {
        let app = start_entry("Paint", "{1AC14E77}\\mspaint.exe");
        assert_eq!((app.ids, app.launch.as_str()), (vec!["mspaint".to_string(), "paint".to_string()], "shell:AppsFolder\\{1AC14E77}\\mspaint.exe"));
        assert_eq!(start_entry("Hesap Makinesi", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").ids, ["hesap makinesi"]);
    }
    #[test] fn sees_the_desktop() {
        assert!(!displays().is_empty());
        let picture = capture(Rect { w: 200, h: 100, ..displays()[0] }, None).unwrap();
        assert_eq!((picture.width(), picture.height()), (200, 100));
    }
}
