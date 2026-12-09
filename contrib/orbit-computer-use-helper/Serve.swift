import AppKit
@preconcurrency import ApplicationServices
import ScreenCaptureKit

// `orbit-computer-use serve`: a long-lived worker Orbit drives over stdin/stdout JSONL,
// one object per line. Orbit owns the grants and the approval card, so this mode never
// shows a consent dialog. It still re-checks the policy file, the app's level, the pid's
// identity and its own TCC grants before every command, and exits when stdin closes or
// the parent dies (the watchdog in `main`).

// The fixed wire error set. Nothing else is ever sent as `error`.
enum ServeError: String, Error {
    case notGranted = "not_granted", windowGone = "window_gone", permissionScreen = "permission_screen",
         permissionAX = "permission_ax", permissionEvents = "permission_events", blocked,
         unsupportedByApp = "unsupported_by_app", notRunning = "not_running", timeout, cancelled, `internal`

    init(_ error: any Error) {
        switch error {
        case let e as ServeError: self = e
        case Refusal.blocked: self = .blocked
        case Refusal.changed: self = .windowGone
        case Refusal.cancelled: self = .cancelled
        case is CancellationError: self = .cancelled
        default: self = .internal
        }
    }
}

// A parsed request. Plain values only, so it can cross from the reader thread.
struct ServeRequest: Sendable {
    let id: Int
    let cmd: String
    let app: String?
    let pid: pid_t?
    let bundle: String?
    let window: CGWindowID?
    let frame: CGRect?
    let x: Double?
    let y: Double?
    let target: Int?

    static let lineLimit = 64 * 1024

    init?(line: String) {
        guard line.utf8.count <= Self.lineLimit,
              let object = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any],
              let id = Self.integer(object["id"]), let cmd = object["cmd"] as? String else { return nil }
        self.id = id
        self.cmd = cmd
        app = object["app"] as? String
        pid = Self.integer(object["pid"]).flatMap { pid_t(exactly: $0) }
        bundle = object["bundle"] as? String
        window = Self.integer(object["window"]).flatMap { CGWindowID(exactly: $0) }
        if let parts = object["frame"] as? [Any], parts.count == 4 {
            let values = parts.compactMap(Self.number)
            frame = values.count == 4 ? CGRect(x: values[0], y: values[1], width: values[2], height: values[3]) : nil
        } else { frame = nil }
        x = Self.number(object["x"])
        y = Self.number(object["y"])
        target = Self.integer(object["target"])
    }

    // JSONSerialization hands booleans over as NSNumber too; never read one as a number.
    private static func number(_ value: Any?) -> Double? {
        guard let n = value as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(), n.doubleValue.isFinite else { return nil }
        return n.doubleValue
    }

    private static func integer(_ value: Any?) -> Int? {
        guard let d = number(value), d == d.rounded() else { return nil }
        return Int(exactly: d)
    }
}

// One serial queue owns stdout, so lines never interleave. A closed stdout raises
// SIGPIPE (default action) and ends the worker, which is what a gone Orbit should do.
enum ServeOutput {
    private static let queue = DispatchQueue(label: "dev.orbit.computer-use.serve.out")

    static func send(_ object: [String: Any]) {
        guard var data = try? JSONSerialization.data(withJSONObject: object, options: [.withoutEscapingSlashes]) else { return }
        data.append(0x0a)
        let line = data
        queue.sync {
            do { try FileHandle.standardOutput.write(contentsOf: line) } catch { exit(0) }
        }
    }

    static func result(_ id: Int, _ result: [String: Any]) { send(["id": id, "result": result]) }
    static func error(_ id: Int, _ error: ServeError) { send(["id": id, "error": error.rawValue]) }
}

// A window as the WindowServer reports it now (global top-left points, as AX and CGEvent use).
private struct LiveWindow {
    let id: CGWindowID
    let pid: pid_t
    let bounds: CGRect

    init?(_ info: [String: Any]) {
        guard let number = info[kCGWindowNumber as String] as? NSNumber, let owner = info[kCGWindowOwnerPID as String] as? NSNumber,
              let layer = info[kCGWindowLayer as String] as? NSNumber, layer.intValue == 0,
              info[kCGWindowIsOnscreen as String] as? Bool == true,
              let dict = info[kCGWindowBounds as String] as? NSDictionary,
              let bounds = CGRect(dictionaryRepresentation: dict as CFDictionary) else { return nil }
        id = number.uint32Value; pid = owner.int32Value; self.bounds = bounds
    }

    // On-screen windows, front to back.
    static func onScreen() -> [LiveWindow] {
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        return list.compactMap(LiveWindow.init)
    }

    static func find(_ id: CGWindowID, pid: pid_t) throws -> LiveWindow {
        guard let w = onScreen().first(where: { $0.id == id }), w.pid == pid else { throw ServeError.windowGone }
        return w
    }
}

private struct ResolvedApp {
    let app: NSRunningApplication
    let name: String
    let bundle: String
    let level: Level

    init(_ app: NSRunningApplication) throws {
        guard !app.isTerminated, app.activationPolicy == .regular, app.processIdentifier > 1, app.processIdentifier != getpid(),
              let bundle = app.bundleIdentifier, let name = app.localizedName,
              let executable = app.executableURL?.resolvingSymlinksInPath().path else { throw ServeError.unsupportedByApp }
        guard let level = Policy.level(bundle: bundle, name: name, executable: executable) else { throw ServeError.blocked }
        self.app = app; self.name = name; self.bundle = bundle; self.level = level
    }

    // The pid must still be the app Orbit granted: same bundle id, still a regular app.
    static func verify(pid: pid_t?, bundle: String?) throws -> ResolvedApp {
        guard let pid, let bundle else { throw ServeError.internal }
        guard let app = NSRunningApplication(processIdentifier: pid), app.bundleIdentifier == bundle else { throw ServeError.windowGone }
        do { return try ResolvedApp(app) } catch ServeError.unsupportedByApp { throw ServeError.windowGone }
    }
}

@MainActor enum Serve {
    private static var pending: [ServeRequest] = []
    private static var running: (id: Int, task: Task<Void, Never>)?
    private static var cancelled: Set<Int> = []

    // Called from `main` after the watchdog is armed. Never returns.
    static func run() -> Never {
        let app = NSApplication.shared
        guard app.setActivationPolicy(.accessory) else { exit(1) }
        // stdin is read off the main thread; each line hops to the main queue in order.
        Thread.detachNewThread { @Sendable in
            while let line = readLine(strippingNewline: true) {
                guard let request = ServeRequest(line: line) else {
                    try? FileHandle.standardError.write(contentsOf: Data("Ignored a malformed serve line.\n".utf8))
                    continue
                }
                DispatchQueue.main.async { MainActor.assumeIsolated { receive(request) } }
            }
            exit(0) // stdin closed: Orbit is done with this session.
        }
        app.run()
        exit(1)
    }

    private static func receive(_ request: ServeRequest) {
        if request.cmd == "cancel" {
            if let target = request.target { cancel(target) }
            return // a cancel has no reply of its own
        }
        pending.append(request)
        pump()
    }

    private static func cancel(_ target: Int) {
        if let index = pending.firstIndex(where: { $0.id == target }) {
            pending.remove(at: index)
            ServeOutput.error(target, .cancelled)
        } else if let running, running.id == target, !cancelled.contains(target) {
            cancelled.insert(target)
            running.task.cancel()
            ServeOutput.error(target, .cancelled)
        }
    }

    // One command at a time; a cancel is the only thing that overtakes the queue.
    private static func pump() {
        guard running == nil, !pending.isEmpty else { return }
        let request = pending.removeFirst()
        let task = Task { @MainActor in
            let reply: Result<[String: Any], ServeError>
            do { reply = .success(try await execute(request)) } catch { reply = .failure(ServeError(error)) }
            finish(request.id, reply)
        }
        running = (request.id, task)
    }

    private static func finish(_ id: Int, _ reply: Result<[String: Any], ServeError>) {
        if cancelled.remove(id) == nil {
            switch reply {
            case .success(let result): ServeOutput.result(id, result)
            case .failure(let error): ServeOutput.error(id, error)
            }
        }
        running = nil
        pump()
    }

    private static func execute(_ request: ServeRequest) async throws -> [String: Any] {
        // Only an interactive, unlocked console session; never act behind a lock screen.
        do { try Consent.requireConsole() } catch { throw ServeError.blocked }
        try requireAutonomous()
        switch request.cmd {
        case "resolve": return try resolve(request)
        case "screenshot": return try await screenshot(request)
        case "click": return try await click(request)
        default: throw ServeError.internal
        }
    }

    // Fresh read every time: a Settings change re-arms or disarms a live session.
    private static func requireAutonomous() throws {
        guard (try? Policy.load())?.allowsAutonomous("app") == true else { throw ServeError.blocked }
    }

    private static func resolve(_ request: ServeRequest) throws -> [String: Any] {
        guard let query = request.app else { throw ServeError.internal }
        // A name no app could have is that one app's problem, not the whole request's.
        guard Policy.plain(query, bytes: 255) else { throw ServeError.unsupportedByApp }
        let apps = NSWorkspace.shared.runningApplications.filter { !$0.isTerminated && $0.activationPolicy == .regular }
        let wanted = query.lowercased()
        guard let match = apps.first(where: { $0.bundleIdentifier?.lowercased() == wanted })
                ?? apps.first(where: { $0.localizedName == query }) else { throw ServeError.unsupportedByApp }
        let resolved = try ResolvedApp(match)
        return ["name": resolved.name, "bundle": resolved.bundle, "pid": Int(match.processIdentifier), "level": resolved.level.rawValue]
    }

    private static func screenshot(_ request: ServeRequest) async throws -> [String: Any] {
        guard #available(macOS 14, *) else { throw ServeError.unsupportedByApp }
        let resolved = try ResolvedApp.verify(pid: request.pid, bundle: request.bundle)
        let pid = resolved.app.processIdentifier
        guard CGPreflightScreenCaptureAccess() else { throw ServeError.permissionScreen }
        let live: LiveWindow
        if let id = request.window {
            live = try LiveWindow.find(id, pid: pid)
        } else {
            // The app's frontmost on-screen layer-0 window.
            guard let front = LiveWindow.onScreen().first(where: { $0.pid == pid }) else { throw ServeError.windowGone }
            live = front
        }
        let content: SCShareableContent
        do { content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true) }
        catch { throw CGPreflightScreenCaptureAccess() ? ServeError.internal : ServeError.permissionScreen }
        guard let window = content.windows.first(where: { $0.windowID == live.id }),
              window.owningApplication?.processID == pid, window.windowLayer == 0, window.isOnScreen else { throw ServeError.windowGone }
        try Task.checkCancellation()
        let image: CGImage
        do {
            image = try await SCScreenshotManager.captureImage(contentFilter: SCContentFilter(desktopIndependentWindow: window), configuration: try captureConfig(window))
        } catch Refusal.changed { throw ServeError.windowGone }
          catch { throw CGPreflightScreenCaptureAccess() ? ServeError.windowGone : ServeError.permissionScreen }
        guard image.width <= 1280, image.height <= 1280 else { throw ServeError.internal }
        // Re-check after the await: the policy or the app may have changed meanwhile.
        try requireAutonomous()
        _ = try ResolvedApp.verify(pid: request.pid, bundle: request.bundle)
        // The frame returned is the geometry the image was captured at; a move or resize
        // during capture would pair the image with the wrong frame and defeat `mapPoint`.
        guard Policy.sameFrame(live.bounds, try LiveWindow.find(live.id, pid: pid).bounds) else { throw ServeError.windowGone }
        let frame = live.bounds
        let bitmap = NSBitmapImageRep(cgImage: image)
        for quality in [0.72, 0.50, 0.30] {
            guard let jpeg = bitmap.representation(using: .jpeg, properties: [.compressionFactor: quality]), jpeg.count <= Policy.jpegLimit else { continue }
            // `size` is the JPEG's pixel size: the model's coordinates are image pixels, and
            // Orbit scales them to window points (`frame`) before sending `click`.
            return ["window": Int(live.id), "frame": [frame.origin.x, frame.origin.y, frame.size.width, frame.size.height].map(Double.init),
                    "size": [image.width, image.height], "jpeg": jpeg.base64EncodedString()]
        }
        throw ServeError.internal
    }

    private static func click(_ request: ServeRequest) async throws -> [String: Any] {
        let resolved = try ResolvedApp.verify(pid: request.pid, bundle: request.bundle)
        guard resolved.level != .view else { throw ServeError.blocked }
        guard let id = request.window, let shot = request.frame, let x = request.x, let y = request.y else { throw ServeError.internal }
        let pid = resolved.app.processIdentifier
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        let point = try Policy.mapPoint(x: x, y: y, shot: shot, now: LiveWindow.find(id, pid: pid).bounds)
        // The point must land on this window, not on another of the app's windows above it.
        // Other apps' windows may cover it: background clicks go to the pid, not the screen.
        guard LiveWindow.onScreen().first(where: { $0.pid == pid && $0.bounds.contains(point) })?.id == id else { throw ServeError.windowGone }

        let application = AXUIElementCreateApplication(pid)
        var hit: AXUIElement?
        guard AXUIElementCopyElementAtPosition(application, Float(point.x), Float(point.y), &hit) == .success,
              let hit, owned(hit, by: pid) else { throw ServeError.unsupportedByApp }
        // Password fields report AXSecureTextField as their subrole (some apps as the role).
        let secure = kAXSecureTextFieldSubrole as String
        if string(hit, kAXRoleAttribute) == secure || string(hit, kAXSubroleAttribute) == secure { throw ServeError.blocked }
        try Task.checkCancellation()

        // The element itself or its nearest ancestor within 3 levels that offers AXPress.
        var candidate: AXUIElement? = hit
        for _ in 0...3 {
            guard let element = candidate, owned(element, by: pid) else { break }
            if pressable(element) {
                guard AXUIElementPerformAction(element, kAXPressAction as CFString) == .success else { throw ServeError.unsupportedByApp }
                return ["method": "ax"]
            }
            candidate = parent(element)
        }

        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        guard let down = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: point, mouseButton: .left),
              let up = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: point, mouseButton: .left) else { throw ServeError.internal }
        down.postToPid(pid)
        up.postToPid(pid)
        return ["method": "event"]
    }

    private static func owned(_ element: AXUIElement, by pid: pid_t) -> Bool {
        var actual: pid_t = -1
        return AXUIElementGetPid(element, &actual) == .success && actual == pid
    }

    private static func string(_ element: AXUIElement, _ key: String) -> String? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success else { return nil }
        return value as? String
    }

    private static func pressable(_ element: AXUIElement) -> Bool {
        var actions: CFArray?
        return AXUIElementCopyActionNames(element, &actions) == .success && (actions as? [String])?.contains(kAXPressAction as String) == true
    }

    private static func parent(_ element: AXUIElement) -> AXUIElement? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXParentAttribute as CFString, &value) == .success,
              let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        // Checked: the CF type id above is AXUIElement's.
        return (value as! AXUIElement)
    }
}
