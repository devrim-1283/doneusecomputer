//! Controls of other apps, read through the accessibility bus (AT-SPI). The same on every display server, except for
//! where an app's own coordinates start.
use super::display::{COUNTS_FROM, inner_corner};
use crate::base::*;
use crate::platform::{Element, Rect, Window};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Many toolkits publish their controls only after someone asks for accessibility.
pub fn start() {
    std::thread::spawn(|| {
        let Ok(bus) = zbus::blocking::Connection::session() else { return };
        if let Ok(status) = zbus::blocking::Proxy::new(&bus, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Status") { let _ = status.set_property("IsEnabled", true); }
    });
}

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
        let answer = self.bus.call_method(Some(node.0.as_str()), &node.1, Some("org.a11y.atspi.Component"), "GetExtents", &COUNTS_FROM).ok()?;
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
    /// On Wayland every app counts like that, because none knows where it is on the screen.
    fn of(tree: &Tree, app: &Node, window: &Window) -> Reading {
        let own = tree.children(app);
        if COUNTS_FROM == FROM_WINDOW {
            let shows = own.iter().any(|w| tree.states(w) & SHOWING != 0);
            return Reading { offset: inner_corner(window.id).unwrap_or((window.rect.x, window.rect.y)), shown: if shows { SHOWING } else { VISIBLE } };
        }
        let corner = own.iter().find_map(|w| tree.rect(w)).filter(|r| (r.x, r.y) == (0, 0));
        match corner.and_then(|_| inner_corner(window.id)).filter(|c| *c != (0, 0)) {
            Some(offset) => Reading { offset, shown: SHOWING | VISIBLE },
            None => Reading { offset: (0, 0), shown: SHOWING },
        }
    }
}

/// AT-SPI counts positions from the screen (0) or from the window of the app (1).
const FROM_WINDOW: u32 = 1;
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
    let Some(app) = tree.app(window.pid) else {
        debug!("atspi", "{:?} (pid {}) is not on the accessibility bus", window.ids, window.pid);
        return Ok(Vec::new());
    };
    let reading = Reading::of(&tree, &app, window);
    let started = Instant::now();
    let end = started + Duration::from_secs(4);
    let (mut waiting, mut found) = (VecDeque::from([app]), Vec::new());
    while let Some(node) = waiting.pop_front() {
        if found.len() >= limit || Instant::now() > end { break }
        found.extend(tree.describe(&node, &reading).filter(|e| e.fits(query)));
        waiting.extend(tree.children(&node));
    }
    // A read that ends with nodes left hit the limit or the 4 seconds.
    debug!("atspi", "{:?}: {} controls in {:?}, {} nodes left, offset {:?}", window.ids, found.len(), started.elapsed(), waiting.len(), reading.offset);
    Ok(found)
}

/// Best effort: only apps that publish their controls can tell.
pub fn password_focused(window: &Window) -> bool {
    read_ui(window, Some("password text"), 200).is_ok_and(|list| list.iter().any(|e| e.focused && e.role == "password text"))
}
