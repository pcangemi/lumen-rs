import AppKit
import SwiftUI

/// Moves someone through a home and receives what they see.
@MainActor @Observable
final class Guide {
    struct Place: Equatable {
        var at: CGPoint
        var heading: Double
        var level: Int
    }
    private(set) var place: Place?
    private(set) var room: Int?
    private(set) var flying = false
    /// The light is being computed: the image is a sketch until then.
    private(set) var moving = true
    private(set) var failure: String?
    @ObservationIgnored fileprivate var show: ((CGImage, _ sharp: Bool) -> Void)?
    @ObservationIgnored private var running = false
    @ObservationIgnored private var awake: NSObjectProtocol?

    struct Move: Encodable {
        var walk: [Double]?
        var fast = false
        var turn = [0.0, 0.0]
        var push = 0.0
        var look = [0.0, 0.0]
        var go: [Double]?
        var stand: [Double]?
        /// The storey to stand on; otherwise the one where the visitor is.
        var level: Int?
        var room: Int?
        var fly: Bool?
        var size: [Int]?
    }

    func enter(_ home: String, _ room: Int, _ size: CGSize) {
        struct Door: Encodable {
            let id: String
            let room: Int
            let size: [Int]
        }
        guard !running else { return }
        running = true
        // Even behind another window, the home gets ready at full speed.
        awake = ProcessInfo.processInfo.beginActivity(options: .userInitiatedAllowingIdleSystemSleep, reason: tr("Visite en cours"))
        let failed: @Sendable (Error) -> Void = { error in Task { @MainActor in self.failure = error.localizedDescription } }
        Engine.tell("visit.enter", Door(id: home, room: room, size: [Int(size.width), Int(size.height)]), or: failed)
        Engine.tell("visit.move", Move(), or: failed)
        let watcher = Thread { [weak self] in Self.watch(self) }
        watcher.name = "visit"
        watcher.qualityOfService = .userInteractive
        watcher.start()
    }

    func leave() {
        guard running else { return }
        running = false
        awake.map(ProcessInfo.processInfo.endActivity)
        awake = nil
        Engine.tell("visit.leave", Nothing(), or: { _ in })
    }

    func move(_ move: Move) {
        guard running else { return }
        Engine.tell("visit.move", move) { error in Task { @MainActor in self.failure = error.localizedDescription } }
    }

    private nonisolated static func watch(_ guide: Guide?) {
        weak let guide = guide
        var last: UInt64 = 0
        var missing = 0
        while guide != nil {
            var frame = LumenFrame()
            switch lumen_frame(last, 200, &frame) {
            case 1:
                missing = 0
                last = frame.number
                let length = Int(frame.width) * Int(frame.height) * 4
                let data = CGDataProvider(dataInfo: nil, data: frame.pixels, size: length) { _, bytes, length in
                    lumen_free_bytes(UnsafeMutablePointer(mutating: bytes.assumingMemoryBound(to: UInt8.self)), length)
                }
                guard let data, let image = CGImage(
                    width: Int(frame.width), height: Int(frame.height), bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: Int(frame.width) * 4,
                    space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                    provider: data, decode: nil, shouldInterpolate: true, intent: .defaultIntent) else { continue }
                let seen = frame
                // One image at a time: a late one would only add to the delay.
                DispatchQueue.main.sync { MainActor.assumeIsolated { guide?.receive(seen, image) } }
            case 0: missing = 0
            default:
                // The visit has not started yet, or it is over.
                missing += 1
                Thread.sleep(forTimeInterval: 0.05)
                let over = DispatchQueue.main.sync { MainActor.assumeIsolated { guide?.isOver(missing) ?? true } }
                if over { return }
            }
        }
    }

    private func isOver(_ missing: Int) -> Bool {
        if running, missing == 20 { move(Move()) }
        return !running || failure != nil
    }

    private func receive(_ frame: LumenFrame, _ image: CGImage) {
        guard running else { return }
        show?(image, frame.samples > 0)
        let next = Place(at: CGPoint(x: Double(frame.x), y: Double(frame.z)), heading: Double(frame.heading), level: Int(frame.level))
        if place != next { place = next }
        let inside = frame.room < 0 ? nil : Int(frame.room)
        if room != inside { room = inside }
        if flying != frame.flying { flying = frame.flying }
        if moving != (frame.samples == 0) { moving = frame.samples == 0 }
    }
}

/// A walk through a home, with its plan in a corner.
struct VisitView: View {
    let id: String
    let room: Int
    @Environment(Store.self) private var store
    @Environment(\.accessibilityReduceMotion) private var still
    @State private var guide = Guide()
    @State private var kept = 0
    @State private var flash = false
    @State private var before = NavigationSplitViewVisibility.automatic
    @AppStorage("visit.map") private var map = true
    @AppStorage("visit.known") private var known = false

    var body: some View {
        let home = store.homes[id]
        ZStack {
            Color.black
            Eyes(guide: guide, home: id, room: room, shoot: shoot)
                .accessibilityLabel(home.flatMap { home in guide.room.map { tr("Vue depuis : \(home.drawing.rooms[$0].name)") } } ?? tr("Vue de la visite"))
            if flash { Color.white.opacity(0.5).allowsHitTesting(false).transition(.opacity) }
            if let failure = guide.failure {
                FailureView(title: tr("La visite s’est arrêtée"), why: failure, id: id)
                    .background(.background)
            } else if guide.place == nil { waiting(home) }
        }
        .overlay(alignment: .bottomLeading) {
            if map, let home, guide.place != nil { MapView(drawing: home.drawing, guide: guide).padding(16) }
        }
        .overlay(alignment: .top) { if !known, guide.place != nil { help } }
        .navigationTitle(store.card(id)?.title ?? tr("Visite"))
        .navigationSubtitle(subtitle(home))
        .toolbar { tools }
        .task { if home == nil { try? await store.load(id) } }
        .onAppear { (before, store.columns) = (store.columns, .detailOnly) }
        .onDisappear { store.columns = before }
    }

    private func subtitle(_ home: Home?) -> String {
        guard let home, guide.place != nil else { return tr("Visite libre") }
        guard let room = guide.room.map({ home.drawing.rooms[$0] }) else {
            // Stairs belong to no room.
            return guide.flying || home.drawing.levels.count == 1 ? "Extérieur".said : "Escalier".said
        }
        let level = home.drawing.levels[room.level].name
        return level.isEmpty ? room.name : "\(room.name), \(level.lowercased())"
    }

    private func waiting(_ home: Home?) -> some View {
        ZStack {
            if let photo = home?.photos.first(where: { $0.view == nil && $0.room == room }) ?? home?.photos.first {
                Picture(url: photo.url, version: photo.taken, side: 1600).blur(radius: 18).overlay(.black.opacity(0.25))
            }
            VStack(spacing: 10) {
                ProgressView()
                Text("Lumen prépare la visite")
                Text("Les meubles et les matières se chargent.").font(.callout).foregroundStyle(.secondary)
            }
            .padding(24)
            .background(.regularMaterial, in: .rect(cornerRadius: 14))
        }
        .clipped()
        .allowsHitTesting(false)
    }

    private var help: some View {
        HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Glissez pour regarder autour de vous, cliquez à un endroit pour y aller, même en haut d’un escalier.")
                Text("Au clavier : flèches ou ZQSD, Maj pour aller plus vite, espace pour garder la vue.").foregroundStyle(.secondary)
            }
            Button("Compris") { known = true }.buttonStyle(.borderedProminent)
        }
        .padding(14)
        .background(.regularMaterial, in: .rect(cornerRadius: 12))
        .padding(16)
    }

    private func shoot() {
        guard guide.place != nil else { return }
        store.shootVisit()
        kept += 1
        guard !still else { return }
        flash = true
        withAnimation(.easeOut(duration: 0.35)) { flash = false }
    }

    @ToolbarContentBuilder
    private var tools: some ToolbarContent {
        ToolbarItemGroup {
            if let home = store.homes[id] {
                Menu {
                    ForEach(home.drawing.levels.indices, id: \.self) { level in
                        SwiftUI.Section(home.drawing.levels[level].name) {
                            ForEach(home.drawing.rooms(on: level), id: \.self) { i in
                                Button(home.drawing.rooms[i].name) { guide.move(Guide.Move(room: i)) }
                            }
                        }
                    }
                } label: { Label("Aller à", systemImage: "door.left.hand.open") }
                    .help("Aller directement dans une pièce")
            }
            Toggle(isOn: Binding { guide.flying } set: { guide.move(Guide.Move(fly: $0)) }) { Label("Voler", systemImage: "bird") }
                .help("Voler : passer à travers les murs, monter et descendre avec Page haut et Page bas (F)")
            Toggle(isOn: $map) { Label("Plan", systemImage: "map") }.help("Afficher le plan")
        }
        ToolbarItem(placement: .primaryAction) {
            Button(action: shoot) {
                Label(kept == 0 ? "Garder cette vue" : kept == 1 ? "1 vue gardée" : "\(kept) vues gardées", systemImage: "camera")
                    .labelStyle(.titleAndIcon)
            }
            .disabled(guide.place == nil)
            .help("Garder cette vue (espace). Elle sera photographiée en « \(store.quality.name) » à la fin de la visite.")
        }
    }
}

/// The plan, with the visitor on it. A click sends them there.
private struct MapView: View {
    let drawing: Drawing
    let guide: Guide
    /// Another storey, looked at until the visitor changes level.
    @State private var other: Int?

    var body: some View {
        let here = guide.place?.level ?? 0
        VStack(spacing: 8) {
            LevelPicker(drawing: drawing, level: Binding { other ?? here } set: { other = $0 })
            map(other ?? here)
        }
        .padding(10)
        .background(.regularMaterial, in: .rect(cornerRadius: 12))
        .fixedSize()
        .onChange(of: here) { other = nil }
    }

    private func map(_ level: Int) -> some View {
        let (low, high) = (drawing.bounds[0], drawing.bounds[1])
        let (wide, deep) = (high.x - low.x, high.y - low.y)
        let scale = min(230 / wide, 210 / deep)
        return PlanView(drawing: drawing, level: level)
            .overlay { if level == guide.place?.level { Marker(sheet: PlanView.sheet(drawing), guide: guide) } }
            .frame(width: wide * scale, height: deep * scale)
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 0).onChanged { drag in
                let at = Fit(PlanView.sheet(drawing), in: CGSize(width: wide * scale, height: deep * scale)).back(drag.location)
                guide.move(Guide.Move(stand: [at.x, at.y], level: level))
            })
            .allowsWindowActivationEvents(true)
            .help("Cliquez ou glissez sur le plan pour y aller")
    }
}

private struct Marker: View {
    let sheet: CGRect
    let guide: Guide

    var body: some View {
        GeometryReader { place in
            if let here = guide.place {
                ZStack {
                    // What the eyes take in.
                    Path { path in
                        path.move(to: CGPoint(x: 30, y: 30))
                        path.addArc(center: CGPoint(x: 30, y: 30), radius: 28, startAngle: .degrees(-125), endAngle: .degrees(-55), clockwise: false)
                    }
                    .fill(Color.accentColor.opacity(0.35))
                    Circle().fill(Color.accentColor).stroke(.white, lineWidth: 2).frame(width: 11, height: 11)
                }
                .frame(width: 60, height: 60)
                .rotationEffect(.radians(here.heading))
                .position(Fit(sheet, in: place.size).point(here.at))
            }
        }
        .allowsHitTesting(false)
    }
}

private struct Eyes: NSViewRepresentable {
    let guide: Guide
    let home: String
    let room: Int
    let shoot: () -> Void

    func makeNSView(context: Context) -> EyesView { EyesView(guide, home, room) }
    func updateNSView(_ view: EyesView, context: Context) { view.shoot = shoot }
    static func dismantleNSView(_ view: EyesView, coordinator: ()) { view.close() }
}

/// Shows what the visitor sees, and takes the keys, the mouse and the trackpad.
@MainActor
final class EyesView: NSView {
    var shoot: () -> Void = {}
    private let guide: Guide
    private let home: String
    private let room: Int
    private let picture = CALayer()
    private var sharp = false
    private var held: Set<UInt16> = []
    private var fast = false
    private var pressed: CGPoint?
    private var dragged = false
    /// Vertical angle of the view, as in visit.rs.
    private static let field = 58.0 * Double.pi / 180

    init(_ guide: Guide, _ home: String, _ room: Int) {
        (self.guide, self.home, self.room) = (guide, home, room)
        super.init(frame: .zero)
        wantsLayer = true
        layer?.masksToBounds = true
        picture.contentsGravity = .resizeAspectFill
        picture.actions = ["contents": NSNull(), "bounds": NSNull(), "position": NSNull()]
        layer?.addSublayer(picture)
        guide.show = { [weak self] in self?.show($0, $1) }
        setAccessibilityElement(true)
        setAccessibilityRole(.image)
    }
    required init?(coder: NSCoder) { nil }
    #if PROBE
    var testGuide: Guide { guide }
    #endif

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    private func show(_ image: CGImage, _ clean: Bool) {
        // The traced light replaces the sketch softly.
        if clean {
            let fade = CATransition()
            fade.type = .fade
            fade.duration = sharp ? 0.35 : 0.2
            picture.add(fade, forKey: "contents")
        } else if sharp { picture.removeAnimation(forKey: "contents") }
        sharp = clean
        picture.contents = image
    }

    private var pixels: CGSize {
        let scale = window?.backingScaleFactor ?? 2
        return CGSize(width: max(bounds.width * scale, 64), height: max(bounds.height * scale, 64))
    }

    override func layout() {
        super.layout()
        picture.frame = bounds
        look()
    }

    /// Start the visit once the size of the view is known, then follow its changes.
    private func look() {
        guard bounds.width > 10, bounds.height > 10, window != nil else { return }
        guide.enter(home, room, pixels)
        guide.move(Guide.Move(size: [Int(pixels.width), Int(pixels.height)]))
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        NotificationCenter.default.removeObserver(self)
        guard let window else { return }
        window.makeFirstResponder(self)
        look()
        NotificationCenter.default.addObserver(self, selector: #selector(letGo), name: NSWindow.didResignKeyNotification, object: window)
    }

    func close() {
        NotificationCenter.default.removeObserver(self)
        guide.leave()
    }

    override func resignFirstResponder() -> Bool {
        letGo()
        return true
    }

    /// Keys released while another window has the keyboard are never announced.
    @objc private func letGo() {
        guard !held.isEmpty || fast else { return }
        (held, fast) = ([], false)
        walk()
    }

    // MARK: Keys, by their place on the keyboard: ZQSD in French, WASD elsewhere

    private static let ways: [UInt16: (right: Double, up: Double, ahead: Double, turn: Double)] = [
        13: (0, 0, 1, 0), 1: (0, 0, -1, 0), 0: (-1, 0, 0, 0), 2: (1, 0, 0, 0),
        126: (0, 0, 1, 0), 125: (0, 0, -1, 0), 123: (0, 0, 0, -1), 124: (0, 0, 0, 1),
        116: (0, 1, 0, 0), 121: (0, -1, 0, 0),
    ]

    private func walk() {
        let ways = held.compactMap { Self.ways[$0] }
        let walk = ways.reduce(into: [0.0, 0, 0]) { total, way in
            total[0] += way.right
            total[1] += way.up
            total[2] += way.ahead
        }
        guide.move(Guide.Move(walk: walk, fast: fast, turn: [ways.map(\.turn).reduce(0, +), 0]))
    }

    override func keyDown(with event: NSEvent) {
        guard event.modifierFlags.isDisjoint(with: [.command, .control, .option]) else { return super.keyDown(with: event) }
        if Self.ways[event.keyCode] != nil {
            if held.insert(event.keyCode).inserted { walk() }
        } else if event.isARepeat { return } else if event.keyCode == 49 { shoot() }
        else if event.keyCode == 3 { guide.move(Guide.Move(fly: !guide.flying)) }
        else { super.keyDown(with: event) }
    }

    override func keyUp(with event: NSEvent) {
        if held.remove(event.keyCode) != nil { walk() }
    }

    override func flagsChanged(with event: NSEvent) {
        let shift = event.modifierFlags.contains(.shift)
        if shift != fast {
            fast = shift
            if !held.isEmpty { walk() }
        }
    }

    // MARK: Mouse and trackpad

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        pressed = event.locationInWindow
        dragged = false
    }

    override func mouseDragged(with event: NSEvent) {
        guard let pressed else { return }
        if !dragged, hypot(event.locationInWindow.x - pressed.x, event.locationInWindow.y - pressed.y) < 4 { return }
        if !dragged { NSCursor.closedHand.push() }
        dragged = true
        turn(event.deltaX, event.deltaY)
    }

    override func mouseUp(with event: NSEvent) {
        if dragged { NSCursor.pop() }
        else if pressed != nil, bounds.width > 0, bounds.height > 0 {
            let at = convert(event.locationInWindow, from: nil)
            guide.move(Guide.Move(go: [at.x / bounds.width, 1 - at.y / bounds.height]))
        }
        pressed = nil
    }

    override func rightMouseDragged(with event: NSEvent) { turn(event.deltaX, event.deltaY) }

    /// The room follows the pointer, as if held by it.
    private func turn(_ x: Double, _ y: Double) {
        let angle = Self.field / max(bounds.height, 1)
        guide.move(Guide.Move(look: [-x * angle, y * angle]))
    }

    override func scrollWheel(with event: NSEvent) {
        let step = event.hasPreciseScrollingDeltas ? 0.006 : 0.12
        let angle = event.hasPreciseScrollingDeltas ? 0.003 : 0.05
        guide.move(Guide.Move(push: event.scrollingDeltaY * step, look: [-event.scrollingDeltaX * angle, 0]))
    }
}
