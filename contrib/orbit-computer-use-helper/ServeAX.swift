import AppKit
@preconcurrency import ApplicationServices

// Accessibility plumbing for `serve`. Reads only identity and geometry attributes
// (role, subrole, title, description, label, placeholder, position, size); never
// AXValue, so no field's contents, a password field's included, ever leave here.
enum AX {
    static let messagingTimeout: Float = 2.0
    static let findDepth = 25
    static let findVisits = 2000
    static let findBudget: Duration = .seconds(10)

    // Every application element the helper makes: a hung app answers within 2 s or not at all.
    static func application(_ pid: pid_t) -> AXUIElement {
        let app = AXUIElementCreateApplication(pid)
        _ = AXUIElementSetMessagingTimeout(app, messagingTimeout)
        return app
    }

    static func owned(_ element: AXUIElement, by pid: pid_t) -> Bool {
        var actual: pid_t = -1
        return AXUIElementGetPid(element, &actual) == .success && actual == pid
    }

    static func string(_ element: AXUIElement, _ key: String) -> String? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success else { return nil }
        return value as? String
    }

    static func pressable(_ element: AXUIElement) -> Bool {
        var actions: CFArray?
        return AXUIElementCopyActionNames(element, &actions) == .success && (actions as? [String])?.contains(kAXPressAction as String) == true
    }

    static func parent(_ element: AXUIElement) -> AXUIElement? { single(element, kAXParentAttribute) }

    static func single(_ element: AXUIElement, _ key: String) -> AXUIElement? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success,
              let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        // Checked: the CF type id above is AXUIElement's.
        return (value as! AXUIElement)
    }

    // Child elements, at most `limit`; anything that is not an AXUIElement is dropped.
    static func children(_ element: AXUIElement, limit: Int) -> [AXUIElement] {
        guard limit > 0 else { return [] }
        var count = 0
        guard AXUIElementGetAttributeValueCount(element, kAXChildrenAttribute as CFString, &count) == .success, count > 0 else { return [] }
        var array: CFArray?
        guard AXUIElementCopyAttributeValues(element, kAXChildrenAttribute as CFString, 0, min(count, limit), &array) == .success,
              let array else { return [] }
        return (array as [AnyObject]).compactMap {
            guard CFGetTypeID($0) == AXUIElementGetTypeID() else { return nil }
            // Checked: the CF type id above is AXUIElement's.
            return ($0 as! AXUIElement)
        }
    }

    // Global top-left points, as CGWindowList and CGEvent use.
    static func frame(_ element: AXUIElement) -> CGRect? {
        var p: CFTypeRef?, s: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXPositionAttribute as CFString, &p) == .success,
              AXUIElementCopyAttributeValue(element, kAXSizeAttribute as CFString, &s) == .success,
              let p, let s, CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID() else { return nil }
        var point = CGPoint.zero, size = CGSize.zero
        // Checked: both CF type ids above are AXValue's.
        guard AXValueGetValue(p as! AXValue, .cgPoint, &point), AXValueGetValue(s as! AXValue, .cgSize, &size),
              point.x.isFinite, point.y.isFinite, size.width.isFinite, size.height.isFinite else { return nil }
        return CGRect(origin: point, size: size)
    }

    // AX has no public window-number attribute: the AX window for a WindowServer window is
    // the one of this pid's AX windows with the same frame (whole points), and the same
    // title when frames alone are ambiguous. Anything but exactly one match is refused.
    static func window(pid: pid_t, bounds: CGRect, title: String?) throws -> AXUIElement {
        let app = application(pid)
        let windows = list(app, kAXWindowsAttribute, limit: 128)
        var matches = windows.filter { owned($0, by: pid) && frame($0).map { Policy.sameFrame($0, bounds) } == true }
        if matches.count > 1, let title, !title.isEmpty { matches = matches.filter { string($0, kAXTitleAttribute) == title } }
        guard matches.count == 1 else { throw matches.isEmpty ? ServeError.windowGone : ServeError.unsupportedByApp }
        return matches[0]
    }

    // Whether `element` sits in `window`: its AXWindow is that window, or the window is on
    // its parent chain (a sheet's or drawer's field included). Unreadable is "no".
    static func belongs(_ element: AXUIElement, to window: AXUIElement) -> Bool {
        if let own = single(element, kAXWindowAttribute), CFEqual(own, window) { return true }
        return Policy.lineage(element, levels: windowDepth, parent: parent).contains { CFEqual($0, window) }
    }

    static let windowDepth = 64

    static func list(_ element: AXUIElement, _ key: String, limit: Int) -> [AXUIElement] {
        var array: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, key as CFString, &array) == .success,
              let items = array as? [AnyObject] else { return [] }
        return items.prefix(limit).compactMap {
            guard CFGetTypeID($0) == AXUIElementGetTypeID() else { return nil }
            // Checked: the CF type id above is AXUIElement's.
            return ($0 as! AXUIElement)
        }
    }

    // The label `query` matched, from the four naming attributes only (never AXValue).
    static func label(_ element: AXUIElement, matching query: String) -> String? {
        for key in [kAXTitleAttribute as String, kAXDescriptionAttribute as String, "AXLabel", kAXPlaceholderValueAttribute as String] {
            guard let text = string(element, key), Policy.plain(text, bytes: 256),
                  text.range(of: query, options: [.caseInsensitive]) != nil else { continue }
            return text
        }
        return nil
    }

    static func bool(_ element: AXUIElement, _ key: String) -> Bool? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success,
              let value, CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
        // Checked: the CF type id above is CFBoolean's.
        return CFBooleanGetValue((value as! CFBoolean))
    }

    // The app's focused element. No focus (or an app that has no such attribute) is nil;
    // an app that does not answer in time is a timeout, never "nothing focused". A failed
    // read (common for a background app with nothing focused) is nil only with
    // `unreadableIsNone` (click); type, key and menu refuse when focus can't be read.
    static func focused(_ app: AXUIElement, unreadableIsNone: Bool = false) throws -> AXUIElement? {
        var value: CFTypeRef?
        switch AXUIElementCopyAttributeValue(app, kAXFocusedUIElementAttribute as CFString, &value) {
        case .success:
            guard let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
            // Checked: the CF type id above is AXUIElement's.
            return (value as! AXUIElement)
        case .noValue, .attributeUnsupported: return nil
        case .apiDisabled: throw ServeError.permissionAX
        case .cannotComplete: throw ServeError.timeout
        case .failure where unreadableIsNone: return nil
        default: throw ServeError.unsupportedByApp
        }
    }

    // The one secure check click, type, key and menu share: `target` and up to five
    // ancestors, and the app's focused element and up to five of its ancestors. Any of them
    // with role or subrole AXSecureTextField refuses the command. Roles are read even of
    // another process's elements on the chain: reading more can only refuse more.
    static func requireNotSecure(target: AXUIElement?, app: AXUIElement, unreadableFocusIsNone: Bool = false) throws {
        let focus = try focused(app, unreadableIsNone: unreadableFocusIsNone)
        let nodes = Policy.lineage(target, parent: parent) + Policy.lineage(focus, parent: parent)
        let chain = nodes.map { (role: string($0, kAXRoleAttribute), subrole: string($0, kAXSubroleAttribute)) }
        if Policy.isSecure(chain: chain) { throw ServeError.blocked }
    }

    // Menu bar → item by exact AXTitle → its menu → item … for each title in `path`. Every
    // step must be this pid's, enabled and the only item with that title; else
    // `unsupported_by_app`. Returns the last item, unpressed.
    static func menuItem(_ app: AXUIElement, pid: pid_t, path: [String]) throws -> AXUIElement {
        guard var container = single(app, kAXMenuBarAttribute), owned(container, by: pid) else { throw ServeError.unsupportedByApp }
        var item: AXUIElement?
        for title in path {
            if let parentItem = item {
                // A menu bar item or a submenu item holds its items in one AXMenu child.
                guard let menu = children(parentItem, limit: 8).first(where: { string($0, kAXRoleAttribute) == kAXMenuRole as String }),
                      owned(menu, by: pid) else { throw ServeError.unsupportedByApp }
                container = menu
            }
            let matches = children(container, limit: 512).filter { owned($0, by: pid) && string($0, kAXTitleAttribute) == title }
            guard matches.count == 1, bool(matches[0], kAXEnabledAttribute) != false else { throw ServeError.unsupportedByApp }
            item = matches[0]
        }
        guard let item else { throw ServeError.unsupportedByApp }
        return item
    }

    struct Found {
        let element: AXUIElement
        let role: String
        let label: String
        let frame: CGRect // global points
    }

    // Breadth-first over `window`'s subtree: depth ≤ 25, ≤ 2000 nodes visited, ≤ `limit`
    // matches. Elements of another process (a remote view) are neither listed nor entered.
    static func find(in window: AXUIElement, pid: pid_t, query: String, limit: Int) throws -> [Found] {
        let deadline = ContinuousClock.now + findBudget
        var queue: [(AXUIElement, Int)] = [(window, 0)], index = 0, found: [Found] = []
        while index < queue.count, index < findVisits, found.count < limit {
            let (element, depth) = queue[index]; index += 1
            guard ContinuousClock.now < deadline else { throw ServeError.timeout }
            guard owned(element, by: pid) else { continue }
            if depth > 0, let role = string(element, kAXRoleAttribute), let text = label(element, matching: query),
               let rect = frame(element), rect.width > 0, rect.height > 0 {
                found.append(Found(element: element, role: Policy.plain(role, bytes: 64) ? role : "AXUnknown", label: text, frame: rect))
            }
            if depth < findDepth {
                queue += children(element, limit: findVisits - queue.count).map { ($0, depth + 1) }
            }
        }
        return found
    }
}
