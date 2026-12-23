//! Keymaps for the virtual keyboard. Shortcuts use the user's own layout, because many apps look at the place of a key.
//! Text gets a keymap made for it, so every character can be typed on every layout.
use super::keysyms::symbols;
use crate::base::*;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use xkbcommon_dl::{xkb_compose_compile_flags, xkb_compose_feed_result, xkb_compose_state, xkb_compose_state_flags, xkb_compose_status, xkb_context_flags, xkb_keymap,
                   xkb_keymap_compile_flags, xkb_keymap_format, xkb_rule_names, xkb_state, xkb_state_component, xkbcommon_compose_option, xkbcommon_option};

/// xkb counts keys from 8, the kernel and Wayland from 0. Everything outside this file uses the numbers of the kernel.
const OFFSET: u32 = 8;
pub const RETURN: u32 = 28;
pub const TAB: u32 = 15;
/// Only keys that carry a character on a real keyboard. Browsers treat some of the others specially
/// whatever they type, and Hyprland finds its own shortcuts, Esc among them, by the place of the key.
fn printing() -> impl Iterator<Item = u32> { (2..=13).chain(16..=27).chain(30..=41).chain(43..=53) }

/// A compiled layout: its text for the compositor, and for every key its symbols without and with Shift.
pub struct Layout { pub text: String, keys: Vec<(u32, [u32; 2])> }
impl Layout {
    pub fn compile([layout, variant, options, model, rules]: &[String; 5]) -> Res<Layout> {
        let problem = || format!("The keyboard layout \"{layout}\" could not be read.");
        let xkb = xkbcommon_option().ok_or("libxkbcommon is missing.")?;
        let [layout, variant, options, model, rules] = [layout, variant, options, model, rules].map(|t| CString::new(t.as_str()).unwrap_or_default());
        let names = xkb_rule_names { rules: rules.as_ptr(), model: model.as_ptr(), layout: layout.as_ptr(), variant: variant.as_ptr(), options: options.as_ptr() };
        // SAFETY: every pointer is checked before use, and what xkbcommon hands out is copied before it is released.
        unsafe {
            let context = (xkb.xkb_context_new)(xkb_context_flags::XKB_CONTEXT_NO_FLAGS);
            if context.is_null() { return Err(problem()) }
            let map = (xkb.xkb_keymap_new_from_names)(context, &names, xkb_keymap_compile_flags::XKB_KEYMAP_COMPILE_NO_FLAGS);
            (xkb.xkb_context_unref)(context);
            if map.is_null() { return Err(problem()) }
            let text = (xkb.xkb_keymap_get_as_string)(map, xkb_keymap_format::XKB_KEYMAP_FORMAT_TEXT_V1);
            let read = (!text.is_null()).then(|| Layout { text: CStr::from_ptr(text).to_string_lossy().into_owned(), keys: Self::keys(map) });
            libc::free(text as *mut libc::c_void);
            (xkb.xkb_keymap_unref)(map);
            read.ok_or_else(problem)
        }
    }
    /// SAFETY: `map` must be a live keymap.
    unsafe fn keys(map: *mut xkb_keymap) -> Vec<(u32, [u32; 2])> {
        let Some(xkb) = xkbcommon_option() else { return Vec::new() };
        let symbol = |key: u32, level: u32| unsafe {
            let mut list = std::ptr::null();
            if (xkb.xkb_keymap_key_get_syms_by_level)(map, key, 0, level, &mut list) == 1 { *list } else { 0 }
        };
        let (first, last) = unsafe { ((xkb.xkb_keymap_min_keycode)(map), (xkb.xkb_keymap_max_keycode)(map)) };
        (first.max(OFFSET)..=last).map(|key| (key - OFFSET, [symbol(key, 0), symbol(key, 1)])).collect()
    }
    /// The key for a symbol and whether it needs Shift. A key that has it without Shift wins.
    pub fn find(&self, wanted: &[u32]) -> Option<(u32, bool)> {
        [0, 1].into_iter().find_map(|level| self.keys.iter().find(|(_, s)| wanted.contains(&s[level])).map(|(key, _)| (*key, level == 1)))
    }
}

/// A keymap for the start of `text`, the key of each character, and how many characters it covers.
pub fn for_text(text: &[char]) -> Res<(String, HashMap<char, u32>, usize)> {
    let mut keys = HashMap::from([('\n', RETURN), ('\t', TAB)]);
    let mut free = printing();
    let mut covered = 0;
    for character in text {
        if !keys.contains_key(character) {
            if character.is_control() { return Err(format!("Character {:#x} cannot be typed. Use `key` for keys.", *character as u32)) }
            let Some(key) = free.next() else { break };
            keys.insert(*character, key);
        }
        covered += 1;
    }
    let name = |c: char| match c { '\n' => 0xff0d, '\t' => 0xff09, c => symbols(c).pop().unwrap_or(0) };
    let mut all: Vec<(u32, char)> = keys.iter().map(|(c, k)| (*k, *c)).collect();
    all.sort();
    let codes: String = all.iter().map(|(k, _)| format!("<K{k}> = {};\n", k + OFFSET)).collect();
    let signs: String = all.iter().map(|(k, c)| format!("key <K{k}> {{ [ {:#x} ] }};\n", name(*c))).collect();
    let map = format!("xkb_keymap {{\nxkb_keycodes \"text\" {{\nminimum = 8;\nmaximum = 255;\n{codes}}};\nxkb_types \"text\" {{ include \"complete\" }};\n\
        xkb_compatibility \"text\" {{ include \"complete\" }};\nxkb_symbols \"text\" {{\n{signs}}};\n}};\n");
    Ok((map, keys, covered))
}

/// Reads what the user types into the chat box, dead keys included. The compositor sends the keymap and key numbers only.
pub struct Reader { state: *mut xkb_state, map: *mut xkb_keymap, compose: *mut xkb_compose_state }
/// A key press: its symbol, the text it types, and whether it repeats while held.
pub struct Pressed { pub symbol: u32, pub text: String, pub repeats: bool }

impl Reader {
    pub fn new(keymap: &[u8]) -> Option<Reader> {
        let xkb = xkbcommon_option()?;
        let keymap = CString::new(keymap.split(|b| *b == 0).next()?).ok()?;
        // SAFETY: every pointer is checked before use. State and keymap are released in `drop`, the rest here.
        unsafe {
            let context = (xkb.xkb_context_new)(xkb_context_flags::XKB_CONTEXT_NO_FLAGS);
            if context.is_null() { return None }
            let map = (xkb.xkb_keymap_new_from_string)(context, keymap.as_ptr(), xkb_keymap_format::XKB_KEYMAP_FORMAT_TEXT_V1, xkb_keymap_compile_flags::XKB_KEYMAP_COMPILE_NO_FLAGS);
            let mut compose = std::ptr::null_mut();
            if let Some(xkb) = xkbcommon_compose_option() {
                let locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().filter_map(|n| std::env::var(n).ok()).find(|v| !v.is_empty()).unwrap_or_else(|| "C".into());
                let locale = CString::new(locale).unwrap_or_default();
                let table = (xkb.xkb_compose_table_new_from_locale)(context, locale.as_ptr(), xkb_compose_compile_flags::XKB_COMPOSE_COMPILE_NO_FLAGS);
                if !table.is_null() {
                    compose = (xkb.xkb_compose_state_new)(table, xkb_compose_state_flags::XKB_COMPOSE_STATE_NO_FLAGS);
                    (xkb.xkb_compose_table_unref)(table);
                }
            }
            (xkb.xkb_context_unref)(context);
            let state = if map.is_null() { std::ptr::null_mut() } else { (xkb.xkb_state_new)(map) };
            let reader = Reader { state, map, compose };
            (!state.is_null()).then_some(reader)
        }
    }
    pub fn modifiers(&mut self, held: u32, latched: u32, locked: u32, layout: u32) {
        // SAFETY: `state` is valid as long as `self` is.
        if let Some(xkb) = xkbcommon_option() { unsafe { (xkb.xkb_state_update_mask)(self.state, held, latched, locked, 0, 0, layout); } }
    }
    pub fn is_held(&self, modifier: &CStr) -> bool {
        // SAFETY: as above, and the name is a C string.
        xkbcommon_option().is_some_and(|xkb| unsafe { (xkb.xkb_state_mod_name_is_active)(self.state, modifier.as_ptr(), xkb_state_component::XKB_STATE_MODS_EFFECTIVE) == 1 })
    }
    pub fn symbol(&self, key: u32) -> u32 {
        // SAFETY: as above.
        xkbcommon_option().map_or(0, |xkb| unsafe { (xkb.xkb_state_key_get_one_sym)(self.state, key + OFFSET) })
    }
    pub fn press(&mut self, key: u32) -> Pressed {
        let symbol = self.symbol(key);
        let Some(xkb) = xkbcommon_option() else { return Pressed { symbol, text: String::new(), repeats: false } };
        // SAFETY: both functions write at most the given size and end the text with a zero.
        let read = |fill: &dyn Fn(*mut std::ffi::c_char, usize) -> i32| {
            let mut bytes = [0u8; 64];
            fill(bytes.as_mut_ptr().cast(), bytes.len());
            CStr::from_bytes_until_nul(&bytes).map_or(String::new(), |t| t.to_string_lossy().into_owned())
        };
        let mut text = read(&|to, size| unsafe { (xkb.xkb_state_key_get_utf8)(self.state, key + OFFSET, to, size) });
        if let Some(compose) = xkbcommon_compose_option().filter(|_| !self.compose.is_null()) {
            // SAFETY: `compose` was checked and is valid as long as `self` is.
            let status = unsafe {
                if (compose.xkb_compose_state_feed)(self.compose, symbol) == xkb_compose_feed_result::XKB_COMPOSE_FEED_ACCEPTED { (compose.xkb_compose_state_get_status)(self.compose) }
                else { xkb_compose_status::XKB_COMPOSE_NOTHING }
            };
            match status {
                xkb_compose_status::XKB_COMPOSE_COMPOSED => text = read(&|to, size| unsafe { (compose.xkb_compose_state_get_utf8)(self.compose, to, size) }),
                xkb_compose_status::XKB_COMPOSE_COMPOSING | xkb_compose_status::XKB_COMPOSE_CANCELLED => text.clear(),
                xkb_compose_status::XKB_COMPOSE_NOTHING => {}
            }
        }
        text.retain(|c| !c.is_control());
        Pressed { symbol, text, repeats: unsafe { (xkb.xkb_keymap_key_repeats)(self.map, key + OFFSET) == 1 } }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: nobody else holds these pointers, and xkbcommon accepts null for the first two.
        unsafe {
            if let Some(xkb) = xkbcommon_option() { (xkb.xkb_state_unref)(self.state); (xkb.xkb_keymap_unref)(self.map) }
            if let Some(compose) = xkbcommon_compose_option().filter(|_| !self.compose.is_null()) { (compose.xkb_compose_state_unref)(self.compose) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn chars(text: &str) -> Vec<char> { text.chars().collect() }

    #[test] fn gives_every_character_a_key_of_its_own() {
        let text = chars("Merhaba ğüş\n€你");
        let (map, keys, covered) = for_text(&text).unwrap();
        assert_eq!((covered, keys[&'\n']), (text.len(), RETURN));
        assert_eq!(keys.values().collect::<std::collections::HashSet<_>>().len(), keys.len());
        assert!(map.contains("0x1004f60") && map.contains("0x10020ac"), "{map}");
    }
    #[test] fn splits_text_with_many_different_characters() {
        let text: Vec<char> = ('a'..='z').chain('A'..='Z').chain('0'..='9').collect();
        let (_, first, covered) = for_text(&text).unwrap();
        assert_eq!((covered, first.contains_key(&text[covered])), (47, false));
        assert_eq!(for_text(&text[covered..]).unwrap().2, text.len() - covered);
        assert!(for_text(&['\u{1b}']).is_err());
    }
    #[test] fn finds_keys_on_the_layout_of_the_user() {
        let layout = |name: &str| Layout::compile(&[name, "", "", "", ""].map(String::from));
        // Machines that only build may lack xkbcommon or its layouts.
        let (Ok(us), Ok(tr)) = (layout("us"), layout("tr")) else { return eprintln!("skipped: no keyboard layouts here") };
        assert_eq!((us.find(&symbols('z')), us.find(&symbols('+'))), (Some((44, false)), Some((13, true))));
        // The Turkish layout has "i" where the American one has the apostrophe.
        assert_eq!((tr.find(&symbols('i')), tr.find(&symbols('ş')), tr.find(&symbols('你'))), (Some((40, false)), Some((39, false)), None));
        assert!(layout("no-such-layout").is_err() && us.text.starts_with("xkb_keymap"));
    }
    #[test] fn reads_what_the_user_types() {
        let Ok(tr) = Layout::compile(&["tr", "", "", "", ""].map(String::from)) else { return eprintln!("skipped: no keyboard layouts here") };
        let mut reader = Reader::new(tr.text.as_bytes()).unwrap();
        let (sh, _) = tr.find(&symbols('ş')).unwrap();
        assert_eq!((reader.press(sh).text, reader.is_held(c"Shift")), ("ş".into(), false));
        reader.modifiers(1, 0, 0, 0);
        assert_eq!((reader.press(sh).text, reader.is_held(c"Shift")), ("Ş".into(), true));
        reader.modifiers(4, 0, 0, 0);
        assert!(reader.is_held(c"Control") && reader.press(30).text.is_empty());
        assert!(Reader::new(b"nonsense").is_none());
    }
}
