import AppKit
import Combine
import SwiftUI

private final class ChatPanel: NSPanel {
    override var canBecomeKey: Bool { true }
}

private final class ChatHost<Content: View>: NSHostingView<Content> {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

/// The chat box: top right, above every window, on every space. It takes the keyboard without activating our app,
/// so the app the agent works in stays in front.
@MainActor final class Overlay: OverlayControl {
    private let panel: NSPanel
    private let hub: Hub
    private let cards = HoverCards()
    private let cardPanel = Overlay.floatingPanel(NSPanel.self, width: 312)
    private var watches: Set<AnyCancellable> = []
    private let draft = Draft()
    private lazy var ring = Ring()
    private let margin: CGFloat = 12

    init(hub: Hub, permissions: Permissions, onSettings: @escaping () -> Void) {
        self.hub = hub
        panel = Self.floatingPanel(ChatPanel.self, width: 340)
        panel.becomesKeyOnlyIfNeeded = true
        panel.isMovableByWindowBackground = true
        panel.title = "UseComputer"
        let view = ChatView(hub: hub, permissions: permissions, draft: draft, cards: cards, onSettings: onSettings) { [weak self] in self?.resize($0) }
        let host = ChatHost(rootView: view)
        host.sizingOptions = []
        panel.contentView = host
        place()
        hub.$box.map { $0 == .hidden }.removeDuplicates().sink { [panel, cards] hidden in
            if hidden { cards.close() }
            hidden ? panel.orderOut(nil) : panel.orderFrontRegardless()
        }.store(in: &watches)
        prepareCards()
        NotificationCenter.default.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.place() }
        }
    }

    private static func floatingPanel<Panel: NSPanel>(_ kind: Panel.Type, width: CGFloat) -> Panel {
        let panel = kind.init(contentRect: NSRect(x: 0, y: 0, width: width, height: 160),
                              styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.hidesOnDeactivate = false
        return panel
    }

    // MARK: Cards of the rings

    private func prepareCards() {
        cardPanel.becomesKeyOnlyIfNeeded = true
        cards.$shown.removeDuplicates().sink { [weak self] kind in
            // The new value arrives only after this call.
            DispatchQueue.main.async { self?.showCard(kind) }
        }.store(in: &watches)
    }

    private func showCard(_ kind: HoverCards.Kind?) {
        guard let kind, kind == cards.shown else { return cardPanel.orderOut(nil) }
        if kind == .limits { hub.refreshLimits() }
        // A window that is away does not lay out its content, so each card starts with a fresh view.
        let host = ChatHost(rootView: HoverCardView(hub: hub, cards: cards) { [weak self] in self?.placeCard($0) })
        cardPanel.contentView = host
        placeCard(host.fittingSize)
    }

    /// Below the ring in the header, above the ring next to the text field, and never outside the screen.
    private func placeCard(_ size: CGSize) {
        DispatchQueue.main.async { [self] in
            guard let kind = cards.shown, let ring = cards.place(of: kind), size.height > 30 else { return }
            let box = panel.frame, area = (panel.screen ?? NSScreen.screens.first)?.visibleFrame ?? box
            let wanted = kind == .context ? ring.minY - 6 - size.height : ring.maxY + 6
            let x = max(area.minX, box.maxX - 14 - size.width), y = min(max(area.minY, wanted), area.maxY - size.height)
            cardPanel.setFrame(NSRect(x: x, y: y, width: size.width, height: size.height), display: true)
            cardPanel.invalidateShadow()
            cardPanel.orderFrontRegardless()
        }
    }

    var isVisible: Bool { panel.isVisible }
    func toggle() { panel.isVisible ? hub.setBox(.hidden) : show() }
    func show() {
        if hub.box == .hidden { hub.setBox(.open) }
        panel.orderFrontRegardless()
        panel.makeKey()
    }

    private func place() {
        guard let area = NSScreen.screens.first?.visibleFrame else { return }
        panel.setFrameTopLeftPoint(NSPoint(x: area.maxX - panel.frame.width - margin, y: area.maxY - margin))
    }

    /// Grows downwards and to the left, so the top right corner stays where the user put it.
    private func resize(_ size: CGSize) {
        guard size.width > 0 else { return }
        DispatchQueue.main.async { [panel] in
            let old = panel.frame
            guard size != old.size else { return }
            panel.setFrame(NSRect(x: old.maxX - size.width, y: old.maxY - size.height, width: size.width, height: size.height),
                           display: true)
            panel.invalidateShadow()
        }
    }

    // MARK: OverlayControl

    var hasKeyboard: Bool { panel.isKeyWindow }
    func passThrough(_ on: Bool) {
        panel.ignoresMouseEvents = on
        cardPanel.ignoresMouseEvents = on
    }
    func mark(_ point: CGPoint) { ring.show(at: point) }

    /// Waits while the user is writing here, then hands the keyboard back to the front app.
    func yieldKeyboard() async throws {
        let limit = Date().addingTimeInterval(60)
        while panel.isKeyWindow, !draft.isEmpty, Date().timeIntervalSince(draft.changed) < 5 {
            guard Date() < limit else { throw ToolError("The user is writing in the chat box. Call chat_wait.") }
            await pause(0.2)
        }
        guard panel.isKeyWindow else { return }
        panel.orderOut(nil)
        panel.orderFrontRegardless()
        await pause(0.15)
    }
}

/// Shows the user where the agent clicks.
@MainActor private final class Ring {
    private let size: CGFloat = 46
    private let panel: NSPanel
    private let layer = CAShapeLayer()

    init() {
        panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: size, height: size),
                        styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.level = .screenSaver
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.ignoresMouseEvents = true
        panel.hidesOnDeactivate = false
        let view = NSView(frame: NSRect(x: 0, y: 0, width: size, height: size))
        view.wantsLayer = true
        layer.path = CGPath(ellipseIn: view.bounds.insetBy(dx: 5, dy: 5), transform: nil)
        layer.fillColor = NSColor(Tint.working).withAlphaComponent(0.18).cgColor
        layer.strokeColor = NSColor(Tint.working).cgColor
        layer.lineWidth = 3
        layer.opacity = 0
        view.layer?.addSublayer(layer)
        panel.contentView = view
    }

    func show(at point: CGPoint) {
        guard let height = NSScreen.screens.first?.frame.height else { return }
        panel.setFrameOrigin(NSPoint(x: point.x - size / 2, y: height - point.y - size / 2))
        panel.orderFrontRegardless()
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = 1
        fade.toValue = 0
        fade.duration = 0.9
        fade.timingFunction = CAMediaTimingFunction(name: .easeIn)
        layer.add(fade, forKey: "fade")
    }
}
