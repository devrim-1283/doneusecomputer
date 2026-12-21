import AppKit
import ScreenCaptureKit

/// Maps between screenshot pixels, which the model sees, and global screen points, which macOS uses.
struct ScreenFrame: Equatable {
    let id: CGDirectDisplayID
    let bounds: CGRect
    let maxEdge: Int

    var scale: Double { min(1, Double(maxEdge) / max(bounds.width, bounds.height)) }
    var width: Int { Int((bounds.width * scale).rounded()) }
    var height: Int { Int((bounds.height * scale).rounded()) }

    func point(x: Double, y: Double) throws -> CGPoint {
        guard (0..<Double(width)).contains(x), (0..<Double(height)).contains(y) else {
            throw ToolError("(\(Int(x)), \(Int(y))) is outside the \(width)x\(height) screenshot.")
        }
        return CGPoint(x: bounds.minX + x / scale, y: bounds.minY + y / scale)
    }

    func pixel(_ point: CGPoint) -> (x: Int, y: Int) {
        (Int(((point.x - bounds.minX) * scale).rounded()), Int(((point.y - bounds.minY) * scale).rounded()))
    }
}

enum Screen {
    static func frames(maxEdge: Int) -> [ScreenFrame] {
        var ids = [CGDirectDisplayID](repeating: 0, count: 16)
        var count: UInt32 = 0
        CGGetActiveDisplayList(16, &ids, &count)
        return ids.prefix(Int(count)).map { ScreenFrame(id: $0, bounds: CGDisplayBounds($0), maxEdge: maxEdge) }
    }

    static var isLocked: Bool {
        let session = CGSessionCopyCurrentDictionary() as? [String: Any]
        return session?["CGSSessionScreenIsLocked"] as? Bool ?? false
    }

    /// The picture stays in memory and is never written to disk.
    /// `hidden` apps are left out of the picture, so the model never sees their windows.
    static func capture(_ frame: ScreenFrame, region: CGRect?, hidden: Set<String>) async throws -> Data {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let display = content.displays.first(where: { $0.displayID == frame.id }) else {
            throw ToolError("That display is no longer connected.")
        }
        let own = ProcessInfo.processInfo.processIdentifier
        let excluded = content.applications.filter { $0.processID == own || hidden.contains($0.bundleIdentifier) }
        let config = SCStreamConfiguration()
        config.width = frame.width
        config.height = frame.height
        if let region {
            config.sourceRect = CGRect(x: region.minX / frame.scale, y: region.minY / frame.scale,
                                       width: region.width / frame.scale, height: region.height / frame.scale)
            let zoom = Double(frame.maxEdge) / max(region.width, region.height)
            config.width = Int(region.width * zoom)
            config.height = Int(region.height * zoom)
        }
        let filter = SCContentFilter(display: display, excludingApplications: excluded, exceptingWindows: [])
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        let bitmap = NSBitmapImageRep(cgImage: image)
        guard let jpeg = bitmap.representation(using: .jpeg, properties: [.compressionFactor: 0.55]) else {
            throw ToolError("The screenshot could not be encoded.")
        }
        return jpeg
    }
}
