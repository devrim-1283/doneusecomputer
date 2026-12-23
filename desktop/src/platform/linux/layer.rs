//! The window of the chat box: a layer surface, like a panel. Unlike a normal window it stays above all others on every
//! workspace, keeps its place, and lets clicks through when it is told to.
use super::wayland::shared_memory;
use super::{hyprland, keymap, raster};
use crate::base::*;
use eframe::egui::{self, Event, PointerButton, Pos2, Vec2, ViewportCommand, ViewportId, pos2, vec2};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_buffer::{self, WlBuffer}, wl_callback::{self, WlCallback}, wl_compositor::WlCompositor, wl_keyboard::{self, WlKeyboard}, wl_pointer::{self, WlPointer},
    wl_region::WlRegion, wl_registry::{self, WlRegistry}, wl_seat::WlSeat, wl_shm::{self, WlShm}, wl_shm_pool::WlShmPool, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child};
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1}, wp_cursor_shape_manager_v1::WpCursorShapeManagerV1};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, wp_fractional_scale_v1::{self, WpFractionalScaleV1}};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols_wlr::data_control::v1::client::{zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1}, zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1}, zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1}};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1}, zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1}};

/// Distance to the top and right edges, and to panels.
const MARGIN: i32 = 12;
const FIRST_SIZE: (i32, i32) = (340, 160);

// MARK: Orders from other threads

enum Order { Show(bool), PassThrough(bool, Sender<()>), GiveUpKeyboard(Sender<()>) }
struct Line { orders: Mutex<VecDeque<Order>>, wake: OwnedFd }
static LINE: Mutex<Option<Arc<Line>>> = Mutex::new(None);
static HAS_KEYBOARD: AtomicBool = AtomicBool::new(false);

impl Line {
    fn wake(&self) {
        // SAFETY: writes eight bytes from a number that lives that long. A full counter wakes just as well.
        unsafe { libc::write(self.wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8); }
    }
}
fn send(order: Order) {
    let Some(line) = lock(&LINE).clone() else { return };
    lock(&line.orders).push_back(order);
    line.wake();
}
/// Waits until the compositor has done it, because a click may follow at once.
fn send_and_wait(order: impl FnOnce(Sender<()>) -> Order) {
    let (done, answer) = channel();
    send(order(done));
    if answer.recv_timeout(Duration::from_millis(500)).is_err() { debug!("layer", "the box did not react in time") }
}
/// Does not wait: the box itself asks for this from inside a frame.
pub fn show(visible: bool) { send(Order::Show(visible)) }
pub fn pass_through(on: bool) { send_and_wait(|done| Order::PassThrough(on, done)) }
/// Hyprland does not count the box as the active window, so this is the only sign that typed text would land in it.
pub fn has_keyboard() -> bool { HAS_KEYBOARD.load(Ordering::Relaxed) }
pub fn give_up_keyboard() { if has_keyboard() { send_and_wait(Order::GiveUpKeyboard) } }

// MARK: The box

struct Tools {
    compositor: WlCompositor, shm: WlShm, shell: ZwlrLayerShellV1, seat: WlSeat,
    scales: Option<(WpFractionalScaleManagerV1, WpViewporter)>, cursors: Option<WpCursorShapeManagerV1>,
    clipboard: Option<(ZwlrDataControlManagerV1, ZwlrDataControlDeviceV1)>,
}
struct Surface { surface: WlSurface, layer: ZwlrLayerSurfaceV1, scale: Option<(WpFractionalScaleV1, WpViewport)>, ready: bool, wish: KeyboardInteractivity }
impl Surface {
    fn destroy(self) {
        if let Some((scale, viewport)) = self.scale { scale.destroy(); viewport.destroy() }
        self.layer.destroy();
        self.surface.destroy();
    }
}
/// Where a drag began. The mouse events count from the corner of the box, and that moves along, with a delay or even an
/// animation. So the box follows the place of the cursor on the screen instead.
struct Grab { cursor: (i32, i32), right: i32, top: i32, screen: (i32, i32) }
impl Grab {
    fn margins(&self, now: (i32, i32), size: (i32, i32)) -> (i32, i32) {
        let right = (self.right - (now.0 - self.cursor.0)).clamp(0, (self.screen.0 - size.0).max(0));
        (right, (self.top + now.1 - self.cursor.1).clamp(0, (self.screen.1 - size.1).max(0)))
    }
}
struct Repeat { key: u32, next: Instant }

struct Box {
    tools: Tools, surface: Option<Surface>, closed: bool,
    size: (i32, i32), asked: (i32, i32), right: i32, top: i32, scale: f32, passes: bool,
    /// Between a commit and the moment the screen shows it. Nothing is drawn or moved then.
    busy: bool, dirty: bool,
    events: Vec<Event>, mouse: Pos2, modifiers: egui::Modifiers, grab: Option<Grab>, press: Option<Pos2>,
    pointer: WlPointer, cursor: Option<WpCursorShapeDeviceV1>, entered: u32, icon: egui::CursorIcon,
    keyboard: WlKeyboard, reader: Option<keymap::Reader>, repeat: Option<Repeat>, rate: (u32, u32),
    offer: Option<(ZwlrDataControlOfferV1, Vec<String>)>, copied: Option<(ZwlrDataControlSourceV1, Arc<String>)>,
}

/// Shows `draw` until the user quits. Sizes, dragging and quitting come as the same commands that eframe takes.
pub fn run(ctx: &egui::Context, mut draw: impl FnMut(&mut egui::Ui)) -> Res<()> {
    let text = |e: &dyn std::fmt::Display| format!("The chat box could not be opened: {e}");
    let c = Connection::connect_to_env().map_err(|e| text(&e))?;
    let (globals, mut queue) = registry_queue_init::<Box>(&c).map_err(|e| text(&e))?;
    let handle = queue.handle();
    let seat: WlSeat = globals.bind(&handle, 5..=5, ()).map_err(|e| text(&e))?;
    let tools = Tools {
        compositor: globals.bind(&handle, 4..=4, ()).map_err(|e| text(&e))?, shm: globals.bind(&handle, 1..=1, ()).map_err(|e| text(&e))?,
        // The fourth version can take the keyboard on a click only.
        shell: globals.bind(&handle, 4..=4, ()).map_err(|e| text(&e))?,
        scales: globals.bind(&handle, 1..=1, ()).ok().zip(globals.bind(&handle, 1..=1, ()).ok()),
        cursors: globals.bind(&handle, 1..=1, ()).ok(),
        clipboard: globals.bind::<ZwlrDataControlManagerV1, _, _>(&handle, 1..=1, ()).ok().map(|m| { let device = m.get_data_device(&seat, &handle, ()); (m, device) }),
        seat,
    };
    let pointer = tools.seat.get_pointer(&handle, ());
    let keyboard = tools.seat.get_keyboard(&handle, ());
    let cursor = tools.cursors.as_ref().map(|m| m.get_pointer(&pointer, &handle, ()));
    let mut state = Box { tools, surface: None, closed: false, size: FIRST_SIZE, asked: FIRST_SIZE, right: MARGIN, top: MARGIN, scale: 1.0, passes: false, busy: false, dirty: true,
        events: Vec::new(), mouse: Pos2::ZERO, modifiers: Default::default(), grab: None, press: None, pointer, cursor, entered: 0, icon: egui::CursorIcon::None,
        keyboard, reader: None, repeat: None, rate: (25, 600), offer: None, copied: None };

    // SAFETY: a new descriptor that belongs to nobody else, checked before use.
    let wake = unsafe { let fd = libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK); if fd < 0 { return Err(text(&std::io::Error::last_os_error())) } OwnedFd::from_raw_fd(fd) };
    let line = Arc::new(Line { orders: Mutex::default(), wake });
    let due = Arc::new(Mutex::new(None::<Instant>));
    ctx.set_request_repaint_callback({
        let (line, due) = (line.clone(), due.clone());
        move |info| {
            let at = Instant::now() + info.delay.min(Duration::from_secs(3600));
            let mut due = lock(&due);
            if due.is_none_or(|d| at < d) { *due = Some(at); line.wake() }
        }
    });
    *lock(&LINE) = Some(line.clone());
    state.open(&handle);
    let mut painter = raster::Painter::default();
    let start = Instant::now();
    while !state.closed {
        queue.dispatch_pending(&mut state).map_err(|e| text(&e))?;
        let orders: Vec<Order> = lock(&line.orders).drain(..).collect();
        for order in orders { state.obey(order, &c, &handle) }
        state.repeat_key();
        if lock(&due).take_if(|d| *d <= Instant::now()).is_some() { state.dirty = true }
        if (state.dirty || !state.events.is_empty()) && !state.busy && state.surface.as_ref().is_some_and(|s| s.ready) {
            state.dirty = false;
            state.frame(ctx, &mut draw, &mut painter, start, &c, &handle)?;
        }
        c.flush().map_err(|e| text(&e))?;
        let Some(reading) = queue.prepare_read() else { continue };
        let next = [*lock(&due), state.repeat.as_ref().map(|r| r.next)].into_iter().flatten().min();
        let wait = next.map_or(-1, |n| n.saturating_duration_since(Instant::now()).as_millis() as i32 + 1);
        let mut ready = [reading.connection_fd().as_raw_fd(), line.wake.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // SAFETY: both descriptors stay open during the call, and the counter is eight bytes.
        unsafe {
            libc::poll(ready.as_mut_ptr(), 2, wait);
            if ready[1].revents != 0 { let mut count = 0u64; libc::read(line.wake.as_raw_fd(), (&mut count as *mut u64).cast(), 8); }
        }
        if ready[0].revents != 0 { reading.read().map_err(|e| text(&e))?; }
    }
    *lock(&LINE) = None;
    state.keyboard.release();
    state.pointer.release();
    if let Some(surface) = state.surface.take() { surface.destroy() }
    let _ = c.roundtrip();
    Ok(())
}

impl Box {
    fn open(&mut self, handle: &QueueHandle<Box>) {
        if self.surface.is_some() { return }
        let surface = self.tools.compositor.create_surface(handle, ());
        let layer = self.tools.shell.get_layer_surface(&surface, None, Layer::Overlay, "usecomputer".into(), handle, ());
        // Held at its top right corner, the box grows to the left and downwards by itself.
        layer.set_anchor(Anchor::Top | Anchor::Right);
        layer.set_margin(self.top, self.right, 0, 0);
        layer.set_size(self.asked.0 as u32, self.asked.1 as u32);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let scale = self.tools.scales.as_ref().map(|(scales, ports)| (scales.get_fractional_scale(&surface, handle, ()), ports.get_viewport(&surface, handle, ())));
        surface.commit();
        self.surface = Some(Surface { surface, layer, scale, ready: false, wish: KeyboardInteractivity::None });
        self.busy = false;
        self.dirty = true;
        self.set_region(handle);
    }
    fn close(&mut self) {
        if let Some(surface) = self.surface.take() { surface.destroy() }
        self.lose_keyboard();
        (self.grab, self.press) = (None, None);
        self.events.push(Event::PointerGone);
    }
    fn obey(&mut self, order: Order, c: &Connection, handle: &QueueHandle<Box>) {
        match order {
            Order::Show(true) => self.open(handle),
            Order::Show(false) => self.close(),
            Order::PassThrough(on, done) => {
                self.passes = on;
                self.set_region(handle);
                if let Some(s) = &self.surface { s.surface.commit() }
                let _ = c.roundtrip();
                let _ = done.send(());
            }
            Order::GiveUpKeyboard(done) => {
                self.wish_keyboard(KeyboardInteractivity::None);
                let _ = c.roundtrip();
                self.lose_keyboard();
                let _ = done.send(());
            }
        }
    }
    fn set_region(&self, handle: &QueueHandle<Box>) {
        let Some(s) = &self.surface else { return };
        if !self.passes { return s.surface.set_input_region(None) }
        let nothing = self.tools.compositor.create_region(handle, ());
        s.surface.set_input_region(Some(&nothing));
        nothing.destroy();
    }
    /// A click asks for the keyboard with `Exclusive`, because Hyprland hands it to an `OnDemand` surface when the mouse
    /// moves and not on a click. Once it is here `OnDemand` lets the user click into another window again. The rest of
    /// the time the box wants none, else it could get the keyboard when a window closes.
    fn wish_keyboard(&mut self, wish: KeyboardInteractivity) {
        let Some(s) = self.surface.as_mut().filter(|s| s.wish != wish) else { return };
        s.wish = wish;
        s.layer.set_keyboard_interactivity(wish);
        s.surface.commit();
    }
    fn lose_keyboard(&mut self) {
        self.repeat = None;
        self.modifiers = Default::default();
        if HAS_KEYBOARD.swap(false, Ordering::Relaxed) { self.events.push(Event::WindowFocused(false)) }
    }

    fn frame(&mut self, ctx: &egui::Context, draw: &mut impl FnMut(&mut egui::Ui), painter: &mut raster::Painter, start: Instant, c: &Connection, handle: &QueueHandle<Box>) -> Res<()> {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(self.size.0 as f32, self.size.1 as f32))), time: Some(start.elapsed().as_secs_f64()),
            events: next_events(&mut self.events), focused: has_keyboard(), ..Default::default()
        };
        let window = input.viewports.entry(ViewportId::ROOT).or_default();
        window.native_pixels_per_point = Some(self.scale);
        // The box asks for its size only once it knows of a screen. Where it lies on it is not its business here.
        window.monitor_size = Some(Vec2::splat(10_000.0));
        let mut output = ctx.run_ui(input, |ui| draw(ui));
        for command in output.viewport_output.get_mut(&ViewportId::ROOT).map(|v| std::mem::take(&mut v.commands)).unwrap_or_default() {
            match command {
                ViewportCommand::InnerSize(size) => self.asked = (size.x.ceil().max(1.0) as i32, size.y.ceil().max(1.0) as i32),
                ViewportCommand::StartDrag => self.grab = self.grab(),
                ViewportCommand::Close => self.closed = true,
                _ => {}
            }
        }
        for command in &output.platform_output.commands { if let egui::OutputCommand::CopyText(text) = command { self.copy(text, handle) } }
        self.set_cursor(output.platform_output.cursor_icon);
        painter.update(&mut output.textures_delta);
        let shapes = ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
        let result = self.present(painter, &shapes, output.pixels_per_point, handle);
        painter.forget(&mut output.textures_delta);
        let _ = c.flush();
        result
    }
    fn present(&mut self, painter: &raster::Painter, shapes: &[egui::ClippedPrimitive], scale: f32, handle: &QueueHandle<Box>) -> Res<()> {
        let Some(s) = &self.surface else { return Ok(()) };
        let edge = |points: i32| (points as f32 * scale).round().max(1.0) as usize;
        let (width, height) = (edge(self.size.0), edge(self.size.1));
        let pixels = painter.paint(shapes, [width, height], scale);
        let memory = shared_memory(pixels.len())?;
        memory.write_all_at(&pixels, 0).map_err(|e| e.to_string())?;
        let pool = self.tools.shm.create_pool(memory.as_fd(), pixels.len() as i32, handle, ());
        // Lives until the compositor has let go of it.
        let buffer = pool.create_buffer(0, width as i32, height as i32, width as i32 * 4, wl_shm::Format::Argb8888, handle, ());
        pool.destroy();
        s.surface.attach(Some(&buffer), 0, 0);
        s.surface.damage_buffer(0, 0, width as i32, height as i32);
        if let Some((_, viewport)) = &s.scale { viewport.set_destination(self.size.0, self.size.1) }
        if self.asked != self.size { s.layer.set_size(self.asked.0 as u32, self.asked.1 as u32) }
        s.surface.frame(handle, s.surface.clone());
        s.surface.commit();
        self.busy = true;
        Ok(())
    }

    /// Counts from where the button went down. The mouse may be further by now, and a quick click is over already.
    fn grab(&self) -> Option<Grab> {
        let press = self.press?;
        let own = hyprland::windows().into_iter().find(|w| w.own)?.rect;
        let screen = hyprland::monitors().into_iter().find(|m| m.rect.overlap(&own).is_some())?.rect;
        Some(Grab { cursor: (own.x + press.x.round() as i32, own.y + press.y.round() as i32), right: self.right, top: self.top, screen: (screen.w, screen.h) })
    }
    fn drag(&mut self) {
        let Some((right, top)) = self.grab.as_ref().and_then(|g| Some(g.margins(hyprland::cursor()?, self.size))) else { return };
        if (right, top) == (self.right, self.top) { return }
        (self.right, self.top) = (right, top);
        if let Some(s) = &self.surface { s.layer.set_margin(top, right, 0, 0) }
        self.dirty = true;
    }
    fn set_cursor(&mut self, icon: egui::CursorIcon) {
        if icon == self.icon { return }
        self.icon = icon;
        let shape = match icon { egui::CursorIcon::PointingHand => Shape::Pointer, egui::CursorIcon::Text => Shape::Text, egui::CursorIcon::Grabbing => Shape::Grabbing, _ => Shape::Default };
        if let Some(cursor) = &self.cursor { cursor.set_shape(self.entered, shape) }
    }

    // MARK: Keys

    fn key(&mut self, key: u32, repeat: bool) {
        let Some(reader) = &mut self.reader else { return };
        let pressed = reader.press(key);
        if !repeat { self.repeat = (pressed.repeats && self.rate.0 > 0).then(|| Repeat { key, next: Instant::now() + Duration::from_millis(self.rate.1 as u64) }) }
        let known = egui_key(pressed.symbol);
        match known {
            Some(egui::Key::C) if self.modifiers.ctrl => return self.events.push(Event::Copy),
            Some(egui::Key::X) if self.modifiers.ctrl => return self.events.push(Event::Cut),
            Some(egui::Key::V) if self.modifiers.ctrl => { if let Some(text) = self.paste() { self.events.push(Event::Paste(text)) } return }
            Some(key) => self.events.push(Event::Key { key, physical_key: None, pressed: true, repeat, modifiers: self.modifiers }),
            None => {}
        }
        if !pressed.text.is_empty() && !self.modifiers.ctrl && !self.modifiers.alt { self.events.push(Event::Text(pressed.text)) }
    }
    fn repeat_key(&mut self) {
        let Some(repeat) = self.repeat.as_mut().filter(|r| r.next <= Instant::now()) else { return };
        repeat.next = Instant::now() + Duration::from_millis(1000 / self.rate.0.max(1) as u64);
        let key = repeat.key;
        self.key(key, true);
    }

    // MARK: Clipboard

    fn copy(&mut self, text: &str, handle: &QueueHandle<Box>) {
        let Some((manager, device)) = &self.tools.clipboard else { return debug!("layer", "this desktop has no clipboard for the box") };
        let source = manager.create_data_source(handle, ());
        for kind in TEXTS { source.offer(kind.into()) }
        device.set_selection(Some(&source));
        self.copied = Some((source, Arc::new(text.into())));
    }
    fn paste(&self) -> Option<String> {
        // Asking ourselves through the compositor would wait for an answer that only this thread can give.
        if let Some((_, text)) = &self.copied { return Some(text.to_string()) }
        let (offer, kinds) = self.offer.as_ref()?;
        let kind = TEXTS.iter().find(|t| kinds.iter().any(|k| k == *t))?;
        let (mut from, to) = std::io::pipe().ok()?;
        offer.receive(kind.to_string(), to.as_fd());
        offer.backend().upgrade().and_then(|b| b.flush().ok())?;
        drop(to);
        // The other app may never answer, so the reading happens elsewhere.
        let (done, answer) = channel();
        std::thread::spawn(move || { let mut bytes = Vec::new(); let _ = from.by_ref().take(1 << 20).read_to_end(&mut bytes); let _ = done.send(bytes); });
        let bytes = answer.recv_timeout(Duration::from_secs(1)).inspect_err(|_| debug!("layer", "the clipboard did not answer")).ok()?;
        Some(String::from_utf8_lossy(&bytes).replace("\r\n", "\n"))
    }
}
/// The events of one frame. egui looks where the mouse is at the end of it, so a press must be the last thing in there:
/// after a slow frame the mouse may have left the button, or the whole box, already.
fn next_events(waiting: &mut Vec<Event>) -> Vec<Event> {
    let end = waiting.iter().position(|e| matches!(e, Event::PointerButton { .. })).map_or(waiting.len(), |i| i + 1);
    waiting.drain(..end).collect()
}
const TEXTS: [&str; 4] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT"];

fn egui_key(symbol: u32) -> Option<egui::Key> {
    use egui::Key::*;
    Some(match symbol {
        0xff0d | 0xff8d => Enter, 0xff09 | 0xfe20 => Tab, 0xff08 => Backspace, 0xff1b => Escape, 0xffff => Delete, 0xff63 => Insert, 0x20 => Space,
        0xff50 => Home, 0xff57 => End, 0xff55 => PageUp, 0xff56 => PageDown, 0xff51 => ArrowLeft, 0xff52 => ArrowUp, 0xff53 => ArrowRight, 0xff54 => ArrowDown,
        0x21..=0x7e => return egui::Key::from_name(&char::from(symbol as u8).to_ascii_uppercase().to_string()),
        _ => return None,
    })
}

// MARK: Events

impl Dispatch<WlRegistry, GlobalListContents> for Box {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(Box: WlCompositor);
delegate_noop!(Box: WlRegion);
delegate_noop!(Box: WlShmPool);
delegate_noop!(Box: ignore WlSurface);
delegate_noop!(Box: ignore WlShm);
delegate_noop!(Box: ignore WlSeat);
delegate_noop!(Box: ZwlrLayerShellV1);
delegate_noop!(Box: WpFractionalScaleManagerV1);
delegate_noop!(Box: WpViewporter);
delegate_noop!(Box: WpViewport);
delegate_noop!(Box: WpCursorShapeManagerV1);
delegate_noop!(Box: WpCursorShapeDeviceV1);
delegate_noop!(Box: ZwlrDataControlManagerV1);

impl Dispatch<ZwlrLayerSurfaceV1, ()> for Box {
    fn event(state: &mut Self, layer: &ZwlrLayerSurfaceV1, event: zwlr_layer_surface_v1::Event, _: &(), _: &Connection, handle: &QueueHandle<Self>) {
        let Some(s) = state.surface.as_mut().filter(|s| s.layer == *layer) else { return };
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                s.ready = true;
                let size = (if width > 0 { width as i32 } else { state.asked.0 }, if height > 0 { height as i32 } else { state.asked.1 });
                // The left edge moved beneath a mouse that lies still, and the compositor does not report that.
                state.mouse.x += (size.0 - state.size.0) as f32;
                state.size = size;
                state.dirty = true;
            }
            // Its screen was unplugged. It opens again on another one.
            zwlr_layer_surface_v1::Event::Closed => { state.close(); state.open(handle) }
            _ => {}
        }
    }
}
impl Dispatch<WlCallback, WlSurface> for Box {
    fn event(state: &mut Self, _: &WlCallback, event: wl_callback::Event, surface: &WlSurface, _: &Connection, _: &QueueHandle<Self>) {
        // A late answer for a surface that was hidden says nothing about the new one.
        if matches!(event, wl_callback::Event::Done { .. }) && state.surface.as_ref().is_some_and(|s| s.surface == *surface) { state.busy = false; state.drag() }
    }
}
impl Dispatch<WlBuffer, ()> for Box {
    fn event(_: &mut Self, buffer: &WlBuffer, event: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if matches!(event, wl_buffer::Event::Release) { buffer.destroy() }
    }
}
impl Dispatch<WpFractionalScaleV1, ()> for Box {
    fn event(state: &mut Self, _: &WpFractionalScaleV1, event: wp_fractional_scale_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event { state.scale = scale as f32 / 120.0; state.dirty = true }
    }
}
impl Dispatch<WlPointer, ()> for Box {
    fn event(state: &mut Self, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_pointer::{Axis, ButtonState, Event as Mouse};
        let place = |x: f64, y: f64| pos2(x as f32, y as f32);
        match event {
            Mouse::Enter { serial, surface_x, surface_y, .. } => {
                state.entered = serial;
                state.icon = egui::CursorIcon::None;
                state.set_cursor(egui::CursorIcon::Default);
                state.mouse = place(surface_x, surface_y);
                state.events.push(Event::PointerMoved(state.mouse));
            }
            Mouse::Motion { surface_x, surface_y, .. } => {
                state.mouse = place(surface_x, surface_y);
                if state.grab.is_some() { if !state.busy { state.drag() } } else { state.events.push(Event::PointerMoved(state.mouse)) }
            }
            Mouse::Leave { .. } => {
                state.events.push(Event::PointerGone);
            }
            Mouse::Button { button, state: WEnum::Value(pressed), .. } => {
                let button = match button { 0x110 => PointerButton::Primary, 0x111 => PointerButton::Secondary, 0x112 => PointerButton::Middle, _ => return };
                let pressed = pressed == ButtonState::Pressed;
                if button == PointerButton::Primary { state.press = pressed.then_some(state.mouse) }
                if !pressed {
                    state.drag();
                    state.grab = None;
                    // Not on the press: Hyprland would end it at once, and with it a drag or a text selection.
                    if !has_keyboard() { state.wish_keyboard(KeyboardInteractivity::Exclusive) }
                }
                state.events.push(Event::PointerButton { pos: state.mouse, button, pressed, modifiers: state.modifiers });
            }
            Mouse::Axis { axis: WEnum::Value(axis), value, .. } => {
                let delta = if axis == Axis::VerticalScroll { vec2(0.0, -value as f32) } else { vec2(-value as f32, 0.0) };
                state.events.push(Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: state.modifiers });
            }
            _ => {}
        }
    }
}
impl Dispatch<WlKeyboard, ()> for Box {
    fn event(state: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_keyboard::{Event as Keys, KeyState};
        match event {
            Keys::Keymap { fd, size, .. } => {
                let mut map = vec![0; size as usize];
                let read = std::fs::File::from(fd).read_exact_at(&mut map, 0);
                state.reader = read.ok().and_then(|_| keymap::Reader::new(&map));
                if state.reader.is_none() { debug!("layer", "the keymap could not be read") }
            }
            Keys::Enter { .. } => {
                HAS_KEYBOARD.store(true, Ordering::Relaxed);
                state.wish_keyboard(KeyboardInteractivity::OnDemand);
                state.events.push(Event::WindowFocused(true));
            }
            Keys::Leave { .. } => { state.lose_keyboard(); state.wish_keyboard(KeyboardInteractivity::None) }
            Keys::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                let Some(reader) = &mut state.reader else { return };
                reader.modifiers(mods_depressed, mods_latched, mods_locked, group);
                let ctrl = reader.is_held(c"Control");
                state.modifiers = egui::Modifiers { alt: reader.is_held(c"Mod1"), ctrl, shift: reader.is_held(c"Shift"), mac_cmd: false, command: ctrl };
                state.events.push(Event::ModifiersChanged(state.modifiers));
            }
            Keys::Key { key, state: WEnum::Value(KeyState::Pressed), .. } => state.key(key, false),
            Keys::Key { key, state: WEnum::Value(KeyState::Released), .. } => {
                if state.repeat.as_ref().is_some_and(|r| r.key == key) { state.repeat = None }
                let known = state.reader.as_ref().and_then(|r| egui_key(r.symbol(key)));
                if let Some(key) = known { state.events.push(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: state.modifiers }) }
            }
            Keys::RepeatInfo { rate, delay } => state.rate = (rate.max(0) as u32, delay.max(0) as u32),
            _ => {}
        }
    }
}
impl Dispatch<ZwlrDataControlDeviceV1, ()> for Box {
    fn event(state: &mut Self, _: &ZwlrDataControlDeviceV1, event: zwlr_data_control_device_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use zwlr_data_control_device_v1::Event as Change;
        match event {
            Change::DataOffer { id } => if let Some((old, _)) = state.offer.replace((id, Vec::new())) { old.destroy() },
            Change::Selection { id: None } => if let Some((old, _)) = state.offer.take() { old.destroy() },
            _ => {}
        }
    }
    event_created_child!(Box, ZwlrDataControlDeviceV1, [zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ())]);
}
impl Dispatch<ZwlrDataControlOfferV1, ()> for Box {
    fn event(state: &mut Self, offer: &ZwlrDataControlOfferV1, event: zwlr_data_control_offer_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let zwlr_data_control_offer_v1::Event::Offer { mime_type } = event else { return };
        if let Some((_, kinds)) = state.offer.as_mut().filter(|(o, _)| o == offer) { kinds.push(mime_type) }
    }
}
impl Dispatch<ZwlrDataControlSourceV1, ()> for Box {
    fn event(state: &mut Self, source: &ZwlrDataControlSourceV1, event: zwlr_data_control_source_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            zwlr_data_control_source_v1::Event::Send { fd, .. } => {
                let Some((_, text)) = &state.copied else { return };
                let text = text.clone();
                // A slow reader must not stop the box.
                std::thread::spawn(move || std::fs::File::from(fd).write_all(text.as_bytes()));
            }
            // Someone else copied something.
            zwlr_data_control_source_v1::Event::Cancelled => {
                if state.copied.as_ref().is_some_and(|(s, _)| s == source) { state.copied = None }
                source.destroy();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn follows_the_cursor_and_stays_on_the_screen() {
        let grab = Grab { cursor: (1100, 30), right: 12, top: 12, screen: (1440, 900) };
        assert_eq!(grab.margins((800, 230), (340, 176)), (312, 212));
        assert_eq!((grab.margins((0, 0), (340, 176)), grab.margins((1439, 899), (340, 176))), ((1100, 0), (0, 724)));
        // Higher than the screen: the top stays visible.
        assert_eq!(grab.margins((1100, 500), (340, 1000)).1, 0);
    }
    #[test] fn a_press_ends_its_frame() {
        let button = |pressed| Event::PointerButton { pos: pos2(90.0, 26.0), button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut waiting = vec![Event::PointerMoved(pos2(90.0, 26.0)), button(true), Event::PointerMoved(pos2(70.0, -4.0)), button(false), Event::PointerGone];
        assert_eq!([(); 4].map(|_| next_events(&mut waiting).len()), [2, 2, 1, 0]);
    }
    #[test] fn knows_the_keys_the_box_uses() {
        for (symbol, key) in [(0xff0d, egui::Key::Enter), (0xff09, egui::Key::Tab), (0xff52, egui::Key::ArrowUp), ('a' as u32, egui::Key::A), ('V' as u32, egui::Key::V), ('7' as u32, egui::Key::Num7)] {
            assert_eq!(egui_key(symbol), Some(key));
        }
        // Letters outside of ASCII only type. Modifiers do nothing by themselves.
        assert_eq!((egui_key(0x1ba), egui_key(0xffe1)), (None, None));
    }
}
