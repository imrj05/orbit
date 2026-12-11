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

// One key press: a US ANSI virtual key code plus CGEventFlags raw bits.
struct KeyStroke: Equatable { let keyCode: UInt16; let flags: UInt64 }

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
        // App control screenshots (Screen Recording) and clicks through AX (Accessibility);
        // full-screen control captures the display and posts events (both again).
        var needsScreen: Bool { Operation.allCases.contains(where: allows) || allowsAutonomous("app") || allowsAutonomous("screen") }
        var needsAccessibility: Bool { allows(.buttons) || allows(.press) || allowsAutonomous("app") || allowsAutonomous("screen") }
        // Full-screen control's listen-only tap (Esc Esc, pause on a real mouse movement).
        var needsInputMonitoring: Bool { allowsAutonomous("screen") }
        // App and full-screen control post clicks and keys (filed under Accessibility, but it can lag).
        var needsPostEvents: Bool { allowsAutonomous("app") || allowsAutonomous("screen") }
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

    // The live preview: ~5 fps, JPEG at 0.6 then once at 0.4, a frame over the cap is dropped,
    // and a full policy/console re-check every `previewAuditFrames` frames.
    static let previewEdge: CGFloat = 960
    static let previewFPS: Int32 = 5
    static let previewJPEGLimit = 192 * 1024
    static let previewQualities: [Double] = [0.6, 0.4]
    static let previewAuditFrames = 25

    // A `preview_start` reads the preview generation before its first await. Capture may
    // start only while it is unchanged: a `preview_stop` or a newer start that landed
    // during the await bumped it and wins.
    static func previewStartCurrent(token: Int, generation: Int) -> Bool { token == generation }

    // The `preview_stopped` reason owed for a `preview_start` that failed with `error` (a
    // serve error code, or "console" for a locked or switched-away console), so the host
    // stops waiting on a stream that never began. None when a stop or newer start took
    // over (the host asked for that) or the start was cancelled.
    static func previewStartStop(error: String, superseded: Bool) -> String? {
        guard !superseded, error != "cancelled" else { return nil }
        switch error {
        case "blocked": return "blocked"
        case "console": return "console"
        default: return "window_gone" // closed, minimized, another Space, not running, capture failed
        }
    }

    // Preview pixel size for a window of `window` points: the longest edge becomes
    // min(960, 2x the window's), aspect kept, each side rounded down and at least 1.
    // `nil` for a zero, negative, NaN or infinite size.
    static func previewSize(_ window: CGSize) -> CGSize? {
        let (w, h) = (window.width, window.height)
        guard w.isFinite, h.isFinite, w > 0, h > 0 else { return nil }
        let edge = max(w, h)
        let target = min(previewEdge, edge * 2)
        // Multiply before dividing so 1440x900 lands on exactly 600, not 599.99….
        func side(_ v: CGFloat) -> CGFloat { v == edge ? target : max(1, (v * target / edge).rounded(.down)) }
        return CGSize(width: side(w), height: side(h))
    }

    // Full-screen control's screenshot: the display's longest edge becomes min(1600, its
    // pixel edge), aspect kept, each side rounded down and at least 1. `nil` for a zero,
    // negative or non-finite size or scale.
    static let screenEdge: CGFloat = 1600
    static let screenJPEGLimit = 384 * 1024

    static func screenSize(points: CGSize, scale: CGFloat) -> CGSize? {
        let (w, h) = (points.width, points.height)
        guard w.isFinite, h.isFinite, scale.isFinite, w > 0, h > 0, scale > 0 else { return nil }
        let edge = max(w, h)
        let target = min(screenEdge, (edge * max(1, scale)).rounded(.down))
        func side(_ v: CGFloat) -> CGFloat { v == edge ? target : max(1, (v * target / edge).rounded(.down)) }
        return CGSize(width: side(w), height: side(h))
    }

    // Whether full-screen control may post `action` with the frontmost app at `front` and
    // the app owning the window under the target point at `underPointer`. `nil` is never
    // (Orbit, the helper, auth UI, no app at all). Full control never lifts a level: a
    // `move` only needs neither to be never; any view app refuses everything else; a click
    // app allows a plain left click and scroll; only full on both sides allows the rest.
    static func screenAllows(front: Level?, underPointer: Level?, action: ScreenAction) -> Bool {
        guard let front, let underPointer else { return false }
        if action == .move { return true }
        func permits(_ level: Level) -> Bool {
            switch level {
            case .view: false
            case .click: action == .leftClick || action == .scroll
            case .full: true
            }
        }
        return permits(front) && permits(underPointer)
    }

    // Why full-control keys or text are refused, if they are. Keys go to the app owning the
    // system-wide focused element (a panel of another process can hold key focus while the
    // frontmost app is unchanged), so that app must allow `action` as well as the frontmost
    // app. Refused only because of the app under the pointer is reported apart, so the host
    // can say "move the pointer" rather than "that app is protected".
    enum KeyRefusal: Equatable { case protectedApp, pointerOverProtected }

    static func keysRefusal(front: Level?, underPointer: Level?, focusOwner: Level?, action: ScreenAction) -> KeyRefusal? {
        guard screenAllows(front: front, underPointer: front, action: action),
              screenAllows(front: focusOwner, underPointer: focusOwner, action: action) else { return .protectedApp }
        return screenAllows(front: front, underPointer: underPointer, action: action) ? nil : .pointerOverProtected
    }

    // Why a full-control pointer event is refused, if it is, with each app's `Standing`.
    // An app another chat holds is never, and says so. Orbit in front (approving the card
    // brings it there) does not refuse a move, a click or a scroll on its own: those go to
    // the app under the pointer, which alone decides (a click into it activates it); keys
    // and text would land in Orbit, so they are refused as `orbitInFront`.
    enum ScreenRefusal: Equatable { case protectedApp, orbitInFront, heldByOtherChat }

    static func screenRefusal(front: Standing, underPointer: Standing, action: ScreenAction) -> ScreenRefusal? {
        if front == .held || underPointer == .held { return .heldByOtherChat }
        if front == .orbit {
            if action == .type || action == .key { return .orbitInFront }
            return screenAllows(front: underPointer.level, underPointer: underPointer.level, action: action) ? nil : .protectedApp
        }
        return screenAllows(front: front.level, underPointer: underPointer.level, action: action) ? nil : .protectedApp
    }

    // `keysRefusal` with each app's `Standing`: an app another chat holds anywhere (front,
    // pointer, key focus) is `heldByOtherChat`; Orbit in front is `orbitInFront`.
    enum KeysRefusal: Equatable { case protectedApp, pointerOverProtected, orbitInFront, heldByOtherChat }

    static func keysRefusal(front: Standing, underPointer: Standing, focusOwner: Standing, action: ScreenAction) -> KeysRefusal? {
        if [front, underPointer, focusOwner].contains(.held) { return .heldByOtherChat }
        if front == .orbit { return .orbitInFront }
        switch keysRefusal(front: front.level, underPointer: underPointer.level, focusOwner: focusOwner.level, action: action) {
        case .protectedApp: return .protectedApp
        case .pointerOverProtected: return .pointerOverProtected
        case nil: return nil
        }
    }

    // System shortcuts full control never presses, whatever app is in front: Spotlight,
    // Force Quit, log out, lock screen, screenshots and the app switcher. A combo matches
    // when it is that key with at least those modifiers (cmd+shift+tab is still cmd+tab).
    static let reservedShortcuts: [KeyStroke] = [
        KeyStroke(keyCode: 49, flags: 0x100000), // cmd+space
        KeyStroke(keyCode: 53, flags: 0x100000 | 0x80000), // cmd+alt+esc
        KeyStroke(keyCode: 12, flags: 0x100000 | 0x20000), // cmd+shift+q (and cmd+alt+shift+q)
        KeyStroke(keyCode: 12, flags: 0x100000 | 0x40000), // ctrl+cmd+q
        KeyStroke(keyCode: 20, flags: 0x100000 | 0x20000), // cmd+shift+3
        KeyStroke(keyCode: 21, flags: 0x100000 | 0x20000), // cmd+shift+4
        KeyStroke(keyCode: 23, flags: 0x100000 | 0x20000), // cmd+shift+5
        KeyStroke(keyCode: 48, flags: 0x100000), // cmd+tab
        KeyStroke(keyCode: 96, flags: 0x100000), // cmd+f5 (VoiceOver; alt+cmd+f5, Accessibility shortcuts)
    ]

    static func reservedShortcut(_ stroke: KeyStroke) -> Bool {
        reservedShortcuts.contains { $0.keyCode == stroke.keyCode && stroke.flags & $0.flags == $0.flags }
    }

    // `eventSourceUserData` on every event the helper posts ("ORBI"), so the watch tap
    // can tell its own input from the person's.
    static let eventMarker: Int64 = 0x4F524249

    static let clipboardLimit = 100_000

    // The general pasteboard's paste-privacy setting for this helper (AppKit's
    // `NSPasteboard.AccessBehavior`, mirrored so this file stays Foundation-only).
    enum PasteAccess { case systemDefault, ask, alwaysAllow, alwaysDeny, unknown }

    // Whether a programmatic clipboard read goes through without the system asking the
    // person (a prompt would stall the serve loop). `nil` is an OS without paste privacy
    // (before 15.4). On macOS 26 and later the default asks on programmatic access, so only
    // an explicit Always Allow reads; on 15.4–15.x the default still reads silently.
    static func clipboardReadAllowed(_ access: PasteAccess?, defaultAsks: Bool) -> Bool {
        switch access {
        case nil, .alwaysAllow: true
        case .systemDefault: !defaultAsks
        case .ask, .alwaysDeny, .unknown: false
        }
    }

    // Clipboard text either way: at most 100 000 UTF-16 code units; empty is allowed.
    static func clipboardText(_ text: String?) throws -> String {
        guard let text, text.utf16.count <= clipboardLimit else { throw Refusal.unavailable }
        return text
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

    // A zoom's output size for `region` (window points) inside a window of `size`: the
    // longest edge is min(1280, 2x the region's longest edge), even, at least 2. A region
    // that is not wholly inside the window (or not finite, or under a point) is refused.
    static func zoomDimensions(_ region: CGRect, in size: CGSize) throws -> (Int, Int) {
        let parts = [region.origin.x, region.origin.y, region.size.width, region.size.height, size.width, size.height]
        guard parts.allSatisfy(\.isFinite), region.origin.x >= 0, region.origin.y >= 0,
              region.size.width >= 1, region.size.height >= 1,
              region.origin.x + region.size.width <= size.width, region.origin.y + region.size.height <= size.height else { throw Refusal.unavailable }
        let edge = max(region.size.width, region.size.height)
        let scale = min(2 * edge, 1280) / edge
        return (max(2, Int(region.size.width * scale) / 2 * 2), max(2, Int(region.size.height * scale) / 2 * 2))
    }

    static let maxKeyCombos = 16

    // US ANSI virtual key codes (kVK_*), as literals so this file stays Foundation-only.
    static let keyCodes: [String: UInt16] = [
        "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11,
        "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "o": 31, "u": 32, "i": 34, "p": 35,
        "l": 37, "j": 38, "k": 40, "n": 45, "m": 46,
        "1": 18, "2": 19, "3": 20, "4": 21, "6": 22, "5": 23, "9": 25, "7": 26, "8": 28, "0": 29,
        "=": 24, "-": 27, "]": 30, "[": 33, "'": 39, ";": 41, "\\": 42, ",": 43, "/": 44, ".": 47, "`": 50,
        "return": 36, "enter": 36, "tab": 48, "space": 49, "delete": 51, "backspace": 51,
        "escape": 53, "esc": 53, "forwarddelete": 117,
        "home": 115, "end": 119, "pageup": 116, "pagedown": 121,
        "left": 123, "right": 124, "down": 125, "up": 126,
        "f1": 122, "f2": 120, "f3": 99, "f4": 118, "f5": 96, "f6": 97,
        "f7": 98, "f8": 100, "f9": 101, "f10": 109, "f11": 103, "f12": 111,
    ]

    // CGEventFlags raw values: maskCommand, maskShift, maskAlternate, maskControl, maskSecondaryFn.
    static let modifierFlags: [String: UInt64] = [
        "cmd": 0x100000, "command": 0x100000, "shift": 0x20000, "alt": 0x80000, "option": 0x80000,
        "ctrl": 0x40000, "control": 0x40000, "fn": 0x800000,
    ]

    // "cmd+shift+s return" -> strokes. All or nothing: any bad token refuses the whole spec.
    static func parseKeys(_ spec: String) throws -> [KeyStroke] {
        let combos = spec.split(whereSeparator: { $0 == " " }).map(String.init)
        guard !combos.isEmpty, combos.count <= maxKeyCombos else { throw Refusal.unavailable }
        return try combos.map { combo in
            // A trailing "+" is the plus-less key name itself only if nothing else follows; none exists here.
            let parts = combo.lowercased().split(separator: "+", omittingEmptySubsequences: false).map(String.init)
            var flags: UInt64 = 0
            for mod in parts.dropLast() {
                guard let bit = modifierFlags[mod] else { throw Refusal.unavailable }
                flags |= bit
            }
            guard let name = parts.last, let code = keyCodes[name] else { throw Refusal.unavailable }
            return KeyStroke(keyCode: code, flags: flags)
        }
    }

    // Keys that commonly move keyboard focus to another element: tab, return/enter,
    // escape, space (presses a button, which may open a sheet), the arrows, home/end and
    // page up/down; and any combo with command or control (shortcuts that open windows,
    // sheets or fields). After posting one the helper waits `focusSettle` for the app to
    // move focus before it re-reads the focused element for the next secure check.
    static let focusMovingKeys: Set<UInt16> = [36, 48, 53, 49, 76, 123, 124, 125, 126, 115, 119, 116, 121]
    static let focusSettleMilliseconds = 40

    static func movesFocus(_ stroke: KeyStroke) -> Bool {
        let commandOrControl: UInt64 = 0x100000 | 0x40000
        return stroke.flags & commandOrControl != 0 || focusMovingKeys.contains(stroke.keyCode)
    }

    // True when any element on the chain (target, ancestors, focused element) is a secure field.
    static func isSecure(chain: [(role: String?, subrole: String?)]) -> Bool {
        chain.contains { $0.role == "AXSecureTextField" || $0.subrole == "AXSecureTextField" }
    }

    static let secureAncestors = 5

    // `start` and at most `levels` of its ancestors, nearest first. Nothing for no start.
    static func lineage<T>(_ start: T?, levels: Int = secureAncestors, parent: (T) -> T?) -> [T] {
        guard var current = start else { return [] }
        var chain = [current]
        for _ in 0..<max(0, levels) {
            guard let next = parent(current) else { break }
            chain.append(next); current = next
        }
        return chain
    }

    // Whether an app at `level` may take `action`. Mirrors the host's Rust `Action`.
    static func permits(_ level: Level, _ action: Action) -> Bool {
        switch action {
        case .observe: true
        case .click: level != .view
        case .interact, .focus: level == .full
        }
    }

    // A validated click: button, click count and modifier flags.
    struct ClickSpec: Equatable {
        let right: Bool
        let count: Int
        let flags: UInt64

        // A plain left single/double click is Click-level; anything else is Interact.
        var action: Action { right || flags != 0 ? .interact : .click }
    }

    // Defaults: left, 1, no modifiers. Unknown button, count outside 1–2 or an unknown
    // modifier refuses the whole click.
    static func clickSpec(button: String?, count: Int?, modifiers: [String]?) throws -> ClickSpec {
        let right: Bool
        switch button ?? "left" {
        case "left": right = false
        case "right": right = true
        default: throw Refusal.unavailable
        }
        let count = count ?? 1
        guard (1...2).contains(count), (modifiers?.count ?? 0) <= modifierFlags.count else { throw Refusal.unavailable }
        var flags: UInt64 = 0
        for name in modifiers ?? [] {
            guard let bit = modifierFlags[name.lowercased()] else { throw Refusal.unavailable }
            flags |= bit
        }
        return ClickSpec(right: right, count: count, flags: flags)
    }

    static let typeLimit = 2000

    // Typed text: not empty, at most 2000 UTF-16 code units.
    static func typeText(_ text: String?) throws -> String {
        guard let text, !text.isEmpty, text.utf16.count <= typeLimit else { throw Refusal.unavailable }
        return text
    }

    static let repeatRange = 1...50

    static func keyRepeat(_ value: Int?) throws -> Int {
        let n = value ?? 1
        guard repeatRange.contains(n) else { throw Refusal.unavailable }
        return n
    }

    static let scrollLimit = 2000.0

    // A scroll delta in points, clamped to ±2000 and rounded. Non-finite is refused.
    static func scrollDelta(_ value: Double?) throws -> Int32 {
        let v = value ?? 0
        guard v.isFinite else { throw Refusal.unavailable }
        return Int32(min(scrollLimit, max(-scrollLimit, v)).rounded())
    }

    static let dragSteps = 10

    // The dragged-event points from `from` to `to`: `steps` evenly spaced, the last one `to`.
    static func dragPoints(from: CGPoint, to: CGPoint, steps: Int = dragSteps) -> [CGPoint] {
        guard steps > 0 else { return [] }
        return (1...steps).map { i in
            let t = Double(i) / Double(steps)
            return i == steps ? to : CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t)
        }
    }

    static let menuDepth = 1...6
    static let menuItemBytes = 128

    // A menu path: 1–6 plain titles, each at most 128 bytes.
    static func menuPath(_ path: [String]?) throws -> [String] {
        guard let path, menuDepth.contains(path.count), path.allSatisfy({ plain($0, bytes: menuItemBytes) }) else { throw Refusal.unavailable }
        return path
    }

    // Where the one process allowed to drive `serve` lives, read from this helper's own
    // executable path. Anything else on the machine (pi's `bash` above all) could start the
    // helper, so `serve` answers only to the Orbit that ships it:
    //  - packaged: `<Host>.app/Contents/Helpers/<Helper>.app/Contents/MacOS/<exe>` answers to
    //    the main executable of `<Host>.app` (its name comes from the host's Info.plist);
    //  - development (`OUT_DIR/Helpers`, Cargo's `<target>/<profile>/build/orbit-pi-<hash>/out`):
    //    answers to `<target>/<profile>/orbit-pi`.
    // Any other layout has no host and is refused.
    enum HostLocation: Equatable {
        case app(bundle: String)
        case executable(String)
    }

    static func hostLocation(helperExecutable path: String) -> HostLocation? {
        let parts = (path as NSString).standardizingPath.split(separator: "/", omittingEmptySubsequences: true).map(String.init)
        // …/<Helper>.app/Contents/MacOS/<exe>
        guard parts.count >= 7, parts[parts.count - 2] == "MacOS", parts[parts.count - 3] == "Contents",
              parts[parts.count - 4].hasSuffix(".app"), parts[parts.count - 5] == "Helpers" else { return nil }
        let above = Array(parts[..<(parts.count - 5)])
        func absolute(_ components: [String]) -> String { "/" + components.joined(separator: "/") }
        if above.count >= 2, above[above.count - 1] == "Contents", above[above.count - 2].hasSuffix(".app") {
            return .app(bundle: absolute(Array(above.dropLast())))
        }
        if above.count >= 5, above[above.count - 1] == "out", above[above.count - 2].hasPrefix("orbit-pi-"),
           above[above.count - 3] == "build" {
            return .executable(absolute(Array(above.dropLast(3)) + ["orbit-pi"]))
        }
        return nil
    }
}

// One full-screen control event, for `Policy.screenAllows`.
enum ScreenAction { case leftClick, otherClick, type, key, scroll, move }

// An app as full control sees it: its access level, Orbit itself (or this helper), an app
// another chat holds, or never (no app, auth UI, anything not identifiable).
enum Standing: Equatable {
    case app(Level), orbit, held, never

    // The level `screenAllows` takes: nil for everything but an app.
    var level: Level? {
        if case .app(let level) = self { return level }
        return nil
    }
}

// Esc Esc: true on the second Escape key-down within 0.5 s of the first. Any other key
// in between starts over, and a detection starts over too (a third Esc is a new first).
struct EscapeDetector {
    static let window: TimeInterval = 0.5
    private var last: TimeInterval?

    mutating func keyDown(isEscape: Bool, at time: TimeInterval) -> Bool {
        guard isEscape else { last = nil; return false }
        if let last, time >= last, time - last <= Self.window {
            self.last = nil
            return true
        }
        last = time
        return false
    }
}

// After the watch starts or the person presses Resume, their hand is still on the mouse
// (they just clicked the badge or the card): motion within this grace is not a new pause.
// Esc Esc is never held back.
extension Policy {
    static let motionGrace: Duration = .seconds(1)

    static func pauseCounts(at now: ContinuousClock.Instant, quietFrom: ContinuousClock.Instant?) -> Bool {
        guard let quietFrom else { return true }
        return now - quietFrom >= motionGrace || now < quietFrom
    }
}

// A real mouse movement: true once at least 8 points of motion the helper did not cause
// add up within 0.25 s. Every event (ours too) moves the anchor the next distance is
// measured from, so the pointer jumping to where the helper clicked never counts.
struct MotionDetector {
    static let distance: CGFloat = 8
    static let window: TimeInterval = 0.25
    private var anchor: CGPoint?
    private var steps: [(time: TimeInterval, distance: CGFloat)] = []

    mutating func moved(to point: CGPoint, at time: TimeInterval, ours: Bool) -> Bool {
        guard point.x.isFinite, point.y.isFinite, time.isFinite else { return false }
        defer { anchor = point }
        guard !ours, let anchor else { return false }
        let step = hypot(point.x - anchor.x, point.y - anchor.y)
        steps.removeAll { time - $0.time > Self.window || $0.time > time }
        if step > 0 { steps.append((time, step)) }
        guard steps.reduce(0, { $0 + $1.distance }) >= Self.distance else { return false }
        steps.removeAll()
        return true
    }
}

// What a command does to an app, for the level check (the host's Rust `Action`).
enum Action { case observe, click, interact, focus }

// The elements of the latest `find`, by id. A `find` starts a new generation for one
// window; an id from any other generation or window is stale and never resolves to
// whatever now sits at that index.
struct ElementTable<T> {
    private var generation = 0
    private var window: UInt32?
    private var elements: [T] = []

    static var limit: Int { 50 }

    mutating func reset(window: UInt32) -> Int {
        generation += 1
        self.window = window
        elements = []
        return generation
    }

    mutating func add(_ e: T) -> Int {
        elements.append(e)
        return elements.count - 1
    }

    func lookup(id: Int, generation: Int, window: UInt32) throws -> T {
        guard let current = self.window, current == window, generation == self.generation,
              elements.indices.contains(id) else { throw Refusal.changed }
        return elements[id]
    }
}
