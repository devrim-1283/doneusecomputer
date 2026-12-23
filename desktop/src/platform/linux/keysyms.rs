//! X keysyms, the numbers both display servers use for what a key means.
use crate::platform::Modifier;

/// Layouts use old names for some letters and Unicode names for others.
pub fn symbols(character: char) -> Vec<u32> {
    let old = match character { 'ş' => 0x1ba, 'Ş' => 0x1aa, 'ğ' => 0x2bb, 'Ğ' => 0x2ab, 'ı' => 0x2b9, 'İ' => 0x2a9, _ => 0 };
    let point = character as u32;
    let modern = if (0x20..0x7f).contains(&point) || (0xa0..0x100).contains(&point) { point } else { 0x0100_0000 | point };
    if old == 0 { vec![modern] } else { vec![old, modern] }
}
pub fn modifier_symbol(modifier: Modifier) -> u32 { match modifier { Modifier::Shift => 0xffe1, Modifier::Ctrl => 0xffe3, Modifier::Alt => 0xffe9, Modifier::Super => 0xffeb } }
pub fn named_symbol(name: &str) -> u32 {
    const NAMES: [(&str, u32); 15] = [("return", 0xff0d), ("tab", 0xff09), ("space", 0x20), ("backspace", 0xff08), ("delete", 0xffff), ("insert", 0xff63),
        ("esc", 0xff1b), ("left", 0xff51), ("up", 0xff52), ("right", 0xff53), ("down", 0xff54), ("home", 0xff50), ("end", 0xff57), ("pageup", 0xff55), ("pagedown", 0xff56)];
    NAMES.iter().find(|(n, _)| *n == name).map(|(_, s)| *s).unwrap_or_else(|| 0xffbd + name[1..].parse::<u32>().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn knows_key_symbols() {
        assert_eq!((named_symbol("f1"), named_symbol("f12"), named_symbol("esc")), (0xffbe, 0xffc9, 0xff1b));
        assert_eq!((symbols('a'), symbols('ş'), symbols('€')), (vec![0x61], vec![0x1ba, 0x0100_015f], vec![0x0100_20ac]));
    }
}
