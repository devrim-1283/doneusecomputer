import SwiftUI

extension Tint {
    /// Blue that stays readable as text on the light and the dark box.
    static let command = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            ? NSColor(red: 0.45, green: 0.68, blue: 1, alpha: 1) : NSColor(red: 0.04, green: 0.34, blue: 0.85, alpha: 1)
    })
}

/// The list above the input while a command is being written.
struct CommandList: View {
    let commands: [SlashCommand]
    let selected: Int
    let choose: (SlashCommand) -> Void
    private let rowHeight: CGFloat = 40

    var body: some View {
        ScrollViewReader { reader in
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(Array(commands.enumerated()), id: \.element.id) { index, command in
                        Button { choose(command) } label: { row(command, index == selected) }
                            .buttonStyle(.plain).id(command.id)
                            .accessibilityLabel("Komut \(command.name). \(command.about)")
                            .accessibilityAddTraits(index == selected ? .isSelected : [])
                    }
                }
            }
            .frame(height: rowHeight * min(CGFloat(commands.count), 4.5))
            .onChange(of: selected) { _, index in
                if commands.indices.contains(index) { reader.scrollTo(commands[index].id) }
            }
        }
        .background(RoundedRectangle(cornerRadius: 12).fill(Color.primary.opacity(0.06)))
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    private func row(_ command: SlashCommand, _ isSelected: Bool) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            HStack(spacing: 6) {
                Text("/\(command.name)").font(.system(size: 13, weight: .semibold)).foregroundStyle(Tint.command)
                Text(command.hint).font(.system(size: 12)).foregroundStyle(.secondary)
            }
            Text(command.about).font(.system(size: 12)).foregroundStyle(.secondary)
        }
        .lineLimit(1).padding(.horizontal, 10)
        .frame(maxWidth: .infinity, minHeight: rowHeight, maxHeight: rowHeight, alignment: .leading)
        .background(isSelected ? Tint.command.opacity(0.18) : .clear).contentShape(Rectangle())
    }
}

enum CommandText {
    /// "/name" in blue, the rest as it is.
    static func colored(_ text: String) -> AttributedString {
        let length = 1 + (SlashCommand.token(in: text)?.count ?? 0)
        var name = AttributedString(String(text.prefix(length)))
        name.foregroundColor = Tint.command
        return name + AttributedString(String(text.dropFirst(length)))
    }
}
