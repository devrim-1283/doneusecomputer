//! The chat box: top right, above every window. It looks and works like the one on the Mac.
use crate::base::*;
use crate::commands::{self, Reading, SlashCommand};
use crate::hub::{Ask, BoxSize, Hub, Item, Order, Prompt, Role};
use crate::notes::Notes;
use crate::platform::os;
use crate::policy::PolicyStore;
use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Frame, Key, Layout, Margin, Modifiers, RichText, Sense, Stroke, Ui, Vec2, ViewportCommand, text::{LayoutJob, TextFormat}};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WORKING: Color32 = Color32::from_rgb(41, 120, 255);
const WAITING: Color32 = Color32::from_rgb(242, 148, 20);
const STOP: Color32 = Color32::from_rgb(204, 41, 41);
/// Blue that stays readable as text on the dark box.
const COMMAND: Color32 = Color32::from_rgb(115, 173, 255);
const TEXT: Color32 = Color32::from_rgb(236, 238, 240);
const QUIET: Color32 = Color32::from_rgb(165, 170, 175);
const PANEL: Color32 = Color32::from_rgb(38, 41, 44);
const RAISED: Color32 = Color32::from_rgb(52, 56, 60);
const WIDTH: f32 = 340.0;
const SMALL_WIDTH: f32 = 250.0;
const MARGIN: f32 = 12.0;
/// Five lines, as on the Mac. A longer prompt scrolls inside the field, so the box never grows off the screen.
const FIELD_HEIGHT: f32 = 88.0;
const MODELS: [&str; 3] = ["opus", "sonnet", "haiku"];

/// eframe knows no layer surfaces, so on Wayland the box brings its own window.
#[cfg(all(target_os = "linux", feature = "wayland"))]
pub fn run(hub: Arc<Hub>, store: Arc<Mutex<PolicyStore>>) -> Res<()> {
    let ctx = egui::Context::default();
    let mut chat = ChatBox::new(&ctx, hub, store);
    os::run_box(&ctx, |ui| chat.draw(ui))
}
#[cfg(not(all(target_os = "linux", feature = "wayland")))]
pub fn run(hub: Arc<Hub>, store: Arc<Mutex<PolicyStore>>) -> Res<()> {
    let window = egui::ViewportBuilder::default().with_title("UseComputer").with_app_id("usecomputer").with_decorations(false).with_transparent(!cfg!(windows))
        .with_always_on_top().with_taskbar(false).with_resizable(false).with_active(false).with_inner_size([WIDTH, 160.0]);
    let options = eframe::NativeOptions { viewport: window, ..Default::default() };
    eframe::run_native("UseComputer", options, Box::new(|context| Ok(Box::new(ChatBox::new(&context.egui_ctx, hub, store))))).map_err(|e| e.to_string())
}

/// A hidden window gets no more frames, so it is hidden and shown from here and not from the frame itself.
fn sync_visibility(hidden: bool) {
    static HIDDEN: Mutex<bool> = Mutex::new(false);
    let mut now = lock(&HIDDEN);
    if *now != hidden { *now = hidden; os::show_box(!hidden) }
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.selection.bg_fill = WORKING.gamma_multiply(0.6);
        for (look, fill) in [(&mut style.visuals.widgets.inactive, 68), (&mut style.visuals.widgets.hovered, 84), (&mut style.visuals.widgets.active, 98)] {
            look.weak_bg_fill = Color32::from_rgb(fill, fill + 4, fill + 9);
            look.bg_fill = look.weak_bg_fill;
            look.corner_radius = CornerRadius::same(7);
        }
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_white_alpha(45));
        style.spacing.button_padding = Vec2::new(9.0, 3.0);
        style.spacing.item_spacing = Vec2::new(8.0, 9.0);
        style.interaction.selectable_labels = true;
        for (_, font) in style.text_styles.iter_mut() { font.size = 13.5 }
    });
}

/// Which ring the mouse is on. Its card lies over the box and goes when the mouse leaves both.
#[derive(Clone, Copy, PartialEq)]
enum Card { Context, Limits }
struct Peek { card: Card, ring: egui::Rect, seen: Instant }

struct ChatBox {
    hub: Arc<Hub>, store: Arc<Mutex<PolicyStore>>,
    draft: String, selected: usize, settings: bool, peek: Option<Peek>, focus: bool,
    size: Vec2,
    /// The top right corner. The box grows from there to the left and downwards.
    corner: Option<egui::Pos2>,
    /// When the size or place last changed, and whether the first place was confirmed.
    changed: Option<Instant>, placed: bool,
}

/// What one frame shows, copied so the lock is not held while drawing.
struct Shown { items: Vec<Item>, prompts: Vec<Prompt>, commands: Vec<SlashCommand>, small: bool, working: bool, status: String, color: Color32 }

impl eframe::App for ChatBox {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] { if cfg!(windows) { PANEL.to_normalized_gamma_f32() } else { [0.0; 4] } }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) { self.draw(ui) }
}

impl ChatBox {
    fn new(ctx: &egui::Context, hub: Arc<Hub>, store: Arc<Mutex<PolicyStore>>) -> ChatBox {
        let (waker, painter) = (hub.clone(), ctx.clone());
        let _ = hub.repaint.set(Box::new(move || {
            let size = waker.state().size();
            sync_visibility(size == BoxSize::Hidden);
            painter.request_repaint();
        }));
        style(ctx);
        ChatBox { hub, store, draft: String::new(), selected: 0, settings: false, peek: None, size: Vec2::ZERO, corner: None, changed: None, placed: false, focus: false }
    }
    fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // A last frame can come after hiding. It must not change the size of a window that is already away.
        if self.hub.state().size() == BoxSize::Hidden { return }
        if [3, 30].contains(&ctx.cumulative_frame_nr()) { os::keep_above() }
        let shown = self.shown();
        let width = if shown.small { SMALL_WIDTH } else { WIDTH };
        let frame = Frame::new().fill(PANEL).corner_radius(if cfg!(windows) { 8 } else { 20 }).stroke(Stroke::new(1.0, Color32::from_white_alpha(30))).inner_margin(Margin::same(14));
        let area = egui::Area::new(egui::Id::unique("box")).fixed_pos([0.0, 0.0]).show(&ctx, |ui| {
            frame.show(ui, |ui| { ui.set_width(width - 30.0); self.header(ui, &shown); if !shown.small { self.content(ui, &shown) } })
        });
        // Only where nothing else takes the press. The area itself always does, so egui counts as using the mouse in any case.
        if ui.input(|i| i.pointer.primary_pressed()) && area.response.is_pointer_button_down_on() { ctx.send_viewport_cmd(ViewportCommand::StartDrag) }
        let card = self.peek_card(&ctx, width);
        self.place(&ctx, Vec2::new(width, area.response.rect.height().max(card).ceil()));
        // Clocks and the 150-second window of an outside session move without any event.
        ctx.request_repaint_after(Duration::from_secs(2));
    }
}

impl ChatBox {
    fn shown(&self) -> Shown {
        let s = self.hub.state();
        let (status, color) = if s.needs_user() { ("Seni bekliyor".into(), WAITING) }
            else if s.stopped { ("Durduruldu".into(), QUIET) }
            else if let Some(status) = &s.status { (status.clone(), if s.is_working() { WORKING } else { QUIET }) }
            else if !s.agent_running && !s.background.is_empty() { ("Arka planda".into(), WORKING) }
            else if s.is_working() { ("Düşünüyor".into(), WORKING) } else { ("Hazır".into(), QUIET) };
        Shown { items: s.items.clone(), prompts: s.prompts.clone(), commands: s.commands.clone(), small: s.size() != BoxSize::Open, working: s.is_working(), status, color }
    }

    /// Keeps the top right corner where the user put it. For a moment after a change the system still reports the old
    /// place, so only later reports count as a move by the user.
    fn place(&mut self, ctx: &egui::Context, wanted: Vec2) {
        let (outer, monitor) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().monitor_size));
        let Some(corner) = self.corner.or_else(|| monitor.map(|m| egui::pos2(m.x - MARGIN, MARGIN + 24.0))) else { return };
        self.corner = Some(corner);
        let settled = self.changed.is_none_or(|c| c.elapsed() > Duration::from_millis(800));
        if let Some(outer) = outer.filter(|_| settled && self.size.x > 0.0) {
            let moved = (outer.right_top() - corner).length() > 3.0;
            // Some window managers choose the first place themselves. Then it is asked for once more.
            if moved && !self.placed { self.size = Vec2::ZERO } else if moved { self.corner = Some(outer.right_top()) }
            self.placed = true;
        }
        if (wanted - self.size).length() < 1.0 { return }
        let corner = self.corner.unwrap_or(corner);
        self.size = wanted;
        self.changed = Some(Instant::now());
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(wanted));
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(corner.x - wanted.x, corner.y)));
    }

    // MARK: Header

    fn header(&mut self, ui: &mut Ui, shown: &Shown) {
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.5, shown.color);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if icon(ui, if shown.small { Icon::Down } else { Icon::Up }, if shown.small { "Sohbeti aç" } else { "Sohbeti küçült" }) {
                    self.hub.with(|s| s.set_box(if shown.small { BoxSize::Open } else { BoxSize::Small }));
                }
                if icon(ui, Icon::Settings, "Ayarlar") { self.settings = !self.settings; self.hub.with(|s| s.set_box(BoxSize::Open)) }
                if icon(ui, Icon::Hide, "Sohbeti gizle. UseComputer'ı yeniden açınca geri gelir.") { self.settings = false; self.hub.with(|s| s.set_box(BoxSize::Hidden)) }
                let context = self.hub.state().context;
                if let Some(using) = context { let place = ring(ui, using.share(), using.share() >= 0.8, &format!("Sohbet hafızası: {}", using.text())); self.look(Card::Context, place) }
                if shown.working { self.stop_button(ui, shown.small) }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(RichText::new(&shown.status).strong()).truncate().selectable(false)));
            });
        });
    }
    fn stop_button(&self, ui: &mut Ui, small: bool) {
        let label = RichText::new(if small { "■" } else { "Durdur" }).color(Color32::WHITE).strong();
        if ui.add(egui::Button::new(label).fill(STOP).corner_radius(12)).on_hover_text("Durdur. Esc de durdurur.").clicked() { self.hub.stop() }
    }

    // MARK: Cards of the rings

    fn look(&mut self, card: Card, ring: Option<egui::Rect>) {
        let Some(ring) = ring else { return };
        if card == Card::Limits && self.peek.as_ref().is_none_or(|p| p.card != card) { self.hub.order(Order::Limits) }
        self.peek = Some(Peek { card, ring, seen: Instant::now() });
    }
    /// Below the ring in the header, above the ring next to the text field. The window grows only if a card does not fit.
    /// Returns where the card ends.
    fn peek_card(&mut self, ctx: &egui::Context, width: f32) -> f32 {
        let Some((card, ring, seen)) = self.peek.as_ref().map(|p| (p.card, p.ring, p.seen)) else { return 0.0 };
        // A short wait, so the mouse can cross from the ring to the card.
        if seen.elapsed() > Duration::from_millis(250) { self.peek = None; return 0.0 }
        let id = egui::Id::unique(("card", card as u8));
        let height = ctx.memory(|m| m.area_rect(id)).map_or(120.0, |r| r.height());
        let top = if card == Card::Context { ring.bottom() + 6.0 } else { (ring.top() - 8.0 - height).max(6.0) };
        let area = egui::Area::new(id).order(egui::Order::Foreground).fixed_pos([14.0, top]).show(ctx, |ui| {
            self::card(RAISED, Color32::from_white_alpha(40)).show(ui, |ui| {
                ui.set_width(width - 54.0);
                if card == Card::Context { self.context(ui) } else { self.limits(ui) }
            });
        });
        let inside = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| area.response.rect.contains(p));
        if let Some(peek) = self.peek.as_mut().filter(|_| inside) { peek.seen = Instant::now() }
        ctx.request_repaint_after(Duration::from_millis(100));
        area.response.rect.bottom() + 6.0
    }

    // MARK: Content

    fn content(&mut self, ui: &mut Ui, shown: &Shown) {
        if self.settings { card(RAISED, Color32::TRANSPARENT).show(ui, |ui| { ui.set_width(ui.available_width()); self.settings_card(ui) }); }
        if !shown.items.is_empty() { messages(ui, &shown.items) } else if !shown.working { self.examples(ui) }
        for prompt in shown.prompts.iter().filter(|p| !p.options.is_empty()) { self.prompt(ui, prompt) }
        let offered = commands::suggestions(&self.draft, &shown.commands);
        if !offered.is_empty() { self.suggestions(ui, &offered) }
        self.input(ui, shown, &offered);
    }

    fn examples(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Ne yapayım?").size(20.0).strong());
        for text in ["Hesap makinesini aç, 48 çarpı 12'yi hesapla", "İndirilenler klasöründeki PDF'leri bir klasöre topla"] {
            if ui.add(egui::Label::new(RichText::new(text).color(QUIET)).sense(Sense::click())).clicked() { self.draft = text.into(); self.focus = true }
        }
    }

    fn prompt(&self, ui: &mut Ui, prompt: &Prompt) {
        card(WAITING.gamma_multiply(0.18), WAITING.gamma_multiply(0.7)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if prompt.kind == Ask::Approval { ui.label(RichText::new(&prompt.title).strong()); }
            if !prompt.detail.is_empty() {
                egui::ScrollArea::vertical().id_salt(prompt.id).max_height(110.0).show(ui, |ui| ui.label(RichText::new(&prompt.detail).color(QUIET)));
            }
            ui.horizontal_wrapped(|ui| for option in &prompt.options { if ui.button(option).clicked() { self.hub.choose(prompt, option) } });
        });
    }

    fn suggestions(&mut self, ui: &mut Ui, offered: &[SlashCommand]) {
        self.selected = self.selected.min(offered.len() - 1);
        card(RAISED, Color32::TRANSPARENT).inner_margin(Margin::same(4)).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("commands").max_height(180.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (index, command) in offered.iter().enumerate() {
                    let fill = if index == self.selected { COMMAND.gamma_multiply(0.25) } else { Color32::TRANSPARENT };
                    let row = Frame::new().fill(fill).corner_radius(8).inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let title = format!("/{}", command.name);
                        ui.add(egui::Label::new(colored(&format!("{title} {}", command.hint), 13.5)).truncate().selectable(false));
                        ui.add(egui::Label::new(RichText::new(first(&command.about, 120)).color(QUIET).size(12.0)).truncate().selectable(false));
                    }).response.interact(Sense::click());
                    if index == self.selected && ui.input(|i| i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowUp)) { row.scroll_to_me(None) }
                    if row.clicked() { self.complete(command) }
                }
            });
        });
    }
    fn complete(&mut self, command: &SlashCommand) { self.draft = format!("/{} ", command.name); self.selected = 0; self.focus = true }

    // MARK: Input

    fn input(&mut self, ui: &mut Ui, shown: &Shown, offered: &[SlashCommand]) {
        let id = egui::Id::unique("input");
        let focused = ui.memory(|m| m.has_focus(id));
        let enter = focused && self.keys(ui, shown, offered);
        let asked = shown.prompts.iter().any(|p| p.kind == Ask::Question);
        let limits = self.hub.state().limits.clone();
        let border = if asked { WAITING } else if focused { WORKING } else { Color32::from_white_alpha(38) };
        ui.horizontal(|ui| {
            let width = ui.available_width() - if limits.is_some() { 32.0 } else { 0.0 };
            card(Color32::from_rgb(28, 31, 33), border).corner_radius(16).inner_margin(Margin { left: 12, right: 4, top: 4, bottom: 4 }).show(ui, |ui| self.field(ui, shown, id, asked, enter, width - 18.0));
            if let Some(limits) = limits {
                let share = limits.five_hours.now();
                let warns = share.max(limits.week.map_or(0.0, |w| w.now())) >= 0.9;
                let place = ring(ui, share, warns, "Claude limiti, 5 saat ve haftalık");
                self.look(Card::Limits, place);
            }
        });
    }
    fn field(&mut self, ui: &mut Ui, shown: &Shown, id: egui::Id, asked: bool, enter: bool, width: f32) {
        ui.set_width(width);
        let is_command = matches!(commands::read(&self.draft, &shown.commands), Reading::Command(..));
        let mut paint = |ui: &Ui, text: &dyn egui::TextBuffer, wrap: f32| {
            let mut job = if is_command { colored(text.as_str(), 13.5) } else { LayoutJob::simple(text.as_str().into(), FontId::proportional(13.5), TEXT, wrap) };
            job.wrap.max_width = wrap;
            ui.fonts_mut(|f| f.layout_job(job))
        };
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::multiline(&mut self.draft).id(id).hint_text(if asked { "Cevabını yaz" } else { "Bir şey iste" }).frame(Frame::NONE).margin(Margin::symmetric(0, 4)).desired_rows(1).desired_width(width - 34.0)
                .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter)).lock_focus(true).layouter(&mut paint);
            // Vertical, because a scroll area in a row takes its full height even when it is empty.
            let response = ui.vertical(|ui| egui::ScrollArea::vertical().id_salt("field").max_width(width - 34.0).max_height(FIELD_HEIGHT).min_scrolled_height(FIELD_HEIGHT)
                .show(ui, |ui| ui.add(edit)).inner).inner;
            if self.focus { self.focus = false; response.request_focus(); caret_to_end(ui.ctx(), id, self.draft.chars().count()) }
            if response.changed() { self.edited() }
            let ready = !self.draft.trim().is_empty();
            if send_button(ui, ready) || enter { self.send() }
        });
    }
    /// Arrows and Tab belong to the list while it is open. Returns true when Return should send.
    fn keys(&mut self, ui: &mut Ui, shown: &Shown, offered: &[SlashCommand]) -> bool {
        let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if !offered.is_empty() {
            if pressed(Key::ArrowDown) { self.selected = (self.selected + 1).min(offered.len() - 1) }
            if pressed(Key::ArrowUp) { self.selected = self.selected.saturating_sub(1) }
        }
        let tab = pressed(Key::Tab);
        let enter = pressed(Key::Enter);
        // Return finishes a half-written command first, so nothing runs that the user has not seen in full.
        let whole = matches!(commands::read(&self.draft, &shown.commands), Reading::Command(..));
        let finishes = tab || (enter && self.draft.starts_with('/') && (self.selected > 0 || !whole));
        match offered.get(self.selected).filter(|_| finishes) {
            Some(command) => { let command = command.clone(); self.complete(&command); false }
            None => enter,
        }
    }
    fn edited(&mut self) {
        self.selected = 0;
        if self.draft == "/" { self.hub.order(Order::Commands) }
        let writing = (!self.draft.trim().is_empty()).then(Instant::now);
        self.hub.state().draft = writing;
    }
    fn send(&mut self) {
        let text = std::mem::take(&mut self.draft);
        self.hub.state().draft = None;
        self.selected = 0;
        self.focus = true;
        self.hub.user_sent(&text);
    }

    // MARK: What the cards show

    fn context(&mut self, ui: &mut Ui) {
        let Some(using) = self.hub.state().context else { self.peek = None; return };
        let full = using.share() >= 0.8;
        ui.horizontal(|ui| { ui.label(RichText::new("Sohbet hafızası").strong()); ui.label(RichText::new(using.text()).color(QUIET)) });
        bar(ui, using.share(), full);
        ui.label(RichText::new(if full { "Dolmak üzere. Yeni iş için yeni sohbet aç." } else { "En çok ekran görüntüleri yer tutar." }).color(QUIET));
        if ui.button("Yeni sohbet").clicked() { self.peek = None; self.hub.new_chat() }
    }
    fn limits(&self, ui: &mut Ui) {
        let Some(limits) = self.hub.state().limits.clone() else { return };
        for (name, window) in [("5 saatlik limit", Some(limits.five_hours)), ("Haftalık limit", limits.week)] {
            let Some(window) = window else { continue };
            ui.horizontal(|ui| { ui.label(RichText::new(name).strong()); ui.label(RichText::new(format!("%{} kullanıldı", (window.now() * 100.0) as u32)).color(QUIET)) });
            bar(ui, window.now(), window.now() >= 0.9);
            if let Some(left) = window.resets_in() { ui.label(RichText::new(format!("Sıfırlanmaya {left} var")).color(QUIET)); }
        }
    }
    fn settings_card(&mut self, ui: &mut Ui) {
        let policy = { let mut store = lock(&self.store); store.reload(); store.policy.clone() };
        let mut free = policy.asks_nothing();
        if ui.checkbox(&mut free, "Sormadan çalış").on_hover_text("Tüm uygulamalara ve komutlara izin verir").changed() { let result = lock(&self.store).set_asks_nothing(free); self.report(result) }
        let mut full = policy.full_access;
        if ui.checkbox(&mut full, "Her şeye eriş").on_hover_text("Kutudaki Claude MCP'leri, skill'leri ve dosyaları da kullanır. Yeni sohbette başlar.").changed() { let result = lock(&self.store).set_full_access(full); self.report(result) }
        ui.horizontal(|ui| {
            ui.label("Model");
            for model in MODELS {
                if ui.selectable_label(policy.agent_model == model, model).clicked() {
                    let result = lock(&self.store).set_model(model);
                    self.hub.post(Role::Note, "Model yeni sohbette değişir.");
                    self.report(result)
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Yeni sohbet").clicked() { self.settings = false; self.hub.new_chat() }
            if ui.button("Notlar").clicked() { let _ = Notes::new(&policy); self.report(open_folder(&policy.notes_folder.as_deref().map(expand).unwrap_or_else(|| state_dir().join("notes")))) }
            if ui.button("Kurallar ve kayıtlar").clicked() { self.report(open_folder(&state_dir())) }
            if ui.button("Gizle").on_hover_text("UseComputer'ı yeniden açınca geri gelir").clicked() { self.settings = false; self.hub.with(|s| s.set_box(BoxSize::Hidden)) }
            if ui.button("Çık").clicked() { ui.ctx().send_viewport_cmd(ViewportCommand::Close) }
        });
        ui.label(RichText::new(format!("Sürüm {VERSION}")).color(QUIET).size(12.0));
    }
    fn report(&self, result: Res<()>) { if let Err(problem) = result { self.hub.post(Role::Note, &format!("Olmadı: {problem}")) } }
}

fn open_folder(folder: &std::path::Path) -> Res<()> {
    let program = if cfg!(windows) { "explorer.exe" } else { "xdg-open" };
    std::process::Command::new(program).arg(folder).spawn().map(|_| ()).map_err(|e| e.to_string())
}

// MARK: Parts

fn card(fill: Color32, border: Color32) -> Frame { Frame::new().fill(fill).stroke(Stroke::new(1.0, border)).corner_radius(14).inner_margin(Margin::same(12)) }

fn messages(ui: &mut Ui, items: &[Item]) {
    egui::ScrollArea::vertical().id_salt("messages").max_height(280.0).stick_to_bottom(true).show(ui, |ui| {
        ui.set_width(ui.available_width());
        for item in items { ui.push_id(item.id, |ui| message(ui, item)); }
    });
}
fn message(ui: &mut Ui, item: &Item) {
    match item.role {
        Role::User => bubble(ui, WORKING, CornerRadius { nw: 14, ne: 14, sw: 14, se: 4 }, LayoutJob::simple(item.text.clone(), FontId::proportional(13.5), Color32::WHITE, 250.0)),
        Role::Command => bubble(ui, COMMAND.gamma_multiply(0.2), CornerRadius::same(14), colored(&item.text, 13.5)),
        Role::Agent => { ui.label(&item.text); }
        Role::Activity => { ui.label(RichText::new(&item.text).color(COMMAND).size(12.5)); }
        Role::Note => { ui.label(RichText::new(&item.text).color(QUIET).size(12.5)); }
    }
}
fn bubble(ui: &mut Ui, fill: Color32, corners: CornerRadius, mut job: LayoutJob) {
    job.wrap.max_width = 236.0;
    // Laid out here, because a label in a right-to-left row does not wrap by itself.
    let text = ui.fonts_mut(|fonts| fonts.layout_job(job));
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| Frame::new().fill(fill).corner_radius(corners).inner_margin(Margin::symmetric(11, 7)).show(ui, |ui| ui.label(text)));
}

/// "/name" in blue, the rest as it is.
fn colored(text: &str, size: f32) -> LayoutJob {
    let length = 1 + commands::token(text).map_or(0, str::len);
    let (name, rest) = text.split_at(length.min(text.len()));
    let format = |color| TextFormat { font_id: FontId::proportional(size), color, ..TextFormat::default() };
    let mut job = LayoutJob::default();
    job.append(name, 0.0, format(COMMAND));
    job.append(rest, 0.0, format(TEXT));
    job
}

fn caret_to_end(ctx: &egui::Context, id: egui::Id, length: usize) {
    let Some(mut state) = egui::TextEdit::load_state(ctx, id) else { return };
    let end = egui::text::CCursor::new(length);
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
    state.store(ctx, id);
}

/// Drawn by hand, because the built-in fonts have no such signs.
enum Icon { Up, Down, Settings, Hide }
fn icon(ui: &mut Ui, icon: Icon, label: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let (center, pen) = (rect.center(), Stroke::new(1.8, if response.hovered() { Color32::WHITE } else { TEXT }));
    let chevron = |way: f32| [(-4.5, 2.5 * way), (0.0, -2.5 * way), (4.5, 2.5 * way)].map(|(x, y)| center + Vec2::new(x, y)).to_vec();
    match icon {
        Icon::Up => { ui.painter().line(chevron(1.0), pen); }
        Icon::Down => { ui.painter().line(chevron(-1.0), pen); }
        Icon::Hide => {
            let lid = |way: f32| (0..=8).map(|i| { let part = i as f32 / 4.0 - 1.0; center + Vec2::new(part * 7.0, way * 4.2 * (1.0 - part * part)) }).collect::<Vec<_>>();
            for way in [-1.0, 1.0] { ui.painter().line(lid(way), Stroke::new(1.5, pen.color)); }
            ui.painter().circle_filled(center, 1.8, pen.color);
            ui.painter().line_segment([center + Vec2::new(-6.0, 6.0), center + Vec2::new(6.0, -6.0)], pen);
        }
        Icon::Settings => {
            ui.painter().circle_stroke(center, 4.2, pen);
            for tooth in 0..8 { let way = Vec2::angled(tooth as f32 * std::f32::consts::FRAC_PI_4); ui.painter().line_segment([center + way * 4.8, center + way * 7.0], pen); }
        }
    }
    response.on_hover_text(label).clicked()
}
fn send_button(ui: &mut Ui, ready: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(21.0), if ready { Sense::click() } else { Sense::hover() });
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ready, "Gönder"));
    let (center, pen) = (rect.center(), Stroke::new(1.7, Color32::WHITE));
    ui.painter().circle_filled(center, 10.5, if ready { WORKING } else { RAISED });
    ui.painter().line_segment([center + Vec2::new(0.0, 4.2), center - Vec2::new(0.0, 4.2)], pen);
    ui.painter().line([(-3.4, -0.8), (0.0, -4.2), (3.4, -0.8)].map(|(x, y)| center + Vec2::new(x, y)).to_vec(), pen);
    response.clicked()
}
/// Returns its place while the mouse is on it.
fn ring(ui: &mut Ui, share: f32, warns: bool, label: &str) -> Option<egui::Rect> {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let color = if warns { WAITING } else { TEXT };
    let point = |part: f32| { let angle = part * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2; rect.center() + 8.0 * Vec2::angled(angle) };
    ui.painter().circle_stroke(rect.center(), 8.0, Stroke::new(2.5, Color32::from_white_alpha(40)));
    let steps = (share.clamp(0.03, 1.0) * 40.0).ceil() as usize;
    ui.painter().line((0..=steps).map(|i| point(share.clamp(0.03, 1.0) * i as f32 / steps as f32)).collect(), Stroke::new(2.5, color));
    (response.contains_pointer() || response.clicked()).then_some(rect)
}
fn bar(ui: &mut Ui, share: f32, warns: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
    ui.painter().rect_filled(rect, 3.0, Color32::from_white_alpha(35));
    let part = egui::Rect::from_min_size(rect.min, Vec2::new((rect.width() * share).max(5.0), 5.0));
    ui.painter().rect_filled(part, 3.0, if warns { WAITING } else { TEXT });
}
