import Carbon.HIToolbox
import CoreGraphics

struct KeyStroke: Equatable {
    let code: CGKeyCode
    let flags: CGEventFlags
}

enum Keys {
    private static let modifiers: [String: CGEventFlags] = [
        "cmd": .maskCommand, "command": .maskCommand, "meta": .maskCommand,
        "ctrl": .maskControl, "control": .maskControl,
        "alt": .maskAlternate, "option": .maskAlternate, "opt": .maskAlternate,
        "shift": .maskShift, "fn": .maskSecondaryFn,
    ]
    private static let named: [String: Int] = [
        "return": kVK_Return, "enter": kVK_Return, "tab": kVK_Tab, "space": kVK_Space,
        "backspace": kVK_Delete, "delete": kVK_Delete, "forwarddelete": kVK_ForwardDelete,
        "esc": kVK_Escape, "escape": kVK_Escape,
        "left": kVK_LeftArrow, "right": kVK_RightArrow, "up": kVK_UpArrow, "down": kVK_DownArrow,
        "home": kVK_Home, "end": kVK_End, "pageup": kVK_PageUp, "pagedown": kVK_PageDown,
        "f1": kVK_F1, "f2": kVK_F2, "f3": kVK_F3, "f4": kVK_F4, "f5": kVK_F5, "f6": kVK_F6,
        "f7": kVK_F7, "f8": kVK_F8, "f9": kVK_F9, "f10": kVK_F10, "f11": kVK_F11, "f12": kVK_F12,
    ]

    static func flags(_ names: [String]) throws -> CGEventFlags {
        try names.reduce(into: CGEventFlags()) { result, name in
            guard let flag = modifiers[name.lowercased()] else { throw ToolError("Unknown modifier: \(name)") }
            result.insert(flag)
        }
    }

    /// "cmd+shift+t", "return", "cmd++". `layout` maps a character to its key on the active keyboard.
    static func parse(_ text: String, layout: [Character: KeyStroke]) throws -> KeyStroke {
        var parts = text.split(separator: "+", omittingEmptySubsequences: false).map(String.init)
        if text == "+" || text.hasSuffix("++") { parts = parts.dropLast(2) + ["+"] }
        guard let key = parts.last, !key.isEmpty else { throw ToolError("No key given.") }
        let flags = try flags(Array(parts.dropLast()))
        if let code = named[key.lowercased()] { return KeyStroke(code: CGKeyCode(code), flags: flags) }
        let characters = Array(key.lowercased())
        guard characters.count == 1, let stroke = layout[characters[0]] else {
            throw ToolError("Unknown key: \(key). Use `type` for text.")
        }
        return KeyStroke(code: stroke.code, flags: flags.union(stroke.flags))
    }

    /// Reads the active layout, so shortcuts hit the right key on Turkish Q, Turkish F, AZERTY and so on.
    @MainActor static func currentLayout() -> [Character: KeyStroke] {
        guard let source = TISCopyCurrentKeyboardLayoutInputSource()?.takeRetainedValue(),
              let pointer = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) else { return [:] }
        let data = Unmanaged<CFData>.fromOpaque(pointer).takeUnretainedValue() as Data
        var result: [Character: KeyStroke] = [:]
        for shift in [true, false] {
            for code in 0..<UInt16(50) {
                guard let character = translate(code, shift: shift, data) else { continue }
                result[character] = KeyStroke(code: code, flags: shift ? .maskShift : [])
            }
        }
        return result
    }

    private static func translate(_ code: UInt16, shift: Bool, _ layout: Data) -> Character? {
        var dead: UInt32 = 0
        var length = 0
        var buffer = [UniChar](repeating: 0, count: 4)
        let status = layout.withUnsafeBytes { raw in
            UCKeyTranslate(raw.bindMemory(to: UCKeyboardLayout.self).baseAddress!, code, UInt16(kUCKeyActionDown),
                           shift ? UInt32(shiftKey >> 8) : 0, UInt32(LMGetKbdType()),
                           OptionBits(kUCKeyTranslateNoDeadKeysMask), &dead, 4, &length, &buffer)
        }
        guard status == noErr, length == 1 else { return nil }
        return String(utf16CodeUnits: buffer, count: length).first
    }
}
