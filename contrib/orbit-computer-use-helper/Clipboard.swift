import AppKit

// The clipboard for `serve`: plain text only (`public.utf8-plain-text`), at most 100 000
// UTF-16 code units each way, under the policy's "clipboard" capability (re-read on every
// call). Anything that is not text reads as "". A secret a password manager marked
// concealed is never read.
@MainActor enum Clipboard {
    static let concealed = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")

    // `nil` when `request` is not a clipboard command.
    static func execute(_ request: ServeRequest) throws -> [String: Any]? {
        switch request.cmd {
        case "clipboard_read":
            try Serve.requireAutonomous("clipboard")
            return ["text": try read()]
        case "clipboard_write":
            let text: String
            do { text = try Policy.clipboardText(request.text) } catch { throw ServeError.internal }
            try Serve.requireAutonomous("clipboard")
            let board = NSPasteboard.general
            board.clearContents()
            guard board.setString(text, forType: .string) else { throw ServeError.internal }
            return [:]
        default:
            return nil
        }
    }

    private static func read() throws -> String {
        let board = NSPasteboard.general
        let types = board.types ?? []
        guard !types.contains(concealed) else { throw ServeError.blocked }
        guard types.contains(.string), let text = board.string(forType: .string) else { return "" }
        // Over the limit is refused whole rather than cut where the model can't tell.
        guard text.utf16.count <= Policy.clipboardLimit else { throw ServeError.unsupportedByApp }
        return text
    }
}
