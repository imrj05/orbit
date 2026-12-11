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
    static let commands: Set<String> = ["displays", "screen_shot", "screen_click", "screen_type", "screen_key", "screen_scroll", "screen_move", "watch_start", "watch_resume"]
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
        case "watch_resume": Watch.resume(); return [:]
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
    // anything else of Orbit's by bundle id. Off-screen windows are listed too, so an Orbit
    // that is hidden or minimized when capture starts is still among the excluded apps.
    @available(macOS 14, *)
    private static func shareable(_ id: CGDirectDisplayID, exclude: pid_t) async throws -> (SCDisplay, [SCRunningApplication]) {
        let content: SCShareableContent
        do { content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: false) }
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

    // Who the host says is off limits beyond the levels: the apps other chats hold (by
    // bundle id) and Orbit's own pid (`exclude_pid`), sent with every screen_* command.
    struct Others {
        let held: Set<String>
        let orbit: pid_t?

        init(_ request: ServeRequest) {
            held = Set((request.held ?? []).map { $0.lowercased() })
            orbit = request.excludePid
        }
    }

    // An app's `Standing`: Orbit (by pid or bundle id) or this helper, an app another chat
    // holds, else its level (never when it has none).
    private static func standing(of app: NSRunningApplication?, _ others: Others) -> Standing {
        guard let app, !app.isTerminated else { return .never }
        let pid = app.processIdentifier
        let bundle = app.bundleIdentifier?.lowercased() ?? ""
        if pid == getpid() || pid == Consent.caller || pid == others.orbit || bundle.hasPrefix("dev.orbit.") { return .orbit }
        if others.held.contains(bundle) { return .held }
        return level(of: app).map(Standing.app) ?? .never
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

    // Before every posted pair: not halted by Esc Esc or a pause, and the frontmost app and
    // the app under `point` allow `action` (`Policy.screenRefusal`).
    private static func require(_ action: ScreenAction, at point: CGPoint, _ others: Others) throws {
        try Watch.requireRunning()
        switch Policy.screenRefusal(front: standing(of: NSWorkspace.shared.frontmostApplication, others),
                                    underPointer: standing(of: owner(at: point), others), action: action) {
        case nil: return
        case .protectedApp: throw ServeError.blocked
        case .orbitInFront: throw ServeFailure(.blocked, detail: "orbit_in_front")
        case .heldByOtherChat: throw ServeFailure(.blocked, detail: "held_by_other_chat")
        }
    }

    // The system-wide focused element and the pid that owns it: where key events land.
    // Unreadable is refused, never assumed to be the frontmost app.
    private static func keyFocus() throws -> (element: AXUIElement, pid: pid_t) {
        let system = AXUIElementCreateSystemWide()
        _ = AXUIElementSetMessagingTimeout(system, AX.messagingTimeout)
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(system, kAXFocusedUIElementAttribute as CFString, &value) == .success,
              let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { throw ServeError.blocked }
        // Checked: the CF type id above is AXUIElement's.
        let element = value as! AXUIElement
        var pid: pid_t = -1
        guard AXUIElementGetPid(element, &pid) == .success, pid > 1 else { throw ServeError.blocked }
        return (element, pid)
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
        let others = Others(request)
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
        try requireNotSecure(at: point)
        try require(.move, at: point, others)
        post(moveEvent)
        for (d, u) in pairs {
            try require(action, at: point, others)
            post(d)
            post(u)
        }
        return [:]
    }

    // Full-screen clicks keep app_click's rule: never into a password field. The element
    // under the point with its ancestors, and the focused chain of the app that owns it,
    // go through the same secure check; an element that cannot be read is refused.
    private static func requireNotSecure(at point: CGPoint) throws {
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        let system = AXUIElementCreateSystemWide()
        _ = AXUIElementSetMessagingTimeout(system, AX.messagingTimeout)
        var hit: AXUIElement?
        var pid: pid_t = -1
        guard AXUIElementCopyElementAtPosition(system, Float(point.x), Float(point.y), &hit) == .success, let hit,
              AXUIElementGetPid(hit, &pid) == .success, pid > 1 else { throw ServeError.unsupportedByApp }
        try AX.requireNotSecure(target: hit, app: AX.application(pid), unreadableFocusIsNone: true)
    }

    // `screen_scroll`: a pixel wheel event at the point. Positive `dy` scrolls down, `dx` right.
    private static func scroll(_ request: ServeRequest) throws -> [String: Any] {
        let others = Others(request)
        let dx = try Policy.scrollDelta(request.dx), dy = try Policy.scrollDelta(request.dy)
        let point = try target(request)
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        let moveEvent = try mouse(.mouseMoved, point)
        // CGEvent wheel deltas are the other way round: positive wheel1 scrolls up.
        guard let wheel = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: -dy, wheel2: -dx, wheel3: 0) else { throw ServeError.internal }
        wheel.location = point
        wheel.flags = []
        try Task.checkCancellation()
        try require(.move, at: point, others)
        post(moveEvent)
        try require(.scroll, at: point, others)
        post(wheel)
        return [:]
    }

    private static func move(_ request: ServeRequest) throws -> [String: Any] {
        let others = Others(request)
        let point = try target(request)
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        let event = try mouse(.mouseMoved, point)
        try Task.checkCancellation()
        try require(.move, at: point, others)
        post(event)
        return [:]
    }

    // `screen_type`: M2's limits and unicode pairs, to whatever app is in front.
    private static func type(_ request: ServeRequest) async throws -> [String: Any] {
        let text = try Policy.typeText(request.text)
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        try await send(try Serve.textPairs(text), times: 1, as: .type, Others(request))
        return [:]
    }

    // `screen_key`: M2's parser (≤ 16 combos) pressed `repeat` (1–50) times.
    private static func key(_ request: ServeRequest) async throws -> [String: Any] {
        let strokes = try Policy.parseKeys(request.keys ?? "")
        let times = try Policy.keyRepeat(request.repeats)
        guard !strokes.contains(where: Policy.reservedShortcut) else { throw ServeError.blocked }
        guard AXIsProcessTrusted() else { throw ServeError.permissionAX }
        guard CGPreflightPostEventAccess() else { throw ServeError.permissionEvents }
        try await send(try Serve.keyPairs(strokes), times: times, as: .key, Others(request))
        return [:]
    }

    // Keys land on the system-wide focused element, which a panel of another process (a
    // launcher, a password manager, Force Quit) can hold while the frontmost app is
    // unchanged; there is no target point, so the pointer's current place stands in for
    // it. Before every pair: M2's pacing (a settle after a key that may move focus, and
    // before the first, for a click that just did), not halted, the policy every 25 pairs,
    // the frontmost app, the focus owner and the app under the pointer (`keysRefusal`),
    // secure event input, the focused element's chain and its owner's focus (re-read in
    // full when the focused element changed), and the frontmost app's own focused chain
    // when another process holds key focus.
    private static func send(_ pairs: [Serve.KeyPair], times: Int, as action: ScreenAction, _ others: Others) async throws {
        var verified: AXUIElement?
        var frontVerified: AXUIElement?
        var frontPid: pid_t?
        var settle = true
        var step = 0
        for _ in 0..<times {
            for pair in pairs {
                try await Task.sleep(for: .milliseconds(settle ? Policy.focusSettleMilliseconds : Serve.paceMilliseconds))
                try Watch.requireRunning()
                if step > 0, step % Serve.recheckEvery == 0 { try Serve.requireAutonomous("screen") }
                let front = NSWorkspace.shared.frontmostApplication
                let focus = try keyFocus()
                switch Policy.keysRefusal(front: standing(of: front, others), underPointer: standing(of: owner(at: try pointer()), others),
                                          focusOwner: standing(of: NSRunningApplication(processIdentifier: focus.pid), others), action: action) {
                case .protectedApp: throw ServeError.blocked
                case .pointerOverProtected: throw ServeFailure(.blocked, detail: "pointer_over_protected")
                case .orbitInFront: throw ServeFailure(.blocked, detail: "orbit_in_front")
                case .heldByOtherChat: throw ServeFailure(.blocked, detail: "held_by_other_chat")
                case nil: break
                }
                guard let front, !IsSecureEventInputEnabled() else { throw ServeError.blocked }
                if verified.map({ !CFEqual($0, focus.element) }) ?? true {
                    try AX.requireNotSecure(target: focus.element, app: AX.application(focus.pid))
                    verified = focus.element
                }
                let pid = front.processIdentifier
                if pid != focus.pid {
                    if frontPid != pid { frontVerified = nil; frontPid = pid }
                    try Serve.secureFocus(AX.application(pid), verified: &frontVerified)
                }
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
    // When the watch started or last resumed: a pause needs `Policy.motionGrace` after it.
    private static var quietFrom: ContinuousClock.Instant?
    // Set by a detection and checked before every posted pair, so a running screen_type,
    // screen_key, click or scroll stops at once: Esc Esc is `cancelled`, a pause `paused`.
    // A new `watch_start` clears both; `watch_resume` clears a pause.
    private static var halt: ServeError?
    // A held mouse keeps moving: one pause line a second is enough for the host.
    static let pauseInterval: Duration = .seconds(1)

    // Whether a tap is now watching. False without Input Monitoring or when the tap can't
    // be made; full control still works then, with Stop on the badge and the dock only.
    static func start() -> Bool {
        stop()
        halt = nil
        quietFrom = .now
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

    static func resume() {
        if halt == .paused { halt = nil }
        // A movement right after Resume is a new pause, not one throttled away — once the
        // grace has passed (the hand that clicked Resume is still moving away).
        lastPause = nil
        quietFrom = .now
    }

    static func requireRunning() throws {
        if let halt { throw halt }
    }

    nonisolated static func detected(_ event: WatchEvent, generation: Int) {
        DispatchQueue.main.async { MainActor.assumeIsolated { report(event, generation: generation) } }
    }

    private static func report(_ event: WatchEvent, generation: Int) {
        guard generation == self.generation, tap != nil else { return }
        if event == .pause, !Policy.pauseCounts(at: .now, quietFrom: quietFrom) { return }
        switch event {
        case .stop: halt = .cancelled
        case .pause: if halt == nil { halt = .paused }
        }
        if event == .pause {
            let now = ContinuousClock.now
            if let lastPause, now - lastPause < pauseInterval { return }
            lastPause = now
        }
        ServeOutput.send(["screen_event": event.rawValue])
    }
}

// One listen-only tap and the thread that runs it. `loop` and `ended` only under `lock`.
final class WatchTap: @unchecked Sendable {
    let port: CFMachPort
    private let detector: WatchDetector
    private let lock = NSLock()
    private var loop: CFRunLoop?
    private var ended = false

    init?(generation: Int) {
        let detector = WatchDetector(generation: generation)
        let types: [CGEventType] = [.keyDown, .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged,
                                    .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp]
        let mask = types.reduce(CGEventMask(0)) { $0 | (CGEventMask(1) << $1.rawValue) }
        // The tap holds the detector unretained; this object retains it, and the thread below
        // retains this object until its run loop ends.
        guard let port = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .tailAppendEventTap, options: .listenOnly, eventsOfInterest: mask,
                                           callback: { _, type, event, info in
                                               if let info { Unmanaged<WatchDetector>.fromOpaque(info).takeUnretainedValue().handle(type, event) }
                                               return Unmanaged.passUnretained(event)
                                           }, userInfo: Unmanaged.passUnretained(detector).toOpaque()) else { return nil }
        self.port = port
        self.detector = detector
        // Before the thread starts, so the tap thread sees it.
        detector.tap = self
        let thread = Thread { [self] in run() }
        thread.name = "dev.orbit.computer-use.watch"
        thread.start()
    }

    private func run() {
        guard let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, port, 0) else { return }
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

    // Lock-guarded, so the tap thread may call it: never re-enables an invalidated tap.
    func enable() {
        lock.lock()
        defer { lock.unlock() }
        if !ended { CGEvent.tapEnable(tap: port, enable: true) }
    }

    func invalidate() {
        lock.lock()
        ended = true
        let loop = loop
        lock.unlock()
        CGEvent.tapEnable(tap: port, enable: false)
        CFMachPortInvalidate(port)
        if let loop { CFRunLoopStop(loop) }
    }
}

// The tap callback's state. Touched only on the tap thread (`tap` is set once, before it starts).
private final class WatchDetector: @unchecked Sendable {
    let generation: Int
    // Weak: the tap owns this detector.
    weak var tap: WatchTap?
    private var escape = EscapeDetector()
    private var motion = MotionDetector()

    init(generation: Int) { self.generation = generation }

    func handle(_ type: CGEventType, _ event: CGEvent) {
        // The system turned the tap off (too slow, or secure input): back on from this
        // thread, so Esc Esc never waits for a busy main actor.
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            tap?.enable()
            return
        }
        let ours = event.getIntegerValueField(.eventSourceUserData) == Policy.eventMarker
        let now = ProcessInfo.processInfo.systemUptime
        if type == .keyDown {
            // The helper's own keys neither count toward nor reset Esc Esc. The keyboard's
            // auto-repeat does count: holding Esc stops control.
            guard !ours else { return }
            let isEscape = event.getIntegerValueField(.keyboardEventKeycode) == Int64(kVK_Escape)
            if escape.keyDown(isEscape: isEscape, at: now) { Watch.detected(.stop, generation: generation) }
            return
        }
        // Every mouse event moves the anchor; only the person's motion can pause.
        if motion.moved(to: event.location, at: now, ours: ours) { Watch.detected(.pause, generation: generation) }
    }
}
