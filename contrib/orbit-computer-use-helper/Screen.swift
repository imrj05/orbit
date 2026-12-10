import AppKit
@preconcurrency import ApplicationServices
import Carbon.HIToolbox
@preconcurrency import ScreenCaptureKit

// Full-screen control for `serve`: the displays, a capture of one display with Orbit's own
// windows left out, and real mouse and keyboard input posted at the HID level. Every
// command re-reads the policy (`autonomous` must list "screen"); the serve loop has already
// checked the console. Full control never lifts an access level: before every posted event
// (every down/up pair, never between the two halves) the frontmost app and the app owning
// the window under the target point are resolved and `Policy.screenAllows` decides. Every
// posted event carries `Policy.eventMarker`, so the watch tap below can tell the person's
// input from the helper's.

@MainActor enum ScreenControl {
    static let commands: Set<String> = ["displays", "screen_shot", "screen_click", "screen_type", "screen_key", "screen_scroll", "screen_move", "watch_start"]
    static let displayLimit: UInt32 = 16

    // `nil` when `request` is not a full-control command.
    static func execute(_ request: ServeRequest) async throws -> [String: Any]? {
        guard commands.contains(request.cmd) else { return nil }
        try Serve.requireAutonomous("screen")
        switch request.cmd {
        case "displays": return try displays()
        case "screen_shot": return try await shot(request)
        case "screen_click": return try click(request)
        case "screen_type": return try await type(request)
        case "screen_key": return try await key(request)
        case "screen_scroll": return try scroll(request)
        case "screen_move": return try move(request)
        default: return ["tap": Watch.start()] // watch_start: no tap is a status, never an error
        }
    }

    // MARK: Displays

    static func activeDisplays() -> [CGDirectDisplayID] {
        var ids = [CGDirectDisplayID](repeating: 0, count: Int(displayLimit))
        var count: UInt32 = 0
        guard CGGetActiveDisplayList(displayLimit, &ids, &count) == .success else { return [] }
        return Array(ids.prefix(Int(count)))
    }

    // The display's frame now (global top-left points, as CGEvent uses); gone is `window_gone`.
    static func liveFrame(_ id: CGDirectDisplayID) throws -> CGRect {
        guard activeDisplays().contains(id) else { throw ServeError.windowGone }
        return CGDisplayBounds(id)
    }

    private static func array(_ r: CGRect) -> [Double] { [r.origin.x, r.origin.y, r.size.width, r.size.height].map(Double.init) }

    private static func displays() throws -> [String: Any] {
        guard CGPreflightScreenCaptureAccess() else { throw ServeError.permissionScreen }
        let main = CGMainDisplayID()
        return ["displays": activeDisplays().map { ["display": Int($0), "frame": array(CGDisplayBounds($0)), "main": $0 == main] as [String: Any] }]
    }

    // Pixels per point of the display's current mode (1 when it can't be read).
    private static func pixelScale(_ id: CGDirectDisplayID) -> CGFloat {
        guard let mode = CGDisplayCopyDisplayMode(id), mode.width > 0, mode.pixelWidth > 0 else { return 1 }
        return CGFloat(mode.pixelWidth) / CGFloat(mode.width)
    }

    // The ScreenCaptureKit display and the apps a capture of it leaves out: `exclude` (the
    // host's own pid, Orbit), the parent that launched this helper, the helper itself and
    // anything else of Orbit's by bundle id.
    @available(macOS 14, *)
    private static func shareable(_ id: CGDirectDisplayID, exclude: pid_t) async throws -> (SCDisplay, [SCRunningApplication]) {
        let content: SCShareableContent
        do { content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true) }
        catch { throw CGPreflightScreenCaptureAccess() ? ServeError.internal : ServeError.permissionScreen }
        guard let display = content.displays.first(where: { $0.displayID == id }) else { throw ServeError.windowGone }
        let own: Set<pid_t> = [exclude, Consent.caller, getpid()]
        let excluding = content.applications.filter { own.contains($0.processID) || $0.bundleIdentifier.lowercased().hasPrefix("dev.orbit.") }
        try Task.checkCancellation()
        return (display, excluding)
    }

    // `screen_shot`: the display (Orbit's windows left out) at ≤ 1600 px on its longest edge,
    // ≤ 384 KiB JPEG, with the frame it was captured at; the host maps image pixels back to
    // display points with that frame, and a later action refuses if it has changed.
    private static func shot(_ request: ServeRequest) async throws -> [String: Any] {
        guard #available(macOS 14, *) else { throw ServeError.unsupportedByApp }
        guard let id = request.display, let exclude = request.excludePid else { throw ServeError.internal }
        guard CGPreflightScreenCaptureAccess() else { throw ServeError.permissionScreen }
        let frame = try liveFrame(id)
        guard let size = Policy.screenSize(points: frame.size, scale: pixelScale(id)) else { throw ServeError.windowGone }
        let (display, excluding) = try await shareable(id, exclude: exclude)
        let config = SCStreamConfiguration()
        config.width = Int(size.width)
        config.height = Int(size.height)
        config.showsCursor = false
        config.capturesAudio = false
        if #available(macOS 15, *) { config.captureMicrophone = false }
        let filter = SCContentFilter(display: display, excludingApplications: excluding, exceptingWindows: [])
        let image: CGImage
        do { image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config) }
        catch { throw CGPreflightScreenCaptureAccess() ? ServeError.windowGone : ServeError.permissionScreen }
        guard image.width <= Int(Policy.screenEdge), image.height <= Int(Policy.screenEdge) else { throw ServeError.internal }
        // Re-check after the await: the console, the policy or the display may have changed.
        do { try Consent.requireConsole() } catch { throw ServeError.blocked }
        try Serve.requireAutonomous("screen")
        guard Policy.sameFrame(frame, try liveFrame(id)) else { throw ServeError.windowGone }
        return ["jpeg": try Serve.jpeg(image, limit: Policy.screenJPEGLimit), "size": [image.width, image.height], "frame": array(frame)]
    }

    // The display form of `preview_start`: M3's stream, frame limits and stop rules, with the
    // display id in the `window` field and "screen" as the capability that keeps it alive.
    @available(macOS 14, *)
    static func startPreview(_ request: ServeRequest, token: Int) async throws {
        try Serve.requireAutonomous("screen")
        guard let id = request.display, let exclude = request.excludePid else { throw ServeError.internal }
        guard CGPreflightScreenCaptureAccess() else { throw ServeError.permissionScreen }
        _ = try liveFrame(id)
        let (display, excluding) = try await shareable(id, exclude: exclude)
        try Serve.requireAutonomous("screen")
        try await PreviewStream.start(display: display, excluding: excluding, token: token) { full in
            if full {
                do { try Consent.requireConsole() } catch { return .stop(.console) }
                do { try Serve.requireAutonomous("screen") } catch { return .stop(.blocked) }
            }
            guard activeDisplays().contains(id) else { return .stop(.windowGone) }
            return .live(title: "", points: CGDisplayBounds(id).size)
        }
    }

    // MARK: Levels

    // An app's access level, `nil` (never) for anything not a regular, identifiable app:
    // Orbit, this helper, the WindowServer (the menu bar), agents and auth UI included.
    private static func level(of app: NSRunningApplication?) -> Level? {
        guard let app, !app.isTerminated, app.activationPolicy == .regular, app.processIdentifier > 1, app.processIdentifier != getpid(),
              let bundle = app.bundleIdentifier, let name = app.localizedName,
              let executable = app.executableURL?.resolvingSymlinksInPath().path else { return nil }
        return Policy.level(bundle: bundle, name: name, executable: executable)
    }

    // The owner of the frontmost visible on-screen window (any layer) containing `point`.
    // Nothing there (the bare desktop) is nil, so never.
    private static func owner(at point: CGPoint) -> NSRunningApplication? {
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        for info in list {
            guard let dict = info[kCGWindowBounds as String] as? NSDictionary,
                  let bounds = CGRect(dictionaryRepresentation: dict as CFDictionary), bounds.contains(point) else { continue }
            if let alpha = info[kCGWindowAlpha as String] as? NSNumber, alpha.doubleValue <= 0 { continue }
            guard let pid = info[kCGWindowOwnerPID as String] as? NSNumber else { return nil }
            return NSRunningApplication(processIdentifier: pid.int32Value)
        }
        return nil
    }

    private static func pointer() throws -> CGPoint {
        guard let location = CGEvent(source: nil)?.location else { throw ServeError.internal }
        return location
    }

    // The frontmost app, when the frontmost app and the app under `point` allow `action`.
    @discardableResult
    private static func require(_ action: ScreenAction, at point: CGPoint) throws -> NSRunningApplication? {
        let front = NSWorkspace.shared.frontmostApplication
        guard Policy.screenAllows(front: level(of: front), underPointer: level(of: owner(at: point)), action: action) else { throw ServeError.blocked }
        return front
    }

    // MARK: Input

    private static func post(_ event: CGEvent) {
        event.setIntegerValueField(.eventSourceUserData, value: Policy.eventMarker)
        event.post(tap: .cghidEventTap)
    }

    private static func mouse(_ type: CGEventType, _ point: CGPoint, _ button: CGMouseButton = .left, flags: UInt64 = 0) throws -> CGEvent {
        guard let event = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: button) else { throw ServeError.internal }
        // Explicit, so a modifier the person is holding never rides along.
        event.flags = CGEventFlags(rawValue: flags)
        return event
    }

    // `x`,`y`: points inside the display as it was at `frame` (the screenshot's); any change voids them.
    private static func target(_ request: ServeRequest) throws -> CGPoint {
        guard let id = request.display, let shot = request.frame, let x = request.x, let y = request.y else { throw ServeError.internal }
        return try Policy.mapPoint(x: x, y: y, shot: shot, now: liveFrame(id))
    }

    // `screen_click`: move there, then down/up pairs (two for a double click). A plain left
    // click is `leftClick`; a right or modifier click is `otherClick` (full apps only).
    private static func click(_ request: ServeRequest) throws -> [String: Any] {
        let spec = try Policy.clickSpec(button: request.button, count: request.count, modifiers: request.modifiers)
        let point = try target(request)
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        let action: ScreenAction = spec.action == .click ? .leftClick : .otherClick
        let (down, up, button): (CGEventType, CGEventType, CGMouseButton) =
            spec.right ? (.rightMouseDown, .rightMouseUp, .right) : (.leftMouseDown, .leftMouseUp, .left)
        let moveEvent = try mouse(.mouseMoved, point)
        let pairs = try (1...spec.count).map { n -> (CGEvent, CGEvent) in
            let pair = (try mouse(down, point, button, flags: spec.flags), try mouse(up, point, button, flags: spec.flags))
            pair.0.setIntegerValueField(.mouseEventClickState, value: Int64(n))
            pair.1.setIntegerValueField(.mouseEventClickState, value: Int64(n))
            return pair
        }
        try Task.checkCancellation()
        try require(.move, at: point)
        post(moveEvent)
        for (d, u) in pairs {
            try require(action, at: point)
            post(d)
            post(u)
        }
        return [:]
    }

    // `screen_scroll`: a pixel wheel event at the point. Positive `dy` scrolls down, `dx` right.
    private static func scroll(_ request: ServeRequest) throws -> [String: Any] {
        let dx = try Policy.scrollDelta(request.dx), dy = try Policy.scrollDelta(request.dy)
        let point = try target(request)
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        let moveEvent = try mouse(.mouseMoved, point)
        // CGEvent wheel deltas are the other way round: positive wheel1 scrolls up.
        guard let wheel = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: -dy, wheel2: -dx, wheel3: 0) else { throw ServeError.internal }
        wheel.location = point
        wheel.flags = []
        try Task.checkCancellation()
        try require(.move, at: point)
        post(moveEvent)
        try require(.scroll, at: point)
        post(wheel)
        return [:]
    }

    private static func move(_ request: ServeRequest) throws -> [String: Any] {
        let point = try target(request)
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        let event = try mouse(.mouseMoved, point)
        try Task.checkCancellation()
        try require(.move, at: point)
        post(event)
        return [:]
    }

    // `screen_type`: M2's limits and unicode pairs, to whatever app is in front.
    private static func type(_ request: ServeRequest) async throws -> [String: Any] {
        let text = try Policy.typeText(request.text)
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        try await send(try Serve.textPairs(text), times: 1, as: .type)
        return [:]
    }

    // `screen_key`: M2's parser (≤ 16 combos) pressed `repeat` (1–50) times.
    private static func key(_ request: ServeRequest) async throws -> [String: Any] {
        let strokes = try Policy.parseKeys(request.keys ?? "")
        let times = try Policy.keyRepeat(request.repeats)
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        try await send(try Serve.keyPairs(strokes), times: times, as: .key)
        return [:]
    }

    // Keys go to the frontmost app, and there is no target point: the pointer's current
    // place stands in for it. Before every pair: M2's pacing (a settle after a key that may
    // move focus, and before the first, for a click that just did), the policy every 25
    // pairs, both levels, secure event input, and the front app's focused chain (re-read in
    // full when focus or the front app changed).
    private static func send(_ pairs: [Serve.KeyPair], times: Int, as action: ScreenAction) async throws {
        var verified: AXUIElement?
        var focusPid: pid_t?
        var settle = true
        var step = 0
        for _ in 0..<times {
            for pair in pairs {
                try await Task.sleep(for: .milliseconds(settle ? Policy.focusSettleMilliseconds : Serve.paceMilliseconds))
                if step > 0, step % Serve.recheckEvery == 0 { try Serve.requireAutonomous("screen") }
                guard let front = try require(action, at: pointer()) else { throw ServeError.blocked }
                guard !IsSecureEventInputEnabled() else { throw ServeError.blocked }
                let pid = front.processIdentifier
                if focusPid != pid { verified = nil; focusPid = pid }
                try Serve.secureFocus(AX.application(pid), verified: &verified)
                post(pair.down)
                post(pair.up)
                settle = pair.movesFocus
                step += 1
            }
        }
    }
}

// MARK: The watch tap

enum WatchEvent: String, Sendable { case stop, pause }

// While full control is on, a listen-only event tap (Input Monitoring) watches for Esc Esc
// (`{"screen_event":"stop"}`) and a real mouse movement (`{"screen_event":"pause"}`). The
// tap lives on its own CFRunLoop thread; detections hop to the main actor and are written
// only while that tap is still the current one. `watch_stop`, a new `watch_start` and the
// end of the session (the process exits with stdin) end it.
@MainActor enum Watch {
    private static var tap: WatchTap?
    private static var generation = 0
    private static var lastPause: ContinuousClock.Instant?
    // A held mouse keeps moving: one pause line a second is enough for the host.
    static let pauseInterval: Duration = .seconds(1)

    // Whether a tap is now watching. False without Input Monitoring or when the tap can't
    // be made; full control still works then, with Stop on the badge and the dock only.
    static func start() -> Bool {
        stop()
        guard CGPreflightListenEventAccess(), let tap = WatchTap(generation: generation) else { return false }
        self.tap = tap
        return true
    }

    static func stop() {
        generation += 1
        lastPause = nil
        tap?.invalidate()
        tap = nil
    }

    nonisolated static func detected(_ event: WatchEvent, generation: Int) {
        DispatchQueue.main.async { MainActor.assumeIsolated { report(event, generation: generation) } }
    }

    private static func report(_ event: WatchEvent, generation: Int) {
        guard generation == self.generation, tap != nil else { return }
        if event == .pause {
            let now = ContinuousClock.now
            if let lastPause, now - lastPause < pauseInterval { return }
            lastPause = now
        }
        ServeOutput.send(["screen_event": event.rawValue])
    }
}

// One listen-only tap and the thread that runs it. `port` is set once in `init`, `loop` and
// `ended` only under `lock`, and the detectors are touched only on the tap thread.
final class WatchTap: @unchecked Sendable {
    let generation: Int
    private var port: CFMachPort?
    private let lock = NSLock()
    private var loop: CFRunLoop?
    private var ended = false
    private var escape = EscapeDetector()
    private var motion = MotionDetector()

    init?(generation: Int) {
        self.generation = generation
        let types: [CGEventType] = [.keyDown, .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged,
                                    .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp]
        let mask = types.reduce(CGEventMask(0)) { $0 | (CGEventMask(1) << $1.rawValue) }
        // The tap holds this object unretained; the thread below retains it until its run loop ends.
        guard let port = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .tailAppendEventTap, options: .listenOnly, eventsOfInterest: mask,
                                           callback: { _, type, event, info in
                                               if let info { Unmanaged<WatchTap>.fromOpaque(info).takeUnretainedValue().handle(type, event) }
                                               return Unmanaged.passUnretained(event)
                                           }, userInfo: Unmanaged.passUnretained(self).toOpaque()) else { return nil }
        self.port = port
        let thread = Thread { [self] in run() }
        thread.name = "dev.orbit.computer-use.watch"
        thread.start()
    }

    private func run() {
        guard let port, let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, port, 0) else { return }
        let current = CFRunLoopGetCurrent()
        lock.lock()
        let go = !ended
        if go { loop = current }
        lock.unlock()
        guard go else { return }
        CFRunLoopAddSource(current, source, .commonModes)
        CGEvent.tapEnable(tap: port, enable: true)
        // Returns once the port is invalidated (its source goes with it) or the loop is stopped.
        CFRunLoopRun()
    }

    func invalidate() {
        lock.lock()
        ended = true
        let loop = loop
        lock.unlock()
        if let port {
            CGEvent.tapEnable(tap: port, enable: false)
            CFMachPortInvalidate(port)
        }
        if let loop { CFRunLoopStop(loop) }
    }

    private var isEnded: Bool {
        lock.lock()
        defer { lock.unlock() }
        return ended
    }

    // On the tap thread.
    private func handle(_ type: CGEventType, _ event: CGEvent) {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let port, !isEnded { CGEvent.tapEnable(tap: port, enable: true) }
            return
        }
        let ours = event.getIntegerValueField(.eventSourceUserData) == Policy.eventMarker
        let now = ProcessInfo.processInfo.systemUptime
        if type == .keyDown {
            // The helper's own keys and the keyboard's auto-repeat neither count toward nor reset Esc Esc.
            guard !ours, event.getIntegerValueField(.keyboardEventAutorepeat) == 0 else { return }
            let isEscape = event.getIntegerValueField(.keyboardEventKeycode) == Int64(kVK_Escape)
            if escape.keyDown(isEscape: isEscape, at: now) { Watch.detected(.stop, generation: generation) }
            return
        }
        // Every mouse event moves the anchor; only the person's motion can pause.
        if motion.moved(to: event.location, at: now, ours: ours) { Watch.detected(.pause, generation: generation) }
    }
}
