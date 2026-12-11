import AppKit
@preconcurrency import ApplicationServices
import Carbon.HIToolbox
import ScreenCaptureKit

// `orbit-computer-use serve`: a long-lived worker Orbit drives over stdin/stdout JSONL,
// one object per line. Orbit owns the grants and the approval card, so this mode never
// shows a consent dialog. It still re-checks the policy file, the app's level, the pid's
// identity and its own TCC grants before every command, and exits when stdin closes or
// the parent dies (the watchdog in `main`).

extension NSApplication {
    // The helper bundle declares LSUIElement, so it already runs as an accessory
    // app. macOS (seen on 27.2) can answer false to setActivationPolicy(.accessory)
    // for such a bundle although nothing needs to change, and treating that as
    // "no interactive desktop" stopped every computer-use command before it ran.
    // Only a policy that really is something else must be (and can be) changed.
    func becomeAccessory() -> Bool {
        activationPolicy() == .accessory || setActivationPolicy(.accessory)
    }
}

// The fixed wire error set. Nothing else is ever sent as `error`.
enum ServeError: String, Error {
    case notGranted = "not_granted", windowGone = "window_gone", permissionScreen = "permission_screen",
         permissionAX = "permission_ax", permissionEvents = "permission_events", blocked,
         unsupportedByApp = "unsupported_by_app", notRunning = "not_running", paused, inUse = "in_use", timeout, cancelled, `internal`

    init(_ error: any Error) {
        switch error {
        case let e as ServeError: self = e
        case let f as ServeFailure: self = f.code
        case Refusal.blocked: self = .blocked
        case Refusal.changed: self = .windowGone
        case Refusal.cancelled: self = .cancelled
        case is CancellationError: self = .cancelled
        default: self = .internal
        }
    }
}

// An error reply with an optional machine-readable `detail` the host passes on as model
// text: "pointer_over_protected" (full-control typing refused because of the app under the
// pointer, not the one receiving keys), "orbit_in_front" (keys would land in Orbit),
// "held_by_other_chat" (an app another chat controls), "clipboard_needs_allow" (paste
// privacy). Every other error is a bare code.
struct ServeFailure: Error {
    let code: ServeError
    let detail: String?

    init(_ code: ServeError, detail: String) { self.code = code; self.detail = detail }

    init(_ error: any Error) {
        if let f = error as? ServeFailure { self = f } else { code = ServeError(error); detail = nil }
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
    let query: String?
    let region: CGRect?
    let button: String?
    let count: Int?
    let modifiers: [String]?
    let element: (id: Int, generation: Int)?
    // An `element` key that is not `{"id","generation"}`: refused, never read as "no element".
    let badElement: Bool
    let text: String?
    let keys: String?
    let repeats: Int?
    let dx: Double?
    let dy: Double?
    let from: CGPoint?
    let to: CGPoint?
    let path: [String]?
    // Full-screen control: a display id, and the pid whose windows a capture leaves out (Orbit's).
    let display: CGDirectDisplayID?
    let excludePid: pid_t?
    // Full-screen control: bundle ids other chats hold, treated as never.
    let held: [String]?

    // Room for `clipboard_write` of 100 000 UTF-16 units, JSON-escaped.
    static let lineLimit = 1024 * 1024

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
        frame = Self.rect(object["frame"])
        x = Self.number(object["x"])
        y = Self.number(object["y"])
        target = Self.integer(object["target"])
        query = object["query"] as? String
        region = Self.rect(object["region"])
        button = object["button"] as? String
        count = Self.integer(object["count"])
        modifiers = object["modifiers"] as? [String]
        if let ref = object["element"] as? [String: Any], let id = Self.integer(ref["id"]), let generation = Self.integer(ref["generation"]) {
            element = (id, generation)
        } else { element = nil }
        badElement = object["element"] != nil && element == nil
        text = object["text"] as? String
        keys = object["keys"] as? String
        repeats = Self.integer(object["repeat"])
        dx = Self.number(object["dx"])
        dy = Self.number(object["dy"])
        from = Self.point(object["from"])
        to = Self.point(object["to"])
        path = object["path"] as? [String]
        display = Self.integer(object["display"]).flatMap { CGDirectDisplayID(exactly: $0) }
        excludePid = Self.integer(object["exclude_pid"]).flatMap { pid_t(exactly: $0) }
        held = object["held"] as? [String]
    }

    // `[x, y]`: exactly two numbers, or nothing.
    private static func point(_ value: Any?) -> CGPoint? {
        guard let parts = value as? [Any], parts.count == 2 else { return nil }
        let values = parts.compactMap(Self.number)
        return values.count == 2 ? CGPoint(x: values[0], y: values[1]) : nil
    }

    // `[x, y, w, h]`: exactly four numbers, or nothing.
    private static func rect(_ value: Any?) -> CGRect? {
        guard let parts = value as? [Any], parts.count == 4 else { return nil }
        let values = parts.compactMap(Self.number)
        return values.count == 4 ? CGRect(x: values[0], y: values[1], width: values[2], height: values[3]) : nil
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
    static func error(_ id: Int, _ error: ServeError, detail: String? = nil) {
        var line: [String: Any] = ["id": id, "error": error.rawValue]
        if let detail { line["detail"] = detail }
        send(line)
    }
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

    // Every layer-0 window of `pid`, on screen or not, front to back where on screen.
    static func all(pid: pid_t) -> [(id: CGWindowID, bounds: CGRect, title: String?, onscreen: Bool)] {
        let list = CGWindowListCopyWindowInfo([.excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        return list.compactMap { info in
            guard let number = info[kCGWindowNumber as String] as? NSNumber, let owner = info[kCGWindowOwnerPID as String] as? NSNumber,
                  owner.int32Value == pid, let layer = info[kCGWindowLayer as String] as? NSNumber, layer.intValue == 0,
                  let dict = info[kCGWindowBounds as String] as? NSDictionary,
                  let bounds = CGRect(dictionaryRepresentation: dict as CFDictionary),
                  bounds.width >= 2, bounds.height >= 2 else { return nil }
            return (number.uint32Value, bounds, info[kCGWindowName as String] as? String, info[kCGWindowIsOnscreen as String] as? Bool == true)
        }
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

    // A regular running instance of `bundle`, if any.
    static func running(bundle: String) -> NSRunningApplication? {
        NSWorkspace.shared.runningApplications.first {
            !$0.isTerminated && $0.activationPolicy == .regular && $0.bundleIdentifier?.lowercased() == bundle.lowercased()
        }
    }

    // The pid must still be the app Orbit granted: same bundle id, still a regular app.
    static func verify(pid: pid_t?, bundle: String?) throws -> ResolvedApp {
        guard let pid, let bundle else { throw ServeError.internal }
        guard let app = NSRunningApplication(processIdentifier: pid), app.bundleIdentifier == bundle else { throw ServeError.windowGone }
        do { return try ResolvedApp(app) } catch ServeError.unsupportedByApp { throw ServeError.windowGone }
    }
}

// An app bundle on disk, read from its Info.plist (it need not be running).
private struct InstalledApp {
    let url: URL
    let name: String
    let bundle: String
    let level: Level

    static let folders: [URL] = ["/Applications", "/Applications/Utilities", "/System/Applications"].map { URL(fileURLWithPath: $0, isDirectory: true) }
        + [FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Applications", isDirectory: true)]

    init(_ url: URL) throws {
        guard let info = Bundle(url: url), let bundle = info.bundleIdentifier,
              let executable = info.executableURL?.resolvingSymlinksInPath().path else { throw ServeError.unsupportedByApp }
        // Agents and background-only apps have no regular instance to drive.
        for key in ["LSUIElement", "LSBackgroundOnly"] where (info.object(forInfoDictionaryKey: key) as? NSNumber)?.boolValue == true
            || (info.object(forInfoDictionaryKey: key) as? String).map({ ["1", "true", "yes"].contains($0.lowercased()) }) == true {
            throw ServeError.unsupportedByApp
        }
        let name = (info.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String)
            ?? (info.object(forInfoDictionaryKey: "CFBundleName") as? String) ?? url.deletingPathExtension().lastPathComponent
        guard let level = Policy.level(bundle: bundle, name: name, executable: executable) else { throw ServeError.blocked }
        self.url = url; self.name = name; self.bundle = bundle; self.level = level
    }

    // `.app` bundles directly inside the four folders (no deeper).
    static func bundles() -> [URL] {
        folders.flatMap { folder in
            ((try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil, options: [.skipsHiddenFiles])) ?? [])
                .filter { $0.pathExtension == "app" }
        }
    }

    // By bundle id through Launch Services, else by exact name (bundle name or file name).
    static func find(_ query: String) throws -> InstalledApp {
        if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: query) { return try InstalledApp(url) }
        for url in bundles() {
            let stem = url.deletingPathExtension().lastPathComponent
            do {
                let app = try InstalledApp(url)
                if app.name == query || stem == query { return app }
            } catch ServeError.blocked where stem == query {
                throw ServeError.blocked // a never-level app named exactly so is blocked, not missing
            } catch { continue }
        }
        throw ServeError.unsupportedByApp
    }
}

@MainActor enum Serve {
    private static var pending: [ServeRequest] = []
    private static var running: (id: Int, task: Task<Void, Never>)?
    private static var cancelled: Set<Int> = []
    // The latest `find`'s elements; any earlier id is stale.
    private static var elements = ElementTable<AXUIElement>()
    static let appLimit = 300
    static let findLimit = 50
    static let queryBytes = 200
    static let openSeconds = 10
    static let windowLimit = 64

    // Called from `main` after the watchdog is armed. Never returns.
    static func run() -> Never {
        let app = NSApplication.shared
        guard app.becomeAccessory() else {
            // The host pipes stderr into the `internal` reply it raises.
            try? FileHandle.standardError.write(contentsOf: Data("No interactive desktop.\n".utf8))
            exit(1)
        }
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
        // Stopping the preview overtakes the queue (a hidden dock should stop at once) and
        // needs no checks: it only ever takes capture away.
        if request.cmd == "preview_stop" {
            // The last word wins: a start still waiting in the queue must not undo this stop.
            // (A start already running sees the generation change after its await.)
            for queued in pending where queued.cmd == "preview_start" { ServeOutput.error(queued.id, .cancelled) }
            pending.removeAll { $0.cmd == "preview_start" }
            if #available(macOS 14, *) { PreviewStream.stop(nil) }
            ServeOutput.result(request.id, [:])
            return
        }
        // Stopping the watch tap overtakes the queue for the same reason (Esc Esc already
        // ended control) and needs no checks: it only ever takes the tap away.
        if request.cmd == "watch_stop" {
            Watch.stop()
            ServeOutput.result(request.id, [:])
            return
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
            let reply: Result<[String: Any], ServeFailure>
            do { reply = .success(try await execute(request)) } catch { reply = .failure(ServeFailure(error)) }
            finish(request.id, reply)
        }
        running = (request.id, task)
    }

    private static func finish(_ id: Int, _ reply: Result<[String: Any], ServeFailure>) {
        if cancelled.remove(id) == nil {
            switch reply {
            case .success(let result): ServeOutput.result(id, result)
            case .failure(let failure): ServeOutput.error(id, failure.code, detail: failure.detail)
            }
        }
        running = nil
        pump()
    }

    private static func execute(_ request: ServeRequest) async throws -> [String: Any] {
        // Runs its own console and policy checks, after stopping the stream it replaces.
        if request.cmd == "preview_start" { return try await previewStart(request) }
        // Only an interactive, unlocked console session; never act behind a lock screen.
        do { try Consent.requireConsole() } catch { throw ServeError.blocked }
        // Full-screen control and the clipboard run under their own capabilities.
        if let reply = try await ScreenControl.execute(request) { return reply }
        if let reply = try Clipboard.execute(request) { return reply }
        try requireAutonomous()
        switch request.cmd {
        case "resolve": return try resolve(request)
        case "screenshot": return try await screenshot(request)
        case "click": return try await click(request)
        case "list_apps": return listApps()
        case "open": return try await open(request)
        case "windows": return try windows(request)
        case "zoom": return try await zoom(request)
        case "find": return try find(request)
        case "type": return try await typeText(request)
        case "key": return try await key(request)
        case "scroll": return try scroll(request)
        case "drag": return try await drag(request)
        case "menu": return try menu(request)
        case "focus": return try focus(request)
        default: throw ServeError.internal
        }
    }

    // Fresh read every time: a Settings change re-arms or disarms a live session.
    static func requireAutonomous(_ capability: String = "app") throws {
        guard (try? Policy.load())?.allowsAutonomous(capability) == true else { throw ServeError.blocked }
    }

    private static func resolve(_ request: ServeRequest) throws -> [String: Any] {
        guard let query = request.app else { throw ServeError.internal }
        // A name no app could have is that one app's problem, not the whole request's.
        guard Policy.plain(query, bytes: 255) else { throw ServeError.unsupportedByApp }
        let apps = NSWorkspace.shared.runningApplications.filter { !$0.isTerminated && $0.activationPolicy == .regular }
        let wanted = query.lowercased()
        func reply(_ app: NSRunningApplication) throws -> [String: Any] {
            let resolved = try ResolvedApp(app)
            return ["name": resolved.name, "bundle": resolved.bundle, "pid": Int(app.processIdentifier), "level": resolved.level.rawValue]
        }
        if let match = apps.first(where: { $0.bundleIdentifier?.lowercased() == wanted }) ?? apps.first(where: { $0.localizedName == query }) {
            return try reply(match)
        }
        // Installed but not running: granted by bundle, bound to a pid once opened.
        let installed = try InstalledApp.find(query)
        // Found on disk under a name its running instance does not show: it is running after all.
        if let match = ResolvedApp.running(bundle: installed.bundle) { return try reply(match) }
        return ["name": installed.name, "bundle": installed.bundle, "pid": NSNull(), "level": installed.level.rawValue]
    }

    // Regular apps Orbit could be granted, running first, then by name. Never-level apps are left out.
    private static func listApps() -> [String: Any] {
        var seen = Set<String>(), rows: [(name: String, bundle: String, running: Bool)] = []
        for app in NSWorkspace.shared.runningApplications {
            guard let resolved = try? ResolvedApp(app), seen.insert(resolved.bundle.lowercased()).inserted else { continue }
            rows.append((resolved.name, resolved.bundle, true))
        }
        for url in InstalledApp.bundles() {
            guard let installed = try? InstalledApp(url), seen.insert(installed.bundle.lowercased()).inserted else { continue }
            rows.append((installed.name, installed.bundle, false))
        }
        rows.sort { $0.running != $1.running ? $0.running : $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        return ["apps": rows.prefix(appLimit).map { ["name": $0.name, "bundle": $0.bundle, "running": $0.running] as [String: Any] }]
    }

    // Launch in the background (no activation, no Recent Items) and wait for its regular instance.
    private static func open(_ request: ServeRequest) async throws -> [String: Any] {
        guard let bundle = request.bundle, Policy.plain(bundle, bytes: 255) else { throw ServeError.internal }
        if let app = ResolvedApp.running(bundle: bundle) { return ["pid": Int(try ResolvedApp(app).app.processIdentifier)] }
        guard let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle) else { throw ServeError.unsupportedByApp }
        let installed = try InstalledApp(url)
        guard installed.bundle.lowercased() == bundle.lowercased() else { throw ServeError.unsupportedByApp }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = false
        configuration.addsToRecentItems = false
        let launched: Bool = await withCheckedContinuation { done in
            NSWorkspace.shared.openApplication(at: url, configuration: configuration) { _, error in done.resume(returning: error == nil) }
        }
        guard launched else { throw ServeError.unsupportedByApp }
        let deadline = ContinuousClock.now + .seconds(openSeconds)
        while true {
            if let app = ResolvedApp.running(bundle: installed.bundle) {
                try requireAutonomous()
                return ["pid": Int(try ResolvedApp(app).app.processIdentifier)]
            }
            guard ContinuousClock.now < deadline else { throw ServeError.timeout }
            try await Task.sleep(for: .milliseconds(100))
        }
    }

    // The app's layer-0 windows. A title that could carry a control or bidi character is sent as "".
    private static func windows(_ request: ServeRequest) throws -> [String: Any] {
        let resolved = try ResolvedApp.verify(pid: request.pid, bundle: request.bundle)
        guard CGPreflightScreenCaptureAccess() else { throw ServeError.permissionScreen }
        let rows = LiveWindow.all(pid: resolved.app.processIdentifier).prefix(windowLimit).map { w -> [String: Any] in
            ["window": Int(w.id), "title": w.title.flatMap { Policy.plain($0, bytes: 512) ? $0 : nil } ?? "",
             "frame": [w.bounds.origin.x, w.bounds.origin.y, w.bounds.size.width, w.bounds.size.height].map(Double.init), "onscreen": w.onscreen]
        }
        return ["windows": Array(rows)]
    }

    // A region of the window (window points) at up to 2x, from the same frame as the screenshot.
    private static func zoom(_ request: ServeRequest) async throws -> [String: Any] {
        guard #available(macOS 14, *) else { throw ServeError.unsupportedByApp }
        let resolved = try ResolvedApp.verify(pid: request.pid, bundle: request.bundle)
        let pid = resolved.app.processIdentifier
        guard let id = request.window, let shot = request.frame, let region = request.region else { throw ServeError.internal }
        guard CGPreflightScreenCaptureAccess() else { throw ServeError.permissionScreen }
        let live = try LiveWindow.find(id, pid: pid)
        guard Policy.sameFrame(shot, live.bounds) else { throw ServeError.windowGone }
        let size: (width: Int, height: Int)
        do { size = try Policy.zoomDimensions(region, in: live.bounds.size) } catch { throw ServeError.internal }
        let window = try await shareable(live, pid: pid)
        let configuration = try captureConfig(window)
        configuration.sourceRect = region
        (configuration.width, configuration.height) = size
        let image = try await capture(window, configuration)
        try requireAutonomous()
        _ = try ResolvedApp.verify(pid: request.pid, bundle: request.bundle)
        guard Policy.sameFrame(live.bounds, try LiveWindow.find(id, pid: pid).bounds) else { throw ServeError.windowGone }
        return ["jpeg": try jpeg(image), "size": [image.width, image.height]]
    }

    // Elements of one window whose name matches `query`. Ids live until the next `find`.
    private static func find(_ request: ServeRequest) throws -> [String: Any] {
        let resolved = try ResolvedApp.verify(pid: request.pid, bundle: request.bundle)
        let pid = resolved.app.processIdentifier
        guard let id = request.window, let query = request.query, Policy.plain(query, bytes: queryBytes) else { throw ServeError.internal }
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        guard CGPreflightScreenCaptureAccess() else { throw ServeError.permissionScreen }
        let live = try LiveWindow.find(id, pid: pid)
        let title = LiveWindow.all(pid: pid).first(where: { $0.id == id })?.title
        let window = try AX.window(pid: pid, bounds: live.bounds, title: title)
        let generation = elements.reset(window: id)
        // Off-window (scrolled away) elements are left out: the agent can't see or click them.
        let found = try AX.find(in: window, pid: pid, query: query, limit: findLimit).filter { $0.frame.intersects(live.bounds) }
        try requireAutonomous()
        _ = try ResolvedApp.verify(pid: request.pid, bundle: request.bundle)
        guard Policy.sameFrame(live.bounds, try LiveWindow.find(id, pid: pid).bounds) else { throw ServeError.windowGone }
        let origin = live.bounds.origin
        let rows = found.map { f -> [String: Any] in
            ["id": elements.add(f.element), "role": f.role, "label": f.label,
             "frame": [f.frame.origin.x - origin.x, f.frame.origin.y - origin.y, f.frame.size.width, f.frame.size.height].map(Double.init)]
        }
        return ["generation": generation, "elements": rows]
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
        let window = try await shareable(live, pid: pid)
        let image: CGImage
        do { image = try await capture(window, try captureConfig(window)) } catch Refusal.changed { throw ServeError.windowGone }
        // Re-check after the await: the policy or the app may have changed meanwhile.
        try requireAutonomous()
        _ = try ResolvedApp.verify(pid: request.pid, bundle: request.bundle)
        // The frame returned is the geometry the image was captured at; a move or resize
        // during capture would pair the image with the wrong frame and defeat `mapPoint`.
        guard Policy.sameFrame(live.bounds, try LiveWindow.find(live.id, pid: pid).bounds) else { throw ServeError.windowGone }
        let frame = live.bounds
        // `size` is the JPEG's pixel size: the model's coordinates are image pixels, and
        // Orbit scales them to window points (`frame`) before sending `click`.
        return ["window": Int(live.id), "frame": [frame.origin.x, frame.origin.y, frame.size.width, frame.size.height].map(Double.init),
                "size": [image.width, image.height], "jpeg": try jpeg(image)]
    }

    // Start (or replace) the live preview of one window: the same checks as `screenshot`,
    // then frames until `preview_stop`, another start, or one of the stream's own stops.
    //
    // The running stream stops first, so a start that fails never leaves the previous
    // window streaming behind a host that has moved on. The generation is read right after,
    // before any await: a `preview_stop` (or newer start) that arrives while this one awaits
    // `shareable` bumps it, and `PreviewStream.start` then cancels instead of capturing.
    // A start that fails on its own also writes `preview_stopped` for its window, so the
    // host shows why rather than waiting for frames that will never come.
    private static func previewStart(_ request: ServeRequest) async throws -> [String: Any] {
        guard #available(macOS 14, *) else { throw ServeError.unsupportedByApp }
        PreviewStream.stop(nil)
        let token = PreviewStream.generation
        do {
            try await startPreview(request, token: token)
            return [:]
        } catch {
            let console = (error as? PreviewStopReason) == .console
            let failure = console ? ServeError.blocked : ServeError(error)
            let superseded = !Policy.previewStartCurrent(token: token, generation: PreviewStream.generation)
            if let window = request.window ?? request.display,
               let reason = Policy.previewStartStop(error: console ? "console" : failure.rawValue, superseded: superseded) {
                ServeOutput.send(["preview_stopped": ["window": Int(window), "reason": reason] as [String: Any]])
            }
            throw failure
        }
    }

    @available(macOS 14, *)
    private static func startPreview(_ request: ServeRequest, token: Int) async throws {
        // Only an interactive, unlocked console session; never capture behind a lock screen.
        do { try Consent.requireConsole() } catch { throw PreviewStopReason.console }
        // The display form (`display` + `exclude_pid`, no app) belongs to full-screen control.
        if request.display != nil {
            guard request.window == nil, request.pid == nil, request.bundle == nil else { throw ServeError.internal }
            return try await ScreenControl.startPreview(request, token: token)
        }
        try requireAutonomous()
        let resolved = try ResolvedApp.verify(pid: request.pid, bundle: request.bundle)
        let pid = resolved.app.processIdentifier
        guard let id = request.window, let bundle = request.bundle else { throw ServeError.internal }
        guard CGPreflightScreenCaptureAccess() else { throw ServeError.permissionScreen }
        let window = try await shareable(try LiveWindow.find(id, pid: pid), pid: pid)
        // Re-check after the await, as `screenshot` does.
        try requireAutonomous()
        _ = try ResolvedApp.verify(pid: pid, bundle: bundle)
        try await PreviewStream.start(window, token: token) { full in
            if full {
                do { try Consent.requireConsole() } catch { return .stop(.console) }
                do { try requireAutonomous() } catch { return .stop(.blocked) }
                do { _ = try ResolvedApp.verify(pid: pid, bundle: bundle) }
                catch ServeError.blocked { return .stop(.blocked) } // the app's level is now never
                catch { return .stop(.windowGone) }
            }
            // Closed, or no longer this pid's: gone. Minimized or on another Space is not
            // closed, so this looks at every layer-0 window of the pid, not just on-screen ones.
            guard let w = LiveWindow.all(pid: pid).first(where: { $0.id == id }) else { return .stop(.windowGone) }
            return .live(title: w.title.flatMap { Policy.plain($0, bytes: 512) ? $0 : nil } ?? "", points: w.bounds.size)
        }
    }

    // The ScreenCaptureKit window for a live window of `pid`, still on screen at layer 0.
    @available(macOS 14, *)
    private static func shareable(_ live: LiveWindow, pid: pid_t) async throws -> SCWindow {
        let content: SCShareableContent
        do { content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true) }
        catch { throw CGPreflightScreenCaptureAccess() ? ServeError.internal : ServeError.permissionScreen }
        guard let window = content.windows.first(where: { $0.windowID == live.id }),
              window.owningApplication?.processID == pid, window.windowLayer == 0, window.isOnScreen else { throw ServeError.windowGone }
        try Task.checkCancellation()
        return window
    }

    @available(macOS 14, *)
    private static func capture(_ window: SCWindow, _ configuration: SCStreamConfiguration) async throws -> CGImage {
        let image: CGImage
        do { image = try await SCScreenshotManager.captureImage(contentFilter: SCContentFilter(desktopIndependentWindow: window), configuration: configuration) }
        catch { throw CGPreflightScreenCaptureAccess() ? ServeError.windowGone : ServeError.permissionScreen }
        guard image.width <= 1280, image.height <= 1280 else { throw ServeError.internal }
        return image
    }

    // Base64 JPEG within `limit` (256 KiB for a window), stepping the quality down; else `internal`.
    static func jpeg(_ image: CGImage, limit: Int = Policy.jpegLimit) throws -> String {
        let bitmap = NSBitmapImageRep(cgImage: image)
        for quality in [0.72, 0.50, 0.30] {
            guard let jpeg = bitmap.representation(using: .jpeg, properties: [.compressionFactor: quality]), jpeg.count <= limit else { continue }
            return jpeg.base64EncodedString()
        }
        throw ServeError.internal
    }

    // MARK: Actions. Each one validates every argument and limit first (nothing is posted
    // for a refused call), re-checks the pid and the app's level, and posts events only to
    // the pid (`postToPid`), never the HID tap or the session.

    static let paceMilliseconds = 4
    static let recheckEvery = 25
    // A posted unicode string longer than this is cut by the WindowServer.
    static let unicodeChunk = 20

    // The pid is still the granted app and its level allows `action`.
    private static func actionApp(_ request: ServeRequest, _ action: Action) throws -> ResolvedApp {
        let resolved = try ResolvedApp.verify(pid: request.pid, bundle: request.bundle)
        guard Policy.permits(resolved.level, action) else { throw ServeError.blocked }
        return resolved
    }

    // A `find` element of this window, still this pid's. Stale ids are `window_gone`.
    private static func element(_ ref: (id: Int, generation: Int), window: CGWindowID, pid: pid_t) throws -> AXUIElement {
        let found: AXUIElement
        do { found = try elements.lookup(id: ref.id, generation: ref.generation, window: window) } catch { throw ServeError.windowGone }
        guard AX.owned(found, by: pid) else { throw ServeError.windowGone }
        return found
    }

    // The point must land on this window, not on another of the app's windows above it.
    // Other apps' windows may cover it: background events go to the pid, not the screen.
    private static func requireTopmost(_ point: CGPoint, window id: CGWindowID, pid: pid_t) throws {
        guard LiveWindow.onScreen().first(where: { $0.pid == pid && $0.bounds.contains(point) })?.id == id else { throw ServeError.windowGone }
    }

    // Between two posted events of a long run: a short pause (which also observes a
    // cancel; `settle` waits longer, for focus to move after a focus-moving key), the app
    // still alive, every `recheckEvery` steps the policy, and, when `application` is given,
    // the secure check before every pair. Secure event input only covers the active app, so
    // a background app's focused chain is the check that counts: a Tab inside one call may
    // have just focused a password field. The full chain is read only when the focused
    // element changed since the last check (`verified`), so long text stays cheap.
    private static func pace(_ step: Int, _ resolved: ResolvedApp, secure application: AXUIElement?, verified: inout AXUIElement?,
                             settle: Bool = false, window: AXUIElement? = nil) async throws {
        try await Task.sleep(for: .milliseconds(settle ? Policy.focusSettleMilliseconds : paceMilliseconds))
        guard !resolved.app.isTerminated else { throw ServeError.windowGone }
        if step % recheckEvery == 0 { try requireAutonomous() }
        if let application {
            guard !IsSecureEventInputEnabled() else { throw ServeError.blocked }
            try secureFocus(application, verified: &verified, window: window)
        }
    }

    // The focused chain, re-read in full only when focus moved to a different element.
    // With `window`, the new focus must also be in that window (see `requireFocus`).
    static func secureFocus(_ application: AXUIElement, verified: inout AXUIElement?, window: AXUIElement? = nil) throws {
        let now = try AX.focused(application)
        if let now, let seen = verified, CFEqual(now, seen) { return }
        try AX.requireNotSecure(target: nil, app: application)
        if let window { try requireFocus(in: window, application, focused: now) }
        verified = now
    }

    // The AX window for the requested WindowServer window.
    private static func axWindow(_ live: LiveWindow) throws -> AXUIElement {
        let title = LiveWindow.all(pid: live.pid).first { $0.id == live.id }?.title
        return try AX.window(pid: live.pid, bounds: live.bounds, title: title)
    }

    // Text and keys go to the app's focus, which may sit in another of its windows: a
    // screenshot of window A does not move focus off window B. The focused element (or,
    // with none, the focused window) must belong to the window the call names.
    private static func requireFocus(in window: AXUIElement, _ application: AXUIElement, focused: AXUIElement?) throws {
        guard let target = focused ?? AX.single(application, kAXFocusedWindowAttribute), AX.belongs(target, to: window) else {
            throw ServeFailure(.unsupportedByApp, detail: "focus_in_other_window")
        }
    }

    // `click`: `x,y` window points (with `frame`) or `element` `{id, generation}` from the
    // latest `find` of `window`; `button` left|right, `count` 1|2, `modifiers`.
    private static func click(_ request: ServeRequest) async throws -> [String: Any] {
        let spec = try Policy.clickSpec(button: request.button, count: request.count, modifiers: request.modifiers)
        guard let id = request.window, !request.badElement else { throw ServeError.internal }
        let resolved = try actionApp(request, spec.action)
        let pid = resolved.app.processIdentifier
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        let live = try LiveWindow.find(id, pid: pid)
        let application = AX.application(pid)
        let target: AXUIElement, point: CGPoint
        if let ref = request.element {
            target = try element(ref, window: id, pid: pid)
            // Posted clicks land at its centre, which must still be inside the window.
            guard let frame = AX.frame(target), frame.width > 0, frame.height > 0 else { throw ServeError.unsupportedByApp }
            point = CGPoint(x: frame.midX, y: frame.midY)
            guard live.bounds.contains(point) else { throw ServeError.windowGone }
        } else {
            guard let shot = request.frame, let x = request.x, let y = request.y else { throw ServeError.internal }
            point = try Policy.mapPoint(x: x, y: y, shot: shot, now: live.bounds)
            try requireTopmost(point, window: id, pid: pid)
            var hit: AXUIElement?
            guard AXUIElementCopyElementAtPosition(application, Float(point.x), Float(point.y), &hit) == .success,
                  let hit, AX.owned(hit, by: pid) else { throw ServeError.unsupportedByApp }
            target = hit
        }
        // Password fields report AXSecureTextField as their subrole (some apps as the role).
        // A background app with nothing focused may answer the focus read with a failure;
        // a click checks its target chain and reads that as no focus.
        try AX.requireNotSecure(target: target, app: application, unreadableFocusIsNone: true)
        try Task.checkCancellation()

        if spec == Policy.ClickSpec(right: false, count: 1, flags: 0) {
            // The element itself (or, for a point, its nearest ancestor within 3 levels) that offers AXPress.
            var candidate: AXUIElement? = target
            for _ in 0...(request.element == nil ? 3 : 0) {
                guard let element = candidate, AX.owned(element, by: pid) else { break }
                if AX.pressable(element) {
                    guard AXUIElementPerformAction(element, kAXPressAction as CFString) == .success else { throw ServeError.unsupportedByApp }
                    return ["method": "ax"]
                }
                candidate = AX.parent(element)
            }
        }
        if request.element != nil { try requireTopmost(point, window: id, pid: pid) }
        try postClick(point, pid: pid, spec)
        return ["method": "event"]
    }

    // Down/up pairs (two for a double click, with the click state 1 then 2), all built before any is posted.
    private static func postClick(_ point: CGPoint, pid: pid_t, _ spec: Policy.ClickSpec) throws {
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        let (down, up, button): (CGEventType, CGEventType, CGMouseButton) =
            spec.right ? (.rightMouseDown, .rightMouseUp, .right) : (.leftMouseDown, .leftMouseUp, .left)
        var events: [CGEvent] = []
        for n in 1...spec.count {
            for type in [down, up] {
                guard let event = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: button) else { throw ServeError.internal }
                event.setIntegerValueField(.mouseEventClickState, value: Int64(n))
                // Explicit, so a modifier the user is holding never rides along.
                event.flags = CGEventFlags(rawValue: spec.flags)
                events.append(event)
            }
        }
        for event in events { event.postToPid(pid) }
    }

    // `type`: into `element` (focused first) or the app's focused element. Sets the
    // selected text (inserts at the caret) when the element allows it, else posts one
    // unicode key event pair per character to the pid.
    private static func typeText(_ request: ServeRequest) async throws -> [String: Any] {
        let text = try Policy.typeText(request.text)
        guard let id = request.window, !request.badElement else { throw ServeError.internal }
        let resolved = try actionApp(request, .interact)
        let pid = resolved.app.processIdentifier
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        let live = try LiveWindow.find(id, pid: pid)
        guard !IsSecureEventInputEnabled() else { throw ServeError.blocked }
        let application = AX.application(pid)
        let window = try axWindow(live)
        // A previous call (a batch step's tab or click) may have just moved focus: let it
        // settle before the first check.
        try await Task.sleep(for: .milliseconds(Policy.focusSettleMilliseconds))
        let given = try request.element.map { try element($0, window: id, pid: pid) }
        guard let target = try given ?? AX.focused(application), AX.owned(target, by: pid) else { throw ServeError.unsupportedByApp }
        // A given element came from this window's `find`; the app's own focus may not be here.
        if given == nil { try requireFocus(in: window, application, focused: target) }
        try AX.requireNotSecure(target: target, app: application)
        if let given {
            _ = AXUIElementSetAttributeValue(given, kAXFocusedAttribute as CFString, kCFBooleanTrue)
            // Focus moved: check the new focus chain too.
            try AX.requireNotSecure(target: given, app: application)
        }
        try Task.checkCancellation()

        var settable: DarwinBoolean = false
        if AXUIElementIsAttributeSettable(target, kAXSelectedTextAttribute as CFString, &settable) == .success, settable.boolValue,
           AXUIElementSetAttributeValue(target, kAXSelectedTextAttribute as CFString, text as CFString) == .success {
            return ["method": "ax"]
        }

        // Key events go to whatever has focus, so a given element must have taken it.
        if let given { guard let now = try AX.focused(application), CFEqual(now, given) else { throw ServeError.unsupportedByApp } }
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        let pairs = try textPairs(text)
        var verified: AXUIElement? = nil
        for (step, pair) in pairs.enumerated() {
            // Before every pair after the first (checked above): the focused chain again,
            // after a settle when the previous pair was a tab or return.
            if step > 0 { try await pace(step, resolved, secure: application, verified: &verified, settle: pairs[step - 1].movesFocus, window: window) }
            guard !IsSecureEventInputEnabled() else { throw ServeError.blocked }
            pair.down.postToPid(pid)
            pair.up.postToPid(pid)
        }
        return ["method": "event"]
    }

    typealias KeyPair = (down: CGEvent, up: CGEvent, movesFocus: Bool)

    // One unicode key event pair per character (cut into chunks the WindowServer keeps whole);
    // return and tab go as their own keys. Shared by `type` and full control's `screen_type`.
    static func textPairs(_ text: String) throws -> [KeyPair] {
        var pairs: [KeyPair] = []
        for character in text {
            let code: CGKeyCode = character == "\n" || character == "\r\n" || character == "\r" ? 36 : character == "\t" ? 48 : 0
            let units = Array((code == 36 ? "\r" : String(character)).utf16)
            for start in stride(from: 0, to: units.count, by: unicodeChunk) {
                let chunk = Array(units[start..<min(start + unicodeChunk, units.count)])
                guard let down = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: true),
                      let up = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: false) else { throw ServeError.internal }
                for event in [down, up] {
                    event.flags = []
                    event.keyboardSetUnicodeString(stringLength: chunk.count, unicodeString: chunk)
                }
                pairs.append((down, up, Policy.movesFocus(KeyStroke(keyCode: code, flags: 0))))
            }
        }
        return pairs
    }

    // One down/up pair per stroke with exactly its modifiers. Shared by `key` and `screen_key`.
    static func keyPairs(_ strokes: [KeyStroke]) throws -> [KeyPair] {
        try strokes.map { stroke in
            guard let down = CGEvent(keyboardEventSource: nil, virtualKey: stroke.keyCode, keyDown: true),
                  let up = CGEvent(keyboardEventSource: nil, virtualKey: stroke.keyCode, keyDown: false) else { throw ServeError.internal }
            down.flags = CGEventFlags(rawValue: stroke.flags)
            up.flags = CGEventFlags(rawValue: stroke.flags)
            return (down, up, Policy.movesFocus(stroke))
        }
    }

    // `key`: `keys` (`parseKeys`, ≤ 16 combos) pressed `repeat` (1–50) times, to the pid.
    private static func key(_ request: ServeRequest) async throws -> [String: Any] {
        let strokes = try Policy.parseKeys(request.keys ?? "")
        let times = try Policy.keyRepeat(request.repeats)
        guard let id = request.window else { throw ServeError.internal }
        let resolved = try actionApp(request, .interact)
        let pid = resolved.app.processIdentifier
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        let live = try LiveWindow.find(id, pid: pid)
        guard !IsSecureEventInputEnabled() else { throw ServeError.blocked }
        let application = AX.application(pid)
        let window = try axWindow(live)
        // A previous call (a batch step's tab or click) may have just moved focus: let it
        // settle before the first check.
        try await Task.sleep(for: .milliseconds(Policy.focusSettleMilliseconds))
        var verified: AXUIElement? = nil
        try secureFocus(application, verified: &verified, window: window)
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        let pairs = try keyPairs(strokes)
        try Task.checkCancellation()
        var step = 0
        var lastMovedFocus = false
        for _ in 0..<times {
            for pair in pairs {
                // Before every pair after the first (checked above): the focused chain
                // again, after a settle when the previous key may have moved focus.
                if step > 0 { try await pace(step, resolved, secure: application, verified: &verified, settle: lastMovedFocus, window: window) }
                guard !IsSecureEventInputEnabled() else { throw ServeError.blocked }
                pair.down.postToPid(pid)
                pair.up.postToPid(pid)
                lastMovedFocus = pair.movesFocus
                step += 1
            }
        }
        return [:]
    }

    // `scroll`: a pixel wheel event at `x,y` (window points). Positive `dy` scrolls down
    // (reveals what is below), positive `dx` right; each clamped to ±2000.
    private static func scroll(_ request: ServeRequest) throws -> [String: Any] {
        let dx = try Policy.scrollDelta(request.dx), dy = try Policy.scrollDelta(request.dy)
        guard let id = request.window, let shot = request.frame, let x = request.x, let y = request.y else { throw ServeError.internal }
        let resolved = try actionApp(request, .click)
        let pid = resolved.app.processIdentifier
        let point = try Policy.mapPoint(x: x, y: y, shot: shot, now: LiveWindow.find(id, pid: pid).bounds)
        try requireTopmost(point, window: id, pid: pid)
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        // CGEvent wheel deltas are the other way round: positive wheel1 scrolls up.
        guard let event = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: -dy, wheel2: -dx, wheel3: 0) else { throw ServeError.internal }
        event.location = point
        event.flags = []
        try Task.checkCancellation()
        event.postToPid(pid)
        return [:]
    }

    // `drag`: left down at `from`, ten dragged events, up at `to` (window points). A cancel
    // mid-drag releases where the pointer last was, so nothing is dropped on `to`.
    private static func drag(_ request: ServeRequest) async throws -> [String: Any] {
        guard let id = request.window, let shot = request.frame, let from = request.from, let to = request.to else { throw ServeError.internal }
        let resolved = try actionApp(request, .interact)
        let pid = resolved.app.processIdentifier
        let bounds = try LiveWindow.find(id, pid: pid).bounds
        let start = try Policy.mapPoint(x: from.x, y: from.y, shot: shot, now: bounds)
        let end = try Policy.mapPoint(x: to.x, y: to.y, shot: shot, now: bounds)
        try requireTopmost(start, window: id, pid: pid)
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        func mouse(_ type: CGEventType, _ point: CGPoint) throws -> CGEvent {
            guard let event = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left) else { throw ServeError.internal }
            event.flags = []
            return event
        }
        let down = try mouse(.leftMouseDown, start)
        let moves = try Policy.dragPoints(from: start, to: end).map { (point: $0, event: try mouse(.leftMouseDragged, $0)) }
        try Task.checkCancellation()
        down.postToPid(pid)
        var last = start
        do {
            for move in moves {
                var unused: AXUIElement? = nil
                try await pace(1, resolved, secure: nil, verified: &unused)
                move.event.postToPid(pid)
                last = move.point
            }
        } catch {
            // Never leave the button down; release in place, not on the target.
            if let release = try? mouse(.leftMouseUp, last) { release.postToPid(pid) }
            throw error
        }
        try mouse(.leftMouseUp, end).postToPid(pid)
        return [:]
    }

    // `menu`: press the item at `path` (exact titles from the menu bar down). Refused while
    // a secure field is focused (Paste, AutoFill and the like act on it), and, like type
    // and key, when the app's focus cannot be read.
    private static func menu(_ request: ServeRequest) throws -> [String: Any] {
        let path = try Policy.menuPath(request.path)
        let resolved = try actionApp(request, .interact)
        let pid = resolved.app.processIdentifier
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        let application = AX.application(pid)
        let item = try AX.menuItem(application, pid: pid, path: path)
        try AX.requireNotSecure(target: nil, app: application)
        try Task.checkCancellation()
        guard AXUIElementPerformAction(item, kAXPressAction as CFString) == .success else { throw ServeError.unsupportedByApp }
        return [:]
    }

    // `focus`: raise the window and activate the app. The only command that takes focus.
    private static func focus(_ request: ServeRequest) throws -> [String: Any] {
        guard let id = request.window else { throw ServeError.internal }
        let resolved = try actionApp(request, .focus)
        let pid = resolved.app.processIdentifier
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        let live = try LiveWindow.find(id, pid: pid)
        let title = LiveWindow.all(pid: pid).first(where: { $0.id == id })?.title
        let window = try AX.window(pid: pid, bounds: live.bounds, title: title)
        try Task.checkCancellation()
        guard AXUIElementPerformAction(window, kAXRaiseAction as CFString) == .success else { throw ServeError.unsupportedByApp }
        let activated: Bool
        if #available(macOS 14, *) { activated = resolved.app.activate() } else { activated = resolved.app.activate(options: []) }
        guard activated else { throw ServeError.unsupportedByApp }
        return [:]
    }
}
