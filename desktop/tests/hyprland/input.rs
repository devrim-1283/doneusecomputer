//! A mouse and a keyboard for the tests in a Hyprland window, where xdotool cannot reach:
//! input move X Y W H | click X Y W H | drag X Y TO_X TO_Y W H | type TEXT. W and H are the size of the screen.
//! MODS holds modifiers while typing: 1 is Shift, 4 is Ctrl.
use std::{collections::HashMap, fmt::Write as _, fs::File, io::Write as _, os::fd::{AsFd, FromRawFd}, thread::sleep, time::Duration};
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_pointer::ButtonState, wl_registry::{self, WlRegistry}, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1};

const LEFT: u32 = 0x110;
const CONTROL: u32 = 29;
struct Nothing;
impl Dispatch<WlRegistry, GlobalListContents> for Nothing {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(Nothing: ignore WlSeat);
delegate_noop!(Nothing: ZwlrVirtualPointerManagerV1);
delegate_noop!(Nothing: ZwlrVirtualPointerV1);
delegate_noop!(Nothing: ZwpVirtualKeyboardManagerV1);
delegate_noop!(Nothing: ZwpVirtualKeyboardV1);

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let connection = Connection::connect_to_env().expect("no Wayland session");
    let (globals, mut queue) = registry_queue_init::<Nothing>(&connection).unwrap();
    if words[0] == "type" { return write(&globals, &mut queue, &words[1]) }

    let n: Vec<i32> = words[1..].iter().map(|w| w.parse().expect("a number")).collect();
    let (handle, seat): (_, WlSeat) = (queue.handle(), globals.bind(&queue.handle(), 1..=7, ()).unwrap());
    let pointer = globals.bind::<ZwlrVirtualPointerManagerV1, _, _>(&handle, 1..=2, ()).unwrap().create_virtual_pointer(Some(&seat), &handle, ());
    let (width, height) = (n[n.len() - 2] as u32, n[n.len() - 1] as u32);
    let mut step = |act: &dyn Fn(), wait: u64| { act(); pointer.frame(); queue.roundtrip(&mut Nothing).unwrap(); sleep(Duration::from_millis(wait)) };
    let go = |x: i32, y: i32| pointer.motion_absolute(0, x as u32, y as u32, width, height);
    step(&|| go(n[0], n[1]), 120);
    if words[0] == "move" { return }
    step(&|| pointer.button(1, LEFT, ButtonState::Pressed), 60);
    if words[0] == "drag" { for i in 1..=30 { step(&|| go(n[0] + (n[2] - n[0]) * i / 30, n[1] + (n[3] - n[1]) * i / 30), if i < 30 { 20 } else { 150 }) } }
    step(&|| pointer.button(2, LEFT, ButtonState::Released), 40);
}

/// Types with a keyboard that has exactly the needed letters, whatever layout the user has.
fn write(globals: &GlobalList, queue: &mut EventQueue<Nothing>, text: &str) {
    let mut keys = HashMap::new();
    let (mut codes, mut symbols) = (String::new(), String::new());
    for letter in text.chars() {
        // Hyprland finds shortcuts by the place of the key, and Esc has one. The numbers of Ctrl and Shift stay free.
        let next = keys.len() as u32 + 2;
        let key = if letter == '\u{1b}' { 1 } else if next < CONTROL { next } else { next + 30 };
        if keys.contains_key(&letter) { continue }
        keys.insert(letter, key);
        let name = match letter { '\n' => "Return".into(), '\t' => "Tab".into(), '\u{1b}' => "Escape".into(), other => format!("U{:04X}", other as u32) };
        write!(codes, "<K{key}>={};", key + 8).unwrap();
        write!(symbols, "key <K{key}> {{[{name}]}};").unwrap();
    }
    let map = format!("xkb_keymap {{ xkb_keycodes \"t\" {{ minimum=8; maximum=255; {codes}<LCTL>=37;<LFSH>=50; }}; xkb_types \"t\" {{ include \"complete\" }}; \
        xkb_compatibility \"t\" {{ include \"complete\" }}; xkb_symbols \"t\" {{ {symbols}key <LCTL> {{[Control_L]}};key <LFSH> {{[Shift_L]}}; \
        modifier_map Control {{<LCTL>}};modifier_map Shift {{<LFSH>}}; }}; }};\0");
    // SAFETY: a new file in memory that nobody else owns. The assertion checks that it exists.
    let mut file = unsafe { let fd = libc::memfd_create(c"keymap".as_ptr(), libc::MFD_CLOEXEC); assert!(fd >= 0); File::from_raw_fd(fd) };
    file.write_all(map.as_bytes()).unwrap();

    let (handle, seat): (_, WlSeat) = (queue.handle(), globals.bind(&queue.handle(), 1..=7, ()).unwrap());
    let keyboard = globals.bind::<ZwpVirtualKeyboardManagerV1, _, _>(&handle, 1..=1, ()).unwrap().create_virtual_keyboard(&seat, &handle, ());
    keyboard.keymap(1, file.as_fd(), map.len() as u32);
    queue.roundtrip(&mut Nothing).unwrap();
    sleep(Duration::from_millis(200));
    let held: u32 = std::env::var("MODS").ok().and_then(|m| m.parse().ok()).unwrap_or(0);
    let control = held & 4 != 0;
    if control { keyboard.key(1, CONTROL, 1) }
    keyboard.modifiers(held, 0, 0, 0);
    for (time, (letter, down)) in text.chars().flat_map(|c| [(c, 1), (c, 0)]).enumerate() {
        keyboard.key(time as u32 * 5 + 2, keys[&letter], down);
        queue.roundtrip(&mut Nothing).unwrap();
        sleep(Duration::from_millis(6));
    }
    sleep(Duration::from_millis(200));
    keyboard.modifiers(0, 0, 0, 0);
    if control { keyboard.key(9999, CONTROL, 0) }
    keyboard.destroy();
    queue.roundtrip(&mut Nothing).unwrap();
}
