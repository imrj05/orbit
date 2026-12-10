import AppKit
import ImageIO
import os
@preconcurrency import ScreenCaptureKit
import UniformTypeIdentifiers
import VideoToolbox

// The live preview Orbit's Computer dock shows: one window (or, under full-screen control,
// one display with Orbit's own windows left out; its id then rides in the `window` field), ~5 fps, small JPEG frames
// written to stdout as `{"preview":{...}}` lines with no `id`. They go through
// `ServeOutput`, the same serialized writer command replies use, so lines never
// interleave. Frames carry pixels and the window title only (never accessibility text
// or field values), and the host never forwards them to pi or the model.
//
// One stream per helper: starting another replaces it. The stream stops itself, and says
// so with `{"preview_stopped":{"window","reason"}}`, when the window closes or capture
// fails (`window_gone`), the policy no longer allows `app` (`blocked`) or the console is
// locked or switched away (`console`). A `preview_start` that fails writes the same line
// for its window (besides its error reply), after stopping the stream it replaced. An
// explicit `preview_stop` or a replacement writes no such line: the host asked for it.

enum PreviewStopReason: String, Error { case windowGone = "window_gone", blocked, console }

// What the serve loop's checks say about the previewed window right now.
enum PreviewWatch {
    // Still the granted window, at `points` (its size now): send the frame with this
    // title ("" when it isn't plain).
    case live(title: String, points: CGSize)
    case stop(PreviewStopReason)
}

@available(macOS 14, *) @MainActor final class PreviewStream {
    private static var current: PreviewStream?
    // Bumped on every start and stop, so a frame or error from a replaced stream is dropped
    // and a start that was overtaken while it awaited never begins capture.
    private(set) static var generation = 0
    // Off the main thread: each sample is turned into a JPEG here, one at a time.
    private static let queue = DispatchQueue(label: "dev.orbit.computer-use.preview", qos: .utility)

    // The window id, or the display id for a display preview: what `preview` lines carry as `window`.
    let window: UInt32
    private let stream: SCStream
    private let sink: PreviewSink
    private let token: Int
    // `full`: also re-check the policy and the console (every `previewAuditFrames` frames
    // and on the timer); otherwise only that the window still exists, plus its title.
    private let watch: (_ full: Bool) -> PreviewWatch
    private var frames = 0
    private var size: CGSize
    private var timer: Task<Void, Never>?

    private init(window: UInt32, stream: SCStream, sink: PreviewSink, token: Int, size: CGSize, watch: @escaping (Bool) -> PreviewWatch) {
        self.window = window; self.stream = stream; self.sink = sink; self.token = token; self.size = size; self.watch = watch
    }

    // Start the stream of `window` for a `preview_start` that stopped the running stream
    // and read `token` (the generation) before its first await. Returns once capture has
    // started; throws `cancelled` when a stop or newer start landed in between.
    static func start(_ window: SCWindow, token: Int, watch: @escaping (Bool) -> PreviewWatch) async throws {
        // `token` is already unique to this start: the caller's `stop(nil)` bumped it.
        guard Policy.previewStartCurrent(token: token, generation: generation) else { throw ServeError.cancelled }
        guard let size = Policy.previewSize(window.frame.size) else { throw ServeError.windowGone }
        let config = try configuration(window, size: size)
        try await begin(SCContentFilter(desktopIndependentWindow: window), id: window.windowID, size: size, config: config, token: token, watch: watch)
    }

    // The display form: the whole display minus `excluding` (Orbit and this helper), sized
    // like a window of the display's point size. Same token, checks and stop rules.
    static func start(display: SCDisplay, excluding: [SCRunningApplication], token: Int, watch: @escaping (Bool) -> PreviewWatch) async throws {
        guard Policy.previewStartCurrent(token: token, generation: generation) else { throw ServeError.cancelled }
        guard let size = Policy.previewSize(CGSize(width: display.width, height: display.height)) else { throw ServeError.windowGone }
        let config = SCStreamConfiguration()
        applyStreamSettings(config, size: size)
        let filter = SCContentFilter(display: display, excludingApplications: excluding, exceptingWindows: [])
        try await begin(filter, id: display.displayID, size: size, config: config, token: token, watch: watch)
    }

    private static func begin(_ filter: SCContentFilter, id: UInt32, size: CGSize, config: SCStreamConfiguration, token: Int,
                              watch: @escaping (Bool) -> PreviewWatch) async throws {
        let sink = PreviewSink(token: token)
        let stream = SCStream(filter: filter, configuration: config, delegate: sink)
        do { try stream.addStreamOutput(sink, type: .screen, sampleHandlerQueue: queue) } catch { throw ServeError.internal }
        do { try await stream.startCapture() } catch { throw CGPreflightScreenCaptureAccess() ? ServeError.windowGone : ServeError.permissionScreen }
        // A `preview_stop` or another start overtook this one while capture was starting.
        guard Policy.previewStartCurrent(token: token, generation: generation), !Task.isCancelled else {
            Task { try? await stream.stopCapture() }
            throw ServeError.cancelled
        }
        let preview = PreviewStream(window: id, stream: stream, sink: sink, token: token, size: size, watch: watch)
        current = preview
        // Frames only arrive when the window changes, so a still window would never be
        // re-checked; the timer covers that at the same cadence (25 frames at 5 fps).
        let seconds = Policy.previewAuditFrames / Int(Policy.previewFPS)
        preview.timer = Task { @MainActor in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(seconds))
                guard !Task.isCancelled, generation == token else { return }
                switch watch(true) {
                case .stop(let reason): stop(reason)
                case .live(_, let points): current?.follow(points)
                }
            }
        }
    }

    // Stop the running stream, if any. `reason` is set only when the helper stops it on its own.
    static func stop(_ reason: PreviewStopReason?) {
        generation += 1
        guard let preview = current else { return }
        current = nil
        preview.timer?.cancel()
        let stream = preview.stream
        Task { try? await stream.stopCapture() }
        if let reason {
            ServeOutput.send(["preview_stopped": ["window": Int(preview.window), "reason": reason.rawValue] as [String: Any]])
        }
    }

    // On the main actor, in arrival order: check, then write the frame line.
    fileprivate static func deliver(_ token: Int, jpeg: String, width: Int, height: Int) {
        guard let preview = current, preview.token == token else { return }
        preview.frames += 1
        switch preview.watch(preview.frames % Policy.previewAuditFrames == 0) {
        case .stop(let reason): stop(reason)
        case .live(let title, let points):
            preview.follow(points)
            ServeOutput.send(["preview": ["window": Int(preview.window), "jpeg": jpeg, "size": [width, height], "title": title] as [String: Any]])
        }
    }

    fileprivate static func failed(_ token: Int) {
        guard current?.token == token else { return }
        stop(.windowGone)
    }

    // A resized window: follow its new aspect rather than letterbox it into the old size.
    private func follow(_ points: CGSize) {
        guard let next = Policy.previewSize(points), next != size else { return }
        size = next
        let config = SCStreamConfiguration()
        Self.applyStreamSettings(config, size: next)
        let stream = stream
        Task { try? await stream.updateConfiguration(config) }
    }

    private static func configuration(_ window: SCWindow, size: CGSize) throws -> SCStreamConfiguration {
        // The screenshot config (no cursor, audio, shadow or child windows), then the preview's own size and rate.
        let config = try captureConfig(window)
        applyStreamSettings(config, size: size)
        return config
    }

    private static func applyStreamSettings(_ config: SCStreamConfiguration, size: CGSize) {
        config.width = Int(size.width)
        config.height = Int(size.height)
        config.minimumFrameInterval = CMTime(value: 1, timescale: Policy.previewFPS)
        config.pixelFormat = kCVPixelFormatType_32BGRA
        // Few buffers in flight: a late frame is worth less than the next one.
        config.queueDepth = 3
        config.showsCursor = false
        config.capturesAudio = false
        config.ignoreShadowsSingleWindow = true
        if #available(macOS 14.2, *) { config.includeChildWindows = false }
        if #available(macOS 15, *) { config.captureMicrophone = false }
    }
}

// Receives samples on `PreviewStream.queue`. Immutable, so it may cross threads.
@available(macOS 14, *) private final class PreviewSink: NSObject, SCStreamOutput, SCStreamDelegate, Sendable {
    let token: Int
    // At most one encoded frame waiting for the main actor; later samples are dropped
    // until it lands, so a busy main thread can't pile up frames in memory.
    private let inFlight = OSAllocatedUnfairLock(initialState: false)

    init(token: Int) { self.token = token }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sampleBuffer.isValid, Self.complete(sampleBuffer), let pixels = sampleBuffer.imageBuffer else { return }
        guard inFlight.withLock({ busy in
            if busy { return false }
            busy = true
            return true
        }) else { return }
        var handedOff = false
        defer { if !handedOff { inFlight.withLock { $0 = false } } }
        var image: CGImage?
        guard VTCreateCGImageFromCVPixelBuffer(pixels, options: nil, imageOut: &image) == noErr, let image,
              let jpeg = Self.jpeg(image) else { return } // over the cap at 0.4 too: drop this frame
        let encoded = jpeg.base64EncodedString(), token = token, width = image.width, height = image.height
        handedOff = true
        DispatchQueue.main.async { [self] in
            inFlight.withLock { $0 = false }
            MainActor.assumeIsolated { PreviewStream.deliver(token, jpeg: encoded, width: width, height: height) }
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: any Error) {
        let token = token
        DispatchQueue.main.async { MainActor.assumeIsolated { PreviewStream.failed(token) } }
    }

    // Idle, blank and suspended samples carry no new picture.
    private static func complete(_ buffer: CMSampleBuffer) -> Bool {
        guard let attachments = CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let raw = attachments.first?[.status] as? Int, let status = SCFrameStatus(rawValue: raw) else { return false }
        return status == .complete
    }

    // JPEG at 0.6, then once at 0.4; `nil` when it is still over the cap.
    private static func jpeg(_ image: CGImage) -> Data? {
        for quality in Policy.previewQualities {
            let data = NSMutableData()
            guard let destination = CGImageDestinationCreateWithData(data, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
            CGImageDestinationAddImage(destination, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
            guard CGImageDestinationFinalize(destination) else { return nil }
            if data.length <= Policy.previewJPEGLimit { return data as Data }
        }
        return nil
    }
}
