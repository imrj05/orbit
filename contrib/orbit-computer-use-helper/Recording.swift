import AppKit
import ScreenCaptureKit
import UniformTypeIdentifiers

@available(macOS 15, *) @MainActor private final class RecordingControls: NSObject, SCStreamDelegate, SCRecordingOutputDelegate {
    let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 340, height: 84), styleMask: [.titled], backing: .buffered, defer: false)
    var stopRequested = false
    var failed = false
    var finished = false

    func show() {
        panel.title = "Orbit · Recording selected window"
        panel.hidesOnDeactivate = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        let stop = NSButton(title: "Stop Recording", target: self, action: #selector(stopNow))
        stop.frame = NSRect(x: 70, y: 24, width: 200, height: 32)
        panel.contentView?.addSubview(stop)
        panel.center()
        Consent.front(panel)
    }
    @objc private func stopNow() { stopRequested = true }
    nonisolated func stream(_ stream: SCStream, didStopWithError error: Error) { Task { @MainActor in self.failed = true } }
    nonisolated func recordingOutput(_ recordingOutput: SCRecordingOutput, didFailWithError error: Error) { Task { @MainActor in self.failed = true } }
    nonisolated func recordingOutputDidFinishRecording(_ recordingOutput: SCRecordingOutput) { Task { @MainActor in self.finished = true } }
}

@available(macOS 15, *) @MainActor func record(_ target: Target) async throws -> Data {
    let panel = NSSavePanel()
    panel.allowedContentTypes = [.mpeg4Movie]
    panel.nameFieldStringValue = "Window Recording.mp4"
    panel.message = "Choose a new local file. Orbit sends only its path to pi and its provider, not the video."
    Consent.front(panel)
    guard panel.runModal() == .OK, let destination = panel.url else { throw Refusal.cancelled }
    try Policy.requireUnblocked(.record)
    let folder = destination.deletingLastPathComponent()
    guard destination.isFileURL, destination.pathExtension.lowercased() == "mp4",
          Policy.plain(destination.path, bytes: 4096), try folder.resourceValues(forKeys: [.volumeIsLocalKey]).volumeIsLocal == true,
          !FileManager.default.fileExists(atPath: destination.path) else { throw Refusal.unavailable }
    try Consent.ask("Start a silent recording of this window?", target.caption + "\n\nStop at any time, or recording stops after \(Policy.recordingSeconds) seconds. Only this path is shared with pi and its model provider:\n" + destination.path, action: "Start Recording")
    let window = try await target.refreshed()
    let config = try captureConfig(window)
    config.minimumFrameInterval = CMTime(value: 1, timescale: 15)
    let controls = RecordingControls()
    let stream = SCStream(filter: SCContentFilter(desktopIndependentWindow: window), configuration: config, delegate: controls)
    // Private staging on the destination volume. Publish only a finalized file;
    // link(2) is atomic and refuses to replace an existing file or symlink.
    let stage = try FileManager.default.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: destination, create: true)
    guard chmod(stage.path, 0o700) == 0 else { throw Refusal.unavailable }
    let movie = stage.appendingPathComponent("window.mp4")
    let moviePath = movie.path, stagePath = stage.path
    atexit_b { @Sendable in unlink(moviePath); rmdir(stagePath) }
    defer { unlink(moviePath); rmdir(stagePath) }
    let settings = SCRecordingOutputConfiguration()
    settings.outputURL = movie
    settings.outputFileType = .mp4
    let output = SCRecordingOutput(configuration: settings, delegate: controls)
    try stream.addRecordingOutput(output)
    controls.show()
    defer { controls.panel.orderOut(nil) }
    // Also bound a hung start/stop/finalization, independently of the main actor.
    alarm(UInt32(Policy.recordingSeconds + 5))
    let deadline = ContinuousClock.now + .seconds(Policy.recordingSeconds)
    try Policy.requireUnblocked(.record)
    try Operation.record.requirePermissions()
    try await stream.startCapture()
    do {
        var nextPolicyCheck = ContinuousClock.now
        while !controls.stopRequested && ContinuousClock.now < deadline {
            if ContinuousClock.now >= nextPolicyCheck {
                try Policy.requireUnblocked(.record)
                nextPolicyCheck = ContinuousClock.now + .seconds(1)
            }
            try target.verifyInstance()
            guard !controls.failed, !controls.finished, controls.panel.isVisible,
                  let entries = CGWindowListCopyWindowInfo(.optionIncludingWindow, window.windowID) as? [[String: Any]],
                  let entry = entries.first, entry[kCGWindowOwnerPID as String] as? pid_t == target.pid,
                  entry[kCGWindowIsOnscreen as String] as? Bool == true else { throw Refusal.changed }
            try await Task.sleep(for: .milliseconds(150))
        }
    } catch {
        try? await stream.stopCapture()
        throw error
    }
    try await stream.stopCapture()
    while !controls.finished && !controls.failed { try await Task.sleep(for: .milliseconds(40)) }
    guard !controls.failed, output.recordedDuration.seconds > 0, output.recordedFileSize > 0 else { throw Refusal.unavailable }
    _ = try await target.refreshed()
    guard chmod(moviePath, 0o600) == 0 else { throw Refusal.unavailable }
    try Policy.requireUnblocked(.record)
    guard link(moviePath, destination.path) == 0 else { throw Refusal.unavailable }
    return Data((destination.path + "\n").utf8)
}
