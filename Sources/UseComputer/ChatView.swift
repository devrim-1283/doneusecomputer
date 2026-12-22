import SwiftUI

/// The two states a user must tell apart from the corner of an eye: it is working, or it needs me.
enum Tint {
    static let working = Color(red: 0.16, green: 0.47, blue: 1.0)
    static let waiting = Color(red: 0.95, green: 0.58, blue: 0.08)
}

struct ChatView: View {
    @ObservedObject var hub: Hub
    @ObservedObject var permissions: Permissions
    @ObservedObject var draft: Draft
    let onSettings: () -> Void
    let onSize: (CGSize) -> Void
    @State private var showsContext = false
    @State private var showsLimits = false
    @State private var listHeight: CGFloat = 0
    @State private var selected = 0
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            header
            if !hub.collapsed { content }
        }
        .padding(14)
        .frame(width: hub.collapsed ? 250 : 340)
        .fixedSize(horizontal: false, vertical: true)
        .modifier(Surface())
        .onGeometryChange(for: CGSize.self) { $0.size } action: { onSize($0) }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
    }

    @ViewBuilder private var content: some View {
        if showsContext, let use = hub.context {
            ContextDetail(use: use) { showsContext = false; hub.startNewChat() }
        }
        if !permissions.complete { PermissionCard(permissions: permissions) }
        if !hub.items.isEmpty { messages } else if !hub.isWorking { examples }
        ForEach(hub.prompts.filter { !$0.options.isEmpty }) { prompt in
            PromptCard(prompt: prompt) { hub.choose(prompt, $0) }
        }
        if showsLimits, let limits = hub.limits { LimitsDetail(limits: limits) }
        if !suggestions.isEmpty { CommandList(commands: suggestions, selected: selected, choose: complete) }
        HStack(alignment: .bottom, spacing: 6) {
            input
            if let limits = hub.limits { limitsButton(limits) }
        }
    }

    // MARK: Header

    private var statusText: String {
        if hub.needsUser { return "Seni bekliyor" }
        if hub.stopped { return "Durduruldu" }
        if let status = hub.status { return status }
        if !hub.agentRunning, !hub.background.isEmpty { return "Arka planda" }
        return hub.isWorking ? "Düşünüyor" : "Hazır"
    }
    private var statusColor: Color {
        if hub.needsUser { return Tint.waiting }
        return hub.isWorking ? Tint.working : .secondary
    }

    private var header: some View {
        HStack(spacing: 8) {
            Circle().fill(statusColor).frame(width: 9, height: 9).accessibilityHidden(true)
            Text(statusText).font(.system(size: 13, weight: .semibold)).lineLimit(1)
                .accessibilityLabel("Durum: \(statusText)")
            Spacer(minLength: 4)
            if hub.isWorking {
                stopButton
            }
            if let use = hub.context { contextButton(use) }
            icon("eye.slash", "Sohbeti gizle. Menü çubuğundan geri gelir.") { hub.setBox(.hidden) }
            icon("gearshape", "Ayarlar", action: onSettings)
            icon(hub.collapsed ? "chevron.down" : "chevron.up", hub.collapsed ? "Sohbeti aç" : "Sohbeti küçült") { hub.collapsed.toggle() }
        }
    }

    /// The small box has no room for the word.
    private var stopButton: some View {
        Button { hub.stop() } label: {
            Group {
                if hub.collapsed { Image(systemName: "stop.fill").font(.system(size: 9)) } else { Text("Durdur").font(.system(size: 12, weight: .semibold)).fixedSize() }
            }
            .foregroundStyle(.white).padding(.horizontal, hub.collapsed ? 7 : 10).frame(height: 23)
            .background(Capsule().fill(Color(red: 0.80, green: 0.16, blue: 0.16)))
        }
        .buttonStyle(.plain).help("Durdur. Esc de durdurur.").accessibilityLabel("Durdur")
    }

    private func contextButton(_ use: ContextUse) -> some View {
        Button {
            showsContext = hub.collapsed || !showsContext
            hub.collapsed = false
        } label: { GaugeRing(share: use.share ?? 0, warns: use.isNearlyFull) }
            .buttonStyle(.plain).help("Sohbet hafızası: \(use.long)")
            .accessibilityLabel("Sohbet hafızası \(use.long)")
    }

    private func limitsButton(_ limits: Limits) -> some View {
        let share = limits.fiveHours.now()
        let warns = max(share, limits.week?.now() ?? 0) >= LimitsDetail.warnsAt
        return Button {
            showsLimits.toggle()
            hub.refreshLimits()
        } label: { GaugeRing(share: share, warns: warns, size: 18) }
            .buttonStyle(.plain).padding(.bottom, 3).help("Claude limiti, 5 saat ve haftalık")
            .accessibilityLabel("Claude limiti, 5 saatin yüzde \(Int(share * 100)) kadarı kullanıldı")
    }

    private func icon(_ symbol: String, _ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 12, weight: .semibold)).frame(width: 24, height: 24).contentShape(Rectangle())
        }
        .buttonStyle(.plain).help(label).accessibilityLabel(label)
    }

    // MARK: Messages

    private var examples: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Ne yapayım?").font(.system(size: 20, weight: .semibold))
            ForEach(["WhatsApp'ı aç, Ayşe'ye \"Yoldayım\" yaz", "Masaüstündeki ekran görüntülerini bir klasöre topla"], id: \.self) { text in
                Button { draft.text = text; focused = true } label: {
                    Text(text).font(.system(size: 13)).multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
                }
                .buttonStyle(.plain).foregroundStyle(.secondary)
            }
        }
    }

    private var messages: some View {
        ScrollViewReader { reader in
            ScrollView {
                VStack(alignment: .leading, spacing: 9) {
                    ForEach(hub.items) { MessageRow(item: $0).id($0.id) }
                }
                .frame(maxWidth: .infinity)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { listHeight = $0 }
            }
            .frame(height: min(listHeight, 280))
            .defaultScrollAnchor(.bottom)
            .onChange(of: hub.items.last?.id) { _, id in reader.scrollTo(id, anchor: .bottom) }
        }
    }

    // MARK: Input

    private var input: some View {
        HStack(alignment: .bottom, spacing: 8) {
            TextField(asked ? "Cevabını yaz" : "Bir şey iste", text: $draft.text, axis: .vertical)
                .textFieldStyle(.plain).font(.system(size: 13)).lineLimit(1...5)
                .foregroundStyle(showsCommand ? Color.clear : Color.primary)
                .overlay(alignment: .topLeading) {
                    // A text field has one color, so the command is drawn over it.
                    if showsCommand { Text(CommandText.colored(draft.text)).font(.system(size: 13)).allowsHitTesting(false).accessibilityHidden(true) }
                }
                .focused($focused).onSubmit(send)
                .onKeyPress(.downArrow) { move(1) }
                .onKeyPress(.upArrow) { move(-1) }
                .onKeyPress(.tab) { completeSelected() }
                .onChange(of: draft.text) { _, text in
                    selected = 0
                    if text == "/" { hub.refreshCommands() }
                }
                .padding(.vertical, 7)
            Button(action: send) {
                Image(systemName: "arrow.up").font(.system(size: 10, weight: .bold)).foregroundStyle(.white)
                    .frame(width: 21, height: 21).background(Circle().fill(draft.isEmpty ? Color.secondary.opacity(0.4) : Tint.working))
            }
            .buttonStyle(.plain).disabled(draft.isEmpty).padding(.bottom, 5).accessibilityLabel("Gönder")
        }
        .padding(.leading, 12).padding(.trailing, 6)
        .background(RoundedRectangle(cornerRadius: 16).fill(.background.opacity(0.65)))
        .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(inputBorder))
    }

    private var asked: Bool { hub.prompts.contains { $0.kind == .question } }

    private var inputBorder: Color {
        if asked { return Tint.waiting }
        return focused ? Tint.working : Color.primary.opacity(0.15)
    }

    // MARK: Commands

    private var suggestions: [SlashCommand] { SlashCommand.suggestions(for: draft.text, in: hub.commands) }

    /// Long texts wrap and scroll in the field, where the overlay could not follow.
    private var showsCommand: Bool {
        guard draft.text.count < 80, case .command = SlashCommand.read(draft.text, in: hub.commands) else { return false }
        return true
    }

    private func complete(_ command: SlashCommand) {
        draft.text = "/\(command.name) "
        focused = true
    }
    private func completeSelected() -> KeyPress.Result {
        guard suggestions.indices.contains(selected) else { return .ignored }
        complete(suggestions[selected])
        return .handled
    }
    private func move(_ step: Int) -> KeyPress.Result {
        guard !suggestions.isEmpty else { return .ignored }
        selected = min(max(0, selected + step), suggestions.count - 1)
        return .handled
    }

    /// Return finishes a half-written command first, so nothing runs that the user has not seen in full.
    private var returnCompletes: Bool {
        draft.text.hasPrefix("/") && !suggestions.isEmpty && (selected > 0 || !showsCommand)
    }

    private func send() {
        if returnCompletes { return _ = completeSelected() }
        let text = draft.text
        draft.text = ""
        hub.userSent(text)
    }
}

/// The text being written. The keyboard tools read it, so they do not type over the user.
@MainActor final class Draft: ObservableObject {
    @Published var text = "" { didSet { changed = Date() } }
    private(set) var changed = Date.distantPast
    var isEmpty: Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
}

private struct MessageRow: View {
    let item: ChatItem
    var body: some View {
        switch item.role {
        case .user:
            Text(item.text).font(.system(size: 13)).foregroundStyle(.white).textSelection(.enabled)
                .padding(.horizontal, 11).padding(.vertical, 7)
                .background(UnevenRoundedRectangle(topLeadingRadius: 14, bottomLeadingRadius: 14, bottomTrailingRadius: 4, topTrailingRadius: 14).fill(Tint.working))
                .frame(maxWidth: .infinity, alignment: .trailing).padding(.leading, 40)
                .accessibilityLabel("Sen: \(item.text)")
        case .command:
            Text(CommandText.colored(item.text)).font(.system(size: 13, weight: .medium)).textSelection(.enabled)
                .padding(.horizontal, 11).padding(.vertical, 7)
                .background(RoundedRectangle(cornerRadius: 14).fill(Tint.command.opacity(0.16)))
                .frame(maxWidth: .infinity, alignment: .trailing).padding(.leading, 40)
                .accessibilityLabel("Komut: \(item.text)")
        case .activity:
            Text(item.text).font(.system(size: 12, weight: .medium)).foregroundStyle(Tint.command).textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
        case .agent:
            Text(item.text).font(.system(size: 13)).textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading).padding(.trailing, 20)
        case .note:
            Text(item.text).font(.system(size: 12)).foregroundStyle(.secondary).textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private struct PromptCard: View {
    let prompt: Prompt
    let choose: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if prompt.kind == .approval { Text(prompt.title).font(.system(size: 13, weight: .semibold)) }
            if !prompt.detail.isEmpty {
                ScrollView { Text(prompt.detail).font(.system(size: 12)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading) }
                    .frame(maxHeight: 110).fixedSize(horizontal: false, vertical: true)
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) { buttons }
                VStack(alignment: .leading, spacing: 6) { buttons }
            }
        }
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 14).fill(Tint.waiting.opacity(0.16)))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(Tint.waiting.opacity(0.7)))
    }

    private var buttons: some View {
        ForEach(prompt.options, id: \.self) { option in
            Button(option) { choose(option) }.controlSize(.regular).lineLimit(1)
        }
    }
}

private struct PermissionCard: View {
    @ObservedObject var permissions: Permissions
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Mac'i kullanabilmem için izin gerekiyor").font(.system(size: 13, weight: .semibold))
            row("Erişilebilirlik", "Tıklamak ve yazmak için", permissions.control, permissions.askControl)
            row("Ekran kaydı", "Ekranı görmek için", permissions.screen, permissions.askScreen)
            if !permissions.screen {
                Button("Ekran iznini açtım, yeniden başlat", action: permissions.relaunch).controlSize(.small)
            }
        }
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 14).fill(Tint.waiting.opacity(0.16)))
    }

    private func row(_ name: String, _ reason: String, _ granted: Bool, _ ask: @escaping () -> Void) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 1) {
                Text(name).font(.system(size: 13))
                Text(reason).font(.system(size: 12)).foregroundStyle(.secondary)
            }
            Spacer()
            if granted { Text("Açık").font(.system(size: 12)).foregroundStyle(.secondary) } else { Button("İzin ver", action: ask).controlSize(.small) }
        }
    }
}

private struct Surface: ViewModifier {
    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: 22, style: .continuous)
        content.background(shape.fill(.regularMaterial)).clipShape(shape)
            .overlay(shape.strokeBorder(Color.primary.opacity(0.12)))
    }
}
