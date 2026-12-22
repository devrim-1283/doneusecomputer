//! Linux on X11: windows through EWMH, input through XTEST, the picture from the root window, controls through AT-SPI.
use super::{App, Button, Element, Key, Modifier, Rect, Stroke, Window, same_app};
use crate::base::*;
use crate::policy::normal_id;
use image::RgbImage;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::composite::ConnectionExt as _;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{self, AtomEnum, ConnectionExt as _, ImageFormat, MapState, WindowClass};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

struct X { c: RustConnection, root: u32, atoms: Mutex<HashMap<String, u32>> }
static X11: OnceLock<Option<X>> = OnceLock::new();

fn x() -> Option<&'static X> {
    X11.get_or_init(|| {
        let (c, screen) = x11rb::connect(None).ok()?;
        let root = c.setup().roots[screen].root;
        Some(X { c, root, atoms: Mutex::default() })
    }).as_ref()
}

impl X {
    fn atom(&self, name: &str) -> u32 {
        if let Some(atom) = lock(&self.atoms).get(name) { return *atom }
        let atom = self.c.intern_atom(false, name.as_bytes()).ok().and_then(|r| r.reply().ok()).map_or(0, |r| r.atom);
        lock(&self.atoms).insert(name.into(), atom);
        atom
    }
    fn property(&self, window: u32, name: &str) -> Option<xproto::GetPropertyReply> {
        self.c.get_property(false, window, self.atom(name), AtomEnum::ANY, 0, 65536).ok()?.reply().ok().filter(|r| r.value_len > 0)
    }
    fn numbers(&self, window: u32, name: &str) -> Vec<u32> { self.property(window, name).and_then(|r| r.value32().map(Iterator::collect)).unwrap_or_default() }
    fn text(&self, window: u32, name: &str) -> Option<String> { self.property(window, name).map(|r| String::from_utf8_lossy(&r.value).into_owned()) }
    fn ask_manager(&self, window: u32, kind: &str, data: [u32; 5]) {
        let event = xproto::ClientMessageEvent::new(32, window, self.atom(kind), data);
        let mask = xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY;
        let _ = self.c.send_event(false, self.root, mask, event);
        let _ = self.c.flush();
    }
    fn children(&self, window: u32) -> Vec<u32> { self.c.query_tree(window).ok().and_then(|r| r.reply().ok()).map_or(Vec::new(), |r| r.children) }
}

// MARK: Start

pub fn start() {
    // Many toolkits publish their controls only after someone asks for accessibility.
    std::thread::spawn(|| {
        let Ok(bus) = zbus::blocking::Connection::session() else { return };
        if let Ok(status) = zbus::blocking::Proxy::new(&bus, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Status") { let _ = status.set_property("IsEnabled", true); }
    });
}

pub fn ready() -> Res<()> {
    let wayland = std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland") || std::env::var_os("WAYLAND_DISPLAY").is_some();
    if wayland { return Err("This is a Wayland session, which hides other apps from UseComputer. Log out and choose an X11 (Xorg) session on the login screen.".into()) }
    if x().is_some() { Ok(()) } else { Err("No X11 display was found. UseComputer needs a graphical X11 session.".into()) }
}

pub fn is_locked() -> bool {
    let Ok(session) = std::env::var("XDG_SESSION_ID") else { return false };
    let output = std::process::Command::new("loginctl").args(["show-session", &session, "-p", "LockedHint", "--value"]).output();
    output.is_ok_and(|o| o.stdout.starts_with(b"yes"))
}

// MARK: Windows

pub fn active_window() -> Option<u64> {
    let x = x()?;
    x.numbers(x.root, "_NET_ACTIVE_WINDOW").first().filter(|id| **id != 0).map(|id| *id as u64)
}

/// Visible windows from front to back, menus and tooltips included.
pub fn windows() -> Vec<Window> {
    let Some(x) = x() else { return Vec::new() };
    x.children(x.root).into_iter().rev().filter_map(|top| describe(x, top)).collect()
}

fn visible_rect(x: &X, top: u32) -> Option<Rect> {
    let attributes = x.c.get_window_attributes(top).ok()?.reply().ok()?;
    if attributes.map_state != MapState::VIEWABLE || attributes.class == WindowClass::INPUT_ONLY { return None }
    let place = x.c.get_geometry(top).ok()?.reply().ok()?;
    let border = place.border_width as i32 * 2;
    Some(Rect { x: place.x.into(), y: place.y.into(), w: place.width as i32 + border, h: place.height as i32 + border }).filter(|r| r.w > 1 && r.h > 1)
}
fn describe(x: &X, top: u32) -> Option<Window> {
    let rect = visible_rect(x, top)?;
    let client = client(x, top, 0).unwrap_or(top);
    let pid = x.numbers(client, "_NET_WM_PID").first().copied().unwrap_or(0);
    let own = pid == std::process::id();
    // Overlays of the desktop let every click through, so they own no part of the screen.
    if !own && lets_clicks_through(x, top) { return None }
    let (ids, name) = identity(x, client, pid);
    let title = x.text(client, "_NET_WM_NAME").or_else(|| x.text(client, "WM_NAME")).unwrap_or_default();
    Some(Window { id: client as u64, pid, ids, name, title, rect, own })
}

/// Window managers put the app's own window inside a frame.
fn client(x: &X, window: u32, depth: u8) -> Option<u32> {
    if x.property(window, "WM_STATE").is_some() { return Some(window) }
    if depth > 3 { return None }
    x.children(window).into_iter().find_map(|child| client(x, child, depth + 1))
}
fn lets_clicks_through(x: &X, window: u32) -> bool {
    x.c.shape_get_rectangles(window, shape::SK::INPUT).ok().and_then(|r| r.reply().ok()).is_some_and(|r| r.rectangles.is_empty())
}

/// The window class and the program behind it. Interpreters are left out, because they say nothing about the app.
fn identity(x: &X, client: u32, pid: u32) -> (Vec<String>, String) {
    let class = x.text(client, "WM_CLASS").unwrap_or_default();
    let mut ids: Vec<String> = class.split('\0').filter(|c| !c.is_empty()).rev().map(normal_id).collect();
    let program = std::fs::read_link(format!("/proc/{pid}/exe")).ok().and_then(|p| p.file_name().map(|n| normal_id(&n.to_string_lossy())));
    ids.extend(program.filter(|p| !["python", "perl", "bash", "sh", "electron", "java", "node", "gjs"].iter().any(|i| p.starts_with(i))));
    ids.dedup();
    if ids.is_empty() { ids.push("unknown".into()) }
    let known = best(entries(), |app| app.ids.iter().any(|id| ids.contains(id)), &ids);
    let name = known.map(|e| e.app.name.clone()).or_else(|| class.split('\0').nth(1).filter(|c| !c.is_empty()).map(str::to_string)).unwrap_or_else(|| ids[0].clone());
    (ids, name)
}

pub fn activate(window: &Window) {
    let Some(x) = x() else { return };
    x.ask_manager(window.id as u32, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
}
pub fn close(window: &Window) { if let Some(x) = x() { x.ask_manager(window.id as u32, "_NET_CLOSE_WINDOW", [0, 2, 0, 0, 0]) } }
pub fn kill(pid: u32) { if pid > 1 { unsafe { libc::kill(pid as i32, libc::SIGKILL); } } }

// MARK: Our own box

fn own_windows(x: &X) -> Vec<u32> {
    let mut all = lock(&OWN);
    for top in x.children(x.root) {
        let client = client(x, top, 0).unwrap_or(top);
        if x.numbers(client, "_NET_WM_PID").first() == Some(&std::process::id()) && !all.contains(&client) { all.push(client) }
    }
    all.clone()
}
/// Where the box was before it was hidden. The window manager would choose a new place for it.
static PLACE: Mutex<Option<(i32, i32)>> = Mutex::new(None);
/// A hidden window leaves the tree of the window manager, so it is remembered.
static OWN: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub fn show_box(visible: bool) {
    let Some(x) = x() else { return };
    for window in own_windows(x) {
        if visible {
            // Zero means "do not give me the keyboard".
            let _ = x.c.change_property32(xproto::PropMode::REPLACE, window, x.atom("_NET_WM_USER_TIME"), AtomEnum::CARDINAL, &[0]);
            let _ = x.c.change_property32(xproto::PropMode::REPLACE, window, x.atom("_NET_WM_STATE"), AtomEnum::ATOM, &[x.atom("_NET_WM_STATE_ABOVE"), x.atom("_NET_WM_STATE_SKIP_TASKBAR")]);
            let _ = x.c.map_window(window);
            std::thread::spawn(move || put_back(x, window));
        } else {
            let place = x.c.translate_coordinates(window, x.root, 0, 0).ok().and_then(|r| r.reply().ok());
            *lock(&PLACE) = place.map(|p| (p.dst_x.into(), p.dst_y.into()));
            let _ = x.c.unmap_window(window);
            let _ = x.c.send_event(false, x.root, xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY,
                xproto::UnmapNotifyEvent { response_type: xproto::UNMAP_NOTIFY_EVENT, sequence: 0, event: x.root, window, from_configure: false });
        }
    }
    let _ = x.c.flush();
}

fn put_back(x: &X, window: u32) {
    let Some((left, top)) = *lock(&PLACE) else { return };
    for _ in 0..3 {
        pause(0.08);
        let _ = x.c.configure_window(window, &xproto::ConfigureWindowAux::new().x(left).y(top));
        let _ = x.c.flush();
    }
}

/// The window manager listens to this only once the window is on the screen, so asking at creation is not enough.
pub fn keep_above() {
    let Some(x) = x() else { return };
    for window in own_windows(x) { x.ask_manager(window, "_NET_WM_STATE", [1, x.atom("_NET_WM_STATE_ABOVE"), x.atom("_NET_WM_STATE_SKIP_TASKBAR"), 1, 0]) }
}

/// While the agent clicks, the box takes no mouse, so the click lands on the app beneath it.
pub fn pass_through(on: bool) {
    let Some(x) = x() else { return };
    for client in own_windows(x) {
        let parent = x.c.query_tree(client).ok().and_then(|r| r.reply().ok()).map(|r| r.parent).filter(|p| *p != x.root && *p != 0);
        for window in [Some(client), parent].into_iter().flatten() {
            let _ = if on { x.c.shape_rectangles(shape::SO::SET, shape::SK::INPUT, xproto::ClipOrdering::UNSORTED, window, 0, 0, &[]) }
                else { x.c.shape_mask(shape::SO::SET, shape::SK::INPUT, window, 0, 0, x11rb::NONE) };
        }
    }
    let _ = x.c.get_input_focus().map(|r| r.reply());
}

// MARK: Picture

pub fn displays() -> Vec<Rect> {
    let Some(x) = x() else { return Vec::new() };
    let monitors = x.c.randr_get_monitors(x.root, true).ok().and_then(|r| r.reply().ok()).map_or(Vec::new(), |r| r.monitors);
    let mut found: Vec<(bool, Rect)> = monitors.iter().map(|m| (!m.primary, Rect { x: m.x.into(), y: m.y.into(), w: m.width.into(), h: m.height.into() })).collect();
    found.sort_by_key(|(second, _)| *second);
    if found.is_empty() {
        if let Some(all) = x.c.get_geometry(x.root).ok().and_then(|r| r.reply().ok()) { found.push((false, Rect { x: 0, y: 0, w: all.width.into(), h: all.height.into() })) }
    }
    found.into_iter().map(|(_, rect)| rect).collect()
}

/// `own` is the part our box covers. What is beneath it comes from the windows themselves if a compositor keeps their
/// pictures, else the part stays gray.
pub fn capture(area: Rect, own: Option<Rect>) -> Res<RgbImage> {
    let x = x().ok_or("No X11 display was found.")?;
    let mut picture = grab(x, x.root, area).ok_or("The screen could not be read.")?;
    let Some(own) = own else { return Ok(picture) };
    paint(&mut picture, area, own, None);
    for window in windows().iter().rev().filter(|w| !w.own) {
        let Some(part) = window.rect.overlap(&own) else { continue };
        let inside = Rect { x: part.x - window.rect.x, y: part.y - window.rect.y, ..part };
        if let Some(pixels) = window_picture(x, window.id as u32, inside) { paint(&mut picture, area, part, Some(&pixels)) }
    }
    Ok(picture)
}
fn paint(picture: &mut RgbImage, area: Rect, part: Rect, pixels: Option<&RgbImage>) {
    let Some(shown) = part.overlap(&area) else { return };
    for y in 0..shown.h { for x in 0..shown.w {
        let color = pixels.map_or(image::Rgb([128, 128, 128]), |p| *p.get_pixel((shown.x - part.x + x) as u32, (shown.y - part.y + y) as u32));
        picture.put_pixel((shown.x - area.x + x) as u32, (shown.y - area.y + y) as u32, color);
    } }
}
fn window_picture(x: &X, client: u32, inside: Rect) -> Option<RgbImage> {
    let mut top = client;
    while let Some(tree) = x.c.query_tree(top).ok().and_then(|r| r.reply().ok()) { if tree.parent == x.root || tree.parent == 0 { break } top = tree.parent }
    let pixmap = x.c.generate_id().ok()?;
    x.c.composite_name_window_pixmap(top, pixmap).ok()?.check().ok()?;
    let picture = grab(x, pixmap, inside);
    let _ = x.c.free_pixmap(pixmap);
    picture
}
fn grab(x: &X, from: u32, area: Rect) -> Option<RgbImage> {
    let image = x.c.get_image(ImageFormat::Z_PIXMAP, from, area.x as i16, area.y as i16, area.w as u16, area.h as u16, !0).ok()?.reply().ok()?;
    if image.depth < 24 || image.data.len() < (area.w * area.h * 4) as usize { return None }
    let rgb = image.data.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    RgbImage::from_raw(area.w as u32, area.h as u32, rgb)
}

// MARK: Mouse and keyboard

fn fake(kind: u8, detail: u8, at: (i32, i32)) {
    let Some(x) = x() else { return };
    let _ = x.c.xtest_fake_input(kind, detail, 0, x.root, at.0 as i16, at.1 as i16, 0);
    // A round trip keeps the events in step with the pauses between them.
    let _ = x.c.get_input_focus().map(|r| r.reply());
}
pub fn move_pointer(x: i32, y: i32) { fake(xproto::MOTION_NOTIFY_EVENT, 0, (x, y)) }
fn button_number(number: u8, down: bool) { fake(if down { xproto::BUTTON_PRESS_EVENT } else { xproto::BUTTON_RELEASE_EVENT }, number, (0, 0)) }
pub fn button(button: Button, down: bool) { button_number(match button { Button::Left => 1, Button::Middle => 2, Button::Right => 3 }, down) }
pub fn wheel(dx: i32, dy: i32) {
    let number = match (dx, dy) { (_, 1..) => 4, (_, ..=-1) => 5, (..=-1, _) => 6, _ => 7 };
    for down in [true, false] { button_number(number, down) }
}
fn code(code: u8, down: bool) { fake(if down { xproto::KEY_PRESS_EVENT } else { xproto::KEY_RELEASE_EVENT }, code, (0, 0)) }

/// The keyboard layout: for every key code its symbols without and with Shift.
struct Keyboard { first: u8, per: usize, symbols: Vec<u32> }
impl Keyboard {
    fn read(x: &X) -> Option<Keyboard> {
        let (first, last) = (x.c.setup().min_keycode, x.c.setup().max_keycode);
        let map = x.c.get_keyboard_mapping(first, last - first + 1).ok()?.reply().ok()?;
        Some(Keyboard { first, per: map.keysyms_per_keycode as usize, symbols: map.keysyms })
    }
    /// The key for a symbol and whether it needs Shift.
    fn find(&self, wanted: &[u32]) -> Option<(u8, bool)> {
        self.symbols.chunks(self.per).enumerate().find_map(|(row, symbols)| {
            let level = symbols.iter().take(2).position(|s| wanted.contains(s))?;
            Some((self.first + row as u8, level == 1))
        })
    }
    fn unused(&self) -> Vec<u8> {
        self.symbols.chunks(self.per).enumerate().filter(|(_, symbols)| symbols.iter().all(|s| *s == 0)).map(|(row, _)| self.first + row as u8).collect()
    }
}
/// Layouts use old names for some letters and Unicode names for others.
fn symbols(character: char) -> Vec<u32> {
    let old = match character { 'ş' => 0x1ba, 'Ş' => 0x1aa, 'ğ' => 0x2bb, 'Ğ' => 0x2ab, 'ı' => 0x2b9, 'İ' => 0x2a9, _ => 0 };
    let point = character as u32;
    let modern = if (0x20..0x7f).contains(&point) || (0xa0..0x100).contains(&point) { point } else { 0x0100_0000 | point };
    if old == 0 { vec![modern] } else { vec![old, modern] }
}
fn modifier_symbol(modifier: Modifier) -> u32 { match modifier { Modifier::Shift => 0xffe1, Modifier::Ctrl => 0xffe3, Modifier::Alt => 0xffe9, Modifier::Super => 0xffeb } }
fn named_symbol(name: &str) -> u32 {
    const NAMES: [(&str, u32); 15] = [("return", 0xff0d), ("tab", 0xff09), ("space", 0x20), ("backspace", 0xff08), ("delete", 0xffff), ("insert", 0xff63),
        ("esc", 0xff1b), ("left", 0xff51), ("up", 0xff52), ("right", 0xff53), ("down", 0xff54), ("home", 0xff50), ("end", 0xff57), ("pageup", 0xff55), ("pagedown", 0xff56)];
    NAMES.iter().find(|(n, _)| *n == name).map(|(_, s)| *s).unwrap_or_else(|| 0xffbd + name[1..].parse::<u32>().unwrap_or(1))
}

pub fn hold(modifier: Modifier, down: bool) {
    let key = x().and_then(Keyboard::read).and_then(|k| k.find(&[modifier_symbol(modifier)]));
    if let Some((key, _)) = key { code(key, down) }
}

pub fn press(stroke: &Stroke) -> Res<()> {
    let keyboard = x().and_then(Keyboard::read).ok_or("The keyboard layout could not be read.")?;
    let wanted = match &stroke.key { Key::Named(name) => vec![named_symbol(name)], Key::Char(c) => symbols(*c) };
    let (key, shifted) = keyboard.find(&wanted).ok_or("That key is not on this keyboard layout. Use `type` for text.")?;
    let mut modifiers = stroke.modifiers.clone();
    if shifted && !modifiers.contains(&Modifier::Shift) { modifiers.push(Modifier::Shift) }
    for m in &modifiers { hold(*m, true) }
    code(key, true);
    pause(0.03);
    code(key, false);
    for m in modifiers.iter().rev() { hold(*m, false) }
    Ok(())
}

/// Characters the layout has are typed with their key. For the others an unused key gets the character for a moment.
pub fn type_text(text: &str, check: impl Fn(usize) -> Res<()>) -> Res<()> {
    let x = x().ok_or("No X11 display was found.")?;
    let keyboard = Keyboard::read(x).ok_or("The keyboard layout could not be read.")?;
    let spare = keyboard.unused();
    let typed: Vec<char> = text.chars().collect();
    let mut done = 0;
    while done < typed.len() {
        // As many characters as the spare keys can carry at once.
        let mut borrowed: HashMap<char, u8> = HashMap::new();
        let mut end = done;
        while end < typed.len() && reachable(&keyboard, typed[end], &spare, &mut borrowed) { end += 1 }
        if end == done { return Err(format!("\"{}\" cannot be typed on this keyboard.", typed[done])) }
        lend(x, &keyboard, &borrowed, true);
        let result: Res<()> = (done..end).try_for_each(|index| { check(index)?; tap(&keyboard, typed[index], &borrowed); Ok(()) });
        lend(x, &keyboard, &borrowed, false);
        result?;
        done = end;
    }
    Ok(())
}
fn plain_key(keyboard: &Keyboard, character: char) -> Option<(u8, bool)> {
    let wanted = match character { '\n' => vec![named_symbol("return")], '\t' => vec![named_symbol("tab")], c => symbols(c) };
    // With a second layout active the first two columns would type something else.
    if active_group() == 0 { keyboard.find(&wanted) } else if character < ' ' { keyboard.find(&wanted) } else { None }
}
fn active_group() -> u16 {
    let Some(x) = x() else { return 0 };
    x.c.query_pointer(x.root).ok().and_then(|r| r.reply().ok()).map_or(0, |r| u16::from(r.mask) >> 13 & 3)
}
fn reachable(keyboard: &Keyboard, character: char, spare: &[u8], borrowed: &mut HashMap<char, u8>) -> bool {
    if borrowed.contains_key(&character) || plain_key(keyboard, character).is_some() { return true }
    let Some(key) = spare.get(borrowed.len()) else { return false };
    borrowed.insert(character, *key);
    true
}
fn lend(x: &X, keyboard: &Keyboard, borrowed: &HashMap<char, u8>, on: bool) {
    if borrowed.is_empty() { return }
    // Apps look the letter up a little after the key press, so the key is taken back late.
    if !on { pause(0.3) }
    for (character, key) in borrowed {
        let symbol = if on { symbols(*character).pop().unwrap_or(0) } else { 0 };
        let _ = x.c.change_keyboard_mapping(1, *key, keyboard.per as u8, &vec![symbol; keyboard.per]);
    }
    let _ = x.c.get_input_focus().map(|r| r.reply());
    if on { pause(0.15) }
}
fn tap(keyboard: &Keyboard, character: char, borrowed: &HashMap<char, u8>) {
    let Some((key, shift)) = borrowed.get(&character).map(|k| (*k, false)).or_else(|| plain_key(keyboard, character)) else { return };
    let shift_key = keyboard.find(&[modifier_symbol(Modifier::Shift)]).filter(|_| shift).map(|(k, _)| k);
    if let Some(k) = shift_key { code(k, true) }
    code(key, true);
    code(key, false);
    if let Some(k) = shift_key { code(k, false) }
    pause(0.012);
}

pub fn idle_seconds() -> f64 {
    let Some(x) = x() else { return 0.0 };
    x.c.screensaver_query_info(x.root).ok().and_then(|r| r.reply().ok()).map_or(10.0, |r| r.ms_since_user_input as f64 / 1000.0)
}

/// Only a real keyboard stops the agent. Keys the agent sends come from the XTEST device.
pub fn watch_escape(stop: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let Ok((c, screen)) = x11rb::connect(None) else { return };
        let root = c.setup().roots[screen].root;
        let Some(tester) = c.xinput_xi_query_device(xinput::Device::ALL).ok().and_then(|r| r.reply().ok())
            .map(|r| r.infos.iter().filter(|i| String::from_utf8_lossy(&i.name).contains("XTEST")).map(|i| i.deviceid).collect::<Vec<_>>()) else { return };
        let mask = xinput::EventMask { deviceid: xinput::Device::ALL_MASTER.into(), mask: vec![xinput::XIEventMask::RAW_KEY_PRESS] };
        if c.xinput_xi_select_events(root, &[mask]).is_err() || c.flush().is_err() { return }
        let escape = Keyboard::read(&X { c: match x11rb::connect(None) { Ok((c, _)) => c, Err(_) => return }, root, atoms: Mutex::default() }).and_then(|k| k.find(&[named_symbol("esc")])).map_or(9, |(k, _)| k);
        while let Ok(event) = c.wait_for_event() {
            if let Event::XinputRawKeyPress(key) = event { if key.detail == escape as u32 && !tester.contains(&key.sourceid) { stop() } }
        }
    });
}

// MARK: Installed apps

struct Entry { app: App, terminal: bool }

fn entries() -> &'static Vec<Entry> {
    static ENTRIES: LazyLock<Vec<Entry>> = LazyLock::new(read_entries);
    &ENTRIES
}
fn read_entries() -> Vec<Entry> {
    let shared = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut folders = vec![user_home().join(".local/share"), PathBuf::from("/var/lib/flatpak/exports/share"), user_home().join(".local/share/flatpak/exports/share"), PathBuf::from("/var/lib/snapd/desktop")];
    folders.extend(shared.split(':').map(PathBuf::from));
    let mut seen = HashSet::new();
    let files = folders.iter().flat_map(|f| std::fs::read_dir(f.join("applications")).into_iter().flatten().flatten());
    files.map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "desktop") && seen.insert(p.file_name().map(|n| n.to_owned())))
        .filter_map(|path| read_entry(&path)).collect()
}
fn read_entry(path: &Path) -> Option<Entry> {
    let text = std::fs::read_to_string(path).ok()?;
    let fields: HashMap<&str, &str> = text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('['))
        .filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect();
    if fields.get("NoDisplay") == Some(&"true") || fields.get("Hidden") == Some(&"true") { return None }
    let launch = fields.get("Exec")?.to_string();
    let program = launch.split_whitespace().find(|w| !w.contains('=') && *w != "env")?.trim_matches('"');
    let language = std::env::var("LANG").unwrap_or_default();
    let localized = format!("Name[{}]", language.split(['_', '.']).next().unwrap_or(""));
    let name = fields.get(localized.as_str()).or(fields.get("Name"))?.to_string();
    let mut ids = vec![normal_id(&path.file_stem()?.to_string_lossy())];
    ids.extend(fields.get("StartupWMClass").map(|c| normal_id(c)));
    ids.extend(Path::new(program).file_name().map(|n| normal_id(&n.to_string_lossy())).filter(|p| !["flatpak", "snap", "sh", "bash", "python3"].contains(&p.as_str())));
    ids.dedup();
    if let Some(plain) = fields.get("Name").filter(|n| **n != name) { ids.push(normal_id(plain)) }
    Some(Entry { app: App { ids, name, launch }, terminal: fields.get("Terminal") == Some(&"true") })
}

pub fn find_app(name: &str) -> Option<App> {
    let entries = read_entries();
    if let Some(entry) = best(&entries, |app| same_app(&app.ids, &app.name, name), &[normal_id(name)]) { return Some(entry.with_terminal()) }
    let path = std::env::var_os("PATH")?;
    let program = std::env::split_paths(&path).map(|f| f.join(name)).find(|p| !name.contains('/') && p.is_file())?;
    Some(App { ids: vec![normal_id(name)], name: name.into(), launch: format!("\"{}\"", program.display()) })
}
/// One program can have several entries, for example one for its settings. The one named after it, then the plainest, wins.
fn best<'a>(entries: &'a [Entry], fits: impl Fn(&App) -> bool, wanted: &[String]) -> Option<&'a Entry> {
    entries.iter().filter(|e| fits(&e.app)).min_by_key(|e| (!wanted.contains(&e.app.ids[0]), e.app.launch.len()))
}
impl Entry {
    fn with_terminal(&self) -> App {
        let launch = if self.terminal { format!("x-terminal-emulator -e {}", self.app.launch) } else { self.app.launch.clone() };
        App { launch, ..self.app.clone() }
    }
}

pub fn launch(app: &App, target: Option<&str>) -> Res<()> {
    let mut words = split_command(&app.launch);
    let takes_file = words.iter().any(|w| ["%f", "%F", "%u", "%U"].contains(&w.as_str()));
    words = words.into_iter().filter_map(|word| match word.as_str() {
        "%f" | "%F" | "%u" | "%U" => target.map(str::to_string),
        w if w.starts_with('%') => None,
        _ => Some(word),
    }).collect();
    if let (Some(target), false) = (target, takes_file) { words.push(target.into()) }
    let (program, arguments) = words.split_first().ok_or("That app has no start command.")?;
    let mut command = std::process::Command::new(program);
    command.args(arguments).current_dir(user_home()).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let mut child = crate::shell::quiet(&mut command).spawn().map_err(|e| format!("{} did not start: {e}", app.name))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}
/// Splits like a shell, with double quotes and backslashes only, as the desktop entry format says.
fn split_command(text: &str) -> Vec<String> {
    let (mut words, mut word, mut quoted) = (Vec::new(), None::<String>, false);
    let mut characters = text.chars();
    while let Some(c) = characters.next() {
        if c.is_whitespace() && !quoted { words.extend(word.take()); continue }
        let word = word.get_or_insert_default();
        match c { '"' => quoted = !quoted, '\\' => word.extend(characters.next()), c => word.push(c) }
    }
    words.extend(word);
    words
}

// MARK: Controls

/// A node of the accessibility tree: the bus name of its app and its path.
type Node = (String, zbus::zvariant::OwnedObjectPath);
const NODE: &str = "org.a11y.atspi.Accessible";

struct Tree { bus: zbus::blocking::Connection }
impl Tree {
    fn open() -> Option<Tree> {
        let session = zbus::blocking::Connection::session().ok()?;
        let address: String = session.call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some("org.a11y.Bus"), "GetAddress", &()).ok()?.body().deserialize().ok()?;
        let bus = zbus::blocking::connection::Builder::address(address.as_str()).ok()?.method_timeout(Duration::from_secs(1)).build().ok()?;
        Some(Tree { bus })
    }
    fn call<T: serde_free::Reply>(&self, node: &Node, interface: &str, method: &str) -> Option<T> { T::read(self.bus.call_method(Some(node.0.as_str()), &node.1, Some(interface), method, &()).ok()?) }
    fn children(&self, node: &Node) -> Vec<Node> { self.call(node, NODE, "GetChildren").unwrap_or_default() }
    fn text(&self, node: &Node, property: &str) -> String {
        zbus::blocking::Proxy::new(&self.bus, node.0.as_str(), &node.1, NODE).ok().and_then(|p| p.get_property::<String>(property).ok()).unwrap_or_default()
    }
    fn app(&self, pid: u32) -> Option<Node> {
        let root = ("org.a11y.atspi.Registry".to_string(), zbus::zvariant::OwnedObjectPath::try_from("/org/a11y/atspi/accessible/root").ok()?);
        self.children(&root).into_iter().find(|app| {
            let answer = self.bus.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "GetConnectionUnixProcessID", &app.0);
            answer.ok().and_then(|a| a.body().deserialize::<u32>().ok()) == Some(pid)
        })
    }
    fn states(&self, node: &Node) -> u64 { self.call::<Vec<u32>>(node, NODE, "GetState").map_or(0, |s| s.iter().take(2).enumerate().map(|(i, part)| (*part as u64) << (32 * i)).sum()) }
    fn rect(&self, node: &Node) -> Option<Rect> {
        let answer = self.bus.call_method(Some(node.0.as_str()), &node.1, Some("org.a11y.atspi.Component"), "GetExtents", &0u32).ok()?;
        let (x, y, w, h) = answer.body().deserialize::<(i32, i32, i32, i32)>().ok()?;
        (w > 1 && h > 1).then_some(Rect { x, y, w, h })
    }
    fn value(&self, node: &Node) -> String {
        let answer = self.bus.call_method(Some(node.0.as_str()), &node.1, Some("org.a11y.atspi.Text"), "GetText", &(0i32, 300i32)).ok();
        answer.and_then(|a| a.body().deserialize::<String>().ok()).unwrap_or_default()
    }
    fn describe(&self, node: &Node, reading: &Reading) -> Option<Element> {
        let states = self.states(node);
        if states & reading.shown == 0 { return None }
        let rect = self.rect(node).map(|r| Rect { x: r.x + reading.offset.0, y: r.y + reading.offset.1, ..r })?;
        let role = self.call::<String>(node, NODE, "GetRoleName").unwrap_or_default();
        let value = if role == "password text" { "<hidden>".into() } else { self.value(node) };
        let label = Some(self.text(node, "Name")).filter(|n| !n.is_empty()).unwrap_or_else(|| self.text(node, "Description"));
        if label.is_empty() && value.is_empty() { return None }
        Some(Element { role, label: first(&label, 200), value: if value == label { String::new() } else { first(&value, 300) }, rect, focused: states & FOCUSED != 0 })
    }
}
/// How an app reports its controls.
struct Reading { offset: (i32, i32), shown: u64 }
impl Reading {
    /// GTK 4 counts from the corner of its own window and never says that a control is showing, only that it is visible.
    fn of(tree: &Tree, app: &Node, window: &Window) -> Reading {
        let corner = tree.children(app).iter().find_map(|w| tree.rect(w)).filter(|r| (r.x, r.y) == (0, 0));
        match corner.and_then(|_| inner_corner(window.id as u32)).filter(|c| *c != (0, 0)) {
            Some(offset) => Reading { offset, shown: SHOWING | VISIBLE },
            None => Reading { offset: (0, 0), shown: SHOWING },
        }
    }
}
/// Where the visible part of an app's own window starts, without the shadow it draws around itself.
fn inner_corner(client: u32) -> Option<(i32, i32)> {
    let x = x()?;
    let place = x.c.translate_coordinates(client, x.root, 0, 0).ok()?.reply().ok()?;
    let shadow = x.numbers(client, "_GTK_FRAME_EXTENTS");
    let part = |index: usize| shadow.get(index).map_or(0, |s| *s as i32);
    Some((place.dst_x as i32 + part(0), place.dst_y as i32 + part(2)))
}

/// Bits of the AT-SPI state set.
const VISIBLE: u64 = 1 << 30;
const FOCUSED: u64 = 1 << 12;
const SHOWING: u64 = 1 << 25;

mod serde_free {
    /// The three kinds of answers the tree gives.
    pub trait Reply: Sized { fn read(message: zbus::Message) -> Option<Self>; }
    impl Reply for String { fn read(m: zbus::Message) -> Option<Self> { m.body().deserialize().ok() } }
    impl Reply for Vec<u32> { fn read(m: zbus::Message) -> Option<Self> { m.body().deserialize().ok() } }
    impl Reply for Vec<super::Node> { fn read(m: zbus::Message) -> Option<Self> { m.body().deserialize().ok() } }
}

pub fn read_ui(window: &Window, query: Option<&str>, limit: usize) -> Res<Vec<Element>> {
    let tree = Tree::open().ok_or("This desktop has no accessibility service (AT-SPI). Use the screenshot.")?;
    let Some(app) = tree.app(window.pid) else { return Ok(Vec::new()) };
    let reading = Reading::of(&tree, &app, window);
    let end = Instant::now() + Duration::from_secs(4);
    let (mut waiting, mut found) = (VecDeque::from([app]), Vec::new());
    while let Some(node) = waiting.pop_front() {
        if found.len() >= limit || Instant::now() > end { break }
        found.extend(tree.describe(&node, &reading).filter(|e| e.fits(query)));
        waiting.extend(tree.children(&node));
    }
    Ok(found)
}

/// Best effort: only apps that publish their controls can tell.
pub fn password_focused(window: &Window) -> bool {
    read_ui(window, Some("password text"), 200).is_ok_and(|list| list.iter().any(|e| e.focused && e.role == "password text"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn splits_start_commands() {
        assert_eq!(split_command(r#"env A=1 "/opt/My App/run" --name "" %U"#), ["env", "A=1", "/opt/My App/run", "--name", "", "%U"]);
    }
    #[test] fn knows_key_symbols() {
        assert_eq!((named_symbol("f1"), named_symbol("f12"), named_symbol("esc")), (0xffbe, 0xffc9, 0xff1b));
        assert_eq!((symbols('a'), symbols('ş'), symbols('€')), (vec![0x61], vec![0x1ba, 0x0100_015f], vec![0x0100_20ac]));
    }
}
