import Foundation

// No AppKit initialization, window discovery, AX access or capture in this target.
@main enum PolicyTests {
    static func permissions() throws {
        let fm = FileManager.default
        let temp = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try fm.createDirectory(at: temp, withIntermediateDirectories: false)
        defer { try? fm.removeItem(at: temp) }
        let directory = temp.appendingPathComponent(".orbit-pi")
        let file = directory.appendingPathComponent("computer-use-permissions.json")
        let operations: [Operation] = [.snapshot, .record, .buttons, .press]
        func expect(_ denied: [Operation]) throws {
            for op in operations {
                do {
                    try Policy.requireUnblocked(op, directory: directory)
                    precondition(!denied.contains(op), "Unexpectedly permitted \(op)")
                } catch Refusal.blocked { precondition(denied.contains(op), "Unexpectedly blocked \(op)") }
            }
        }
        try expect(operations) // first run; no settings directory
        try fm.createDirectory(at: directory, withIntermediateDirectories: false)
        try expect(operations) // directory exists, policy absent
        for mask in 0..<16 {
            let denied = operations.enumerated().compactMap { mask & (1 << $0.offset) != 0 ? $0.element : nil }
            let blocked = String(decoding: try JSONEncoder().encode(denied.map(\.rawValue)), as: UTF8.self)
            for enabled: Bool? in [true, false, nil] {
                let field = enabled.map { "\"enabled\":\($0)," } ?? ""
                try Data("{\(field)\"blocked\":\(blocked)}".utf8).write(to: file, options: .atomic)
                let rules = try Policy.load(directory: directory)
                let on = enabled == true
                precondition((rules.enabled == true) == on && rules.blocked == denied)
                precondition(rules.needsScreen == (on && denied.count < operations.count))
                precondition(rules.needsAccessibility == (on && (!denied.contains(.buttons) || !denied.contains(.press))))
                try expect(on ? denied : operations) // fresh read after every replacement
            }
        }
        try Data(#"{"version":2,"enabled":true,"blocked":["press"],"autonomous":["app"]}"#.utf8).write(to: file, options: .atomic)
        let v2 = try Policy.load(directory: directory)
        precondition(v2.allowsAutonomous("app") && !v2.allowsAutonomous("screen"))
        try expect([.press])
        // App control alone still needs both grants (screenshots and AX clicks).
        try Data(#"{"version":2,"enabled":true,"blocked":["snapshot","record","buttons","press"],"autonomous":["app"]}"#.utf8).write(to: file, options: .atomic)
        let appOnly = try Policy.load(directory: directory)
        precondition(appOnly.needsScreen && appOnly.needsAccessibility, "App control must request both grants")
        try Data(#"{"version":2,"enabled":false,"blocked":["snapshot","record","buttons","press"],"autonomous":["app"]}"#.utf8).write(to: file, options: .atomic)
        let appOff = try Policy.load(directory: directory)
        precondition(!appOff.needsScreen && !appOff.needsAccessibility, "Off needs nothing")
        // Full-screen control needs all three grants; app control alone never asks for Input Monitoring.
        precondition(!appOnly.needsInputMonitoring && !appOff.needsInputMonitoring)
        try Data(#"{"version":2,"enabled":true,"blocked":["snapshot","record","buttons","press"],"autonomous":["screen"]}"#.utf8).write(to: file, options: .atomic)
        let screen = try Policy.load(directory: directory)
        precondition(screen.needsInputMonitoring && screen.needsScreen && screen.needsAccessibility, "Full control must request all grants")
        try Data(#"{"version":2,"enabled":false,"blocked":[],"autonomous":["screen"]}"#.utf8).write(to: file, options: .atomic)
        let screenOff = try Policy.load(directory: directory)
        precondition(!screenOff.needsInputMonitoring, "Off needs nothing")
        // Posting events: app or full-screen control on, never with the master switch off.
        precondition(appOnly.needsPostEvents && screen.needsPostEvents, "Control must request post-event access")
        precondition(!appOff.needsPostEvents && !screenOff.needsPostEvents, "Off needs nothing")
        try Data(#"{"enabled":true,"blocked":[]}"#.utf8).write(to: file, options: .atomic)
        let legacy = try Policy.load(directory: directory)
        precondition(!legacy.allowsAutonomous("app") && !legacy.needsPostEvents)
        try Data(#"{"version":2,"enabled":false,"blocked":[],"autonomous":["app"]}"#.utf8).write(to: file, options: .atomic)
        let off = try Policy.load(directory: directory)
        precondition(!off.allowsAutonomous("app"))
        for invalid in [#"{"version":2,"enabled":true,"blocked":[],"autonomous":["x"]}"#, #"{"version":1,"enabled":true,"blocked":[]}"#,
                        #"{"version":2,"enabled":true,"blocked":[],"autonomous":["app",]}"#, #"{"version":2,"enabled":true,"blocked":[],"autonomous":"app"}"#] {
            try Data(invalid.utf8).write(to: file, options: .atomic)
            do {
                _ = try Policy.load(directory: directory)
                preconditionFailure("Malformed v2 policy accepted: \(invalid)")
            } catch Refusal.blocked {}
        }
        for invalid in ["", "{", "{}", "null", "[]", #"{"blocked":true}"#, #"{"blocked":"record"}"#,
                        #"{"blocked":["press","other"]}"#, #"{"blocked":[null]}"#, #"{"blocked":[],"allow":[]}"#,
                        #"{"enabled":true}"#, #"{"enabled":1,"blocked":[]}"#, #"{"enabled":0,"blocked":[]}"#,
                        #"{"enabled":null,"blocked":[]}"#, #"{"enabled":"true","blocked":[]}"#,
                        #"{"enabled":true,"enabled":false,"blocked":[]}"#, #"{"enabled":true,"\u0065nabled":true,"blocked":[]}"#,
                        #"{"enabled":true,"blocked":[],"blocked":["press"]}"#, #"{"enabled":true,"blocked":[],"x":false}"#,
                        #"{"blocked":[],"blocked":["press"]}"#, #"{"blocked":["press",]}"#, #"{"blocked":[],}"#,
                        #"{"blocked":[]}garbage"#, String(repeating: " ", count: 4096) + #"{"blocked":[]}"#] {
            try Data(invalid.utf8).write(to: file)
            do {
                _ = try Policy.load(directory: directory)
                preconditionFailure("Malformed policy accepted: \(invalid)")
            } catch Refusal.blocked {}
            try expect(operations)
        }
        try fm.removeItem(at: file)
        try fm.createSymbolicLink(at: file, withDestinationURL: temp.appendingPathComponent("missing"))
        try expect(operations) // dangling link is not a missing policy
        try fm.removeItem(at: file)
        try fm.createDirectory(at: file, withIntermediateDirectories: false)
        try expect(operations) // existing but unreadable as a regular file
    }

    static func levels() {
        func level(_ id: String, _ name: String = "App") -> Level? {
            Policy.level(bundle: id, name: name, executable: "/Applications/\(name).app/Contents/MacOS/\(name)")
        }
        precondition(level("com.apple.Safari", "Safari") == .view)
        precondition(level("com.googlecode.iterm2", "iTerm2") == .click)
        precondition(level("com.jetbrains.intellij", "IntelliJ IDEA") == .click)
        precondition(level("com.apple.Terminal", "Terminal") == .click)
        precondition(level("com.apple.dt.Xcode", "Xcode") == .click)
        precondition(level("com.apple.TextEdit", "TextEdit") == .full)
        precondition(level("com.example.notes", "Notes") == .full)
        for id in ["com.apple.systempreferences", "dev.orbit.pi", "dev.orbit.pi.alpha", "dev.orbit.pi.computer-use", "dev.orbit.pi.alpha.computer-use",
                   "com.apple.keychainaccess", "com.apple.Passwords", "com.apple.SecurityAgent", ""] {
            precondition(level(id) == nil, "Unexpected level for \(id)")
        }
        // The helper's own executable is never a target, whatever bundle id it claims.
        precondition(Policy.level(bundle: "com.example.app", name: "Helper", executable: "/x/orbit-computer-use") == nil)
        print("levels ok")
    }

    static func click_refuses_stale_frame() throws {
        // Foundation alone has no CGRect(x:y:width:height:); this target links no CoreGraphics.
        func rect(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat) -> CGRect { CGRect(origin: CGPoint(x: x, y: y), size: CGSize(width: w, height: h)) }
        let shot = rect(100, 100, 800, 600)
        let point = try Policy.mapPoint(x: 10, y: 20, shot: shot, now: shot)
        precondition(point.x == 110 && point.y == 120) // CGPoint is Equatable only with CoreGraphics
        // Sub-point jitter is not a move.
        let jitter = try Policy.mapPoint(x: 10, y: 20, shot: shot, now: rect(100.2, 99.8, 800, 600))
        precondition(jitter.x == 110.2 && jitter.y == 119.8)
        func refused(_ x: Double, _ y: Double, now: CGRect) -> Bool {
            do { _ = try Policy.mapPoint(x: x, y: y, shot: shot, now: now); return false } catch Refusal.changed { return true } catch { return false }
        }
        precondition(refused(10, 20, now: rect(101, 100, 800, 600)))
        precondition(refused(10, 20, now: rect(100, 100, 801, 600)))
        for (x, y) in [(900.0, 20.0), (800, 20), (10, 600), (-1, 20), (10, -0.5), (.nan, 20), (10, .infinity)] {
            precondition(refused(x, y, now: shot), "Accepted out-of-window point \(x),\(y)")
        }
        // The screenshot's captured-vs-returned frame check.
        precondition(Policy.sameFrame(shot, rect(100.3, 99.7, 800.2, 600)))
        precondition(!Policy.sameFrame(shot, rect(100, 100, 800, 601)))
        precondition(!Policy.sameFrame(shot, rect(99, 100, 800, 600)))
        precondition(!Policy.sameFrame(shot, rect(.nan, 100, 800, 600)))
        precondition(!Policy.sameFrame(rect(100, 100, .infinity, 600), rect(100, 100, .infinity, 600)))
        print("click_refuses_stale_frame ok")
    }

    static func parse_keys_is_all_or_nothing() throws {
        let cmd: UInt64 = 0x100000, shift: UInt64 = 0x20000
        let one = try Policy.parseKeys("cmd+s")
        precondition(one == [KeyStroke(keyCode: 1, flags: cmd)])
        let two = try Policy.parseKeys("cmd+shift+left return")
        precondition(two == [KeyStroke(keyCode: 123, flags: cmd | shift), KeyStroke(keyCode: 36, flags: 0)])
        let mixed = try Policy.parseKeys("f12 ctrl+alt+fn+/")
        precondition(mixed == [KeyStroke(keyCode: 111, flags: 0), KeyStroke(keyCode: 44, flags: 0x40000 | 0x80000 | 0x800000)])
        for bad in ["cmd+banana", "", "  ", "cmd", "cmd+", "+a", "a+", String(repeating: "a ", count: 17)] {
            do { _ = try Policy.parseKeys(bad); preconditionFailure("Accepted \(bad.debugDescription)") } catch Refusal.unavailable {}
        }
        precondition((try? Policy.parseKeys(String(repeating: "a ", count: 16))) != nil)
        print("parse_keys_is_all_or_nothing ok")
    }

    static func focus_moving_keys_wait_before_the_next_secure_check() throws {
        for spec in ["tab", "return", "enter", "escape", "space", "up", "down", "left", "right",
                     "home", "end", "pageup", "pagedown", "cmd+a", "ctrl+f", "cmd+shift+n", "shift+tab"] {
            let strokes = try Policy.parseKeys(spec)
            precondition(strokes.allSatisfy(Policy.movesFocus), spec)
        }
        for spec in ["a", "shift+h", "1", "delete", "f5", "alt+e", "/"] {
            let strokes = try Policy.parseKeys(spec)
            precondition(!strokes.contains(where: Policy.movesFocus), spec)
        }
        // Typed text posts "\t" and "\n" as tab and return, everything else as key code 0.
        precondition(Policy.movesFocus(KeyStroke(keyCode: 48, flags: 0)) && Policy.movesFocus(KeyStroke(keyCode: 36, flags: 0)))
        precondition(!Policy.movesFocus(KeyStroke(keyCode: 0, flags: 0)))
        print("focus_moving_keys_wait_before_the_next_secure_check ok")
    }

    static func secure_chain_detects_ancestor_and_focus() {
        precondition(Policy.isSecure(chain: [(role: "AXGroup", subrole: nil), (role: "AXTextField", subrole: "AXSecureTextField")]))
        precondition(Policy.isSecure(chain: [(role: "AXSecureTextField", subrole: nil)]))
        precondition(!Policy.isSecure(chain: [(role: "AXTextField", subrole: nil), (role: "AXButton", subrole: nil)]))
        precondition(!Policy.isSecure(chain: []))
        print("secure_chain_detects_ancestor_and_focus ok")
    }

    static func element_table_rejects_other_generation() throws {
        var table = ElementTable<String>()
        let g1 = table.reset(window: 7)
        let a = table.add("a"), b = table.add("b")
        precondition(a == 0 && b == 1)
        let first = try table.lookup(id: 0, generation: g1, window: 7), second = try table.lookup(id: 1, generation: g1, window: 7)
        precondition(first == "a" && second == "b")
        let g2 = table.reset(window: 7)
        precondition(g2 != g1)
        func refused(_ id: Int, _ g: Int, _ w: UInt32) -> Bool {
            do { _ = try table.lookup(id: id, generation: g, window: w); return false } catch Refusal.changed { return true } catch { return false }
        }
        precondition(refused(0, g1, 7), "Old generation accepted")
        precondition(refused(0, g2, 8), "Other window accepted")
        precondition(refused(5, g2, 7), "Unknown id accepted")
        precondition(refused(-1, g2, 7), "Negative id accepted")
        let c = table.add("c")
        let third = try table.lookup(id: c, generation: g2, window: 7)
        precondition(c == 0 && third == "c")
        // A fresh table answers nothing, not even generation 0.
        let empty = ElementTable<String>()
        do { _ = try empty.lookup(id: 0, generation: 0, window: 0); preconditionFailure("Empty table answered") } catch Refusal.changed {}
        print("element_table_rejects_other_generation ok")
    }

    static func zoom_dimensions_double_up_to_the_cap() throws {
        func rect(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat) -> CGRect { CGRect(origin: CGPoint(x: x, y: y), size: CGSize(width: w, height: h)) }
        let window = CGSize(width: 1600, height: 1000)
        let small = try Policy.zoomDimensions(rect(10, 10, 100, 50), in: window)
        let large = try Policy.zoomDimensions(rect(0, 0, 1000, 500), in: window)
        let thin = try Policy.zoomDimensions(rect(0, 0, 1600, 1), in: window)
        precondition(small == (200, 100) && large == (1280, 640) && thin == (1280, 2))
        for bad in [rect(-1, 0, 10, 10), rect(0, 0, 0.5, 10), rect(1500, 0, 101, 10), rect(0, 990, 10, 11), rect(.nan, 0, 10, 10), rect(0, 0, .infinity, 10)] {
            do { _ = try Policy.zoomDimensions(bad, in: window); preconditionFailure("Accepted region \(bad)") } catch Refusal.unavailable {}
        }
        print("zoom_dimensions_double_up_to_the_cap ok")
    }

    static func action_limits_are_checked_before_acting() throws {
        func refused(_ body: () throws -> Void) -> Bool { do { try body(); return false } catch Refusal.unavailable { return true } catch { return false } }
        // Levels: view observes only; click adds plain clicks and scroll; full does everything.
        for (level, allowed) in [(Level.view, [Action.observe]), (.click, [.observe, .click]), (.full, [.observe, .click, .interact, .focus])] {
            for action in [Action.observe, .click, .interact, .focus] { precondition(Policy.permits(level, action) == allowed.contains(action)) }
        }
        let plain = try Policy.clickSpec(button: nil, count: nil, modifiers: nil)
        precondition(plain == Policy.ClickSpec(right: false, count: 1, flags: 0) && plain.action == .click)
        precondition(try! Policy.clickSpec(button: "left", count: 2, modifiers: []).action == .click)
        precondition(try! Policy.clickSpec(button: "right", count: 1, modifiers: nil).action == .interact)
        let modified = try Policy.clickSpec(button: "left", count: 1, modifiers: ["cmd", "Shift"])
        precondition(modified.flags == 0x100000 | 0x20000 && modified.action == .interact)
        precondition(refused { _ = try Policy.clickSpec(button: "middle", count: 1, modifiers: nil) })
        precondition(refused { _ = try Policy.clickSpec(button: nil, count: 3, modifiers: nil) })
        precondition(refused { _ = try Policy.clickSpec(button: nil, count: 0, modifiers: nil) })
        precondition(refused { _ = try Policy.clickSpec(button: nil, count: 1, modifiers: ["hyper"]) })
        // Text: 1–2000 UTF-16 units (an emoji is two).
        precondition(try! Policy.typeText(String(repeating: "a", count: 2000)).utf16.count == 2000)
        precondition(try! Policy.typeText(String(repeating: "😀", count: 1000)).utf16.count == 2000)
        precondition(refused { _ = try Policy.typeText(String(repeating: "😀", count: 1000) + "a") })
        precondition(refused { _ = try Policy.typeText("") } && refused { _ = try Policy.typeText(nil) })
        let repeats = try [Policy.keyRepeat(nil), Policy.keyRepeat(50)]
        precondition(repeats == [1, 50])
        precondition(refused { _ = try Policy.keyRepeat(0) } && refused { _ = try Policy.keyRepeat(51) })
        let deltas = try [Policy.scrollDelta(5000), Policy.scrollDelta(-5000), Policy.scrollDelta(12.4), Policy.scrollDelta(nil)]
        precondition(deltas == [2000, -2000, 12, 0])
        precondition(refused { _ = try Policy.scrollDelta(.nan) } && refused { _ = try Policy.scrollDelta(.infinity) })
        let points = Policy.dragPoints(from: CGPoint(x: 0, y: 100), to: CGPoint(x: 100, y: 0))
        func at(_ i: Int, _ x: Double, _ y: Double) -> Bool { points[i].x == x && points[i].y == y }
        precondition(points.count == 10 && at(0, 10, 90) && at(4, 50, 50) && at(9, 100, 0))
        precondition(try! Policy.menuPath(["File", "New"]) == ["File", "New"])
        precondition(refused { _ = try Policy.menuPath([]) } && refused { _ = try Policy.menuPath(nil) })
        precondition(refused { _ = try Policy.menuPath(Array(repeating: "A", count: 7)) })
        precondition(refused { _ = try Policy.menuPath(["File", String(repeating: "x", count: 129)]) })
        precondition(refused { _ = try Policy.menuPath(["File\nQuit"]) } && refused { _ = try Policy.menuPath([" "]) })
        // The secure chain: the start plus at most five ancestors, nearest first.
        precondition(Policy.lineage(10) { $0 > 0 ? $0 - 1 : nil } == [10, 9, 8, 7, 6, 5])
        precondition(Policy.lineage(2) { $0 > 0 ? $0 - 1 : nil } == [2, 1, 0])
        precondition(Policy.lineage(nil as Int?) { $0 - 1 }.isEmpty)
        print("action_limits_are_checked_before_acting ok")
    }

    static func preview_size_bounds() {
        // As "WxH" so a fractional side can't pass as its rounded value.
        func size(_ w: CGFloat, _ h: CGFloat) -> String? {
            Policy.previewSize(CGSize(width: w, height: h)).map { "\($0.width)x\($0.height)" }
        }
        // The longest edge is min(960, 2x the window's); aspect kept, rounded down, at least 1.
        precondition(size(1440, 900) == "960.0x600.0")
        precondition(size(300, 200) == "600.0x400.0")
        precondition(size(5000, 100) == "960.0x19.0")
        precondition(size(100, 5000) == "19.0x960.0")
        precondition(size(100_000, 1) == "960.0x1.0")
        for (w, h) in [(0, 10), (10, 0), (-5, 10), (CGFloat.nan, 10), (10, CGFloat.nan), (CGFloat.infinity, 10)] as [(CGFloat, CGFloat)] {
            precondition(size(w, h) == nil, "Accepted \(w)x\(h)")
        }
        print("preview_size_bounds ok")
    }

    static func preview_start_yields_to_a_later_stop() {
        // A stop (or newer start) during the start's await moved the generation: no capture.
        precondition(Policy.previewStartCurrent(token: 4, generation: 4))
        precondition(!Policy.previewStartCurrent(token: 4, generation: 5))
        // A start that failed on its own owes the host a stop line; one that was overtaken does not.
        precondition(Policy.previewStartStop(error: "window_gone", superseded: false) == "window_gone")
        precondition(Policy.previewStartStop(error: "internal", superseded: false) == "window_gone")
        precondition(Policy.previewStartStop(error: "permission_screen", superseded: false) == "window_gone")
        precondition(Policy.previewStartStop(error: "blocked", superseded: false) == "blocked")
        precondition(Policy.previewStartStop(error: "console", superseded: false) == "console")
        precondition(Policy.previewStartStop(error: "cancelled", superseded: false) == nil)
        precondition(Policy.previewStartStop(error: "window_gone", superseded: true) == nil)
        print("preview_start_yields_to_a_later_stop ok")
    }

    static func screen_input_respects_levels_under_pointer_and_front() {
        let all: [ScreenAction] = [.leftClick, .otherClick, .type, .key, .scroll, .move]
        // A browser under the pointer is look-only, whatever is in front.
        precondition(!Policy.screenAllows(front: .full, underPointer: .view, action: .leftClick))
        precondition(Policy.screenAllows(front: .full, underPointer: .view, action: .move))
        // A terminal under the pointer takes a plain left click and scroll, nothing else.
        precondition(Policy.screenAllows(front: .full, underPointer: .click, action: .leftClick))
        precondition(Policy.screenAllows(front: .full, underPointer: .click, action: .scroll))
        for action in [ScreenAction.type, .key, .otherClick] {
            precondition(!Policy.screenAllows(front: .full, underPointer: .click, action: action))
            precondition(!Policy.screenAllows(front: .click, underPointer: .full, action: action))
        }
        // Never (nil) under the pointer or in front refuses everything, a move included.
        for action in all {
            precondition(!Policy.screenAllows(front: .full, underPointer: nil, action: action))
            precondition(!Policy.screenAllows(front: nil, underPointer: .full, action: action))
            precondition(Policy.screenAllows(front: .full, underPointer: .full, action: action))
        }
        print("screen_input_respects_levels_under_pointer_and_front ok")
    }

    static func keys_check_the_focus_owner_and_refuse_system_shortcuts() throws {
        // A panel of another app holding key focus decides as much as the frontmost app.
        precondition(Policy.keysRefusal(front: .full, underPointer: .full, focusOwner: .full, action: .type) == nil)
        precondition(Policy.keysRefusal(front: .full, underPointer: .full, focusOwner: nil, action: .type) == .protectedApp)
        precondition(Policy.keysRefusal(front: .full, underPointer: .full, focusOwner: .click, action: .key) == .protectedApp)
        precondition(Policy.keysRefusal(front: .click, underPointer: .full, focusOwner: .full, action: .key) == .protectedApp)
        // Only the pointer is in the way: reported apart.
        precondition(Policy.keysRefusal(front: .full, underPointer: .view, focusOwner: .full, action: .type) == .pointerOverProtected)
        precondition(Policy.keysRefusal(front: .full, underPointer: nil, focusOwner: .full, action: .key) == .pointerOverProtected)
        for spec in ["cmd+space", "cmd+alt+escape", "cmd+shift+q", "cmd+alt+shift+q", "ctrl+cmd+q", "cmd+shift+3",
                     "cmd+shift+4", "cmd+shift+5", "cmd+ctrl+shift+4", "cmd+tab", "cmd+shift+tab", "cmd+f5", "alt+cmd+f5"] {
            let strokes = try Policy.parseKeys(spec)
            precondition(strokes.contains(where: Policy.reservedShortcut), "Not reserved: \(spec)")
        }
        for spec in ["space", "tab", "escape", "q", "cmd+q", "cmd+s", "shift+3", "cmd+3", "ctrl+tab", "alt+escape", "f5", "alt+f5"] {
            let strokes = try Policy.parseKeys(spec)
            precondition(!strokes.contains(where: Policy.reservedShortcut), "Reserved: \(spec)")
        }
        print("keys_check_the_focus_owner_and_refuse_system_shortcuts ok")
    }

    static func orbit_in_front_and_held_apps() {
        let full = Standing.app(.full), click = Standing.app(.click), view = Standing.app(.view)
        // Orbit in front: the app under the pointer alone decides pointer events.
        precondition(Policy.screenRefusal(front: .orbit, underPointer: full, action: .move) == nil)
        precondition(Policy.screenRefusal(front: .orbit, underPointer: full, action: .leftClick) == nil)
        precondition(Policy.screenRefusal(front: .orbit, underPointer: full, action: .scroll) == nil)
        precondition(Policy.screenRefusal(front: .orbit, underPointer: full, action: .otherClick) == nil)
        precondition(Policy.screenRefusal(front: .orbit, underPointer: click, action: .leftClick) == nil)
        precondition(Policy.screenRefusal(front: .orbit, underPointer: click, action: .otherClick) == .protectedApp)
        precondition(Policy.screenRefusal(front: .orbit, underPointer: view, action: .leftClick) == .protectedApp)
        precondition(Policy.screenRefusal(front: .orbit, underPointer: view, action: .move) == nil)
        for pointer in [Standing.orbit, .never] {
            precondition(Policy.screenRefusal(front: .orbit, underPointer: pointer, action: .move) == .protectedApp)
        }
        // ...but keys and text would land in Orbit.
        for action in [ScreenAction.type, .key] {
            precondition(Policy.screenRefusal(front: .orbit, underPointer: full, action: action) == .orbitInFront)
            precondition(Policy.keysRefusal(front: .orbit, underPointer: full, focusOwner: full, action: action) == .orbitInFront)
        }
        // Orbit under the pointer with another app in front is never, as before.
        precondition(Policy.screenRefusal(front: full, underPointer: .orbit, action: .leftClick) == .protectedApp)
        // An app another chat holds is never, wherever it is, and says so.
        for action in [ScreenAction.move, .leftClick, .scroll, .otherClick, .type, .key] {
            precondition(Policy.screenRefusal(front: .held, underPointer: full, action: action) == .heldByOtherChat)
            precondition(Policy.screenRefusal(front: full, underPointer: .held, action: action) == .heldByOtherChat)
            precondition(Policy.screenRefusal(front: .orbit, underPointer: .held, action: action) == .heldByOtherChat)
        }
        precondition(Policy.keysRefusal(front: full, underPointer: full, focusOwner: .held, action: .type) == .heldByOtherChat)
        precondition(Policy.keysRefusal(front: full, underPointer: .held, focusOwner: full, action: .key) == .heldByOtherChat)
        // Otherwise the level rules stand.
        precondition(Policy.screenRefusal(front: full, underPointer: full, action: .type) == nil)
        precondition(Policy.screenRefusal(front: full, underPointer: view, action: .leftClick) == .protectedApp)
        precondition(Policy.screenRefusal(front: .never, underPointer: full, action: .move) == .protectedApp)
        precondition(Policy.keysRefusal(front: full, underPointer: view, focusOwner: full, action: .type) == .pointerOverProtected)
        precondition(Policy.keysRefusal(front: full, underPointer: full, focusOwner: .never, action: .type) == .protectedApp)
        precondition(Policy.keysRefusal(front: full, underPointer: full, focusOwner: full, action: .key) == nil)
        print("orbit_in_front_and_held_apps ok")
    }

    static func escape_twice_within_half_a_second_stops() {
        var d = EscapeDetector()
        precondition(!d.keyDown(isEscape: true, at: 0.0))
        precondition(d.keyDown(isEscape: true, at: 0.4))
        d = EscapeDetector()
        precondition(!d.keyDown(isEscape: true, at: 0.0))
        precondition(!d.keyDown(isEscape: true, at: 0.6))
        // Holding Esc: the keyboard's auto-repeat key-downs count, so a held Esc stops too.
        d = EscapeDetector()
        precondition(!d.keyDown(isEscape: true, at: 0.0))
        precondition(d.keyDown(isEscape: true, at: 0.03))
        d = EscapeDetector()
        precondition(!d.keyDown(isEscape: true, at: 0.0))
        precondition(!d.keyDown(isEscape: false, at: 0.1))
        precondition(!d.keyDown(isEscape: true, at: 0.2))
        print("escape_twice_within_half_a_second_stops ok")
    }

    static func real_motion_pauses_but_ours_does_not() {
        var m = MotionDetector()
        precondition(!m.moved(to: CGPoint(x: 0, y: 0), at: 0, ours: true))
        precondition(!m.moved(to: CGPoint(x: 50, y: 0), at: 0.05, ours: true)) // ours: 50 pt
        m = MotionDetector()
        precondition(!m.moved(to: CGPoint(x: 100, y: 100), at: 1.0, ours: true)) // where our last event left the pointer
        precondition(!m.moved(to: CGPoint(x: 103, y: 100), at: 1.05, ours: false))
        precondition(!m.moved(to: CGPoint(x: 106, y: 100), at: 1.1, ours: false))
        precondition(m.moved(to: CGPoint(x: 109, y: 100), at: 1.2, ours: false))
        m = MotionDetector()
        precondition(!m.moved(to: CGPoint(x: 0, y: 0), at: 0, ours: true))
        for i in 1...5 { precondition(!m.moved(to: CGPoint(x: Double(i) * 2, y: 0), at: Double(i) * 0.25, ours: false)) }
        // Our own jump (a click elsewhere) moves the anchor; it never counts as the person's.
        m = MotionDetector()
        precondition(!m.moved(to: CGPoint(x: 0, y: 0), at: 0, ours: false))
        precondition(!m.moved(to: CGPoint(x: 800, y: 500), at: 0.05, ours: true))
        precondition(!m.moved(to: CGPoint(x: 801, y: 500), at: 0.1, ours: false))
        print("real_motion_pauses_but_ours_does_not ok")
    }

    static func motion_right_after_resume_does_not_pause() {
        let resumed = ContinuousClock.now
        precondition(Policy.pauseCounts(at: resumed, quietFrom: nil), "no grace before any start")
        precondition(!Policy.pauseCounts(at: resumed + .milliseconds(500), quietFrom: resumed))
        precondition(!Policy.pauseCounts(at: resumed + .milliseconds(999), quietFrom: resumed))
        precondition(Policy.pauseCounts(at: resumed + .seconds(1), quietFrom: resumed))
        precondition(Policy.pauseCounts(at: resumed + .seconds(5), quietFrom: resumed))
        print("motion_right_after_resume_does_not_pause ok")
    }

    static func screen_shot_and_clipboard_limits() throws {
        func size(_ w: CGFloat, _ h: CGFloat, _ s: CGFloat) -> String? {
            Policy.screenSize(points: CGSize(width: w, height: h), scale: s).map { "\(Int($0.width))x\(Int($0.height))" }
        }
        precondition(size(1440, 900, 2) == "1600x1000")
        precondition(size(1440, 900, 1) == "1440x900")
        precondition(size(3840, 2160, 1) == "1600x900")
        precondition(size(0, 900, 2) == nil && size(.nan, 900, 2) == nil && size(1440, 900, .infinity) == nil)
        precondition(Policy.screenJPEGLimit == 384 * 1024)
        let empty = try Policy.clipboardText("")
        precondition(empty == "")
        let longest = try Policy.clipboardText(String(repeating: "a", count: 100_000))
        precondition(longest.utf16.count == 100_000)
        for bad in [nil, String(repeating: "a", count: 100_001), String(repeating: "😀", count: 50_001)] as [String?] {
            precondition((try? Policy.clipboardText(bad)) == nil)
        }
        // Paste privacy: never a read that would raise the system's paste prompt.
        precondition(Policy.clipboardReadAllowed(nil, defaultAsks: false) && Policy.clipboardReadAllowed(nil, defaultAsks: true))
        precondition(Policy.clipboardReadAllowed(.alwaysAllow, defaultAsks: true))
        precondition(Policy.clipboardReadAllowed(.systemDefault, defaultAsks: false)) // 15.4–15.x
        precondition(!Policy.clipboardReadAllowed(.systemDefault, defaultAsks: true)) // 26+
        for access: Policy.PasteAccess in [.ask, .alwaysDeny, .unknown] {
            precondition(!Policy.clipboardReadAllowed(access, defaultAsks: false) && !Policy.clipboardReadAllowed(access, defaultAsks: true))
        }
        print("screen_shot_and_clipboard_limits ok")
    }

    static func host_location_follows_the_two_layouts() {
        let helper = "Orbit Computer Use.app/Contents/MacOS/orbit-computer-use"
        precondition(Policy.hostLocation(helperExecutable: "/Applications/Orbit Pi.app/Contents/Helpers/\(helper)")
            == .app(bundle: "/Applications/Orbit Pi.app"))
        precondition(Policy.hostLocation(helperExecutable: "/w/orbit/target/debug/build/orbit-pi-0a1b/out/Helpers/\(helper)")
            == .executable("/w/orbit/target/debug/orbit-pi"))
        // Dots are resolved before the layout is read.
        precondition(Policy.hostLocation(helperExecutable: "/A.app/Contents/Helpers/x/../\(helper)") == .app(bundle: "/A.app"))
        for refused in ["/tmp/\(helper)", "/tmp/Helpers/\(helper)", "/tmp/Fake/Contents/Helpers/\(helper)",
                        "/w/target/debug/build/other-0a1b/out/Helpers/\(helper)", "/usr/bin/orbit-computer-use", ""] {
            precondition(Policy.hostLocation(helperExecutable: refused) == nil, "Unexpected host for \(refused)")
        }
    }

    static func main() throws {
        host_location_follows_the_two_layouts()
        screen_input_respects_levels_under_pointer_and_front()
        try keys_check_the_focus_owner_and_refuse_system_shortcuts()
        orbit_in_front_and_held_apps()
        escape_twice_within_half_a_second_stops()
        real_motion_pauses_but_ours_does_not()
        motion_right_after_resume_does_not_pause()
        try screen_shot_and_clipboard_limits()
        preview_size_bounds()
        preview_start_yields_to_a_later_stop()
        try action_limits_are_checked_before_acting()
        try zoom_dimensions_double_up_to_the_cap()
        try element_table_rejects_other_generation()
        try parse_keys_is_all_or_nothing()
        secure_chain_detects_ancestor_and_focus()
        try focus_moving_keys_wait_before_the_next_secure_check()
        try permissions()
        levels()
        try click_refuses_stale_frame()
        for op in [Operation.snapshot, .record, .buttons, .press] {
            precondition(Operation(arguments: ["helper", op.rawValue]) == op)
            precondition(Operation(arguments: ["helper", op.rawValue, "target"]) == nil)
        }
        for args in [[], ["helper"], ["helper", "--window=1"], ["helper", "PRESS"],
                     ["helper", "permission-status"], ["helper", "request-permissions"]] {
            precondition(Operation(arguments: args) == nil)
        }
        for (id, name, exe) in [
            ("com.apple.SecurityAgent", "SecurityAgent", "/System/Library/CoreServices/SecurityAgent"),
            ("com.apple.systempreferences", "System Settings", "/System/Applications/System Settings.app"),
            ("com.apple.new-permission-ui", "New prompt", "/System/Library/new"),
            ("dev.orbit.pi.alpha", "Editor", "/Applications/Editor"),
            ("org.example.app", "Editor", "/tmp/debug/orbit-pi"),
            ("org.example.app", "Orbit Computer Use", "/Applications/Helper"),
            ("", "Unidentified", "/Applications/Unknown"),
            ("dev.orbit.pi.computer-use", "Helper", "/Applications/Helper"),
            ("org.example.app", "Helper", "/Applications/Helper.app/Contents/MacOS/orbit-computer-use"),
        ] { precondition(!Policy.eligible(bundle: id, name: name, executable: exe)) }
        // Orbit's helper is never a target, not even to look at.
        precondition(!Policy.eligible(bundle: "dev.orbit.pi.computer-use", name: "Orbit Computer Use", executable: "/x/orbit-computer-use", operation: .snapshot))
        // The word "orbit" alone doesn't exclude an unrelated app.
        precondition(Policy.eligible(bundle: "com.example.orbital", name: "Orbital", executable: "/Applications/Orbital.app/Contents/MacOS/Orbital"))
        precondition(Policy.eligible(bundle: "com.example.Notes", name: "Orbit Notes", executable: "/Applications/Orbit Notes.app/Contents/MacOS/Orbit Notes"))
        precondition(Policy.eligible(bundle: "com.apple.TextEdit", name: "TextEdit", executable: "/System/Applications/TextEdit.app/Contents/MacOS/TextEdit"))
        precondition(Policy.eligible(bundle: "com.example.Test", name: "Example", executable: "/Applications/Example.app/Contents/MacOS/Example"))
        for op in [Operation.snapshot, .record, .buttons, .press] {
            precondition(Policy.eligible(bundle: "dev.orbit.pi", name: "Orbit", executable: "/Applications/Orbit.app", operation: op) == (op == .snapshot || op == .record))
        }
        for s in ["", " ", "OK\nCancel", "\u{1b}[31m", "\u{202e}Press", "A\u{2028}B", String(repeating: "é", count: 49)] {
            precondition(!Policy.plain(s, bytes: 96))
        }
        precondition(Policy.plain("保存する", bytes: 96))
        let landscape = try Policy.dimensions(CGSize(width: 8192, height: 4096))
        let portrait = try Policy.dimensions(CGSize(width: 601, height: 1201))
        precondition(landscape == (1280, 640) && portrait == (600, 1200))
        for size in [CGSize(width: 0, height: 0), CGSize(width: CGFloat.infinity, height: 15), CGSize(width: 64, height: CGFloat.nan)] {
            precondition((try? Policy.dimensions(size)) == nil)
        }
        print("Passed permissions, CLI, protected-owner, label-safety and capture-dimension checks.")
    }
}
