//! Shared state between the chat box, the MCP sessions and the built-in agent.
use crate::base::*;
use crate::commands::{self, HookCount, Kind, Reading, SlashCommand};
use crate::meter::{ContextUse, Limits};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

pub mod choice {
    pub const ONCE: &str = "Bir kez";
    pub const SESSION: &str = "Bu oturumda";
    pub const ALWAYS: &str = "Her zaman";
    pub const DENY: &str = "Reddet";
}
/// An outside session (Claude Code, for example) counts as active this long after its last call.
const EXTERNAL_WINDOW: Duration = Duration::from_secs(150);

/// `Command` is a "/name" the user sent; `Activity` is a skill or hook at work. Both are blue.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role { User, Command, Agent, Activity, Note }
#[derive(Clone)]
pub struct Item { pub id: u64, pub role: Role, pub text: String }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ask { Question, Approval, Message }
#[derive(Clone)]
pub struct Prompt { pub id: u64, pub kind: Ask, pub title: String, pub detail: String, pub options: Vec<String> }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BoxSize { Open, Small, Hidden }

/// What the built-in agent is asked to do. It works through these in order.
#[derive(Debug, PartialEq)]
pub enum Order { Send(String), Command(SlashCommand, String), Stop, NewChat, Limits, Commands }

#[derive(Default)]
pub struct State {
    pub items: Vec<Item>,
    pub prompts: Vec<Prompt>,
    pub status: Option<String>,
    pub stopped: bool,
    pub agent_running: bool,
    pub small: Option<BoxSize>,
    user_box: Option<BoxSize>,
    pub context: Option<ContextUse>,
    pub limits: Option<Limits>,
    pub commands: Vec<SlashCommand>,
    /// Work a skill left running after its turn.
    pub background: HashSet<String>,
    pub hooks: HookCount,
    hook_row: Option<u64>,
    /// Where the agent last clicked, for the marker.
    pub inbox: Vec<String>,
    answers: HashMap<u64, Option<String>>,
    last_external: Option<Instant>,
    external_done: bool,
    calls: HashMap<u64, Cancel>,
    counter: u64,
    /// The user's unsent text in the box, and when it changed.
    pub draft: Option<Instant>,
}

impl State {
    pub fn next(&mut self) -> u64 { self.counter += 1; self.counter }
    pub fn size(&self) -> BoxSize { self.small.unwrap_or(BoxSize::Open) }
    pub fn needs_user(&self) -> bool { self.prompts.iter().any(|p| p.kind != Ask::Message) }
    pub fn external_active(&self) -> bool {
        let Some(last) = self.last_external else { return false };
        !self.external_done && (!self.prompts.is_empty() || last.elapsed() < EXTERNAL_WINDOW)
    }
    pub fn is_working(&self) -> bool { !self.stopped && (self.agent_running || !self.background.is_empty() || self.external_active()) }

    pub fn set_box(&mut self, size: BoxSize) { self.user_box = None; self.small = Some(size) }
    /// Claude may move the box away while it works. It comes back when the work ends or Claude needs the user.
    pub fn agent_set_box(&mut self, size: BoxSize) { self.user_box = self.user_box.or(Some(self.size())); self.small = Some(size) }
    pub fn restore_box(&mut self) { if let Some(before) = self.user_box { self.set_box(before) } }

    pub fn post(&mut self, role: Role, text: &str) {
        let text = text.trim();
        if text.is_empty() { return }
        let id = self.next();
        self.items.push(Item { id, role, text: text.into() });
        if self.items.len() > 300 { self.items.remove(0); }
    }
    /// One line per turn, however many hooks there are.
    pub fn show_hooks(&mut self) {
        let text = self.hooks.text();
        let row = self.hook_row;
        if let Some(item) = self.items.iter_mut().find(|i| Some(i.id) == row) { item.text = text; return }
        self.post(Role::Activity, &text);
        self.hook_row = self.items.last().map(|i| i.id);
    }
    pub fn new_turn(&mut self) { self.hooks = HookCount::default(); self.hook_row = None }

    /// The end of the chat, for a session that takes over.
    pub fn transcript(&self) -> String {
        let recent = &self.items[self.items.len().saturating_sub(12)..];
        let lines: Vec<String> = recent.iter().filter(|i| matches!(i.role, Role::User | Role::Agent))
            .map(|i| format!("{}: {}", if i.role == Role::User { "User" } else { "Claude" }, i.text)).collect();
        let all = lines.join("\n");
        all.chars().skip(all.chars().count().saturating_sub(3000)).collect()
    }
}

pub struct Hub {
    state: Mutex<State>,
    changed: Condvar,
    orders: Mutex<Sender<Order>>,
    /// Wakes the window. Set once the window exists.
    pub repaint: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl Hub {
    pub fn new(orders: Sender<Order>) -> Self {
        let state = State { commands: commands::local(), ..State::default() };
        Hub { state: Mutex::new(state), changed: Condvar::new(), orders: Mutex::new(orders), repaint: OnceLock::new() }
    }
    pub fn state(&self) -> MutexGuard<'_, State> { lock(&self.state) }
    /// Changes the state, then wakes everyone who waits for it.
    pub fn with<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let result = change(&mut self.state());
        self.changed.notify_all();
        if let Some(repaint) = self.repaint.get() { repaint() }
        result
    }
    pub fn order(&self, order: Order) { let _ = lock(&self.orders).send(order); }
    pub fn post(&self, role: Role, text: &str) { self.with(|s| s.post(role, text)) }
    pub fn set_status(&self, text: Option<String>) { self.with(|s| s.status = text) }

    // MARK: Messages from the user

    pub fn user_sent(&self, raw: &str) {
        let text = raw.trim();
        if text.is_empty() { return }
        let reading = commands::read(text, &self.state().commands);
        match reading {
            Reading::Text => self.deliver(text),
            Reading::Unknown(name) => self.post(Role::Note, &format!("/{name} diye bir komut yok. Listeyi görmek için / yaz.")),
            Reading::Command(command, arguments) => self.run(command, &arguments),
        }
    }
    fn run(&self, command: SlashCommand, arguments: &str) {
        if command.kind == Kind::NewChat { return self.new_chat() }
        if self.state().agent_running { return self.post(Role::Note, "Önceki iş sürüyor. Bitince ya da durdurunca yeniden dene.") }
        self.with(|s| s.stopped = false);
        let line = format!("/{} {arguments}", command.name).trim_end().to_string();
        self.order(Order::Command(command, line));
    }
    fn deliver(&self, text: &str) {
        let to_agent = self.with(|s| {
            s.post(Role::User, text);
            s.stopped = false;
            if let Some(waiting) = s.prompts.iter().find(|p| p.kind != Ask::Approval).map(|p| p.id) {
                resolve(s, waiting, Some(text.into()));
                return false;
            }
            if s.agent_running || !s.external_active() { s.agent_running = true; return true }
            s.inbox.push(text.into());
            false
        });
        if to_agent { self.order(Order::Send(text.into())) }
    }
    pub fn new_chat(&self) {
        self.stop();
        self.with(|s| { s.items.clear(); s.inbox.clear(); s.stopped = false });
        self.order(Order::NewChat);
    }

    /// An outside session may have ended without reading a message. Then the built-in agent takes it.
    pub fn hand_over_unread(&self) {
        let waiting = self.with(|s| if s.inbox.is_empty() || s.external_active() { Vec::new() } else { std::mem::take(&mut s.inbox) });
        for text in waiting { self.order(Order::Send(text)) }
    }

    // MARK: Waiting for the user

    pub fn prompt(&self, kind: Ask, title: &str, detail: &str, options: &[&str], timeout: f64, cancel: &Cancel) -> Option<String> {
        let id = self.with(|s| {
            let id = s.next();
            let options = options.iter().map(|o| o.to_string()).collect();
            s.prompts.push(Prompt { id, kind, title: title.into(), detail: detail.into(), options });
            if kind == Ask::Message { s.restore_box() } else { s.set_box(BoxSize::Open) }
            id
        });
        let end = Instant::now() + Duration::from_secs_f64(timeout);
        let mut state = self.state();
        while !state.answers.contains_key(&id) && !cancel.is_set() && Instant::now() < end {
            state = self.changed.wait_timeout(state, Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner()).0;
        }
        state.prompts.retain(|p| p.id != id);
        let answer = state.answers.remove(&id).flatten();
        drop(state);
        self.with(|_| ());
        answer
    }
    /// A button in the chat box was pressed.
    pub fn choose(&self, prompt: &Prompt, option: &str) {
        self.with(|s| {
            if prompt.kind == Ask::Question { s.post(Role::User, option) }
            resolve(s, prompt.id, Some(option.into()))
        })
    }

    // MARK: Activity

    pub fn track(&self, cancel: &Cancel) -> u64 { let mut s = self.state(); let id = s.next(); s.calls.insert(id, cancel.clone()); id }
    pub fn untrack(&self, id: u64) { self.state().calls.remove(&id); }
    pub fn touch_external(&self) { self.with(|s| { s.last_external = Some(Instant::now()); s.external_done = false }) }
    pub fn finish_external(&self) { self.with(|s| { s.external_done = true; s.status = None; s.restore_box() }) }

    pub fn stop(&self) {
        let stopped = self.with(|s| {
            if s.stopped || !(s.is_working() || !s.calls.is_empty()) { return false }
            s.stopped = true;
            s.status = None;
            s.restore_box();
            s.inbox.clear();
            s.calls.values().for_each(Cancel::set);
            for id in s.prompts.iter().map(|p| p.id).collect::<Vec<_>>() { resolve(s, id, None) }
            s.post(Role::Note, "Durduruldu. Devam etmek için yaz.");
            true
        });
        if stopped { self.order(Order::Stop) }
    }
    /// A stop holds for the session it hit. An outside session that starts fresh much later is a new request.
    pub fn clear_stale_stop(&self) {
        let mut s = self.state();
        if s.stopped && !s.agent_running && s.last_external.is_some_and(|l| l.elapsed() > EXTERNAL_WINDOW) { s.stopped = false }
    }
}

fn resolve(state: &mut State, id: u64, answer: Option<String>) {
    if state.prompts.iter().any(|p| p.id == id) { state.prompts.retain(|p| p.id != id); state.answers.insert(id, answer); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc::{Receiver, channel}};
    fn hub() -> (Arc<Hub>, Receiver<Order>) { let (sender, receiver) = channel(); (Arc::new(Hub::new(sender)), receiver) }
    fn until(check: impl Fn() -> bool) { for _ in 0..200 { if check() { return } pause(0.01) } panic!("never happened") }

    #[test] fn message_goes_to_the_agent_or_the_active_session() {
        let (hub, orders) = hub();
        hub.user_sent(" merhaba ");
        assert_eq!(orders.try_recv(), Ok(Order::Send("merhaba".into())));
        hub.with(|s| s.agent_running = false);
        hub.touch_external();
        hub.user_sent("dur bekle");
        assert!(orders.try_recv().is_err() && hub.state().inbox == ["dur bekle"]);
        hub.finish_external();
        hub.hand_over_unread();
        assert_eq!(orders.try_recv(), Ok(Order::Send("dur bekle".into())));
    }
    #[test] fn typed_text_answers_a_question_but_not_an_approval() {
        let (hub, _orders) = hub();
        hub.touch_external();
        let ask = |kind| { let hub = hub.clone(); std::thread::spawn(move || hub.prompt(kind, "?", "", &["Reddet"], 5.0, &Cancel::default())) };
        let (approval, question) = (ask(Ask::Approval), ask(Ask::Question));
        until(|| hub.state().prompts.len() == 2);
        hub.user_sent("evet");
        assert_eq!(question.join().unwrap().as_deref(), Some("evet"));
        let left = hub.state().prompts.clone();
        assert!(left.len() == 1 && left[0].kind == Ask::Approval);
        hub.choose(&left[0], "Reddet");
        assert_eq!(approval.join().unwrap().as_deref(), Some("Reddet"));
    }
    #[test] fn stop_releases_everything_until_the_user_writes() {
        let (hub, orders) = hub();
        hub.touch_external();
        let call = Cancel::default();
        hub.track(&call);
        let waiting = { let hub = hub.clone(); std::thread::spawn(move || hub.prompt(Ask::Question, "?", "", &[], 60.0, &Cancel::default())) };
        until(|| !hub.state().prompts.is_empty());
        hub.stop();
        assert!(waiting.join().unwrap().is_none() && call.is_set() && hub.state().stopped);
        assert_eq!(orders.try_recv(), Ok(Order::Stop));
        hub.user_sent("devam");
        assert!(!hub.state().stopped);
    }
    #[test] fn routes_commands() {
        let (hub, orders) = hub();
        hub.with(|s| s.commands = commands::tests::sample());
        for text in ["/new", "/günaydın 3", "/yok"] { hub.user_sent(text) }
        assert_eq!(orders.try_recv(), Ok(Order::NewChat));
        assert!(matches!(orders.try_recv(), Ok(Order::Command(_, line)) if line == "/gunaydin 3"));
        assert!(orders.try_recv().is_err());
        hub.with(|s| s.agent_running = true);
        hub.user_sent("/gunaydin");
        assert!(orders.try_recv().is_err() && hub.state().items.last().unwrap().role == Role::Note);
    }
    #[test] fn box_comes_back_and_hooks_share_a_row() {
        let (hub, _orders) = hub();
        hub.with(|s| { s.set_box(BoxSize::Small); s.agent_set_box(BoxSize::Hidden); s.agent_set_box(BoxSize::Open); s.restore_box() });
        assert_eq!(hub.state().size(), BoxSize::Small);
        hub.with(|s| for _ in 0..3 { s.hooks.add(&serde_json::json!({"subtype": "hook_started", "hook_event": "Stop"})); s.show_hooks() });
        assert_eq!(hub.state().items.iter().map(|i| i.text.clone()).collect::<Vec<_>>(), ["Hook: Stop 3"]);
    }
}
