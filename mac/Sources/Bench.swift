import AppKit
import Observation

enum Tool: Hashable, CaseIterable, Identifiable {
    case pick, wall, opening(Kind), stairs, skylight, room, scale, straight
    static let allCases: [Tool] = [.pick, .wall, .opening(.door), .opening(.window), .opening(.french), .opening(.entrance), .opening(.passage), .stairs, .skylight, .room, .scale, .straight]
    var id: Self { self }

    var name: String {
        switch self {
        case .pick: tr("Sélection")
        case .wall: tr("Mur")
        case .opening(.entrance): tr("Entrée")
        case .opening(let kind): kind.name
        case .stairs: tr("Escalier")
        case .skylight: tr("Fenêtre de toit")
        case .room: tr("Pièce")
        case .scale: tr("Échelle")
        case .straight: tr("Redresser")
        }
    }
    var key: Character {
        switch self {
        case .pick: "v"
        case .wall: Language.current == .french ? "m" : "w"
        case .opening(.door): Language.current == .french ? "p" : "d"
        case .opening(.window): Language.current == .french ? "f" : "i"
        case .opening(.french): Language.current == .french ? "g" : "f"
        case .opening(.entrance): "e"
        case .opening(.passage): "o"
        case .stairs: "s"
        case .skylight: "t"
        case .room: "n"
        case .scale: "l"
        case .straight: "r"
        }
    }
    var symbol: String {
        switch self {
        case .pick: "cursorarrow"
        case .wall: "line.diagonal"
        case .opening(.door): "door.left.hand.open"
        case .opening(.window): "window.casement"
        case .opening(.french): "window.vertical.open"
        case .opening(.entrance): "door.left.hand.closed"
        case .opening(.passage): "rectangle.portrait.arrowtriangle.2.outward"
        case .stairs: "stairs"
        case .skylight: "house.lodge"
        case .room: "character.textbox"
        case .scale: "ruler"
        case .straight: "level"
        }
    }
    var hint: String {
        switch self {
        case .pick: tr("Cliquez un mur, une ouverture ou une pièce pour la corriger. Glissez le fond pour vous déplacer.")
        case .wall: tr("Tracez le long d’un mur, même approximativement : Lumen s’ajuste au dessin.")
        case .opening(.door): tr("Cliquez le passage de la porte sur un mur.")
        case .opening(.window): tr("Cliquez la fenêtre sur un mur. Lumen en trouve la largeur.")
        case .opening(.french): tr("Cliquez la baie vitrée sur un mur, celle qui descend jusqu’au sol.")
        case .opening(.entrance): tr("Cliquez la porte d’entrée du logement.")
        case .opening(.passage): tr("Cliquez une ouverture sans porte.")
        case .stairs: tr("Tracez le rectangle qu’occupe l’escalier qui monte de ce niveau, puis choisissez sa forme et son sens.")
        case .skylight: tr("Cliquez l’endroit de la fenêtre de toit. Lumen la place dans la pente.")
        case .room: tr("Cliquez dans une pièce pour la nommer. « Extérieur » pour une loggia ou une terrasse.")
        case .scale: tr("Tracez une distance connue, une cote par exemple, puis écrivez sa longueur.")
        case .straight: tr("Plan de travers : tracez le long d’un mur qui devrait être droit.")
        }
    }
}

enum Pick: Equatable {
    case wall(Int)
    case opening(Int, Int)
    case room(Int)
    case stair(Int)
    case skylight(Int)
}

struct Line: Equatable {
    var a: CGPoint
    var b: CGPoint
    var length: Double { hypot(b.x - a.x, b.y - a.y) }
}

extension Sketch.Wall {
    var isLevel: Bool { abs(end.x - start.x) >= abs(end.y - start.y) }
    var span: Double { isLevel ? end.x - start.x : end.y - start.y }
    /// Axis of the wall across its length.
    var across: Double { isLevel ? start.y : start.x }
    /// Place of a point along the wall and across it.
    func local(_ p: CGPoint) -> (t: Double, n: Double) {
        isLevel ? (p.x - start.x, p.y - start.y) : (p.y - start.y, p.x - start.x)
    }
    func place(_ t: Double, _ n: Double = 0) -> CGPoint {
        isLevel ? CGPoint(x: start.x + t, y: start.y + n) : CGPoint(x: start.x + n, y: start.y + t)
    }
    func box(_ from: Double, _ to: Double, _ thick: Double) -> CGRect {
        let (a, b) = (place(from, -thick / 2), place(to, thick / 2))
        return CGRect(x: min(a.x, b.x), y: min(a.y, b.y), width: abs(b.x - a.x), height: abs(b.y - a.y))
    }
}

/// A plan being corrected. Every position is in pixels of its page; the engine measures the rooms
/// as it will build them.
@MainActor @Observable
final class Bench {
    static let names = ["Séjour / Cuisine", "Séjour", "Cuisine", "Salle à manger", "Chambre", "Suite parentale", "Salle de bain", "Salle d’eau",
                        "WC", "Entrée", "Dégagement", "Palier", "Bureau", "Buanderie", "Cellier", "Dressing", "Placard", "Mezzanine", "Combles", "Grenier",
                        "Vide sur séjour", "Extérieur", "Non aménagé"]
    @ObservationIgnored let store: Store
    private(set) var plan: Import
    @ObservationIgnored private var files: [OpenImport.Files]
    private(set) var check: Check
    /// The levels as corrected, the lowest first.
    private(set) var levels: [Import.Level]
    /// The level on screen.
    var shown = 0 {
        didSet {
            guard shown != oldValue else { return }
            (picked, draft) = (nil, nil)
            board?.frameAll()
        }
    }
    /// The walls of the level below, seen through the page.
    var showsBelow = true
    var title: String { didSet { if title != oldValue { changed(after: 0.6) } } }
    var house: Bool { didSet { if house != oldValue { changed() } } }
    var tool = Tool.pick { didSet { draft = nil; if tool != .pick { picked = nil } } }
    var picked: Pick?
    /// The line being drawn, or the known distance whose length is asked for.
    var draft: Line?
    var asksLength = false
    /// What Lumen is doing, when the person has to wait.
    private(set) var busy: String?
    private(set) var hasChanges = false

    @ObservationIgnored weak var board: Board?
    @ObservationIgnored weak var undo: UndoManager?
    @ObservationIgnored private var thickness: Double?
    @ObservationIgnored private var changes = 0
    @ObservationIgnored private var measuring: Task<Void, Never>?

    init(_ opened: OpenImport, store: Store) {
        self.store = store
        (plan, check, levels, files) = (opened.import, opened.check, opened.import.levels, opened.files)
        (title, house) = (opened.import.title, opened.import.house)
    }

    var level: Import.Level { levels[shown] }
    var sketch: Sketch { levels[shown].sketch }
    /// Files keep the place that their level had when it was read.
    private var file: OpenImport.Files { files[plan.levels.firstIndex { $0.key == level.key } ?? 0] }
    var picture: String { file.picture }
    /// Rooms and marks of the level on screen, as measured.
    var spaces: [Check.Room] { check.rooms.filter { $0.level == shown } }
    var marks: Check.Level? { check.levels.indices.contains(shown) ? check.levels[shown] : nil }

    var scale: Double { sketch.pixelsPerMetre }
    var blocking: Int { check.problems.count(where: \.blocking) }
    /// Thickness of the wall being drawn.
    var lineThickness: Double { thickness ?? 0.07 * scale }

    // MARK: Changes

    /// Change the drawing. The person can take it back.
    func edit(_ change: (inout Sketch) -> Void) { editLevel { change(&$0.sketch) } }

    func editLevel(_ change: (inout Import.Level) -> Void) {
        keep()
        change(&levels[shown])
        changed()
    }

    func keep() { keep(levels, shown) }
    private func keep(_ old: [Import.Level], _ place: Int) {
        undo?.registerUndo(withTarget: self) { bench in
            MainActor.assumeIsolated {
                bench.keep(bench.levels, bench.shown)
                bench.levels = old
                if bench.shown != place { bench.shown = place }
                bench.picked = nil
                bench.changed()
            }
        }
    }

    /// Follow a gesture. `keep` was called when it began, and `changed` will be when it ends.
    func drag(_ change: (inout Sketch) -> Void) { change(&levels[shown].sketch) }

    func changed(after delay: Double = 0.12) {
        changes += 1
        hasChanges = true
        measuring?.cancel()
        measuring = Task {
            try? await Task.sleep(for: .seconds(delay))
            if !Task.isCancelled { await measure() }
        }
    }

    private struct Corrected: Encodable {
        struct Correction: Encodable {
            let title: String
            let house: Bool
            let levels: [Level]
        }
        struct Level: Encodable {
            let key: Int
            let name: String
            let ceiling: Double
            let shift: CGPoint
            let sketch: Sketch
        }
        let id: String
        let correction: Correction
    }

    private func measure() async {
        let mine = changes
        let corrected = levels.map { Corrected.Level(key: $0.key, name: $0.name, ceiling: $0.ceiling, shift: $0.shift, sketch: $0.sketch) }
        let input = Corrected(id: plan.id, correction: .init(title: title, house: house, levels: corrected))
        do {
            let answer: Check = try await Engine.call("import.correct", input)
            if mine == changes { (check, hasChanges) = (answer, false) }
        } catch { store.problem = error.localizedDescription }
    }

    /// Save what has not been saved yet.
    func settle() async {
        measuring?.cancel()
        while hasChanges, store.problem == nil { await measure() }
    }

    func leave() {
        undo?.removeAllActions(withTarget: self)
        Task {
            await settle()
            try? await store.refresh()
        }
    }

    func erase() {
        guard let picked else { return }
        self.picked = nil
        edit { sketch in
            switch picked {
            case .wall(let w): sketch.walls.remove(at: w)
            case .opening(let w, let o): sketch.walls[w].openings.remove(at: o)
            case .room(let r): sketch.rooms.remove(at: r)
            case .stair(let s): sketch.stairs.remove(at: s)
            case .skylight(let s): sketch.skylights.remove(at: s)
            }
        }
    }

    // MARK: Rooms

    func name(_ name: String, at point: CGPoint, room: Int?) {
        var full = name.replacing("’", with: "'")
        if name == "Chambre" {
            let elsewhere = levels.indices.filter { $0 != shown }.flatMap { levels[$0].sketch.rooms }
            let here = sketch.rooms.enumerated().filter { $0.offset != room }.map(\.element)
            let others = (elsewhere + here).map(\.name)
            full = (1...).lazy.map { "Chambre \($0)" }.first { !others.contains($0) }!
        }
        edit { sketch in
            if let room { sketch.rooms[room].name = full } else { sketch.rooms.append(.init(name: full, at: point, area: nil)) }
        }
    }

    // MARK: Walls and openings

    /// The wall under a point, preferably the one whose axis is nearest.
    func wall(under p: CGPoint, reach: Double) -> (index: Int, t: Double)? {
        sketch.walls.enumerated().map { w, wall in
            let (t, n) = wall.local(p)
            let far = max(0, abs(n) - wall.thickness / 2) + max(0, -t, t - wall.span)
            return (w, t, far)
        }
        .min { $0.2 < $1.2 }
        .flatMap { $0.2 < reach ? ($0.0, $0.1) : nil }
    }

    /// Bring one coordinate to the axis of a wall nearby.
    func snap(_ value: Double, level: Bool, reach: Double, except skip: Int? = nil) -> Double {
        let lines = sketch.walls.enumerated().filter { $0.offset != skip && $0.element.isLevel == level }.map(\.element.across)
        guard let best = lines.min(by: { abs($0 - value) < abs($1 - value) }), abs(best - value) < reach else { return value }
        return best
    }

    /// Add the wall drawn beneath a rough line. `unit` is the size of a point of the screen.
    func addWall(_ line: Line, unit: Double) async {
        let flat = abs(line.b.x - line.a.x) >= abs(line.b.y - line.a.y)
        let (a, b, near) = flat ? (line.a.x, line.b.x, line.a.y) : (line.a.y, line.b.y, line.a.x)
        var (from, to) = (min(a, b), max(a, b))
        guard to - from >= 0.15 * scale else { return }
        struct Rough: Encodable {
            let id: String
            let level: Int
            let flat: Bool
            let from, to, near, scale: Double
        }
        struct Found: Decodable { let across, thickness: Double }
        let found: Found? = try? await Engine.ask("magnet.wall", Rough(id: plan.id, level: level.key, flat: flat, from: from, to: to, near: near, scale: scale))
        let across = found?.across ?? snap(near, level: flat, reach: 6 * unit)
        let thick = found?.thickness ?? lineThickness
        thickness = thick
        let reach = max(0.2 * scale, 10 * unit)
        (from, to) = (snap(from, level: !flat, reach: reach), snap(to, level: !flat, reach: reach))
        guard to > from else { return }
        let ends = [from, to].map { flat ? CGPoint(x: $0, y: across) : CGPoint(x: across, y: $0) }
        edit { $0.walls.append(.init(start: ends[0], end: ends[1], thickness: thick, openings: [])) }
    }

    /// Add an opening where the person clicked, or along the part of the wall that they followed.
    func addOpening(_ kind: Kind, wall w: Int, from: Double, to: Double) async {
        let wall = sketch.walls[w]
        let clicked = abs(to - from) < 0.25 * scale
        let middle = (from + to) / 2
        if clicked, let old = wall.openings.firstIndex(where: { middle >= $0.from && middle <= $0.to }) {
            edit { $0.walls[w].openings[old].kind = kind }
            return
        }
        struct Click: Encodable {
            let id: String
            let level: Int
            let wall: Sketch.Wall
            let at, usual, scale: Double
        }
        struct Gap: Decodable {
            let ends: [Double]?
            let hingeEnd, positive: Bool
        }
        let usual = clicked ? kind.width * scale : abs(to - from)
        let gap: Gap? = try? await Engine.ask("magnet.opening", Click(id: plan.id, level: level.key, wall: wall, at: middle, usual: usual, scale: scale))
        guard sketch.walls.indices.contains(w), sketch.walls[w] == wall else { return }
        var (low, high) = clicked ? (middle - usual / 2, middle + usual / 2) : (min(from, to), max(from, to))
        if clicked, let ends = gap?.ends { (low, high) = (ends[0], ends[1]) }
        for other in wall.openings where other.to > low && other.from < high {
            if (other.from + other.to) / 2 < middle { low = max(low, other.to + 1) } else { high = min(high, other.from - 1) }
        }
        (low, high) = (low.within(0, wall.span), high.within(0, wall.span))
        guard high - low >= 0.3 * scale else {
            store.problem = tr("Il n’y a pas la place pour cette ouverture sur ce mur.")
            return
        }
        edit { sketch in
            sketch.walls[w].openings.append(.init(kind: kind, from: low, to: high, hingeEnd: gap?.hingeEnd ?? false, positive: gap?.positive ?? true))
            sketch.walls[w].openings.sort { $0.from < $1.from }
        }
    }

    // MARK: Stairs and roof

    /// Add a stair over a rectangle. A long one goes straight, a square one turns.
    func addStair(_ line: Line) {
        let (low, high) = (CGPoint(x: min(line.a.x, line.b.x), y: min(line.a.y, line.b.y)), CGPoint(x: max(line.a.x, line.b.x), y: max(line.a.y, line.b.y)))
        let (width, height) = (high.x - low.x, high.y - low.y)
        guard min(width, height) >= 0.5 * scale, max(width, height) >= 1 * scale else {
            store.problem = tr("Tracez tout le rectangle de l’escalier, d’un coin à l’autre.")
            return
        }
        let upright = height >= width
        let shape: Sketch.Stair.Shape = max(width, height) > 1.9 * min(width, height) ? .straight : .quarter
        // One climbs away from the place where the drag began.
        let climb = upright ? (line.a.y >= line.b.y ? 0 : 2) : (line.a.x <= line.b.x ? 1 : 3)
        edit { $0.stairs.append(.init(low: low, high: high, shape: shape, climb: climb, left: false, width: nil)) }
        tool = .pick
        picked = .stair(sketch.stairs.count - 1)
    }

    /// Slopes on the two long sides, as most roofs have.
    var usualRoof: Sketch.Roof {
        let walls = home
        let wide = walls.width >= walls.height
        return .init(sides: [wide, !wide, wide, !wide], foot: 1, pitch: 40)
    }

    func addSkylight(at point: CGPoint) {
        let roof = sketch.roof ?? usualRoof
        edit { sketch in
            sketch.roof = roof
            sketch.skylights.append(.init(at: point, width: 0.78, length: 1.18))
        }
        tool = .pick
        picked = .skylight(sketch.skylights.count - 1)
    }

    /// The box of the outer walls, between their axes.
    var home: CGRect {
        sketch.walls.reduce(CGRect.null) { $0.union(CGRect(x: min($1.start.x, $1.end.x), y: min($1.start.y, $1.end.y), width: abs($1.end.x - $1.start.x), height: abs($1.end.y - $1.start.y))) }
    }

    /// Where the roof comes down below 1.80 m, which does not count as living area.
    var lowParts: [CGRect] {
        guard let roof = sketch.roof, !sketch.walls.isEmpty else { return [] }
        let home = home
        let far = max(0, 1.8 - roof.foot) / tan(roof.pitch * .pi / 180) * scale
        let deep = far + (sketch.walls.map(\.thickness).max() ?? 0) / 2
        let strips = [CGRect(x: home.minX, y: home.minY, width: home.width, height: deep), CGRect(x: home.maxX - deep, y: home.minY, width: deep, height: home.height),
                      CGRect(x: home.minX, y: home.maxY - deep, width: home.width, height: deep), CGRect(x: home.minX, y: home.minY, width: deep, height: home.height)]
        return far > 0 ? zip(strips, roof.sides).filter(\.1).map(\.0) : []
    }

    /// The box of a roof window on the page.
    func box(_ window: Sketch.Skylight) -> CGRect {
        guard let roof = sketch.roof else { return CGRect(origin: window.at, size: .zero) }
        let home = home
        let away = [window.at.y - home.minY, home.maxX - window.at.x, home.maxY - window.at.y, window.at.x - home.minX]
        let side = (0..<4).filter { roof.sides[$0] }.min { away[$0] < away[$1] } ?? 0
        let (along, up) = (window.width * scale, window.length * cos(roof.pitch * .pi / 180) * scale)
        let size = side % 2 == 0 ? CGSize(width: along, height: up) : CGSize(width: up, height: along)
        return CGRect(x: window.at.x - size.width / 2, y: window.at.y - size.height / 2, width: size.width, height: size.height)
    }

    // MARK: Levels

    func moveLevel(by step: Int) {
        let other = shown + step
        guard levels.indices.contains(other) else { return }
        keep()
        levels.swapAt(shown, other)
        shown = other
        changed()
    }

    /// Slide the level over the one below, in metres.
    func nudge(_ x: Double, _ y: Double) { editLevel { $0.shift = CGPoint(x: $0.shift.x + x, y: $0.shift.y + y) } }

    private struct OneLevel: Encodable {
        let id: String
        let level: Int
    }

    func addLevelAbove() { change(tr("Lumen prépare ce niveau…")) { [self] in try await Engine.call("import.level.above", OneLevel(id: plan.id, level: level.key)) } }

    func removeLevel() { change(tr("Lumen retire ce niveau…")) { [self] in try await Engine.call("import.level.remove", OneLevel(id: plan.id, level: level.key)) } }

    /// Add the levels that a page shows, of this document or of another one.
    func addLevel(page: Int?, of url: URL? = nil) {
        struct Page: Encodable {
            let id: String
            let original: String
            let file: String
            let raster: Raster
        }
        let source = url ?? URL(filePath: file.original)
        let (id, name) = (plan.id, url?.lastPathComponent ?? level.file)
        change(tr("Lecture du plan…")) {
            try await Paper.draw(source, page: page) { raster in
                try await Engine.call("import.level.page", Page(id: id, original: source.path, file: name, raster: raster))
            }
        }
    }

    /// Change the list of levels, once the corrections are saved.
    private func change(_ what: String, _ work: @escaping () async throws -> OpenImport) {
        busy = what
        store.attempt { [self] in
            defer { busy = nil }
            await settle()
            let known = Set(levels.map(\.key))
            let opened = try await work()
            let fresh = opened.import.levels.firstIndex { !known.contains($0.key) }
            take(opened, showing: fresh ?? min(shown, opened.import.levels.count - 1))
        }
    }

    private func take(_ opened: OpenImport, showing place: Int) {
        undo?.removeAllActions(withTarget: self)
        measuring?.cancel()
        changes += 1
        // The old levels must never be shown at a place that they do not have.
        shown = 0
        (plan, check, levels, files) = (opened.import, opened.check, opened.import.levels, opened.files)
        shown = place
        (picked, draft, tool, hasChanges) = (nil, nil, .pick, false)
        board?.frameAll()
    }

    // MARK: Scale and page

    func rescale(_ value: Double, from: String) {
        guard value > 4, value < 4000 else {
            store.problem = tr("Cette échelle est impossible.")
            return
        }
        edit { sketch in
            sketch.pixelsPerMetre = value
            sketch.scaleFrom = from
        }
    }

    /// Read the file again: another page, or the same one turned.
    func read(page: Int, turn: Double) {
        busy = tr("Lecture du plan…")
        store.attempt { [self] in
            defer { busy = nil }
            struct Again: Encodable {
                let id: String
                let level: Int
                let raster: Raster
                let turn: Double
            }
            await settle()
            let (id, key) = (plan.id, level.key)
            let opened: OpenImport = try await Paper.draw(URL(filePath: file.original), page: page) { raster in
                try await Engine.call("import.page", Again(id: id, level: key, raster: raster, turn: turn))
            }
            take(opened, showing: shown)
        }
    }

    func furnish() {
        busy = tr("Lumen place les meubles…")
        store.attempt { [self] in
            defer { busy = nil }
            await settle()
            try await store.furnish(plan.id)
        }
    }
}
