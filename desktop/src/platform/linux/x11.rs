//! X11: windows through EWMH, input through XTEST, the picture from the root window.
use super::apps;
use crate::base::*;
use crate::platform::{Button, Key, Modifier, Rect, Stroke, Window};
use crate::policy::normal_id;
use image::RgbImage;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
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
        let (c, screen) = x11rb::connect(None).inspect_err(|e| debug!("x11", "no connection: {e}")).ok()?;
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

pub fn ready() -> Res<()> {
    let wayland = std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland") || std::env::var_os("WAYLAND_DISPLAY").is_some();
    if wayland { return Err("This is a Wayland session, which hides other apps from UseComputer. Log out and choose an X11 (Xorg) session on the login screen.".into()) }
    if x().is_some() { Ok(()) } else { Err("No X11 display was found. UseComputer needs a graphical X11 session.".into()) }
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
    let name = apps::shown_name(&ids).or_else(|| class.split('\0').nth(1).filter(|c| !c.is_empty()).map(str::to_string)).unwrap_or_else(|| ids[0].clone());
    (ids, name)
}

pub fn activate(window: &Window) {
    let Some(x) = x() else { return };
    debug!("x11", "activating {:#x} {:?}", window.id, window.ids);
    x.ask_manager(window.id as u32, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
}
pub fn close(window: &Window) { if let Some(x) = x() { x.ask_manager(window.id as u32, "_NET_CLOSE_WINDOW", [0, 2, 0, 0, 0]) } }
/// Where the visible part of an app's own window starts, without the shadow it draws around itself.
pub fn inner_corner(client: u32) -> Option<(i32, i32)> {
    let x = x()?;
    let place = x.c.translate_coordinates(client, x.root, 0, 0).ok()?.reply().ok()?;
    let shadow = x.numbers(client, "_GTK_FRAME_EXTENTS");
    let part = |index: usize| shadow.get(index).map_or(0, |s| *s as i32);
    Some((place.dst_x as i32 + part(0), place.dst_y as i32 + part(2)))
}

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
    let started = Instant::now();
    let mut picture = grab(x, x.root, area).ok_or("The screen could not be read.")?;
    debug!("x11", "captured {area:?} in {:?}, box at {own:?}", started.elapsed());
    let Some(own) = own else { return Ok(picture) };
    paint(&mut picture, area, own, None);
    for window in windows().iter().rev().filter(|w| !w.own) {
        let Some(part) = window.rect.overlap(&own) else { continue };
        let inside = Rect { x: part.x - window.rect.x, y: part.y - window.rect.y, ..part };
        match window_picture(x, window.id as u32, inside) {
            Some(pixels) => paint(&mut picture, area, part, Some(&pixels)),
            None => debug!("x11", "no picture of window {:#x} beneath the box, is a compositor running?", window.id),
        }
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
        debug!("x11", "typing {} characters, {} of them on borrowed keys", end - done, borrowed.len());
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
        debug!("x11", "watching Esc on key code {escape}, ignoring devices {tester:?}");
        while let Ok(event) = c.wait_for_event() {
            if let Event::XinputRawKeyPress(key) = event { if key.detail == escape as u32 && !tester.contains(&key.sourceid) { debug!("x11", "Esc on device {}", key.sourceid); stop() } }
        }
        debug!("x11", "lost the connection that watches Esc");
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn knows_key_symbols() {
        assert_eq!((named_symbol("f1"), named_symbol("f12"), named_symbol("esc")), (0xffbe, 0xffc9, 0xff1b));
        assert_eq!((symbols('a'), symbols('ş'), symbols('€')), (vec![0x61], vec![0x1ba, 0x0100_015f], vec![0x0100_20ac]));
    }
}
