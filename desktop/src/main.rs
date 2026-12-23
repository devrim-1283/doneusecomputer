//! usecomputer for Linux and Windows. One program: the app with the chat box, or with `mcp` the bridge an MCP client starts.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod agent;
mod audit;
mod base;
mod commands;
mod hub;
mod instructions;
mod meter;
mod notes;
mod platform;
mod policy;
mod screen;
mod server;
mod setup;
mod shell;
mod tools;
mod ui;

use base::*;
use std::sync::{Arc, Mutex};

fn main() {
    leave_app_image();
    let result = match std::env::args().nth(1).as_deref() {
        Some("mcp") => server::bridge(),
        Some("setup") => prepare_only(),
        Some("--version") => { println!("{NAME} {VERSION}"); Ok(()) }
        Some(other) => Err(format!("Unknown option {other}. Use no option for the app, `setup` to install and connect Claude Code, or `mcp` for an MCP client.")),
        None => app(),
    };
    if let Err(problem) = result {
        eprintln!("{NAME}: {problem}");
        // On Windows the app has no console, so this file is the only place to find the reason.
        let _ = std::fs::write(own_file("last-error.txt"), &problem);
        std::process::exit(1);
    }
}

/// For installers and administrators: everything the app does at its first start, except the sign-in.
fn prepare_only() -> Res<()> {
    prepare_state()?;
    let mut store = policy::PolicyStore::default();
    store.reload();
    setup::prepare(&store.policy, &|text| println!("{text}")).map(|_| ())
}

fn app() -> Res<()> {
    prepare_state()?;
    if server::show_running() { return Ok(()) }
    platform::os::start();
    let mut store = policy::PolicyStore::default();
    store.reload();
    audit::purge(store.policy.audit_retention_days);
    let store = Arc::new(Mutex::new(store));
    let (sender, orders) = std::sync::mpsc::channel();
    let hub = Arc::new(hub::Hub::new(sender));
    let token = server::random_token();
    let agent = agent::Agent::new(hub.clone(), store.clone(), token.clone());
    server::Server { tools: tools::Tools::new(hub.clone(), store.clone()), agent_token: token }.start()?;
    agent.start(orders);
    if let Err(problem) = platform::os::ready() { hub.post(hub::Role::Note, &problem) }
    if let Some(problem) = &lock(&store).problem { hub.post(hub::Role::Note, &format!("Kurallar okunamadı, her şey kapalı. {problem}")) }
    let stopper = hub.clone();
    platform::os::watch_escape(move || stopper.stop());
    let result = ui::run(hub, store);
    agent.reset();
    result
}
