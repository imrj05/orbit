import AppKit
// The SDK declares kAXTrustedCheckOptionPrompt as a mutable C global. Only read it on the main actor.
@preconcurrency import ApplicationServices
import ScreenCaptureKit

// ScreenCaptureKit window discovery needs Screen Recording even for AX operations.
// Normal operations only preflight; only the Settings command below may request access.
extension Operation {
    func requirePermissions() throws {
        guard CGPreflightScreenCaptureAccess(), (self != .buttons && self != .press) || AXIsProcessTrusted() else {
            throw Refusal.unavailable
        }
    }
}

private enum PermissionCommand: String {
    case status = "permission-status", request = "request-permissions"

    @MainActor func run() throws {
        if self == .request {
            func liveRules() throws -> Policy.Rules {
                let rules = try Policy.load()
                guard rules.enabled == true else { throw Refusal.blocked }
                return rules
            }
            // At most one request per missing permission; never poll for a grant.
            // A prompt can outlive a Settings edit, so don't reuse the first read.
            let rules = try liveRules()
            // Post-event access is filed under Accessibility: when this run asks for that,
            // one switch must not raise two dialogs, so it is asked for on a later run.
            let trustedAtStart = AXIsProcessTrusted()
            if rules.needsScreen && !CGPreflightScreenCaptureAccess() {
                try Consent.requireConsole()
                if try liveRules().needsScreen { _ = CGRequestScreenCaptureAccess() }
            }
            if try liveRules().needsAccessibility && !AXIsProcessTrusted() {
                try Consent.requireConsole()
                if try liveRules().needsAccessibility {
                    let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
                    _ = AXIsProcessTrustedWithOptions([key: true] as CFDictionary)
                }
            }
            // Posting clicks and keys: filed under Accessibility, but it can lag behind that switch.
            if trustedAtStart, try liveRules().needsPostEvents, !CGPreflightPostEventAccess() {
                try Consent.requireConsole()
                if try liveRules().needsPostEvents { _ = CGRequestPostEventAccess() }
            }
            // Clipboard reads: only while the system would still ask (Default). Ask and Always
            // Deny are the person's own choice in System Settings; never re-prompt over them.
            if try liveRules().allowsAutonomous("clipboard") && !Clipboard.readsAllowed && Clipboard.access == .systemDefault {
                try Consent.requireConsole()
                if try liveRules().allowsAutonomous("clipboard") { Clipboard.requestAccess() }
            }
            // Full-screen control's watch tap (Esc Esc, pause on a real mouse movement).
            if try liveRules().needsInputMonitoring && !CGPreflightListenEventAccess() {
                try Consent.requireConsole()
                if try liveRules().needsInputMonitoring { _ = CGRequestListenEventAccess() }
            }
        }
        let status = ["screen": CGPreflightScreenCaptureAccess(), "accessibility": AXIsProcessTrusted(),
                      "input_monitoring": CGPreflightListenEventAccess(), "clipboard": Clipboard.readsAllowed,
                      "post_events": CGPreflightPostEventAccess(),
                      // Whether `request-permissions` can still raise the paste alert (only while the
                      // setting is the system default); false before macOS 15.4, where access is nil.
                      "clipboard_asks": Clipboard.access == .systemDefault && !Clipboard.readsAllowed]
        try FileHandle.standardOutput.write(contentsOf: JSONEncoder().encode(status))
    }
}

@MainActor enum Consent {
    static let caller = getppid()

    static func requireConsole() throws {
        guard caller > 1, getppid() == caller, let s = CGSessionCopyCurrentDictionary() as? [String: Any],
              s[kCGSessionOnConsoleKey] as? Bool == true, s[kCGSessionLoginDoneKey] as? Bool == true,
              s[kCGSessionUserIDKey] as? UInt32 == getuid(), s["CGSSessionScreenIsLocked"] as? Bool != true,
              !NSScreen.screens.isEmpty else { throw Refusal.unavailable }
    }

    static func front(_ window: NSWindow) {
        NSApp.activate(ignoringOtherApps: true)
        window.level = .floating
        window.sharingType = .none
        window.makeKeyAndOrderFront(nil)
    }

    // Cancel owns both Return and the initial focus. A picker has no implicit first choice.
    static func ask(_ title: String, _ detail: String, action: String, accessory: NSView? = nil) throws {
        try requireConsole()
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = detail
        let cancel = alert.addButton(withTitle: "Cancel")
        cancel.keyEquivalent = "\r"
        alert.addButton(withTitle: action).keyEquivalent = ""
        alert.accessoryView = accessory
        front(alert.window)
        guard alert.runModal() == .alertSecondButtonReturn else { throw Refusal.cancelled }
        try requireConsole()
    }

    static func choose(_ title: String, _ detail: String, _ choices: [String], action: String) throws -> Int {
        guard !choices.isEmpty else { throw Refusal.unavailable }
        let popup = NSPopUpButton(frame: NSRect(x: 0, y: 0, width: 520, height: 30), pullsDown: false)
        popup.addItem(withTitle: "Choose…")
        // addItem(withTitle:) coalesces duplicate titles. Never let AppKit remap an index.
        for choice in choices { popup.menu?.addItem(NSMenuItem(title: choice, action: nil, keyEquivalent: "")) }
        popup.selectItem(at: 0)
        try ask(title, detail, action: action, accessory: popup)
        let index = popup.indexOfSelectedItem - 1
        guard choices.indices.contains(index) else { throw Refusal.cancelled }
        return index
    }
}

@MainActor struct Target {
    let operation: Operation
    let window: SCWindow
    let app: NSRunningApplication
    let pid: pid_t
    let ownerName: String
    let bundle: String

    var caption: String { "#\(window.windowID) · \(ownerName) [\(bundle)] · \(window.title ?? "Untitled window")" }

    init?(_ w: SCWindow, operation: Operation) {
        guard w.windowID != 0, w.isOnScreen, w.windowLayer == 0,
              let owner = w.owningApplication, owner.processID > 1, owner.processID != getpid(),
              let app = NSRunningApplication(processIdentifier: owner.processID),
              !app.isTerminated, app.activationPolicy == .regular,
              app.bundleIdentifier == owner.bundleIdentifier,
              let executable = app.executableURL?.resolvingSymlinksInPath().path,
              Policy.eligible(bundle: owner.bundleIdentifier, name: owner.applicationName, executable: executable, operation: operation),
              w.title.map({ $0.isEmpty || Policy.plain($0, bytes: 512) }) ?? true,
              (try? Policy.dimensions(w.frame.size)) != nil else { return nil }
        self.operation = operation
        window = w; self.app = app; pid = owner.processID; ownerName = owner.applicationName; bundle = owner.bundleIdentifier
    }

    func verifyInstance() throws {
        try Consent.requireConsole()
        guard app.processIdentifier == pid, let current = NSRunningApplication(processIdentifier: pid),
              current.isEqual(app), !app.isTerminated, current.bundleIdentifier == bundle else { throw Refusal.changed }
    }

    static func windows(_ op: Operation) async throws -> [SCWindow] {
        try Policy.requireUnblocked(op)
        try op.requirePermissions()
        return try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true).windows
    }

    func refreshed() async throws -> SCWindow {
        let windows = try await Self.windows(operation)
        try verifyInstance()
        guard let w = windows.first(where: { $0.windowID == window.windowID }), let now = Target(w, operation: operation),
              now.pid == pid, now.app.isEqual(app), now.caption == caption else { throw Refusal.changed }
        return w
    }

    static func pick(_ op: Operation) async throws -> Target {
        let targets = try await windows(op).compactMap { Target($0, operation: op) }.sorted { $0.caption < $1.caption }
        let index = try Consent.choose("Orbit: choose a window for \(op.rawValue)", "Only this window will be used for this request. Nothing has been shared with pi or its provider.", targets.map(\.caption), action: "Use Selected Window")
        try Policy.requireUnblocked(op)
        return targets[index]
    }
}

@MainActor func captureConfig(_ window: SCWindow) throws -> SCStreamConfiguration {
    let config = SCStreamConfiguration()
    (config.width, config.height) = try Policy.dimensions(window.frame.size)
    config.showsCursor = false
    config.capturesAudio = false
    if #available(macOS 14, *) { config.ignoreShadowsSingleWindow = true }
    if #available(macOS 14.2, *) { config.includeChildWindows = false }
    if #available(macOS 15, *) { config.captureMicrophone = false }
    return config
}

@available(macOS 14, *) @MainActor private func snapshot(_ target: Target) async throws -> Data {
    let window = try await target.refreshed()
    try Policy.requireUnblocked(.snapshot)
    try Operation.snapshot.requirePermissions()
    let image = try await SCScreenshotManager.captureImage(contentFilter: SCContentFilter(desktopIndependentWindow: window), configuration: try captureConfig(window))
    guard image.width <= 1280, image.height <= 1280 else { throw Refusal.unavailable }
    let bitmap = NSBitmapImageRep(cgImage: image)
    for quality in [0.72, 0.50, 0.30] {
        guard let jpeg = bitmap.representation(using: .jpeg, properties: [.compressionFactor: quality]), jpeg.count <= Policy.jpegLimit else { continue }
        let preview = NSImageView(frame: NSRect(x: 0, y: 0, width: 480, height: 280))
        preview.imageScaling = .scaleProportionallyUpOrDown
        preview.image = NSImage(data: jpeg)
        guard preview.image != nil else { throw Refusal.unavailable }
        try Consent.ask("Share this snapshot with pi and its model provider?", target.caption, action: "Share Snapshot", accessory: preview)
        _ = try await target.refreshed()
        return jpeg
    }
    throw Refusal.unavailable
}

@main enum ComputerUseHelper {
    @MainActor static func main() {
        // First, before any TCC-checked call: run on this helper's own grants.
        Responsibility.ensureOwn()
        let args = CommandLine.arguments
        if args.count == 2, let command = PermissionCommand(rawValue: args[1]) {
            do { try command.run(); return }
            catch Refusal.blocked { fail(blockedMessage) }
            catch { fail("Permission check unavailable.") }
        }
        // Autonomous mode: Orbit drives it over stdio and owns approval. No consent
        // dialog, no deadline; it lives as long as stdin and the parent do.
        if args.count == 2, args[1] == "serve" {
            // Only the Orbit that ships this helper may drive it (see `Host`).
            do { try Host.requireOrbit() } catch { fail("Not started by Orbit.") }
            let lifeline = lifeline()
            withExtendedLifetime(lifeline) { Serve.run() }
        }
        guard let op = Operation(arguments: args) else { fail("Expected a fixed computer-use command.") }
        do { try Policy.requireUnblocked(op) } catch { fail(blockedMessage) }
        let parent = Consent.caller
        let (watchdog, signals) = lifeline()
        alarm(300)
        let app = NSApplication.shared
        guard app.setActivationPolicy(.accessory) else { fail("No interactive desktop.") }
        Task { @MainActor in
            do {
                try Consent.requireConsole()
                if op == .snapshot { guard #available(macOS 14, *) else { fail("Snapshot requires macOS 14 or newer.") } }
                if op == .record { guard #available(macOS 15, *) else { fail("Recording requires macOS 15 or newer.") } }
                let target = try await Target.pick(op)
                let output: Data
                switch op {
                case .snapshot:
                    guard #available(macOS 14, *) else { throw Refusal.unavailable }
                    output = try await snapshot(target)
                case .record:
                    guard #available(macOS 15, *) else { throw Refusal.unavailable }
                    output = try await record(target)
                case .buttons, .press:
                    output = try await accessibility(op, target)
                }
                try Consent.requireConsole()
                guard getppid() == parent else { throw Refusal.cancelled }
                try Policy.requireUnblocked(op)
                try FileHandle.standardOutput.write(contentsOf: output)
                exit(0)
            } catch Refusal.blocked { fail(blockedMessage) }
              catch Refusal.cancelled { fail("Cancelled.") }
              catch Refusal.changed { fail("Selection changed; request cancelled.") }
              catch { fail("Operation unavailable. Check permissions and window availability.") }
        }
        withExtendedLifetime((watchdog, signals)) { app.run() }
        exit(1)
    }

    // Independent of AppKit's modal run loop, AX IPC and ScreenCaptureKit callbacks.
    // The OS tears down this process's capture on exit. No recorder subprocess exists.
    @MainActor private static func lifeline() -> (any DispatchSourceTimer, [any DispatchSourceSignal]) {
        let parent = Consent.caller
        guard parent > 1 else { fail("No active caller.") }
        let watchdog = DispatchSource.makeTimerSource(queue: DispatchQueue.global(qos: .userInitiated))
        watchdog.schedule(deadline: .now(), repeating: .milliseconds(200))
        watchdog.setEventHandler { @Sendable in if getppid() != parent { exit(1) } }
        watchdog.resume()
        // Run private-file cleanup for a normal abort or deadline, even if an AX
        // call is stuck. SIGKILL still tears down the capture at the OS boundary.
        let signals = [SIGTERM, SIGINT, SIGHUP, SIGALRM].map { number in
            signal(number, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: number, queue: .global(qos: .userInitiated))
            source.setEventHandler { @Sendable in exit(1) }
            source.resume()
            return source
        }
        return (watchdog, signals)
    }

    private static let blockedMessage = "Blocked in Orbit computer-use permissions."

    private static func fail(_ message: String) -> Never {
        try? FileHandle.standardError.write(contentsOf: Data((message + "\n").utf8))
        exit(1)
    }
}
