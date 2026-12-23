//! Wayland: the picture through screencopy, input through virtual devices, focus through foreign-toplevel. These are the
//! protocols of wlroots, which Hyprland has too. What they leave open is in `hyprland`.
use super::keysyms::{modifier_symbol, named_symbol, symbols};
use super::{hyprland, keymap, paint};
use crate::base::*;
use crate::platform::{Button, Key, Modifier, Rect, Stroke, Window};
use image::{RgbImage, imageops};
use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};
use wayland_client::globals::{BindError, GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_buffer::WlBuffer, wl_output::{self, WlOutput}, wl_pointer, wl_registry::{self, WlRegistry}, wl_seat::WlSeat, wl_shm::{self, WlShm}, wl_shm_pool::WlShmPool};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child};
use wayland_protocols::ext::idle_notify::v1::client::{ext_idle_notification_v1::{self, ExtIdleNotificationV1}, ext_idle_notifier_v1::ExtIdleNotifierV1};
use wayland_protocols_hyprland::global_shortcuts::v1::client::{hyprland_global_shortcut_v1::{self, HyprlandGlobalShortcutV1}, hyprland_global_shortcuts_manager_v1::HyprlandGlobalShortcutsManagerV1};
use wayland_protocols_hyprland::lock_notify::v1::client::{hyprland_lock_notification_v1::{self, HyprlandLockNotificationV1}, hyprland_lock_notifier_v1::HyprlandLockNotifierV1};
use wayland_protocols_hyprland::toplevel_export::v1::client::{hyprland_toplevel_export_frame_v1::{self, HyprlandToplevelExportFrameV1}, hyprland_toplevel_export_manager_v1::HyprlandToplevelExportManagerV1};
use wayland_protocols_hyprland::toplevel_mapping::v1::client::{hyprland_toplevel_mapping_manager_v1::HyprlandToplevelMappingManagerV1, hyprland_toplevel_window_mapping_handle_v1::{self, HyprlandToplevelWindowMappingHandleV1}};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1, zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1}};
use wayland_protocols_wlr::screencopy::v1::client::{zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1}, zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1};

// MARK: Connection

struct Wayland { c: Connection, globals: GlobalList, registry: Mutex<EventQueue<State>> }
static WAYLAND: OnceLock<Res<Wayland>> = OnceLock::new();

fn wayland() -> Res<&'static Wayland> {
    WAYLAND.get_or_init(|| {
        let c = Connection::connect_to_env().map_err(|e| format!("No Wayland display was found: {e}"))?;
        let (globals, queue) = registry_queue_init(&c).map_err(|e| e.to_string())?;
        Ok(Wayland { c, globals, registry: Mutex::new(queue) })
    }).as_ref().map_err(Clone::clone)
}

/// What one operation hears back. Every operation has its own queue, so none waits for the events of another.
#[derive(Default)]
struct State {
    outputs: Vec<(WlOutput, String)>,
    buffer: Option<(u32, u32, u32, wl_shm::Format)>, upside_down: bool, done: Option<bool>,
    toplevels: Vec<ZwlrForeignToplevelHandleV1>, addresses: HashMap<usize, Option<u64>>,
}

impl Wayland {
    fn bind<I: Proxy + 'static>(&self, queue: &EventQueue<State>, newest: u32) -> Res<I> where State: Dispatch<I, ()> {
        self.globals.bind(&queue.handle(), 1..=newest, ()).map_err(|e| match e {
            BindError::NotPresent => format!("This desktop lacks {}, which UseComputer needs.", I::interface().name),
            e => e.to_string(),
        })
    }
    /// The screen with this name. The list is brought up to date first, because screens come and go.
    fn output(&self, queue: &mut EventQueue<State>, state: &mut State, name: &str) -> Res<WlOutput> {
        lock(&self.registry).roundtrip(&mut State::default()).map_err(|e| e.to_string())?;
        for global in self.globals.contents().clone_list().iter().filter(|g| g.interface == WlOutput::interface().name) {
            let output = self.globals.registry().bind(global.name, global.version.min(4), &queue.handle(), ());
            state.outputs.push((output, String::new()));
        }
        queue.roundtrip(state).map_err(|e| e.to_string())?;
        let found = state.outputs.iter().find(|(_, n)| n == name).map(|(o, _)| o.clone());
        found.ok_or_else(|| format!("The screen {name} is gone."))
    }
    /// Makes sure the compositor has handled everything sent so far.
    fn settle(&self) { if let Err(e) = self.c.roundtrip() { debug!("wayland", "connection lost: {e}") } }
}

fn wait_for(queue: &mut EventQueue<State>, state: &mut State, seconds: u64, done: impl Fn(&State) -> bool) -> Res<bool> {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !done(state) {
        if Instant::now() > end { return Ok(false) }
        queue.roundtrip(state).map_err(|e| e.to_string())?;
        if !done(state) { pause(0.004) }
    }
    Ok(true)
}
/// Memory shared with the compositor, for pictures and keymaps.
fn shared_memory(size: usize) -> Res<std::fs::File> {
    // SAFETY: the name is a valid C string, and the new descriptor belongs to nobody else.
    let fd = unsafe { libc::memfd_create(c"usecomputer".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 { return Err(std::io::Error::last_os_error().to_string()) }
    let file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    file.set_len(size as u64).map_err(|e| e.to_string())?;
    Ok(file)
}
fn now() -> u32 { static START: LazyLock<Instant> = LazyLock::new(Instant::now); START.elapsed().as_millis() as u32 }

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<WlOutput, ()> for State {
    fn event(state: &mut Self, output: &WlOutput, event: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Name { name } = event { if let Some(known) = state.outputs.iter_mut().find(|(o, _)| o == output) { known.1 = name } }
    }
}
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ZwlrScreencopyManagerV1);
delegate_noop!(State: HyprlandToplevelExportManagerV1);
delegate_noop!(State: HyprlandToplevelMappingManagerV1);
delegate_noop!(State: ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ZwlrVirtualPointerV1);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);
delegate_noop!(State: ignore ZwlrForeignToplevelHandleV1);

// MARK: Start

/// 0 while nobody has asked for Esc, 1 when it works, 2 when it does not.
static ESCAPE: AtomicU8 = AtomicU8::new(0);

pub fn start() {
    // Before the box opens, else it is tiled first.
    if hyprland::ready().is_ok() { hyprland::place_box(); }
    hyprland::on_reload(|| {
        debug!("hyprland", "the config was read again");
        hyprland::place_box();
        ESCAPE.store(if hyprland::bind_escape() { 1 } else { 2 }, Ordering::Relaxed);
    });
    std::thread::spawn(|| if let Err(e) = watch_session() { debug!("wayland", "idle time and lock are unknown: {e}") });
}

pub fn ready() -> Res<()> {
    hyprland::ready()?;
    wayland()?;
    // Without Esc the user could not stop the agent, so it does not start.
    if ESCAPE.load(Ordering::Relaxed) == 2 { return Err("Esc could not be set up as the stop key, so UseComputer does not touch the screen. Start it again.".into()) }
    Ok(())
}

// MARK: Windows

pub use super::hyprland::{active_window, is_clear, windows};

/// Runs `action` on the handle of a window. The handles have no address of their own, so Hyprland is asked for each.
fn with_handle(window: &Window, action: impl FnOnce(&ZwlrForeignToplevelHandleV1, &WlSeat)) -> Res<()> {
    let w = wayland()?;
    let (mut queue, mut state) = (w.c.new_event_queue::<State>(), State::default());
    let seat: WlSeat = w.bind(&queue, 5)?;
    let mapping: HyprlandToplevelMappingManagerV1 = w.bind(&queue, 1)?;
    let manager: ZwlrForeignToplevelManagerV1 = w.bind(&queue, 3)?;
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    for (index, handle) in state.toplevels.iter().enumerate() { mapping.get_window_for_toplevel_wlr(handle, &queue.handle(), index); }
    let count = state.toplevels.len();
    wait_for(&mut queue, &mut state, 1, |s| s.addresses.len() >= count)?;
    let found = state.addresses.iter().find(|(_, address)| **address == Some(window.id)).and_then(|(index, _)| state.toplevels.get(*index));
    if let Some(handle) = found { action(handle, &seat) }
    manager.stop();
    for handle in &state.toplevels { handle.destroy() }
    mapping.destroy();
    w.settle();
    found.map(|_| ()).ok_or_else(|| format!("{} has no handle", window.name))
}
impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(state: &mut Self, _: &ZwlrForeignToplevelManagerV1, event: zwlr_foreign_toplevel_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event { state.toplevels.push(toplevel) }
    }
    event_created_child!(State, ZwlrForeignToplevelManagerV1, [zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ())]);
}
impl Dispatch<HyprlandToplevelWindowMappingHandleV1, usize> for State {
    fn event(state: &mut Self, handle: &HyprlandToplevelWindowMappingHandleV1, event: hyprland_toplevel_window_mapping_handle_v1::Event, index: &usize, _: &Connection, _: &QueueHandle<Self>) {
        use hyprland_toplevel_window_mapping_handle_v1::Event;
        let address = match event { Event::WindowAddress { address_hi, address } => Some((address_hi as u64) << 32 | address as u64), _ => None };
        state.addresses.insert(*index, address);
        handle.destroy();
    }
}

pub fn activate(window: &Window) {
    debug!("wayland", "activating {:#x} {:?}", window.id, window.ids);
    if let Err(e) = with_handle(window, |handle, seat| handle.activate(seat)) { debug!("wayland", "not activated: {e}") }
}
pub fn close(window: &Window) { if let Err(e) = with_handle(window, |handle, _| handle.close()) { debug!("wayland", "not closed: {e}") } }

/// For AT-SPI: from the window, because no app knows where it is on the screen.
pub const COUNTS_FROM: u32 = 1;
/// Hyprland leaves the shadow an app draws around itself out of the window's place.
pub fn inner_corner(id: u64) -> Option<(i32, i32)> { hyprland::windows().iter().find(|w| w.id == id).map(|w| (w.rect.x, w.rect.y)) }

// MARK: Our own box

/// The box is an XWayland window for now. Hyprland gives it every click in its frame even if it asks for none, so it
/// steps out of the way instead of letting clicks through.
const AWAY: i32 = 20000;
static PLACE: Mutex<Option<(i32, i32)>> = Mutex::new(None);

fn step_aside(aside: bool) {
    let Some(own) = windows().into_iter().find(|w| w.own) else { return };
    let mut place = lock(&PLACE);
    if aside {
        if own.rect.x < AWAY { *place = Some((own.rect.x, own.rect.y)); hyprland::move_window(own.id, AWAY, AWAY) }
    } else if let Some((x, y)) = place.take() { hyprland::move_window(own.id, x, y) }
}
pub fn show_box(visible: bool) { HIDDEN.store(!visible, Ordering::Relaxed); step_aside(!visible) }
static HIDDEN: AtomicBool = AtomicBool::new(false);
/// The window rule does this.
pub fn keep_above() {}
pub fn pass_through(on: bool) { if !HIDDEN.load(Ordering::Relaxed) { step_aside(on) } }

// MARK: Picture

pub fn displays() -> Vec<Rect> { hyprland::monitors().into_iter().map(|m| m.rect).collect() }

/// `own` is the part our box covers. Hyprland can show each window by itself, so what is beneath the box is put together
/// from those. The wallpaper and panels have no picture of their own and stay gray.
pub fn capture(area: Rect, own: Option<Rect>) -> Res<RgbImage> {
    let started = Instant::now();
    let mut picture = RgbImage::new(area.w as u32, area.h as u32);
    for monitor in hyprland::monitors() {
        let Some(part) = monitor.rect.overlap(&area) else { continue };
        if monitor.turned { return Err(format!("The screen {} is rotated, which UseComputer cannot read on Wayland yet.", monitor.name)) }
        let inside = Rect { x: part.x - monitor.rect.x, y: part.y - monitor.rect.y, ..part };
        paint(&mut picture, area, part, Some(&screen_picture(&monitor.name, inside)?));
    }
    debug!("wayland", "captured {area:?} in {:?}, box at {own:?}", started.elapsed());
    let Some(own) = own else { return Ok(picture) };
    paint(&mut picture, area, own, None);
    for window in windows().iter().rev().filter(|w| !w.own) {
        let Some(part) = window.rect.overlap(&own) else { continue };
        match window_picture(window) {
            Ok(whole) => {
                let inside = imageops::crop_imm(&whole, (part.x - window.rect.x) as u32, (part.y - window.rect.y) as u32, part.w as u32, part.h as u32).to_image();
                paint(&mut picture, area, part, Some(&inside));
            }
            Err(e) => debug!("wayland", "no picture of {:?} beneath the box: {e}", window.ids),
        }
    }
    Ok(picture)
}
fn screen_picture(name: &str, inside: Rect) -> Res<RgbImage> {
    let w = wayland()?;
    let (mut queue, mut state) = (w.c.new_event_queue(), State::default());
    let output = w.output(&mut queue, &mut state, name)?;
    let manager: ZwlrScreencopyManagerV1 = w.bind(&queue, 3)?;
    let frame = manager.capture_output_region(0, &output, inside.x, inside.y, inside.w, inside.h, &queue.handle(), ());
    let picture = receive(w, &mut queue, &mut state, |buffer| frame.copy(buffer));
    frame.destroy();
    for (output, _) in &state.outputs { if output.version() >= 3 { output.release() } }
    fit(picture?, inside)
}
fn window_picture(window: &Window) -> Res<RgbImage> {
    let w = wayland()?;
    let (mut queue, mut state) = (w.c.new_event_queue(), State::default());
    let manager: HyprlandToplevelExportManagerV1 = w.bind(&queue, 1)?;
    // The protocol takes the lower half of the address.
    let frame = manager.capture_toplevel(0, window.id as u32, &queue.handle(), ());
    let picture = receive(w, &mut queue, &mut state, |buffer| frame.copy(buffer, 1));
    frame.destroy();
    manager.destroy();
    fit(picture?, window.rect)
}
/// Pictures come in the pixels of the panel. Everything else counts in the points of the desktop.
fn fit(picture: RgbImage, wanted: Rect) -> Res<RgbImage> {
    let (w, h) = (wanted.w as u32, wanted.h as u32);
    Ok(if picture.dimensions() == (w, h) { picture } else { imageops::resize(&picture, w, h, imageops::FilterType::Triangle) })
}
fn receive(w: &Wayland, queue: &mut EventQueue<State>, state: &mut State, copy: impl Fn(&WlBuffer)) -> Res<RgbImage> {
    // Hyprland holds the answer back while it asks the user for permission.
    let silent = "The desktop did not hand out the picture. If it asks whether UseComputer may record the screen, the user must allow that.";
    if !wait_for(queue, state, 4, |s| s.buffer.is_some() || s.done.is_some())? { return Err(silent.into()) }
    let (width, height, stride, format) = state.buffer.ok_or("The screen could not be read.")?;
    let size = stride as usize * height as usize;
    let memory = shared_memory(size)?;
    let shm: WlShm = w.bind(queue, 1)?;
    let pool = shm.create_pool(memory.as_fd(), size as i32, &queue.handle(), ());
    let buffer = pool.create_buffer(0, width as i32, height as i32, stride as i32, format, &queue.handle(), ());
    copy(&buffer);
    let answered = wait_for(queue, state, 4, |s| s.done.is_some());
    buffer.destroy();
    pool.destroy();
    if !answered? { return Err(silent.into()) }
    if state.done != Some(true) { return Err("The screen could not be read.".into()) }
    let mut bytes = vec![0; size];
    memory.read_exact_at(&mut bytes, 0).map_err(|e| e.to_string())?;
    let picture = to_rgb(&bytes, width, height, stride, format).ok_or_else(|| format!("The screen uses the pixel format {format:?}, which UseComputer cannot read."))?;
    Ok(if state.upside_down { imageops::flip_vertical(&picture) } else { picture })
}
fn to_rgb(bytes: &[u8], width: u32, height: u32, stride: u32, format: wl_shm::Format) -> Option<RgbImage> {
    use wl_shm::Format::*;
    let color: fn(u32) -> [u8; 3] = match format {
        Argb8888 | Xrgb8888 => |p| [(p >> 16) as u8, (p >> 8) as u8, p as u8],
        Abgr8888 | Xbgr8888 => |p| [p as u8, (p >> 8) as u8, (p >> 16) as u8],
        // Ten bits for each color; the lower two are dropped.
        Argb2101010 | Xrgb2101010 => |p| [(p >> 22) as u8, (p >> 12) as u8, (p >> 2) as u8],
        Abgr2101010 | Xbgr2101010 => |p| [(p >> 2) as u8, (p >> 12) as u8, (p >> 22) as u8],
        _ => return None,
    };
    let rows = bytes.chunks_exact(stride as usize).take(height as usize);
    let rgb = rows.flat_map(|row| row[..width as usize * 4].chunks_exact(4)).flat_map(|p| color(u32::from_le_bytes([p[0], p[1], p[2], p[3]]))).collect();
    RgbImage::from_raw(width, height, rgb)
}
macro_rules! frame_events { ($frame:ty, $module:ident) => {
    impl Dispatch<$frame, ()> for State {
        fn event(state: &mut Self, _: &$frame, event: $module::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            match event {
                $module::Event::Buffer { format: WEnum::Value(format), width, height, stride } => state.buffer = Some((width, height, stride, format)),
                $module::Event::Flags { flags: WEnum::Value(flags) } => state.upside_down = flags.contains($module::Flags::YInvert),
                $module::Event::Ready { .. } => state.done = Some(true),
                $module::Event::Failed => state.done = Some(false),
                _ => {}
            }
        }
    }
} }
frame_events!(ZwlrScreencopyFrameV1, zwlr_screencopy_frame_v1);
frame_events!(HyprlandToplevelExportFrameV1, hyprland_toplevel_export_frame_v1);

// MARK: Mouse

/// One pointer for each screen, because positions are given as a part of one screen. The last one used has the buttons.
static POINTERS: Mutex<Vec<(hyprland::Monitor, ZwlrVirtualPointerV1)>> = Mutex::new(Vec::new());

pub fn move_pointer(x: i32, y: i32) { if let Err(e) = try_move(x, y) { debug!("wayland", "the pointer did not move: {e}") } }
fn try_move(x: i32, y: i32) -> Res<()> {
    let w = wayland()?;
    let monitor = hyprland::monitors().into_iter().find(|m| m.rect.contains(x, y)).ok_or("no screen there")?;
    let mut pointers = lock(&POINTERS);
    match pointers.iter().position(|(m, _)| *m == monitor) {
        Some(index) => { let used = pointers.remove(index); pointers.push(used) }
        None => {
            // A pointer for the same screen in an old place or size would miss.
            pointers.retain(|(m, p)| { let keep = m.name != monitor.name; if !keep { p.destroy() } keep });
            let (mut queue, mut state) = (w.c.new_event_queue(), State::default());
            let output = w.output(&mut queue, &mut state, &monitor.name)?;
            let seat: WlSeat = w.bind(&queue, 5)?;
            let manager: ZwlrVirtualPointerManagerV1 = w.bind(&queue, 2)?;
            let pointer = manager.create_virtual_pointer_with_output(Some(&seat), Some(&output), &queue.handle(), ());
            pointers.push((monitor.clone(), pointer));
        }
    }
    if let Some((_, pointer)) = pointers.last() {
        pointer.motion_absolute(now(), (x - monitor.rect.x) as u32, (y - monitor.rect.y) as u32, monitor.rect.w as u32, monitor.rect.h as u32);
        pointer.frame();
    }
    w.settle();
    Ok(())
}
fn with_pointer(action: impl FnOnce(&ZwlrVirtualPointerV1)) {
    let (Ok(w), pointers) = (wayland(), lock(&POINTERS)) else { return };
    let Some((_, pointer)) = pointers.last() else { return };
    action(pointer);
    pointer.frame();
    // A round trip keeps the events in step with the pauses between them.
    w.settle();
}
pub fn button(button: Button, down: bool) {
    let code = match button { Button::Left => 0x110, Button::Right => 0x111, Button::Middle => 0x112 };
    with_pointer(|p| p.button(now(), code, if down { wl_pointer::ButtonState::Pressed } else { wl_pointer::ButtonState::Released }));
}
pub fn wheel(dx: i32, dy: i32) {
    let (axis, step) = if dy != 0 { (wl_pointer::Axis::VerticalScroll, -dy) } else { (wl_pointer::Axis::HorizontalScroll, dx) };
    with_pointer(|p| { p.axis_source(wl_pointer::AxisSource::Wheel); p.axis_discrete(now(), axis, step as f64 * 15.0, step) });
}

// MARK: Keyboard

/// Lives only while it is used. Then the keys of the user mean what they always do.
struct Keyboard { device: ZwpVirtualKeyboardV1, held: u32 }
/// The keyboard that holds modifiers during a click.
static HOLDING: Mutex<Option<(Keyboard, keymap::Layout)>> = Mutex::new(None);

impl Keyboard {
    fn new(map: &str) -> Res<Keyboard> {
        let w = wayland()?;
        let queue = w.c.new_event_queue();
        let seat: WlSeat = w.bind(&queue, 5)?;
        let manager: ZwpVirtualKeyboardManagerV1 = w.bind(&queue, 1)?;
        let keyboard = Keyboard { device: manager.create_virtual_keyboard(&seat, &queue.handle(), ()), held: 0 };
        keyboard.load(map)?;
        Ok(keyboard)
    }
    fn load(&self, map: &str) -> Res<()> {
        let size = map.len() + 1;
        let memory = shared_memory(size)?;
        memory.write_all_at(map.as_bytes(), 0).map_err(|e| e.to_string())?;
        self.device.keymap(1, memory.as_fd(), size as u32);
        debug!("wayland", "keymap of {size} bytes on descriptor {}", memory.as_raw_fd());
        wayland()?.settle();
        // XWayland and some toolkits need a moment to take over a new keymap.
        pause(0.15);
        Ok(())
    }
    fn key(&self, code: u32, down: bool) {
        self.device.key(now(), code, down as u32);
        if let Ok(w) = wayland() { w.settle() }
    }
    /// The compositor does not work out modifiers from the keys of a virtual keyboard, so they are sent as well.
    fn modifier(&mut self, layout: &keymap::Layout, modifier: Modifier, down: bool) {
        let bit = match modifier { Modifier::Shift => 1, Modifier::Ctrl => 4, Modifier::Alt => 8, Modifier::Super => 64 };
        let key = layout.find(&[modifier_symbol(modifier)]).map(|(key, _)| key);
        if down { if let Some(key) = key { self.key(key, true) } self.held |= bit } else { self.held &= !bit }
        self.device.modifiers(self.held, 0, 0, 0);
        if !down { if let Some(key) = key { self.key(key, false) } }
    }
}
impl Drop for Keyboard {
    fn drop(&mut self) {
        pause(0.03);
        self.device.destroy();
        if let Ok(w) = wayland() { w.settle() }
    }
}
fn user_layout() -> Res<keymap::Layout> { keymap::Layout::compile(&hyprland::layout()) }

pub fn hold(modifier: Modifier, down: bool) {
    let mut holding = lock(&HOLDING);
    if holding.is_none() && down {
        match user_layout().and_then(|layout| Ok((Keyboard::new(&layout.text)?, layout))) {
            Ok(ready) => *holding = Some(ready),
            Err(e) => return debug!("wayland", "{modifier:?} is not held: {e}"),
        }
    }
    let Some((keyboard, layout)) = holding.as_mut() else { return };
    keyboard.modifier(layout, modifier, down);
    if keyboard.held == 0 { *holding = None }
}

pub fn press(stroke: &Stroke) -> Res<()> {
    let layout = user_layout()?;
    let wanted = match &stroke.key { Key::Named(name) => vec![named_symbol(name)], Key::Char(c) => symbols(*c) };
    let (key, shifted) = layout.find(&wanted).ok_or("That key is not on this keyboard layout. Use `type` for text.")?;
    let mut modifiers = stroke.modifiers.clone();
    if shifted && !modifiers.contains(&Modifier::Shift) { modifiers.push(Modifier::Shift) }
    let mut keyboard = Keyboard::new(&layout.text)?;
    if stroke.key == Key::Named("esc") { *lock(&OUR_ESCAPE) = Some(Instant::now()) }
    for m in &modifiers { keyboard.modifier(&layout, *m, true) }
    keyboard.key(key, true);
    pause(0.03);
    keyboard.key(key, false);
    for m in modifiers.iter().rev() { keyboard.modifier(&layout, *m, false) }
    Ok(())
}

/// Every piece of the text gets a keymap that has exactly its characters.
pub fn type_text(text: &str, check: impl Fn(usize) -> Res<()>) -> Res<()> {
    let typed: Vec<char> = text.chars().collect();
    let mut keyboard = None::<Keyboard>;
    let mut done = 0;
    while done < typed.len() {
        let (map, keys, covered) = keymap::for_text(&typed[done..])?;
        debug!("wayland", "typing {covered} characters with {} keys", keys.len());
        match &keyboard { Some(k) => { pause(0.1); k.load(&map)? } None => keyboard = Some(Keyboard::new(&map)?) }
        let Some(keyboard) = &keyboard else { break };
        for (index, character) in typed.iter().enumerate().skip(done).take(covered) {
            check(index)?;
            for down in [true, false] { keyboard.key(keys[character], down) }
            pause(0.008);
        }
        done += covered;
    }
    Ok(())
}

// MARK: What the user does

/// Since when the user's hands are still. None while they move.
static STILL: Mutex<Option<Instant>> = Mutex::new(None);
static LOCKED: AtomicBool = AtomicBool::new(false);
static OUR_ESCAPE: Mutex<Option<Instant>> = Mutex::new(None);
/// The caller waits for 1.5 seconds, so nothing shorter has to be measured.
const REST: f64 = 1.5;

pub fn idle_seconds() -> f64 { lock(&STILL).map_or(0.0, |since| REST + since.elapsed().as_secs_f64()) }
pub fn is_locked() -> bool { LOCKED.load(Ordering::Relaxed) }

/// These events come at any time, so they have a connection and a thread of their own.
struct Session { stop: Option<Box<dyn Fn() + Send>> }

fn watch_session() -> Res<()> {
    let c = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<Session>(&c).map_err(|e| e.to_string())?;
    let handle = queue.handle();
    let seat: WlSeat = globals.bind(&handle, 1..=5, ()).map_err(|e| e.to_string())?;
    match globals.bind::<HyprlandLockNotifierV1, _, _>(&handle, 1..=1, ()) {
        Ok(notifier) => { notifier.get_lock_notification(&handle, ()); }
        Err(e) => debug!("wayland", "a locked screen goes unnoticed: {e}"),
    }
    let idle: ExtIdleNotifierV1 = globals.bind(&handle, 1..=2, ()).map_err(|e| e.to_string())?;
    let rest = (REST * 1000.0) as u32;
    // The second version also counts while a video keeps the screen awake.
    if idle.version() >= 2 { idle.get_input_idle_notification(rest, &seat, &handle, ()); } else { idle.get_idle_notification(rest, &seat, &handle, ()); }
    let mut session = Session { stop: None };
    loop { queue.blocking_dispatch(&mut session).map_err(|e| e.to_string())?; }
}

/// Hyprland sends Esc here and still to the app in front.
pub fn watch_escape(stop: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let watched = watch_shortcut(Box::new(stop));
        debug!("wayland", "Esc is no longer watched: {watched:?}");
        ESCAPE.store(2, Ordering::Relaxed);
    });
}
fn watch_shortcut(stop: Box<dyn Fn() + Send>) -> Res<()> {
    let c = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<Session>(&c).map_err(|e| e.to_string())?;
    let manager: HyprlandGlobalShortcutsManagerV1 = globals.bind(&queue.handle(), 1..=1, ()).map_err(|e| e.to_string())?;
    let (app, id) = hyprland::STOP;
    manager.register_shortcut(id.into(), app.into(), "Stop the agent".into(), "Esc".into(), &queue.handle(), ());
    let mut session = Session { stop: Some(stop) };
    queue.roundtrip(&mut session).map_err(|e| e.to_string())?;
    if !hyprland::bind_escape() { return Err("Hyprland refused the key".into()) }
    debug!("wayland", "watching Esc");
    ESCAPE.store(1, Ordering::Relaxed);
    loop { queue.blocking_dispatch(&mut session).map_err(|e| e.to_string())?; }
}

impl Dispatch<WlRegistry, GlobalListContents> for Session {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(Session: ignore WlSeat);
delegate_noop!(Session: ExtIdleNotifierV1);
delegate_noop!(Session: HyprlandLockNotifierV1);
delegate_noop!(Session: HyprlandGlobalShortcutsManagerV1);
impl Dispatch<ExtIdleNotificationV1, ()> for Session {
    fn event(_: &mut Self, _: &ExtIdleNotificationV1, event: ext_idle_notification_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        *lock(&STILL) = matches!(event, ext_idle_notification_v1::Event::Idled).then(Instant::now);
    }
}
impl Dispatch<HyprlandLockNotificationV1, ()> for Session {
    fn event(_: &mut Self, _: &HyprlandLockNotificationV1, event: hyprland_lock_notification_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        LOCKED.store(matches!(event, hyprland_lock_notification_v1::Event::Locked), Ordering::Relaxed);
    }
}
impl Dispatch<HyprlandGlobalShortcutV1, ()> for Session {
    fn event(session: &mut Self, _: &HyprlandGlobalShortcutV1, event: hyprland_global_shortcut_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if !matches!(event, hyprland_global_shortcut_v1::Event::Pressed { .. }) { return }
        if lock(&OUR_ESCAPE).is_some_and(|pressed| pressed.elapsed() < Duration::from_millis(300)) { return debug!("wayland", "Esc came from the agent") }
        debug!("wayland", "Esc");
        if let Some(stop) = &session.stop { stop() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn reads_every_pixel_format() {
        use wl_shm::Format::*;
        // Red 0xff, green 0x80, blue 0x01, with a row that is longer than the picture.
        let row = |pixel: u32| [pixel.to_le_bytes(), [9; 4]].concat();
        for (format, pixel) in [(Xrgb8888, 0x00ff_8001), (Abgr8888, 0xff01_80ff), (Xrgb2101010, 0x3ff << 20 | 0x200 << 10 | 0x004), (Xbgr2101010, 0x004 << 20 | 0x200 << 10 | 0x3ff)] {
            let picture = to_rgb(&[row(pixel), row(0)].concat(), 1, 2, 8, format).unwrap();
            assert_eq!((picture.get_pixel(0, 0).0, picture.get_pixel(0, 1).0), ([0xff, 0x80, 0x01], [0, 0, 0]), "{format:?}");
        }
        assert!(to_rgb(&[0; 8], 1, 1, 8, Nv12).is_none());
    }
    #[test] fn fits_pictures_of_scaled_screens() {
        let picture = fit(RgbImage::from_pixel(30, 15, image::Rgb([1, 2, 3])), Rect { x: 0, y: 0, w: 20, h: 10 }).unwrap();
        assert_eq!((picture.dimensions(), picture.get_pixel(19, 9).0), ((20, 10), [1, 2, 3]));
    }
}
