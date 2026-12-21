import AppKit
import ApplicationServices

/// Reads labels and positions of on-screen controls. It backs up the screenshot when text is small or ambiguous.
enum Accessibility {
    struct Element { let role: String; let label: String; let value: String; let frame: CGRect; let focused: Bool }

    static func read(pid: pid_t, query: String?, limit: Int) -> [Element] {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 1)
        // Electron apps build their accessibility tree only after this is set.
        AXUIElementSetAttributeValue(app, "AXManualAccessibility" as CFString, kCFBooleanTrue)
        let deadline = Date().addingTimeInterval(4)
        var queue = [app], next = 0
        var found: [Element] = []
        while next < queue.count, found.count < limit, Date() < deadline {
            let node = queue[next]
            next += 1
            if let element = describe(node), matches(element, query) { found.append(element) }
            queue += children(node)
        }
        return found
    }

    /// The app whose control is really under the point.
    static func owner(at point: CGPoint) -> pid_t? {
        var element: AXUIElement?, pid: pid_t = 0
        guard AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(), Float(point.x), Float(point.y), &element) == .success,
              let element, AXUIElementGetPid(element, &pid) == .success else { return nil }
        return pid
    }

    private static func matches(_ element: Element, _ query: String?) -> Bool {
        guard let query, !query.isEmpty else { return true }
        let options: String.CompareOptions = [.caseInsensitive, .diacriticInsensitive]
        return [element.label, element.value, element.role].contains { $0.range(of: query, options: options) != nil }
    }

    private static func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
        var value: CFTypeRef?
        return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
    }

    private static func children(_ element: AXUIElement) -> [AXUIElement] {
        attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? []
    }

    private static func describe(_ element: AXUIElement) -> Element? {
        guard let frame = frame(element), frame.width > 1, frame.height > 1 else { return nil }
        let labels = [kAXTitleAttribute, kAXDescriptionAttribute, kAXPlaceholderValueAttribute, kAXHelpAttribute]
        let label = labels.lazy.compactMap { attribute(element, $0) as? String }.first { !$0.isEmpty } ?? ""
        let secret = attribute(element, kAXSubroleAttribute) as? String == kAXSecureTextFieldSubrole
        let value = secret ? "<hidden>" : text(attribute(element, kAXValueAttribute))
        guard !label.isEmpty || !value.isEmpty else { return nil }
        return Element(role: attribute(element, kAXRoleAttribute) as? String ?? "", label: String(label.prefix(200)),
                       value: String(value.prefix(300)), frame: frame,
                       focused: attribute(element, kAXFocusedAttribute) as? Bool ?? false)
    }

    private static func text(_ value: CFTypeRef?) -> String {
        if let string = value as? String { return string }
        return (value as? NSNumber)?.stringValue ?? ""
    }

    private static func frame(_ element: AXUIElement) -> CGRect? {
        var origin = CGPoint.zero, size = CGSize.zero
        guard let position = attribute(element, kAXPositionAttribute), CFGetTypeID(position) == AXValueGetTypeID(),
              let extent = attribute(element, kAXSizeAttribute), CFGetTypeID(extent) == AXValueGetTypeID(),
              AXValueGetValue(position as! AXValue, .cgPoint, &origin),
              AXValueGetValue(extent as! AXValue, .cgSize, &size) else { return nil }
        return CGRect(origin: origin, size: size)
    }
}
