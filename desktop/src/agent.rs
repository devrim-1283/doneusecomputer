//! Runs Claude Code headless, so the chat box works without any other app open. The conversation stays in one process
//! and keeps its context until the user starts a new chat.
use crate::base::*;
use crate::commands::{self, Kind, SlashCommand};
use crate::hub::{Ask, Hub, Order, Role, choice};
use crate::meter::{ContextUse, Limits};
use crate::notes::Notes;
use crate::policy::{Policy, PolicyStore, Rule};
use crate::{audit, instructions, setup, shell};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// `Screen` has only our tools and starts fast. Skills need files, commands, connectors and hooks, so they run in
/// `Full`: a normal Claude Code session with the user's own settings. The chat stays there until a new one starts.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Profile { #[default] Screen, Full }

struct Running { child: Child, stdin: ChildStdin, number: u64 }

#[derive(Default)]
struct Chat {
    running: Option<Running>,
    profile: Profile,
    /// The chat before a skill took over, so the new session knows what was said.
    earlier: String,
    /// Tools the user allowed for this chat.
    allowed: HashSet<String>,
    model: Option<String>,
    window: Option<u64>,
    count: u64,
    commands_read: Option<Instant>,
    /// Ends the questions that belong to this process.
    cancel: Cancel,
}

pub struct Agent { hub: Arc<Hub>, store: Arc<Mutex<PolicyStore>>, token: String, chat: Mutex<Chat> }

const STREAM: [&str; 6] = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"];

impl Agent {
    pub fn new(hub: Arc<Hub>, store: Arc<Mutex<PolicyStore>>, token: String) -> Arc<Self> {
        Arc::new(Agent { hub, store, token, chat: Mutex::default() })
    }

    pub fn start(self: &Arc<Self>, orders: Receiver<Order>) {
        let agent = self.clone();
        std::thread::spawn(move || for order in orders { agent.obey(order) });
        let agent = self.clone();
        // On its own thread, because it can wait for a download or for the user.
        std::thread::spawn(move || {
            setup::at_start(&agent.hub, &agent.policy(), &Cancel::default());
            agent.refresh_commands();
            agent.refresh_limits();
        });
        let agent = self.clone();
        // Other sessions use up the same plan, so the numbers are read again every few minutes.
        std::thread::spawn(move || {
            for tick in 1u64.. {
                if tick % 100 == 0 { agent.refresh_limits() }
                agent.hub.hand_over_unread();
                pause(3.0);
            }
        });
    }

    fn obey(self: &Arc<Self>, order: Order) {
        match order {
            Order::Send(text) => self.send(&text),
            Order::Command(command, line) => self.run_command(&command, &line),
            Order::Stop => self.stop(),
            Order::NewChat => self.reset(),
            Order::Limits => { let agent = self.clone(); std::thread::spawn(move || agent.refresh_limits()); }
            Order::Commands => { let agent = self.clone(); std::thread::spawn(move || agent.refresh_commands()); }
        }
    }

    fn policy(&self) -> Policy { let mut store = lock(&self.store); store.reload(); store.policy.clone() }
    fn is_chatting(&self) -> bool { lock(&self.chat).running.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None))) }

    fn send(self: &Arc<Self>, text: &str) {
        let sent = if self.is_chatting() { Ok(()) } else { self.launch() }.and_then(|_| {
            self.hub.with(|s| { s.agent_running = true; s.new_turn() });
            self.write(&json!({"type": "user", "message": {"role": "user", "content": text}}))
        });
        if let Err(problem) = sent { self.hub.with(|s| { s.agent_running = false; s.status = None; s.post(Role::Note, &problem) }) }
    }

    fn run_command(self: &Arc<Self>, command: &SlashCommand, line: &str) {
        let chatting = self.is_chatting();
        if let Some(problem) = obstacle(command.kind, &self.policy(), chatting) { return self.hub.post(Role::Note, problem) }
        self.hub.post(Role::Command, line);
        audit::write(json!({"client": "chat box", "tool": format!("/{}", command.name), "ok": true}));
        if command.kind == Kind::Skill && (!chatting || lock(&self.chat).profile == Profile::Screen) {
            let earlier = self.hub.state().transcript();
            self.reset();
            let mut chat = lock(&self.chat);
            chat.earlier = earlier;
            chat.profile = Profile::Full;
        }
        self.hub.set_status(Some(if command.kind == Kind::Skill { format!("{} çalışıyor", command.name) } else { "Sohbeti özetliyor".into() }));
        self.send(line);
    }

    /// Interrupts the turn but keeps the conversation. If Claude does not react, the process goes.
    fn stop(self: &Arc<Self>) {
        // An interrupt ends the turn, but not the work it left in the background.
        let (running, background) = { let s = self.hub.state(); (s.agent_running, !s.background.is_empty()) };
        if background { return self.reset() }
        if !running { return }
        let _ = self.write(&json!({"type": "control_request", "request_id": "stop", "request": {"subtype": "interrupt"}}));
        let (agent, number) = (self.clone(), lock(&self.chat).count);
        std::thread::spawn(move || {
            pause(4.0);
            let stuck = { let s = agent.hub.state(); s.stopped && s.agent_running };
            if stuck && lock(&agent.chat).count == number { agent.reset() }
        });
    }

    pub fn reset(&self) {
        let old = {
            let mut chat = lock(&self.chat);
            chat.cancel.set();
            let (count, commands_read) = (chat.count + 1, chat.commands_read);
            std::mem::replace(&mut *chat, Chat { count, commands_read, ..Chat::default() }).running
        };
        if let Some(mut old) = old { shell::kill_tree(&mut old.child) }
        self.hub.with(|s| { s.background.clear(); s.context = None; s.agent_running = false; s.status = None });
    }

    fn write(&self, message: &Value) -> Res<()> {
        let mut chat = lock(&self.chat);
        let running = chat.running.as_mut().ok_or("Claude çalışmıyor.")?;
        running.stdin.write_all(&json_line(message)).and_then(|_| running.stdin.flush()).map_err(|e| format!("Claude yanıt vermiyor: {e}"))
    }

    // MARK: Starting Claude Code

    fn launch(self: &Arc<Self>) -> Res<()> {
        let policy = self.policy();
        let claude = find_claude(policy.claude_path.as_deref())?;
        if policy.starts_full() {
            let mut chat = lock(&self.chat);
            if chat.profile == Profile::Screen { chat.profile = Profile::Full }
        }
        let (profile, earlier) = { let chat = lock(&self.chat); (chat.profile, chat.earlier.clone()) };
        let server = self.server()?;
        let mut command = match profile {
            Profile::Screen => {
                let notes = Notes::new(&policy).overview();
                let mut command = Command::new(claude);
                command.args(screen_arguments(&server, &policy.agent_model, &notes)).current_dir(state_dir());
                command
            }
            Profile::Full => {
                let mut command = through_login_shell(claude);
                command.args(full_arguments(&server, &policy.agent_model, &earlier)).current_dir(user_home());
                command
            }
        };
        let mut child = shell::quiet(command.env_remove("CLAUDECODE").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()))
            .spawn().map_err(|e| format!("Claude Code başlamadı: {e}"))?;
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return Err("Claude Code başlamadı.".into());
        };
        let number = { let mut chat = lock(&self.chat); chat.count += 1; let number = chat.count; chat.running = Some(Running { child, stdin, number }); number };
        let errors = tail(stderr);
        let agent = self.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
                if let Ok(message) = serde_json::from_slice(&line) { agent.received(&message, number) }
            }
            pause(0.2);
            agent.ended(number, &lock(&errors));
        });
        Ok(())
    }

    fn server(&self) -> Res<String> {
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        let env = json!({"USECOMPUTER_AGENT": self.token, "USECOMPUTER_HOME": state_dir()});
        Ok(json!({"mcpServers": {"usecomputer": {"command": program, "args": ["mcp"], "env": env}}}).to_string())
    }

    fn is_current(&self, number: u64) -> bool { lock(&self.chat).running.as_ref().is_some_and(|r| r.number == number) }

    fn ended(&self, number: u64, errors: &str) {
        if !self.is_current(number) { return }
        if self.hub.state().agent_running { self.hub.post(Role::Note, &format!("Claude kapandı. {errors}")) }
        self.reset();
    }

    // MARK: What Claude Code says

    fn received(self: &Arc<Self>, message: &Value, number: u64) {
        if !self.is_current(number) { return }
        match message["type"].as_str().unwrap_or("") {
            "assistant" if message["parent_tool_use_id"].is_null() => { self.measure(message); self.show(message) }
            "system" => self.show_system(message),
            "control_request" => self.answer_request(message, number),
            "result" => self.finished(message),
            "rate_limit_event" | "control_response" => if let Some(limits) = Limits::read(message) { self.hub.with(|s| s.limits = Some(limits)) },
            _ => {}
        }
    }

    fn measure(&self, message: &Value) {
        let Some(used) = ContextUse::used(message) else { return };
        let window = { let mut chat = lock(&self.chat); chat.model = message["message"]["model"].as_str().map(str::to_string); chat.window };
        self.hub.with(|s| s.context = Some(ContextUse { used, window }));
    }

    fn show(&self, message: &Value) {
        if self.hub.state().stopped { return }
        for part in message["message"]["content"].as_array().into_iter().flatten() {
            // Background work can start a new turn by itself.
            self.hub.with(|s| s.agent_running = true);
            match part["type"].as_str() {
                Some("text") => self.hub.post(Role::Agent, part["text"].as_str().unwrap_or("")),
                Some("tool_use") => self.show_tool(part),
                _ => {}
            }
        }
    }
    /// Our own tools report their status themselves.
    fn show_tool(&self, call: &Value) {
        let name = call["name"].as_str().unwrap_or("");
        if name.starts_with("mcp__usecomputer") { return }
        if name == "Skill" { self.hub.post(Role::Activity, &format!("Skill: {}", call["input"]["skill"].as_str().unwrap_or("?"))) }
        self.hub.set_status(Some(tool_status(name)));
    }

    fn show_system(&self, message: &Value) {
        let task = message["task_id"].as_str().unwrap_or("").to_string();
        self.hub.with(|s| match message["subtype"].as_str().unwrap_or("") {
            "task_started" => { s.background.insert(task); }
            "task_notification" => { s.background.remove(&task); }
            "compact_boundary" => s.post(Role::Note, "Sohbet özetlendi."),
            _ => if s.hooks.add(message) { s.show_hooks() },
        });
    }

    fn finished(&self, message: &Value) {
        let window = { let mut chat = lock(&self.chat); chat.window = ContextUse::window(message, chat.model.as_deref()).or(chat.window); chat.window };
        self.hub.with(|s| {
            s.agent_running = false;
            s.status = None;
            s.restore_box();
            if let Some(context) = &mut s.context { context.window = window }
            if message["is_error"] != true || s.stopped { return }
            let text = message["result"].as_str().or(message["subtype"].as_str()).unwrap_or("Bilinmeyen hata");
            if s.items.last().is_none_or(|i| i.text != text) { s.post(Role::Note, text) }
        });
    }

    // MARK: Permission requests of a skill

    fn answer_request(self: &Arc<Self>, message: &Value, number: u64) {
        let (agent, id, request) = (self.clone(), message["request_id"].clone(), message["request"].clone());
        if request["subtype"] != "can_use_tool" { return }
        std::thread::spawn(move || {
            let answer = agent.decide(&request);
            if !agent.is_current(number) { return }
            let _ = agent.write(&json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": answer}}));
        });
    }
    fn decide(&self, request: &Value) -> Value {
        let (tool, input) = (request["tool_name"].as_str().unwrap_or("?"), &request["input"]);
        if tool == "AskUserQuestion" { return self.ask_questions(input) }
        let policy = self.policy();
        let rule = request_rule(request, &policy, &lock(&self.chat).allowed);
        let granted = rule == Rule::Allow || (rule == Rule::Ask && self.approve(tool, input));
        audit::write(json!({"client": "skill", "tool": tool, "ok": granted}));
        if granted { json!({"behavior": "allow", "updatedInput": input}) } else { refusal() }
    }
    fn approve(&self, tool: &str, input: &Value) -> bool {
        let detail = input["command"].as_str().or(input["file_path"].as_str()).map(str::to_string)
            .unwrap_or_else(|| if input.as_object().is_some_and(|o| o.is_empty()) { String::new() } else { input.to_string() });
        let title = format!("{} kullanılsın mı?", tool_label(tool));
        let cancel = lock(&self.chat).cancel.clone();
        let answer = self.hub.prompt(Ask::Approval, &title, &clip(&detail, 2000), &[choice::ONCE, choice::SESSION, choice::DENY], 1800.0, &cancel);
        if answer.as_deref() == Some(choice::SESSION) { lock(&self.chat).allowed.insert(tool.into()); }
        matches!(answer.as_deref(), Some(choice::ONCE | choice::SESSION))
    }
    fn ask_questions(&self, input: &Value) -> Value {
        let mut updated = input.clone();
        let cancel = lock(&self.chat).cancel.clone();
        updated["answers"] = json!({});
        for item in input["questions"].as_array().into_iter().flatten() {
            let question = item["question"].as_str().unwrap_or("");
            let options: Vec<&str> = item["options"].as_array().into_iter().flatten().filter_map(|o| o["label"].as_str()).collect();
            self.hub.post(Role::Agent, question);
            let Some(answer) = self.hub.prompt(Ask::Question, question, "", &options, 1800.0, &cancel) else { return refusal() };
            updated["answers"][question] = json!(answer);
        }
        json!({"behavior": "allow", "updatedInput": updated})
    }

    // MARK: Plan limits and the command list

    /// Asks the running chat. Without one, a short-lived Claude answers; no message is sent, so it costs nothing.
    fn refresh_limits(&self) {
        if self.is_chatting() { let _ = self.write(&Limits::request()); return }
        let limits = self.query(&["--setting-sources", ""], &Limits::request(), Limits::read);
        if limits.is_some() { self.hub.with(|s| s.limits = limits) }
    }
    /// Reads which skills exist. Hooks are off for this short session, because no work happens in it.
    fn refresh_commands(&self) {
        if !self.policy().skills { return self.hub.with(|s| s.commands = commands::local()) }
        {
            let mut chat = lock(&self.chat);
            if chat.commands_read.is_some_and(|read| read.elapsed().as_secs() < 60) { return }
            chat.commands_read = Some(Instant::now());
        }
        let list = self.query(&["--settings", "{\"disableAllHooks\":true}"], &commands::request(), commands::list);
        if let Some(list) = list { self.hub.with(|s| s.commands = list) }
    }
    fn query<T>(&self, options: &[&str], request: &Value, read: impl Fn(&Value) -> Option<T>) -> Option<T> {
        let mut command = Command::new(find_claude(self.policy().claude_path.as_deref()).ok()?);
        command.args(STREAM).args(["--tools", "", "--strict-mcp-config", "--no-session-persistence"]).args(options)
            .current_dir(state_dir()).env_remove("CLAUDECODE").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = shell::quiet(&mut command).spawn().ok()?;
        let (mut stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
        let _ = stdin.write_all(&json_line(request));
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) { if sender.send(line).is_err() { return } }
        });
        let end = Instant::now() + std::time::Duration::from_secs(30);
        let answer = std::iter::from_fn(|| receiver.recv_timeout(end.saturating_duration_since(Instant::now())).ok())
            .find_map(|line| read(&serde_json::from_slice(&line).ok()?));
        shell::kill_tree(&mut child);
        answer
    }
}

fn refusal() -> Value { json!({"behavior": "deny", "message": "The user or the policy did not allow this. Do not look for a way around it."}) }

/// What stands in the way of a command, in words for the user.
fn obstacle(kind: Kind, policy: &Policy, chatting: bool) -> Option<&'static str> {
    match kind {
        Kind::Compact if !chatting => Some("Özetlenecek bir sohbet yok."),
        // A skill can run commands, so a policy that forbids commands forbids skills too.
        Kind::Skill if !policy.skills || policy.shell == Rule::Deny => Some("Skill'ler kurallarla kapatılmış."),
        _ => None,
    }
}

fn request_rule(request: &Value, policy: &Policy, allowed: &HashSet<String>) -> Rule {
    if policy.shell == Rule::Deny || !policy.skills { return Rule::Deny }
    // A hook or a safety check that asks wants a person, whatever the policy says.
    let wants_person = matches!(request["decision_reason_type"].as_str(), Some("hook" | "safetyCheck")) || request["requires_user_interaction"] == true;
    if wants_person { return Rule::Ask }
    if policy.shell == Rule::Allow || allowed.contains(request["tool_name"].as_str().unwrap_or("")) { Rule::Allow } else { Rule::Ask }
}

fn tool_label(tool: &str) -> String { tool.strip_prefix("mcp__").map_or(tool.to_string(), |rest| rest.replace("__", ", ")) }
fn tool_status(tool: &str) -> String {
    match tool {
        "Bash" | "PowerShell" => "Komut çalıştırıyor",
        "Read" => "Dosya okuyor",
        "Grep" | "Glob" => "Dosyalarda arıyor",
        "Write" | "Edit" => "Dosya yazıyor",
        "Agent" => "Alt ajan çalıştırıyor",
        "WebSearch" | "WebFetch" => "Web'e bakıyor",
        "Skill" => "Skill açıyor",
        _ => return format!("{} kullanıyor", tool_label(tool)),
    }.into()
}

fn screen_arguments(server: &str, model: &str, notes: &str) -> Vec<String> {
    let prompt = instructions::builtin(notes);
    STREAM.into_iter().chain(["--model", model, "--system-prompt", &prompt, "--tools", "", "--strict-mcp-config", "--mcp-config", server,
        "--allowedTools", "mcp__usecomputer", "--permission-mode", "dontAsk", "--setting-sources", "", "--no-session-persistence"]).map(str::to_string).collect()
}
/// Permission requests come to us (`stdio`) and the policy or the user answers them.
fn full_arguments(server: &str, model: &str, earlier: &str) -> Vec<String> {
    let prompt = instructions::skill(earlier);
    STREAM.into_iter().chain(["--include-hook-events", "--model", model, "--append-system-prompt", &prompt, "--mcp-config", server,
        "--allowedTools", "mcp__usecomputer", "--permission-mode", "manual", "--permission-prompt-tool", "stdio"]).map(str::to_string).collect()
}

/// Hooks and connectors need the PATH and variables of the user's terminal. Windows gives those to every program.
fn through_login_shell(claude: PathBuf) -> Command {
    if cfg!(windows) { return Command::new(claude) }
    let mut command = Command::new(std::env::var("SHELL").ok().filter(|s| s.ends_with("/bash") || s.ends_with("/zsh")).unwrap_or_else(|| "bash".into()));
    command.args(["-lic", "exec \"$0\" \"$@\""]).arg(claude);
    command
}

pub fn find_claude(custom: Option<&str>) -> Res<PathBuf> {
    let file = if cfg!(windows) { "claude.exe" } else { "claude" };
    let usual = [user_home().join(".local/bin"), user_home().join(".claude/local"), PathBuf::from("/usr/local/bin")];
    let path = std::env::var_os("PATH").unwrap_or_default();
    let places = usual.into_iter().chain(std::env::split_paths(&path)).map(|folder| folder.join(file));
    custom.map(expand).into_iter().chain(places).find(|p| p.is_file())
        .ok_or_else(|| "Claude Code bulunamadı. Kur ya da policy.json içinde claudePath yaz.".into())
}

/// The last lines of what a process complained about.
fn tail(mut from: impl Read + Send + 'static) -> Arc<Mutex<String>> {
    let text = Arc::new(Mutex::new(String::new()));
    let copy = text.clone();
    std::thread::spawn(move || {
        let mut buffer = [0; 4096];
        while let Ok(count @ 1..) = from.read(&mut buffer) {
            let mut text = lock(&copy);
            text.push_str(&String::from_utf8_lossy(&buffer[..count]));
            let extra = text.chars().count().saturating_sub(600);
            *text = text.chars().skip(extra).collect();
        }
    });
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn policy_decides_and_hooks_still_ask() {
        let (open, careful) = (Policy { shell: Rule::Allow, ..Policy::default() }, Policy::default());
        let (none, bash) = (HashSet::new(), HashSet::from(["Bash".to_string()]));
        let request = json!({"tool_name": "Bash"});
        assert_eq!([request_rule(&request, &open, &none), request_rule(&request, &careful, &none), request_rule(&request, &careful, &bash)], [Rule::Allow, Rule::Ask, Rule::Allow]);
        for (key, value) in [("decision_reason_type", json!("hook")), ("decision_reason_type", json!("safetyCheck")), ("requires_user_interaction", json!(true))] {
            let mut request = request.clone();
            request[key] = value;
            assert_eq!(request_rule(&request, &open, &bash), Rule::Ask);
        }
    }
    #[test] fn closed_by_policy() {
        for policy in [Policy { shell: Rule::Deny, ..Policy::default() }, Policy { skills: false, shell: Rule::Allow, ..Policy::default() }] {
            assert!(obstacle(Kind::Skill, &policy, true).is_some());
            assert_eq!(request_rule(&json!({"tool_name": "Read"}), &policy, &HashSet::from(["Read".to_string()])), Rule::Deny);
        }
        assert!(obstacle(Kind::Skill, &Policy::default(), false).is_none() && obstacle(Kind::Compact, &Policy::default(), false).is_some());
    }
}
