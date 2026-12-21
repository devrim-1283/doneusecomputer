import Foundation

/// stdio <-> unix socket pipe. It holds no logic, so the permissions stay with the signed app and not with
/// whichever terminal or editor started the MCP client.
enum Bridge {
    static func run() -> Never {
        signal(SIGPIPE, SIG_IGN)
        guard let fd = connectStartingApp() else {
            FileHandle.standardError.write(Data("usecomputer: UseComputer.app did not start.\n".utf8))
            exit(1)
        }
        let token = ProcessInfo.processInfo.environment["USECOMPUTER_AGENT"] ?? ""
        _ = UnixSocket.writeAll(fd, JSON.line(["hello": token]))
        Thread.detachNewThread {
            UnixSocket.readChunks(STDIN_FILENO) { _ = UnixSocket.writeAll(fd, $0) }
            shutdown(fd, SHUT_WR)
        }
        UnixSocket.readChunks(fd) { _ = UnixSocket.writeAll(STDOUT_FILENO, $0) }
        exit(0)
    }

    private static func connectStartingApp() -> Int32? {
        if let fd = UnixSocket.connect(Paths.socket) { return fd }
        let bundle = Bundle.main.bundlePath
        guard bundle.hasSuffix(".app") else { return nil }
        let open = Process()
        open.executableURL = URL(fileURLWithPath: "/usr/bin/open")
        open.arguments = ["-g", bundle]
        try? open.run()
        for _ in 0..<50 {
            usleep(200_000)
            if let fd = UnixSocket.connect(Paths.socket) { return fd }
        }
        return nil
    }
}
