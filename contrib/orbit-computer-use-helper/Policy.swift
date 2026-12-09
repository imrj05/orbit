import Darwin
import Foundation

enum Operation: String, Decodable, CaseIterable {
    case snapshot, record, buttons, press

    init?(arguments: [String]) {
        guard arguments.count == 2 else { return nil }
        self.init(rawValue: arguments[1])
    }
}

enum Refusal: Error { case unavailable, cancelled, changed, blocked }

// What an autonomous (serve) session may do to an app. `nil` from `Policy.level` is never.
enum Level: String { case view, click, full }

enum Policy {
    static let jpegLimit = 256 * 1024
    static let buttonLimit = 32
    static let recordingSeconds = 30

    struct Rules: Decodable {
        // Only an explicit JSON true opts in. Legacy files have no enabled key.
        let enabled: Bool?
        let blocked: [Operation]
        let version: Int?
        let autonomous: [String]?

        init(enabled: Bool?, blocked: [Operation], version: Int? = nil, autonomous: [String]? = nil) {
            self.enabled = enabled; self.blocked = blocked; self.version = version; self.autonomous = autonomous
        }

        static let capabilities = ["app", "screen", "clipboard"]
        // Autonomous capabilities ride on the master switch; legacy files list none.
        func allowsAutonomous(_ cap: String) -> Bool { enabled == true && autonomous?.contains(cap) == true }
        func allows(_ op: Operation) -> Bool { enabled == true && !blocked.contains(op) }
        // App control screenshots (Screen Recording) and clicks through AX (Accessibility).
        var needsScreen: Bool { Operation.allCases.contains(where: allows) || allowsAutonomous("app") }
        var needsAccessibility: Bool { allows(.buttons) || allows(.press) || allowsAutonomous("app") }
    }

    static let directory = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".orbit-pi")

    static func load(directory: URL = directory) throws -> Rules {
        let dir = open(directory.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        guard dir >= 0 else { if errno == ENOENT { return Rules(enabled: false, blocked: []) }; throw Refusal.blocked }
        defer { close(dir) }
        let fd = openat(dir, "computer-use-permissions.json", O_RDONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC)
        guard fd >= 0 else { if errno == ENOENT { return Rules(enabled: false, blocked: []) }; throw Refusal.blocked }
        let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        var info = stat()
        let limit = 4096
        guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG, (1...Int64(limit)).contains(info.st_size),
              let data = try? file.read(upToCount: limit + 1), data.count == info.st_size,
              !data.contains(0), data.first(where: { ![9, 10, 13, 32].contains($0) }) == 0x7b,
              let rules = try? JSONDecoder().decode(Rules.self, from: data) else { throw Refusal.blocked }
        // Foundation ignores extra keys, coalesces duplicates and accepts trailing commas.
        // Neither separator can occur inside a valid key or operation name. Count the
        // expected separators from decoded fields (an explicit null is not a missing key).
        let fields = 1 + (rules.enabled == nil ? 0 : 1) + (rules.version == nil ? 0 : 1) + (rules.autonomous == nil ? 0 : 1)
        guard rules.version == nil || rules.version == 2,
              rules.autonomous?.allSatisfy(Rules.capabilities.contains) ?? true,
              data.count(where: { $0 == 0x3a }) == fields,
              data.count(where: { $0 == 0x2c }) == fields - 1 + max(0, rules.blocked.count - 1) + max(0, (rules.autonomous?.count ?? 0) - 1) else { throw Refusal.blocked }
        return rules
    }

    // Passing this gate never substitutes for interactive consent.
    static func requireUnblocked(_ op: Operation, directory: URL = directory) throws {
        guard try load(directory: directory).allows(op) else { throw Refusal.blocked }
    }

    // Never let a title/label inject another line, terminal escape or bidi override
    // into a consent prompt or the tool result. Reject rather than truncate actions.
    static func plain(_ s: String, bytes: Int) -> Bool {
        !s.isEmpty && s.utf8.count <= bytes && !s.trimmingCharacters(in: .whitespaces).isEmpty &&
        !s.unicodeScalars.contains { [.control, .format, .lineSeparator, .paragraphSeparator].contains($0.properties.generalCategory) }
    }

    static func eligible(bundle: String, name: String, executable: String, operation: Operation = .press) -> Bool {
        guard plain(bundle, bytes: 255), plain(name, bytes: 128), !executable.isEmpty else { return false }
        let id = bundle.lowercased()
        // System policy, authentication, consent, settings, and helper processes
        // must never become targets. Opt ordinary Apple apps in, not agents out.
        if id.hasPrefix("com.apple.") && !["com.apple.textedit", "com.apple.preview", "com.apple.calculator", "com.apple.finder", "com.apple.safari", "com.apple.notes"].contains(id) { return false }
        // Orbit is matched by its own identities, never by the word "orbit": an
        // unrelated app named, say, Orbital stays a normal target.
        let program = executable.split(separator: "/").last.map { $0.lowercased() } ?? ""
        // An Orbit window can be reviewed visually, but never automate its approvals.
        if ["dev.orbit.pi", "dev.orbit.pi.alpha"].contains(id) || program == "orbit-pi" {
            return operation == .snapshot || operation == .record
        }
        // Nothing else of Orbit's (this helper included) is ever a target.
        if id.hasPrefix("dev.orbit.") || program == "orbit-computer-use" || name.lowercased() == "orbit computer use" { return false }
        let identity = [id, name.lowercased(), executable.lowercased()].joined(separator: " ")
        return !["securityagent", "authorizationhost", "securityui", "usernotificationcenter", "coreauth", "secremote", "authorizationui", "system settings", "system preferences", "loginwindow", "passwords.app"].contains(where: identity.contains)
    }

    static func dimensions(_ size: CGSize) throws -> (Int, Int) {
        let edge = max(size.width, size.height)
        guard size.width.isFinite, size.height.isFinite, min(size.width, size.height) >= 2 else { throw Refusal.changed }
        let scale = min(1, 1280 / edge)
        return (max(2, Int(size.width * scale) / 2 * 2), max(2, Int(size.height * scale) / 2 * 2))
    }

    // Bundle ids, lower-cased. Browsers are look-only; terminals and IDEs take left clicks
    // only. These two tables are the spec's and are checked before the `eligible` opt-in,
    // so Terminal and Xcode (com.apple.*) land at click rather than never.
    static let viewApps: Set<String> = ["com.apple.safari", "com.google.chrome", "org.mozilla.firefox", "com.microsoft.edgemac",
                                        "company.thebrowser.browser", "com.brave.browser", "com.kagi.kagimacos"]
    static let clickApps: Set<String> = ["com.apple.terminal", "com.googlecode.iterm2", "dev.warp.warp-stable", "com.mitchellh.ghostty",
                                         "net.kovidgoyal.kitty", "com.github.wez.wezterm", "com.microsoft.vscode",
                                         "com.todesktop.230313mzl4w4u92", "dev.zed.zed", "com.apple.dt.xcode"]
    static let clickPrefixes = ["com.jetbrains."]
    static let neverApps: Set<String> = ["com.apple.keychainaccess", "com.apple.passwords"]

    static func level(bundle: String, name: String, executable: String) -> Level? {
        // Explicit view/click lists win over `eligible` (Terminal and Xcode are click, not never).
        guard plain(bundle, bytes: 255), plain(name, bytes: 128), !executable.isEmpty else { return nil }
        let id = bundle.lowercased()
        let program = executable.split(separator: "/").last.map { $0.lowercased() } ?? ""
        // Orbit, its helper and the credential stores are never targets, whatever the tables say.
        if id.hasPrefix("dev.orbit.") || program == "orbit-pi" || program == "orbit-computer-use" || neverApps.contains(id) { return nil }
        if viewApps.contains(id) { return .view }
        if clickApps.contains(id) || clickPrefixes.contains(where: id.hasPrefix) { return .click }
        return eligible(bundle: bundle, name: name, executable: executable, operation: .press) ? .full : nil
    }

    // Two window frames are the same geometry when they agree at whole-point precision.
    static func sameFrame(_ a: CGRect, _ b: CGRect) -> Bool {
        let parts = [a.origin.x, a.origin.y, a.size.width, a.size.height, b.origin.x, b.origin.y, b.size.width, b.size.height]
        guard parts.allSatisfy(\.isFinite) else { return false }
        return parts[0..<4].map { $0.rounded() } == parts[4..<8].map { $0.rounded() }
    }

    // `x`/`y` are points inside the window as it was at screenshot time. Any move or
    // resize since then (at whole-point precision) voids them: the agent re-screenshots.
    static func mapPoint(x: Double, y: Double, shot: CGRect, now: CGRect) throws -> CGPoint {
        guard sameFrame(shot, now), x.isFinite, y.isFinite,
              x >= 0, y >= 0, x < now.size.width, y < now.size.height else { throw Refusal.changed }
        return CGPoint(x: now.origin.x + x, y: now.origin.y + y)
    }
}
