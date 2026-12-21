import AppKit
import Carbon.HIToolbox
import CoreGraphics

/// Sends real mouse and keyboard events.
enum Input {
    /// Marks our own events, so that only the user's physical Esc stops the agent.
    static let signature: Int64 = 0x5553_4543
    private static let source: CGEventSource? = {
        let source = CGEventSource(stateID: .combinedSessionState)
        source?.userData = signature
        source?.localEventsSuppressionInterval = 0
        return source
    }()

    enum Button: String {
        case left, right, middle
        var events: (down: CGEventType, up: CGEventType, button: CGMouseButton) {
            switch self {
            case .left: (.leftMouseDown, .leftMouseUp, .left)
            case .right: (.rightMouseDown, .rightMouseUp, .right)
            case .middle: (.otherMouseDown, .otherMouseUp, .center)
            }
        }
    }

    private static func mouse(_ type: CGEventType, _ point: CGPoint, _ button: CGMouseButton = .left,
                              clicks: Int = 1, flags: CGEventFlags = []) {
        let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: button)
        event?.setIntegerValueField(.mouseEventClickState, value: Int64(clicks))
        event?.flags = flags
        event?.post(tap: .cghidEventTap)
    }

    static func move(to point: CGPoint) async {
        mouse(.mouseMoved, point)
        await pause(0.05)
    }

    static func click(_ point: CGPoint, button: Button, count: Int, flags: CGEventFlags) async {
        await move(to: point)
        let events = button.events
        for number in 1...count {
            mouse(events.down, point, events.button, clicks: number, flags: flags)
            await pause(0.04)
            mouse(events.up, point, events.button, clicks: number, flags: flags)
            await pause(0.06)
        }
    }

    static func drag(from start: CGPoint, to end: CGPoint) async {
        await move(to: start)
        mouse(.leftMouseDown, start)
        await pause(0.12)
        for step in 1...20 {
            let part = Double(step) / 20
            mouse(.leftMouseDragged, CGPoint(x: start.x + (end.x - start.x) * part, y: start.y + (end.y - start.y) * part))
            await pause(0.015)
        }
        await pause(0.12)
        mouse(.leftMouseUp, end)
    }

    static func scroll(at point: CGPoint, dx: Int, dy: Int) async {
        await move(to: point)
        let steps = max(abs(dx), abs(dy))
        for _ in 0..<steps {
            let event = CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 2,
                                wheel1: Int32(dy.signum() * 3), wheel2: Int32(dx.signum() * 3), wheel3: 0)
            event?.post(tap: .cghidEventTap)
            await pause(0.03)
        }
    }

    static func press(_ stroke: KeyStroke) async {
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: source, virtualKey: stroke.code, keyDown: down)
            event?.flags = stroke.flags
            event?.post(tap: .cghidEventTap)
            await pause(0.03)
        }
    }

    /// Types one character by its Unicode value, so the active keyboard layout does not matter.
    static func type(_ character: Character) async {
        switch character {
        case "\n", "\r\n": await press(KeyStroke(code: CGKeyCode(kVK_Return), flags: []))
        case "\t": await press(KeyStroke(code: CGKeyCode(kVK_Tab), flags: []))
        default:
            let units = Array(String(character).utf16)
            for down in [true, false] {
                let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)
                event?.flags = []
                event?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                event?.post(tap: .cghidEventTap)
            }
            await pause(0.012)
        }
    }

    /// True while a password field has the keyboard.
    /// Time since the last mouse or keyboard event.
    static var idleSeconds: Double {
        CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: CGEventType(rawValue: ~0)!)
    }

    static var isSecureField: Bool { IsSecureEventInputEnabled() }

    /// The lock is system-wide, so the password field can be in another app than the front one.
    static var secureOwner: String {
        let session = CGSessionCopyCurrentDictionary() as? [String: Any]
        let pid = session?["kCGSSessionSecureInputPID"] as? pid_t
        return pid.flatMap { NSRunningApplication(processIdentifier: $0)?.localizedName } ?? "some app"
    }
}
