import AppKit
import ApplicationServices
import ScreenCaptureKit

private func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success else { return nil }
    return value
}

private func belongs(_ element: AXUIElement, to pid: pid_t) -> Bool {
    var actual: pid_t = -1
    return AXUIElementGetPid(element, &actual) == .success && actual == pid
}

private func same(_ value: CFTypeRef?, _ element: AXUIElement) -> Bool {
    guard let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return false }
    return CFEqual(value, element)
}

private func frame(_ window: AXUIElement) -> CGRect? {
    guard let p = attribute(window, kAXPositionAttribute), CFGetTypeID(p) == AXValueGetTypeID(),
          let s = attribute(window, kAXSizeAttribute), CFGetTypeID(s) == AXValueGetTypeID() else { return nil }
    var point = CGPoint.zero, size = CGSize.zero
    guard AXValueGetValue(p as! AXValue, .cgPoint, &point), AXValueGetValue(s as! AXValue, .cgSize, &size) else { return nil }
    return CGRect(origin: point, size: size)
}

private func elements(_ root: AXUIElement, _ key: String, limit: Int) throws -> [AXUIElement] {
    var count = 0
    let status = AXUIElementGetAttributeValueCount(root, key as CFString, &count)
    if status == .attributeUnsupported || status == .noValue || (status == .success && count == 0) { return [] }
    guard status == .success, (1...limit).contains(count) else { throw Refusal.unavailable }
    var array: CFArray?
    guard AXUIElementCopyAttributeValues(root, key as CFString, 0, count, &array) == .success,
          let array, CFArrayGetCount(array) == count else { throw Refusal.changed }
    return try (array as [AnyObject]).map {
        guard CFGetTypeID($0) == AXUIElementGetTypeID() else { throw Refusal.unavailable }
        return $0 as! AXUIElement
    }
}

@MainActor private func selectedAXWindow(_ target: Target) async throws -> AXUIElement {
    // AX has no public WindowServer window-ID attribute. Require a title + exact
    // bounds match unique in BOTH inventories, then pin the AX object itself.
    let sc = try await target.refreshed()
    guard let title = sc.title, !title.isEmpty else { throw Refusal.unavailable }
    try Policy.requireUnblocked(target.operation)
    try target.operation.requirePermissions()
    let all = try await SCShareableContent.current.windows
    let pid = target.pid
    let candidates = all.filter { $0.owningApplication?.processID == pid && $0.title == title && $0.frame == sc.frame }
    guard candidates.count == 1, candidates[0].windowID == sc.windowID else { throw Refusal.changed }
    try target.verifyInstance()
    let application = AXUIElementCreateApplication(pid)
    try Policy.requireUnblocked(target.operation)
    let windows = try elements(application, kAXWindowsAttribute, limit: 128)
    let matches = try windows.filter {
        // An unreadable candidate isn't evidence of uniqueness.
        guard belongs($0, to: pid), let bounds = frame($0) else { throw Refusal.changed }
        guard bounds == sc.frame else { return false }
        guard let candidateTitle = attribute($0, kAXTitleAttribute) as? String else { throw Refusal.changed }
        return candidateTitle == title
    }
    guard matches.count == 1, let window = matches.first,
          attribute(window, kAXRoleAttribute) as? String == kAXWindowRole,
          attribute(window, kAXSubroleAttribute) as? String == kAXStandardWindowSubrole,
          attribute(window, kAXMinimizedAttribute) as? Bool == false,
          try !elements(window, kAXChildrenAttribute, limit: 256).contains(where: { attribute($0, kAXRoleAttribute) as? String == kAXSheetRole }) else { throw Refusal.changed }
    return window
}

private struct ActionButton {
    let element: AXUIElement
    let label: String
}

private func buttons(_ window: AXUIElement, _ pid: pid_t) throws -> [ActionButton] {
    var queue = [window], index = 0, result: [ActionButton] = []
    // Descend only known structural roles. Never traverse inputs, sheets, nested
    // windows, foreign processes, menus, or read AXValue (even for buttons).
    let containers = [kAXGroupRole, kAXToolbarRole, kAXSplitGroupRole, kAXScrollAreaRole, kAXTabGroupRole]
    while index < queue.count {
        let element = queue[index]; index += 1
        guard belongs(element, to: pid), let role = attribute(element, kAXRoleAttribute) as? String else { throw Refusal.changed }
        if !CFEqual(element, window) {
            guard same(attribute(element, kAXWindowAttribute), window), same(attribute(element, kAXTopLevelUIElementAttribute), window) else { continue }
        }
        if role == kAXButtonRole {
            guard attribute(element, kAXEnabledAttribute) as? Bool == true else { continue }
            var actions: CFArray?
            guard AXUIElementCopyActionNames(element, &actions) == .success, (actions as? [String])?.contains(kAXPressAction) == true else { continue }
            let title = attribute(element, kAXTitleAttribute) as? String
            guard let label = (title?.isEmpty == false ? title : attribute(element, kAXDescriptionAttribute) as? String),
                  Policy.plain(label, bytes: 96) else { continue }
            result.append(ActionButton(element: element, label: label))
            guard result.count <= Policy.buttonLimit else { throw Refusal.unavailable }
        } else if CFEqual(element, window) || containers.contains(role) {
            queue += try elements(element, kAXChildrenAttribute, limit: 256)
            guard queue.count <= 512 else { throw Refusal.unavailable }
        }
    }
    return result
}

@MainActor func accessibility(_ op: Operation, _ target: Target) async throws -> Data {
    let window = try await selectedAXWindow(target)
    let pid = target.pid
    let choices = try buttons(window, pid)
    let labels = choices.map(\.label)
    guard !choices.isEmpty else { throw Refusal.unavailable }
    if op == .buttons {
        let preview = NSScrollView(frame: NSRect(x: 0, y: 0, width: 480, height: 180))
        preview.hasVerticalScroller = true
        let text = NSTextView(frame: preview.bounds)
        text.isEditable = false
        text.string = labels.joined(separator: "\n")
        preview.documentView = text
        try Consent.ask("Share these button labels with pi and its model provider?", target.caption, action: "Share Labels", accessory: preview)
        guard CFEqual(try await selectedAXWindow(target), window), try buttons(window, pid).map(\.label) == labels else { throw Refusal.changed }
        return Data((labels.joined(separator: "\n") + "\n").utf8)
    }
    guard op == .press else { throw Refusal.unavailable }
    let index = try Consent.choose("Choose the button to press", target.caption, labels, action: "Review Button")
    try Policy.requireUnblocked(op)
    let chosen = choices[index]
    guard labels.filter({ $0 == chosen.label }).count == 1 else { throw Refusal.unavailable }
    try Consent.ask("Press “\(chosen.label)” once?", target.caption + "\n\nThis performs the button’s own Accessibility press action. Only completion is returned to pi.", action: "Press Button")
    guard CFEqual(try await selectedAXWindow(target), window) else { throw Refusal.changed }
    let matches = try buttons(window, pid).filter { $0.label == chosen.label }
    try target.verifyInstance()
    guard matches.count == 1, CFEqual(matches[0].element, chosen.element) else { throw Refusal.changed }
    try Policy.requireUnblocked(.press)
    try Operation.press.requirePermissions()
    guard AXUIElementPerformAction(chosen.element, kAXPressAction as CFString) == .success else { throw Refusal.changed }
    return Data("done\n".utf8)
}
