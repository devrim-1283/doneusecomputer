import AppKit
import SwiftUI

/// Which ring the mouse is on. Its card lies over the box in a window of its own, so the box keeps its size.
@MainActor final class HoverCards: ObservableObject {
    enum Kind { case context, limits }
    @Published private(set) var shown: Kind?
    /// The rings themselves, asked for their place on the screen when a card opens.
    private let rings = NSMapTable<NSString, NSView>.strongToWeakObjects()
    private var closing: Task<Void, Never>?

    func register(_ view: NSView, for kind: Kind) { rings.setObject(view, forKey: "\(kind)" as NSString) }
    func place(of kind: Kind) -> CGRect? {
        guard let ring = rings.object(forKey: "\(kind)" as NSString), let window = ring.window else { return nil }
        return window.convertToScreen(ring.convert(ring.bounds, to: nil))
    }

    func open(_ kind: Kind) {
        closing?.cancel()
        if shown != kind { shown = kind }
    }
    func stay() { closing?.cancel() }
    /// A short wait, so the mouse can cross from the ring to the card.
    func leave() {
        closing?.cancel()
        closing = Task { [weak self] in
            await pause(0.2)
            if !Task.isCancelled { self?.shown = nil }
        }
    }
    func close() {
        closing?.cancel()
        if shown != nil { shown = nil }
    }
}

struct HoverCardView: View {
    @ObservedObject var hub: Hub
    @ObservedObject var cards: HoverCards
    let onSize: (CGSize) -> Void

    var body: some View {
        card.padding(14).frame(width: 312).fixedSize(horizontal: false, vertical: true)
            .modifier(Surface(material: .thickMaterial))
            .background(HoverArea { $0 ? cards.stay() : cards.leave() })
            .onGeometryChange(for: CGSize.self) { $0.size } action: { onSize($0) }
    }

    @ViewBuilder private var card: some View {
        if cards.shown == .context, let use = hub.context {
            ContextDetail(use: use) { cards.close(); hub.startNewChat() }
        } else if cards.shown == .limits, let limits = hub.limits {
            LimitsDetail(limits: limits)
        }
    }
}

/// SwiftUI's own hover needs an active app, and this one never is.
struct HoverArea: NSViewRepresentable {
    var onAppear: (NSView) -> Void = { _ in }
    let onHover: (Bool) -> Void

    func makeNSView(context: Context) -> Tracker { Tracker() }
    func updateNSView(_ view: Tracker, context: Context) {
        view.onHover = onHover
        onAppear(view)
    }

    final class Tracker: NSView {
        var onHover: (Bool) -> Void = { _ in }
        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            trackingAreas.forEach(removeTrackingArea)
            addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self))
        }
        override func mouseEntered(with event: NSEvent) { onHover(true) }
        override func mouseExited(with event: NSEvent) { onHover(false) }
    }
}
