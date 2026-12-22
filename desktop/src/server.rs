//! Speaks MCP (JSON-RPC, one message per line) with every connected bridge, and is that bridge in `usecomputer mcp`.
use crate::base::*;
use crate::hub::{BoxSize, Hub};
use crate::instructions;
use crate::tools::{Session, Tools, catalogue};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// A unix socket in the user's private folder on Linux. On Windows a loopback port, whose number and secret key are in
/// a file only the user can read.
#[cfg(unix)]
mod link {
    use super::*;
    pub use std::os::unix::net::UnixStream as Stream;
    fn path() -> std::path::PathBuf { state_dir().join("mcp.sock") }
    pub fn listen() -> Res<(std::os::unix::net::UnixListener, String)> {
        let _ = std::fs::remove_file(path());
        let listener = std::os::unix::net::UnixListener::bind(path()).map_err(|e| e.to_string())?;
        Ok((listener, String::new()))
    }
    pub fn connect() -> Option<(Stream, String)> { Some((Stream::connect(path()).ok()?, String::new())) }
}
#[cfg(windows)]
mod link {
    use super::*;
    pub use std::net::TcpStream as Stream;
    fn path() -> std::path::PathBuf { state_dir().join("endpoint.json") }
    pub fn listen() -> Res<(std::net::TcpListener, String)> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let (port, key) = (listener.local_addr().map_err(|e| e.to_string())?.port(), random_token());
        std::fs::write(path(), json!({"port": port, "key": key}).to_string()).map_err(|e| e.to_string())?;
        Ok((listener, key))
    }
    pub fn connect() -> Option<(Stream, String)> {
        let file: Value = serde_json::from_str(&std::fs::read_to_string(path()).ok()?).ok()?;
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], u16::try_from(file["port"].as_u64()?).ok()?));
        let stream = Stream::connect_timeout(&address, std::time::Duration::from_secs(2)).ok()?;
        let _ = stream.set_nodelay(true);
        Some((stream, file["key"].as_str()?.into()))
    }
}
use link::Stream;

/// 128 random bits from the operating system, through the seed of Rust's own hash maps.
pub fn random_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    (0..2).map(|_| format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())).collect()
}

struct Connection { writer: Mutex<Stream>, session: Session, calls: Mutex<HashMap<String, Cancel>> }
impl Connection {
    fn send(&self, mut body: Value) {
        body["jsonrpc"] = json!("2.0");
        let _ = lock(&self.writer).write_all(&json_line(&body));
    }
}

pub struct Server { pub tools: Tools, pub agent_token: String }

impl Server {
    pub fn start(self) -> Res<()> {
        let (listener, key) = link::listen()?;
        let server = Arc::new(self);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (server, key) = (server.clone(), key.clone());
                std::thread::spawn(move || server.serve(stream, &key));
            }
        });
        Ok(())
    }

    /// The first line must be the bridge's greeting with the right key.
    fn serve(self: Arc<Self>, stream: Stream, key: &str) {
        let Ok(writer) = stream.try_clone() else { return };
        let mut lines = BufReader::new(stream).split(b'\n').map_while(Result::ok);
        let hello: Value = lines.next().and_then(|line| serde_json::from_slice(&line).ok()).unwrap_or_default();
        if hello["key"].as_str() != Some(key) { return }
        if hello["show"] == true { return self.tools.hub.with(|s| s.set_box(BoxSize::Open)) }
        let connection = Arc::new(Connection { writer: Mutex::new(writer), session: Session::default(), calls: Mutex::default() });
        connection.session.builtin.store(hello["hello"].as_str() == Some(&self.agent_token), Ordering::Relaxed);
        for line in lines.filter(|l| !l.is_empty()) { self.receive(&line, &connection) }
        // A closed outside session reads no more messages, so the built-in agent takes over at once.
        lock(&connection.calls).values().for_each(Cancel::set);
        if !connection.session.is_builtin() && !lock(&connection.session.client).is_empty() { self.tools.hub.finish_external() }
    }

    fn receive(self: &Arc<Self>, line: &[u8], connection: &Arc<Connection>) {
        let Ok(message) = serde_json::from_slice::<Value>(line) else {
            return connection.send(json!({"id": null, "error": {"code": -32700, "message": "Parse error"}}));
        };
        let (method, params) = (message["method"].as_str().unwrap_or(""), &message["params"]);
        let id = message["id"].clone();
        if id.is_null() { return cancelled(method, params, connection) }
        match method {
            "initialize" => connection.send(json!({"id": id, "result": initialize(params, &connection.session)})),
            "ping" => connection.send(json!({"id": id, "result": {}})),
            "tools/list" => connection.send(json!({"id": id, "result": {"tools": catalogue()}})),
            "tools/call" => self.call(id, params.clone(), connection.clone()),
            _ => connection.send(json!({"id": id, "error": {"code": -32601, "message": format!("Unknown method: {method}")}})),
        }
    }

    fn call(self: &Arc<Self>, id: Value, params: Value, connection: Arc<Connection>) {
        let (server, cancel) = (self.clone(), Cancel::default());
        lock(&connection.calls).insert(id.to_string(), cancel.clone());
        std::thread::spawn(move || {
            let hub: &Hub = &server.tools.hub;
            let tracked = hub.track(&cancel);
            let args = if params["arguments"].is_object() { params["arguments"].clone() } else { json!({}) };
            let (content, failed) = server.tools.call(params["name"].as_str().unwrap_or(""), &args, &connection.session, &cancel);
            hub.untrack(tracked);
            lock(&connection.calls).remove(&id.to_string());
            let content: Vec<Value> = content.iter().map(|c| c.json()).collect();
            connection.send(json!({"id": id, "result": {"content": content, "isError": failed}}));
        });
    }
}

fn cancelled(method: &str, params: &Value, connection: &Connection) {
    if method != "notifications/cancelled" { return }
    if let Some(call) = lock(&connection.calls).get(&params["requestId"].to_string()) { call.set() }
}

fn initialize(params: &Value, session: &Session) -> Value {
    let name = if session.is_builtin() { "built-in agent" } else { params["clientInfo"]["name"].as_str().unwrap_or("unknown") };
    *lock(&session.client) = name.into();
    let asked = params["protocolVersion"].as_str().unwrap_or("");
    let version = if VERSIONS.contains(&asked) { asked } else { VERSIONS[1] };
    json!({"protocolVersion": version, "capabilities": {"tools": {}}, "serverInfo": {"name": "usecomputer", "version": VERSION},
           "instructions": instructions::external()})
}

// MARK: Bridge

/// True if an app was already running. It brings its chat box back.
pub fn show_running() -> bool {
    let Some((mut stream, key)) = link::connect() else { return false };
    stream.write_all(&json_line(&json!({"key": key, "show": true}))).is_ok()
}

/// stdio to the app and back. It holds no logic, so there is one policy and one chat box for every client.
pub fn bridge() -> Res<()> {
    let (mut stream, key) = connect_starting_app().ok_or("The UseComputer app did not start.")?;
    let token = std::env::var("USECOMPUTER_AGENT").unwrap_or_default();
    stream.write_all(&json_line(&json!({"hello": token, "key": key}))).map_err(|e| e.to_string())?;
    let mut to_app = stream.try_clone().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = copy(&mut std::io::stdin(), &mut to_app);
        let _ = to_app.shutdown(std::net::Shutdown::Write);
    });
    copy(&mut stream, &mut std::io::stdout()).map_err(|e| e.to_string())
}
fn copy(from: &mut impl Read, to: &mut impl Write) -> std::io::Result<()> {
    let mut buffer = [0; 65536];
    loop {
        let count = from.read(&mut buffer)?;
        if count == 0 { return Ok(()) }
        to.write_all(&buffer[..count])?;
        to.flush()?;
    }
}
fn connect_starting_app() -> Option<(Stream, String)> {
    if let Some(link) = link::connect() { return Some(link) }
    let mut app = std::process::Command::new(std::env::current_exe().ok()?);
    app.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    crate::shell::quiet(&mut app).spawn().ok()?;
    (0..75).find_map(|_| { pause(0.2); link::connect() })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn answers_with_a_known_version_and_different_tokens() {
        let session = Session::default();
        assert_eq!(initialize(&json!({"protocolVersion": "2025-03-26", "clientInfo": {"name": "t"}}), &session)["protocolVersion"], "2025-03-26");
        assert_eq!(initialize(&json!({"protocolVersion": "1"}), &session)["protocolVersion"], VERSIONS[1]);
        assert!(random_token() != random_token() && random_token().len() == 32);
    }
}
