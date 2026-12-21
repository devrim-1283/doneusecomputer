import SwiftUI

/// How much of the model's context the chat fills. Only the built-in agent reports it.
struct ContextUse: Equatable {
    var used: Int
    /// Unknown until Claude finishes its first answer.
    var window: Int?

    var share: Double? { window.map { min(1, Double(used) / Double(max($0, 1))) } }
    var isNearlyFull: Bool { (share ?? 0) >= 0.8 }
    var long: String { window.map { "\(Self.count(used)) / \(Self.count($0)) token" } ?? "\(Self.count(used)) token" }

    static func count(_ tokens: Int) -> String {
        if tokens < 1000 { return "\(tokens)" }
        if tokens < 1_000_000 { return "\(tokens / 1000) bin" }
        let millions = String(format: "%.1f", Double(tokens / 100_000) / 10)
        return millions.replacingOccurrences(of: ".0", with: "").replacingOccurrences(of: ".", with: ",") + " milyon"
    }

    /// Everything the last request sent plus the answer, because the answer is part of the next request.
    static func used(in assistant: [String: Any]) -> Int? {
        guard let usage = (assistant["message"] as? [String: Any])?["usage"] as? [String: Any] else { return nil }
        let keys = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"]
        let total = keys.reduce(0) { $0 + (usage[$1] as? Int ?? 0) }
        return total > 0 ? total : nil
    }
    /// A result can list helper models too, so the chat's own model is looked up by name.
    static func window(in result: [String: Any], model: String?) -> Int? {
        let models = result["modelUsage"] as? [String: [String: Any]] ?? [:]
        let own = model.flatMap { models[$0] } ?? (models.count == 1 ? models.values.first : nil)
        return own?["contextWindow"] as? Int
    }
}

struct ContextDetail: View {
    let use: ContextUse
    let onNewChat: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Sohbet hafızası").font(.system(size: 12, weight: .semibold))
                Spacer()
                Text(use.long).font(.system(size: 12)).monospacedDigit().foregroundStyle(.secondary)
            }
            GaugeBar(share: use.share ?? 0, warns: use.isNearlyFull)
            HStack(alignment: .firstTextBaseline) {
                Text(use.isNearlyFull ? "Dolmak üzere. Yeni iş için yeni sohbet aç." : "En çok ekran görüntüleri yer tutar.")
                    .font(.system(size: 12)).foregroundStyle(.secondary)
                Spacer(minLength: 8)
                Button("Yeni sohbet", action: onNewChat).controlSize(.small)
            }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 14).fill(Color.primary.opacity(0.06)))
    }
}
