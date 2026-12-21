import SwiftUI

/// How much of the Claude plan is used. Claude Code reports it; asking costs no quota.
struct Limits: Equatable {
    struct Window: Equatable {
        let share: Double
        let resets: Date?
        /// A window that has reset since the last report is empty again.
        func now(_ date: Date = Date()) -> Double { resets.map { $0 <= date } == true ? 0 : min(1, max(0, share)) }
    }
    let fiveHours: Window
    let week: Window?

    static let request: [String: Any] = ["type": "control_request", "request_id": "usage", "request": ["subtype": "get_usage"]]

    /// Two messages carry the same numbers: the answer to `request` (percent, ISO dates) and the event that comes with
    /// every turn (fractions, epoch seconds).
    init?(_ message: [String: Any]) {
        let answer = (message["response"] as? [String: Any])?["response"] as? [String: Any]
        let event = message["rate_limit_info"] as? [String: Any]
        guard let source = (answer?["rate_limits"] ?? event?["unifiedWindows"]) as? [String: Any] else { return nil }
        let scale: Double = answer == nil ? 1 : 100
        guard let five = Self.window(source["five_hour"], scale) else { return nil }
        fiveHours = five
        week = Self.window(source["seven_day"], scale)
    }

    private static func window(_ raw: Any?, _ scale: Double) -> Window? {
        guard let raw = raw as? [String: Any], let used = raw["utilization"] as? Double else { return nil }
        let date = (raw["resetsAt"] as? Double).map { Date(timeIntervalSince1970: $0) }
            ?? (raw["resets_at"] as? String).flatMap { ISO8601DateFormatter().date(from: $0) }
        return Window(share: used / scale, resets: date)
    }
}

/// The ring and bar that the context and the plan limits share.
struct GaugeRing: View {
    let share: Double
    let warns: Bool
    var size: CGFloat = 13

    var body: some View {
        ZStack {
            Circle().stroke(Color.primary.opacity(0.18), lineWidth: 2.5)
            Circle().trim(from: 0, to: max(0.03, share))
                .stroke(warns ? Tint.waiting : Color.primary.opacity(0.75), style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: size, height: size)
        .frame(width: 24, height: 24).contentShape(Rectangle())
    }
}

struct GaugeBar: View {
    let share: Double
    let warns: Bool

    var body: some View {
        GeometryReader { area in
            ZStack(alignment: .leading) {
                Capsule().fill(Color.primary.opacity(0.14))
                Capsule().fill(warns ? Tint.waiting : Color.primary.opacity(0.75))
                    .frame(width: max(5, area.size.width * share))
            }
        }
        .frame(height: 5).accessibilityHidden(true)
    }
}

struct LimitsDetail: View {
    static let warnsAt = 0.9
    let limits: Limits

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            row("5 saatlik limit", limits.fiveHours, "HH.mm")
            if let week = limits.week { row("Haftalık limit", week, "EEEE HH.mm") }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 14).fill(Color.primary.opacity(0.06)))
    }

    private func row(_ name: String, _ window: Limits.Window, _ format: String) -> some View {
        let share = window.now()
        return VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(name).font(.system(size: 12, weight: .semibold))
                Spacer()
                Text("%\(Int(share * 100)) kullanıldı").font(.system(size: 12)).monospacedDigit().foregroundStyle(.secondary)
            }
            GaugeBar(share: share, warns: share >= Self.warnsAt)
            if let resets = window.resets, resets > Date() {
                Text("Sıfırlanma: \(Self.text(resets, format))").font(.system(size: 12)).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
    }

    private static func text(_ date: Date, _ format: String) -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "tr_TR")
        formatter.dateFormat = format
        return formatter.string(from: date)
    }
}
