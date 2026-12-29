import AppKit

/// Drives the app from a folder, for tests: each line written to `in` is a command, whose answer is
/// added to `out`. Only built with PROBE=1. Clicks and keys go through the app's own event queue.
@MainActor
enum Probe {
    static weak var arranger: Arranger?

    static func run(_ store: Store) async {
        guard let path = ProcessInfo.processInfo.environment["LUMEN_PROBE"] else { return }
        let (input, output) = (URL(filePath: path).appending(path: "in"), URL(filePath: path).appending(path: "out"))
        while true {
            try? await Task.sleep(for: .milliseconds(80))
            guard let text = try? String(contentsOf: input, encoding: .utf8) else { continue }
            try? FileManager.default.removeItem(at: input)
            var answers = ""
            for line in text.split(separator: "\n") {
                let words = line.split(separator: " ").map(String.init)
                answers += "\(line) -> \(await perform(words, store))\n"
            }
            try? (answers + "done\n").write(to: output, atomically: true, encoding: .utf8)
        }
    }

    private static var window: NSWindow? { NSApp.windows.first { $0.isVisible && $0.contentView != nil && $0.canBecomeMain } }
    private static var board: Board? { window?.contentView.flatMap(find) }
    private static var eyes: EyesView? { window?.contentView.flatMap(find) }
    private static func find<T: NSView>(_ view: NSView) -> T? { (view as? T) ?? view.subviews.lazy.compactMap(find).first }

    private static func perform(_ words: [String], _ store: Store) async -> String {
        let n = words.dropFirst().compactMap(Double.init)
        switch words[0] {
        case "wait": try? await Task.sleep(for: .seconds(n[0]))
        case "size": window?.setContentSize(NSSize(width: n[0], height: n[1]))
        case "dark": NSApp.appearance = NSAppearance(named: words[1] == "1" ? .darkAqua : .aqua)
        // `snap FILE all` also shows the popovers.
        case "snap": return snap(URL(filePath: words[1]), all: words.count > 2)
        case "active": return active()
        case "speak":
            Language(rawValue: words[1])?.keep()
            Language.startAgain()
        case "section": store.section = ["catalogue": .catalogue, "mine": .mine, "importing": .importing][words[1]]
        case "home": store.path = [.home(words[1])]
        case "level": HomeView.testLevel = n.first.map { Int($0) }
        // Walk to a place of a storey: x, z, level.
        case "stand": eyes?.testGuide.move(Guide.Move(stand: [n[0], n[1]], level: Int(n[2])))
        case "enter": eyes?.testGuide.move(Guide.Move(room: Int(n[0])))
        case "visit": store.path = [.home(words[1]), .visit(words[1], Int(words[2])!)]
        case "hold":
            // A key by its place on the keyboard, for some seconds.
            press(UInt16(n[0]), .keyDown)
            try? await Task.sleep(for: .seconds(n[1]))
            press(UInt16(n[0]), .keyUp)
        case "eyes":
            guard let guide = eyes?.testGuide else { return "no visit" }
            let at = guide.place.map { "\(($0.at.x * 100).rounded() / 100),\(($0.at.y * 100).rounded() / 100) heading \(($0.heading * 57.3).rounded())" } ?? "-"
            return "\(at) level \(guide.place?.level ?? -1) room \(guide.room ?? -1) flying \(guide.flying) moving \(guide.moving) failure \(guide.failure ?? "-")"
        case "arrange": store.path = [.home(words[1]), .arrange(words[1])]
        case "pieces":
            guard let state = arranger?.state else { return "closed" }
            return "changed \(state.changed) refused \(arranger?.refused ?? "-") picked \(arranger?.picked ?? "-")\n"
                + state.items.filter { !$0.raised }.map { "  \($0.level) \($0.id) \($0.model) \(Double($0.center.x).digits(2)) \(Double($0.center.y).digits(2)) \(Int($0.yaw))" }.joined(separator: "\n")
        case "pick": arranger?.picked = words.count > 1 ? words.dropFirst().joined(separator: " ") : nil
        case "replace": arranger.flatMap { a in a.piece.map { a.put($0, model: words[1]) } }
        case "bench": store.path = [.bench(words[1])]
        case "import": store.read(URL(filePath: words[1]))
        case "order": store.order(words[1], [Int(words[2])!])
        case "cancel": store.cancelAll()
        case "remove": store.remove(words[1])
        case "problem":
            defer { store.problem = nil }
            return store.problem ?? "none"
        case "where": return "\(store.section.map { "\($0)" } ?? "-") \(store.path) reading \(store.reading ?? "-") jobs \(store.work.jobs.map { "\($0.home)/\($0.room) \($0.step) \(Int($0.progress * 100))%" })"
        case "click": mouse(CGPoint(x: n[0], y: n[1]), nil)
        case "drag": mouse(CGPoint(x: n[0], y: n[1]), CGPoint(x: n[2], y: n[3]))
        case "swing":
            // The hand on the mouse: unlike posted events, these carry how far it moved.
            guard let eyes else { return "no visit" }
            func event(_ type: CGEventType, _ step: Double) -> NSEvent? {
                let at = CGPoint(x: 400 + n[0] * step, y: 400 + n[1] * step)
                let event = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: at, mouseButton: .left)
                if type == .leftMouseDragged {
                    event?.setIntegerValueField(.mouseEventDeltaX, value: Int64(n[0] / 10))
                    event?.setIntegerValueField(.mouseEventDeltaY, value: Int64(n[1] / 10))
                }
                return event.flatMap(NSEvent.init(cgEvent:))
            }
            event(.leftMouseDown, 0).map(eyes.mouseDown)
            for i in 1...10 { event(.leftMouseDragged, Double(i) / 10).map(eyes.mouseDragged) }
            event(.leftMouseUp, 1).map(eyes.mouseUp)
        case "key": key(words[1], words.count > 2 ? words[2] : "")
        case "menu": return menu(words.dropFirst().joined(separator: " "))
        case "draw", "tap":
            guard let board, let window else { return "no board" }
            let place = { (x: Double, y: Double) in
                let p = board.convert(board.screen(CGPoint(x: x, y: y)), to: nil)
                return CGPoint(x: p.x, y: (window.contentView?.superview?.bounds.height ?? 0) - p.y)
            }
            mouse(place(n[0], n[1]), n.count > 3 ? place(n[2], n[3]) : nil)
        case "tool":
            guard let bench = board?.testBench, let tool = Tool.allCases.first(where: { String($0.key) == words[1] }) else { return "no board" }
            bench.tool = tool
        case "name": board?.testBench.name(words.dropFirst(3).joined(separator: " "), at: CGPoint(x: n[0], y: n[1]), room: nil)
        case "turn": board?.testBench.read(page: 1, turn: n[0])
        case "furnish": board?.testBench.furnish()
        // The levels of a plan being corrected.
        case "sheet":
            guard let bench = board?.testBench else { return "no board" }
            if let place = n.first { bench.shown = Int(place) }
            return bench.levels.enumerated().map { place, level in
                "\(place == bench.shown ? ">" : " ") \(level.key) \(level.name) page \(level.page)/\(level.pages), \(level.sketch.walls.count) walls, \(level.sketch.rooms.count) names, \(level.sketch.stairs.count) stairs, ceiling \(level.ceiling), shift \(level.shift)"
            }.joined(separator: "\n")
        case "above": board?.testBench.addLevelAbove()
        case "addpage": board?.testBench.addLevel(page: words.count > 2 ? nil : Int(n[0]), of: words.count > 2 ? URL(filePath: words[2]) : nil)
        case "removelevel": board?.testBench.removeLevel()
        case "movelevel": board?.testBench.moveLevel(by: Int(n[0]))
        case "undo": board?.testBench.undo?.undo()
        case "redo": board?.testBench.undo?.redo()
        case "roof":
            // Sides as four figures, then the height of the foot and the pitch.
            board?.testBench.edit { $0.roof = .init(sides: words[1].map { $0 == "1" }, foot: n[1], pitch: n[2]) }
        case "stair":
            // Its number, shape, way up and side.
            board?.testBench.edit { sketch in
                let s = Int(n[0])
                sketch.stairs[s].shape = .init(rawValue: words[2]) ?? .straight
                sketch.stairs[s].climb = Int(words[3]) ?? 0
                sketch.stairs[s].left = words.count > 4
            }
        case "sketch":
            guard let bench = board?.testBench else { return "no board" }
            let encoder = JSONEncoder()
            let check = bench.check
            return "\(bench.sketch.walls.count) walls, scale \(bench.scale), changes \(bench.hasChanges), ready \(check.ready), area \(check.area)\n"
                + check.rooms.map { "  \($0.level) room \($0.name.isEmpty ? "?" : $0.name) \($0.area) written \($0.written ?? 0)" }.joined(separator: "\n") + "\n"
                + check.problems.map { "  \($0.level) \($0.blocking ? "MUST" : "see") \($0.text) at \($0.at.map { "\(Int($0.x)),\(Int($0.y))" } ?? "-")" }.joined(separator: "\n")
                + (words.contains("all") ? "\n" + String(decoding: (try? encoder.encode(bench.sketch)) ?? Data(), as: UTF8.self) : "")
        default: return "unknown"
        }
        return "ok"
    }

    /// From the top left corner of the window, title bar included.
    private static func mouse(_ from: CGPoint, _ to: CGPoint?) {
        guard let window, let height = window.contentView?.superview?.bounds.height else { return }
        func send(_ type: NSEvent.EventType, _ p: CGPoint) {
            let event = NSEvent.mouseEvent(with: type, location: CGPoint(x: p.x, y: height - p.y), modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                           windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: type == .leftMouseUp ? 0 : 1)
            event.map { NSApp.postEvent($0, atStart: false) }
        }
        // The person may be working in another app, which must stay in front.
        let front: @convention(block) (NSWindow) -> Bool = { _ in true }
        for name in ["isKeyWindow", "isMainWindow"] { class_replaceMethod(type(of: window), Selector(name), imp_implementationWithBlock(front), "c@:") }
        if let view = window.contentView?.superview?.hitTest(CGPoint(x: from.x, y: height - from.y)) {
            let always: @convention(block) (NSView, NSEvent?) -> Bool = { _, _ in true }
            class_replaceMethod(type(of: view), #selector(NSView.acceptsFirstMouse(for:)), imp_implementationWithBlock(always), "c@:@")
        }
        send(.leftMouseDown, from)
        if let to {
            for i in 1...8 { send(.leftMouseDragged, CGPoint(x: from.x + (to.x - from.x) * Double(i) / 8, y: from.y + (to.y - from.y) * Double(i) / 8)) }
        }
        send(.leftMouseUp, to ?? from)
    }

    private static func press(_ code: UInt16, _ type: NSEvent.EventType) {
        let event = NSEvent.keyEvent(with: type, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                     windowNumber: window?.windowNumber ?? 0, context: nil, characters: " ", charactersIgnoringModifiers: " ", isARepeat: false, keyCode: code)
        event.map { NSApp.postEvent($0, atStart: false) }
    }

    private static func key(_ name: String, _ flags: String) {
        let special = ["delete": "\u{7f}", "escape": "\u{1b}", "space": " "]
        var modifiers: NSEvent.ModifierFlags = []
        if flags.contains("c") { modifiers.insert(.command) }
        if flags.contains("s") { modifiers.insert(.shift) }
        for type in [NSEvent.EventType.keyDown, .keyUp] {
            let text = special[name] ?? name
            let event = NSEvent.keyEvent(with: type, location: .zero, modifierFlags: modifiers, timestamp: ProcessInfo.processInfo.systemUptime,
                                         windowNumber: window?.windowNumber ?? 0, context: nil, characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: 0)
            event.map { NSApp.postEvent($0, atStart: false) }
        }
    }

    private static func menu(_ title: String) -> String {
        func items(_ menu: NSMenu) -> [NSMenuItem] { menu.items.flatMap { [$0] + ($0.submenu.map(items) ?? []) } }
        guard let main = NSApp.mainMenu else { return "no menu" }
        if title.isEmpty { return items(main).map { "\($0.title)\($0.isEnabled ? "" : " (off)")" }.joined(separator: " | ") }
        guard let item = items(main).first(where: { $0.title == title }), let menu = item.menu else { return "not found" }
        menu.update()
        guard item.isEnabled else { return "disabled" }
        menu.performActionForItem(at: menu.index(of: item))
        return "ok"
    }

    /// Draw the window as the one in use, while the person works in another app.
    private static func active() -> String {
        guard let window, let kind = object_getClass(window) else { return "no window" }
        let yes: @convention(block) (AnyObject) -> Bool = { _ in true }
        let names = ["hasKeyAppearance", "hasMainAppearance", "_hasActiveAppearance", "_hasKeyAppearance", "_hasMainAppearance", "_hasActiveControls", "isKeyWindow", "isMainWindow"]
        let known = names.filter { name in
            guard let method = class_getInstanceMethod(kind, Selector((name))) else { return false }
            class_replaceMethod(kind, Selector((name)), imp_implementationWithBlock(yes), method_getTypeEncoding(method))
            return true
        }
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didBecomeMainNotification] { NotificationCenter.default.post(name: name, object: window) }
        window.contentView?.superview?.needsDisplay = true
        return known.joined(separator: " ")
    }

    private static func snap(_ url: URL, all: Bool) -> String {
        guard let window, let frame = window.contentView?.superview else { return "no window" }
        typealias Capture = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
        var image: CGImage?
        if let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage") {
            // The window alone, without its shadow, as it is on screen.
            image = unsafeBitCast(symbol, to: Capture.self)(.null, 1 << 3, UInt32(window.windowNumber), 1 << 0)?.takeRetainedValue()
        }
        typealias Captures = @convention(c) (CGRect, CFArray, UInt32) -> Unmanaged<CGImage>?
        if all, let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImageFromArray") {
            var numbers = NSApp.windows.filter { $0.isVisible && $0.alphaValue > 0 && $0.windowNumber > 0 }.sorted { $0.orderedIndex > $1.orderedIndex }
                .map { UnsafeRawPointer(bitPattern: $0.windowNumber) }
            image = CFArrayCreate(nil, &numbers, numbers.count, nil).flatMap { unsafeBitCast(symbol, to: Captures.self)(window.frame.flipped, $0, 1 << 0)?.takeRetainedValue() }
        }
        var way = "screen"
        if CGDisplayIsAsleep(CGMainDisplayID()) != 0, let layer = frame.layer {
            // Nothing is on screen: the window draws itself, layer by layer.
            let scale = 2.0
            let size = CGSize(width: frame.bounds.width * scale, height: frame.bounds.height * scale)
            CATransaction.flush()
            if let space = CGColorSpace(name: CGColorSpace.sRGB),
               let context = CGContext(data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8, bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) {
                context.scaleBy(x: scale, y: scale)
                layer.render(in: context)
                (image, way) = (context.makeImage(), "layers")
            }
        }
        if image == nil || image!.width < 10, let bitmap = frame.bitmapImageRepForCachingDisplay(in: frame.bounds) {
            frame.cacheDisplay(in: frame.bounds, to: bitmap)
            (image, way) = (bitmap.cgImage, "views")
        }
        guard let image, let file = CGImageDestinationCreateWithURL(url as CFURL, "public.png" as CFString, 1, nil) else { return "no image" }
        CGImageDestinationAddImage(file, image, nil)
        return CGImageDestinationFinalize(file) ? "\(way) \(image.width)x\(image.height)" : "not written"
    }
}

private extension CGRect {
    /// From the bottom of the screen to its top, as the window server counts.
    var flipped: CGRect { CGRect(x: minX, y: (NSScreen.screens.first?.frame.maxY ?? 0) - maxY, width: width, height: height) }
}
