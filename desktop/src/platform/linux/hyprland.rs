//! What Wayland itself does not tell, asked from Hyprland over its socket: where windows are, which one lies on top, and
//! the keyboard layout. Also the few settings UseComputer needs there. They live until Hyprland reads its config again.
use super::apps;
use crate::base::*;
use crate::platform::{Rect, Window};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

fn socket(name: &str) -> Res<UnixStream> {
    let missing = "This Wayland desktop is not supported yet. UseComputer for Wayland needs Hyprland.";
    let instance = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").map_err(|_| missing)?;
    let folder = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).ok_or(missing)?;
    UnixStream::connect(folder.join("hypr").join(instance).join(name)).map_err(|e| format!("Hyprland does not answer: {e}"))
}
fn ask(request: &str) -> Res<String> {
    let mut stream = socket(".socket.sock")?;
    let mut answer = Vec::new();
    // Hyprland answers from its main loop. While it hangs, waiting longer would only hang UseComputer too.
    stream.set_read_timeout(Some(Duration::from_secs(3))).map_err(|e| e.to_string())?;
    stream.write_all(request.as_bytes()).and_then(|_| stream.read_to_end(&mut answer)).map_err(|e| format!("Hyprland does not answer: {e}"))?;
    Ok(String::from_utf8_lossy(&answer).into_owned())
}
fn json(what: &str) -> Value {
    let answer = ask(&format!("j/{what}")).and_then(|text| serde_json::from_str(&text).map_err(|e| e.to_string()));
    answer.unwrap_or_else(|e| { debug!("hyprland", "{what}: {e}"); Value::Null })
}
pub fn ready() -> Res<()> { ask("j/version").map(|_| ()) }

/// Since 0.55 the config is Lua or the old language, and each understands only its own commands.
fn command(lua: &str, old: &[String]) -> bool {
    if ask(&format!("eval {lua}")).is_ok_and(|a| a.trim() == "ok") { return true }
    let answers: Vec<String> = old.iter().map(|line| ask(line).unwrap_or_else(|e| e)).collect();
    let worked = !answers.is_empty() && answers.iter().all(|a| a.trim() == "ok");
    if !worked { debug!("hyprland", "refused: {lua} / {answers:?}") }
    worked
}

// MARK: Screens

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor { pub name: String, pub rect: Rect, pub turned: bool }

pub fn monitors() -> Vec<Monitor> { read_monitors(&json("monitors")) }
fn whole(value: &Value) -> i32 { value.as_f64().unwrap_or(0.0).round() as i32 }
fn read_monitors(answer: &Value) -> Vec<Monitor> {
    answer.as_array().into_iter().flatten().map(|m| {
        let scale = m["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0);
        let edge = |name: &str| (m[name].as_f64().unwrap_or(0.0) / scale).round() as i32;
        let turn = m["transform"].as_i64().unwrap_or(0);
        // Width and height are those of the panel. Odd turns are the ones by a quarter.
        let (w, h) = if turn % 2 == 1 { (edge("height"), edge("width")) } else { (edge("width"), edge("height")) };
        Monitor { name: m["name"].as_str().unwrap_or("").into(), rect: Rect { x: whole(&m["x"]), y: whole(&m["y"]), w, h }, turned: turn != 0 }
    }).collect()
}

// MARK: Windows

/// A window or a layer surface (a panel, a launcher) with its place in the stack. Higher levels lie on top.
#[derive(Clone, Debug)]
struct Place { id: u64, pid: u32, classes: Vec<String>, title: String, rect: Rect, level: u8, focus: i64 }

fn address(value: &Value) -> u64 { value.as_str().and_then(|a| u64::from_str_radix(a.trim_start_matches("0x"), 16).ok()).unwrap_or(0) }

/// Everything visible, front to back. Hyprland lists the windows from back to front.
fn stack(clients: &Value, monitors: &Value, layers: &Value) -> Vec<Place> {
    let shown: Vec<i64> = monitors.as_array().into_iter().flatten()
        .flat_map(|m| [m["activeWorkspace"]["id"].as_i64(), m["specialWorkspace"]["id"].as_i64()]).flatten().filter(|id| *id != 0).collect();
    let on = |value: &Value| value.as_bool() == Some(true);
    let mut all: Vec<Place> = clients.as_array().into_iter().flatten().filter(|c| {
        let here = on(&c["pinned"]) || c["workspace"]["id"].as_i64().is_some_and(|id| shown.contains(&id));
        // `visible` is false for windows beneath a maximized one. Older versions do not send it.
        on(&c["mapped"]) && !on(&c["hidden"]) && here && c["visible"].as_bool() != Some(false)
    }).map(|c| {
        let special = c["workspace"]["id"].as_i64().unwrap_or(0) < 0 && c["workspace"]["name"].as_str().is_some_and(|n| n.starts_with("special"));
        let level = if on(&c["pinned"]) { 5 } else if c["fullscreen"].as_i64().unwrap_or(0) > 1 { 6 } else { special as u8 * 2 + on(&c["floating"]) as u8 };
        let classes = ["class", "initialClass"].iter().filter_map(|k| c[k].as_str()).filter(|n| !n.is_empty()).map(str::to_string).collect();
        let rect = Rect { x: whole(&c["at"][0]), y: whole(&c["at"][1]), w: whole(&c["size"][0]), h: whole(&c["size"][1]) };
        Place { id: address(&c["address"]), pid: c["pid"].as_u64().unwrap_or(0) as u32, classes, title: c["title"].as_str().unwrap_or("").into(),
                rect, level, focus: c["focusHistoryID"].as_i64().unwrap_or(i64::MAX) }
    }).collect();
    all.reverse();
    // Levels 0 and 1 of the layers are the wallpaper and its widgets, which count as the desktop.
    for (level, name) in [(5, "2"), (7, "3")] {
        for l in layers.as_object().into_iter().flat_map(|o| o.values()).flat_map(|m| m["levels"][name].as_array().into_iter().flatten()) {
            let rect = Rect { x: whole(&l["x"]), y: whole(&l["y"]), w: whole(&l["w"]), h: whole(&l["h"]) };
            let classes = l["namespace"].as_str().filter(|n| !n.is_empty()).map(str::to_string).into_iter().collect();
            all.push(Place { id: address(&l["address"]), pid: l["pid"].as_u64().unwrap_or(0) as u32, classes, title: String::new(), rect, level, focus: 0 });
        }
    }
    all.retain(|p| p.rect.w > 1 && p.rect.h > 1);
    all.sort_by_key(|p| std::cmp::Reverse(p.level));
    all
}
fn places() -> Vec<Place> { stack(&json("clients"), &json("monitors"), &json("layers")) }

pub fn windows() -> Vec<Window> {
    places().into_iter().map(|p| {
        let (ids, name) = apps::identify(&p.classes, p.pid);
        Window { id: p.id, pid: p.pid, ids, name, title: p.title, rect: p.rect, own: p.pid == std::process::id() }
    }).collect()
}
pub fn active_window() -> Option<u64> { Some(address(&json("activewindow")["address"])).filter(|id| *id != 0) }

/// Whether it is known which app gets a click there. A window can get the focus without coming to the top, and Hyprland
/// then lists it in a place that does not match the screen. Only if the list and the focus agree is the answer safe.
pub fn is_clear(x: i32, y: i32) -> bool { clear_at(&places(), std::process::id(), x, y) }
fn clear_at(stack: &[Place], own: u32, x: i32, y: i32) -> bool {
    let mut here = stack.iter().filter(|p| p.pid != own && p.rect.contains(x, y));
    let Some(top) = here.next() else { return true };
    here.filter(|p| p.level == top.level && p.pid != top.pid).all(|p| top.focus < p.focus)
}

// MARK: Keyboard and Esc

/// Layout, variant, options, model and rules of the keyboard the user types on.
pub fn layout() -> [String; 5] { read_layout(&json("devices")) }
fn read_layout(devices: &Value) -> [String; 5] {
    let real: Vec<&Value> = devices["keyboards"].as_array().into_iter().flatten().filter(|k| !k["name"].as_str().unwrap_or("").contains("virtual")).collect();
    let Some(keyboard) = real.iter().find(|k| k["main"] == true).or(real.first()) else { return Default::default() };
    let index = keyboard["active_layout_index"].as_u64().unwrap_or(0) as usize;
    let text = |name: &str| keyboard[name].as_str().unwrap_or("").to_string();
    let active = |name: &str| text(name).split(',').nth(index).unwrap_or("").trim().to_string();
    [active("layout"), active("variant"), text("options"), text("model"), text("rules")]
}

pub const STOP: (&str, &str) = ("usecomputer", "stop");
/// Sends Esc to UseComputer and still to the app in front. The keyboard the agent types on is left out where Hyprland can
/// do that; `wayland` also ignores Esc for a moment after the agent pressed it.
pub fn bind_escape() -> bool {
    let program = std::fs::read_to_string("/proc/self/comm").unwrap_or_default();
    let target = format!("{}:{}", STOP.0, STOP.1);
    command(&format!("if usecomputer_esc then usecomputer_esc:remove() end usecomputer_esc = hl.bind('escape', hl.dsp.global('{target}'), \
        {{non_consuming=true, ignore_mods=true, locked=true, device={{inclusive=false, list={{'hl-virtual-keyboard-{}'}}}}}})", program.trim().to_lowercase()),
        &[format!("keyword bindnil , escape, global, {target}")])
}

// MARK: The chat box

/// Without this Hyprland would tile the box and give it the keyboard.
pub fn place_box() -> bool {
    command("hl.window_rule({ name='usecomputer', match={class='^usecomputer$'}, float=true, pin=true, no_initial_focus=true, border_size=0, no_shadow=true, no_blur=true })",
        &["float on", "pin on", "no_initial_focus on", "border_size 0", "no_shadow on", "no_blur on"].map(|rule| format!("keyword windowrule match:class ^usecomputer$, {rule}")))
}
pub fn move_window(id: u64, x: i32, y: i32) {
    command(&format!("hl.dispatch(hl.dsp.window.move({{x={x}, y={y}, window='address:{id:#x}'}}))"), &[format!("dispatch movewindowpixel exact {x} {y},address:{id:#x}")]);
}

/// Runs `again` whenever Hyprland has read its config, because that drops everything set here.
pub fn on_reload(again: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let Ok(events) = socket(".socket2.sock") else { return };
        // Titles in other events may hold bytes that are not UTF-8, so the lines stay bytes.
        for line in BufReader::new(events).split(b'\n').map_while(Result::ok) { if line.starts_with(b"configreloaded") { again() } }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn window(id: &str, pid: u32, at: [i32; 2], more: Value) -> Value {
        let mut w = json!({"address": id, "pid": pid, "class": id, "title": "", "at": at, "size": [100, 100], "mapped": true, "hidden": false, "visible": true,
            "floating": true, "pinned": false, "fullscreen": 0, "focusHistoryID": 0, "workspace": {"id": 1, "name": "1"}});
        w.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        w
    }
    fn screens() -> Value { json!([{"activeWorkspace": {"id": 1}, "specialWorkspace": {"id": 0}}]) }
    fn order(stack: &[Place]) -> Vec<u64> { stack.iter().map(|p| p.id).collect() }

    #[test] fn puts_windows_in_the_order_of_the_screen() {
        let clients = json!([
            window("0x1", 1, [0, 0], json!({"pinned": true, "workspace": {"id": 9, "name": "9"}})), window("0x2", 2, [0, 0], json!({"floating": false})),
            window("0x3", 3, [0, 0], json!({})), window("0x4", 4, [0, 0], json!({}))]);
        let layers = json!({"DP-1": {"levels": {"0": [{"address": "0xa", "w": 900, "h": 900, "namespace": "wallpaper"}], "2": [{"address": "0xb", "w": 900, "h": 30, "namespace": "waybar"}],
            "3": [{"address": "0xc", "w": 50, "h": 50, "namespace": "launcher"}]}}});
        assert_eq!(order(&stack(&clients, &screens(), &layers)), [0xc, 0x1, 0xb, 0x4, 0x3, 0x2]);
    }
    #[test] fn leaves_out_what_cannot_be_seen() {
        let clients = json!([
            window("0x1", 1, [0, 0], json!({"workspace": {"id": 2, "name": "2"}})), window("0x2", 2, [0, 0], json!({"hidden": true})),
            window("0x3", 3, [0, 0], json!({"visible": false})), window("0x4", 4, [0, 0], json!({"mapped": false})), window("0x5", 5, [0, 0], json!({}))]);
        assert_eq!(order(&stack(&clients, &screens(), &Value::Null)), [0x5]);
        assert!(stack(&Value::Null, &Value::Null, &Value::Null).is_empty());
    }
    #[test] fn a_click_is_clear_only_if_list_and_focus_agree() {
        let two = |lower: i64, upper: i64, pid: u32| stack(&json!([window("0x1", 1, [0, 0], json!({"focusHistoryID": lower})), window("0x2", pid, [50, 0], json!({"focusHistoryID": upper}))]), &screens(), &Value::Null);
        assert!(clear_at(&two(1, 0, 2), 99, 70, 10));
        assert!(!clear_at(&two(0, 1, 2), 99, 70, 10));
        // No doubt where they do not overlap, within one app, or on the desktop.
        assert!(clear_at(&two(0, 1, 2), 99, 10, 10) && clear_at(&two(0, 1, 1), 99, 70, 10) && clear_at(&two(0, 1, 2), 99, 500, 500));
        // Our own box takes no clicks from the agent.
        assert!(clear_at(&two(0, 1, 99), 99, 70, 10));
    }
    #[test] fn measures_scaled_and_turned_monitors() {
        let answer = json!([{"name": "eDP-1", "x": 0, "y": 0, "width": 2880, "height": 1800, "scale": 1.5, "transform": 0}, {"name": "DP-1", "x": 1920, "y": -10, "width": 1920, "height": 1080, "scale": 1.0, "transform": 1}]);
        assert_eq!(read_monitors(&answer), [Monitor { name: "eDP-1".into(), rect: Rect { x: 0, y: 0, w: 1920, h: 1200 }, turned: false },
            Monitor { name: "DP-1".into(), rect: Rect { x: 1920, y: -10, w: 1080, h: 1920 }, turned: true }]);
    }
    #[test] fn finds_the_layout_in_use() {
        let devices = json!({"keyboards": [{"name": "hl-virtual-keyboard-usecomputer", "main": true, "layout": "us"}, {"name": "power-button", "main": false, "layout": "de"},
            {"name": "at-keyboard", "main": true, "layout": "us,tr", "variant": ",f", "options": "grp:alt_shift_toggle", "active_layout_index": 1}]});
        assert_eq!(read_layout(&devices), ["tr", "f", "grp:alt_shift_toggle", "", ""].map(String::from));
        assert_eq!(read_layout(&Value::Null), [const { String::new() }; 5]);
    }
}
