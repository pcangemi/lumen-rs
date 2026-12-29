import AppKit
import SwiftUI

extension Kind {
    var color: NSColor {
        switch self {
        case .window: .systemTeal
        case .french: .systemGreen
        case .door: .systemOrange
        case .entrance: .systemRed
        case .passage: .systemPurple
        }
    }
}

struct BoardView: NSViewRepresentable {
    let bench: Bench
    // Named here so that the board is drawn again when one of them changes.
    let level: Import.Level
    let below: Bool
    let check: Check
    let tool: Tool
    let picked: Pick?
    let draft: Line?
    let picture: String

    init(_ bench: Bench) {
        self.bench = bench
        (level, below, check, tool, picked, draft) = (bench.level, bench.showsBelow, bench.check, bench.tool, bench.picked, bench.draft)
        picture = bench.picture
    }
    func makeNSView(context: Context) -> Board { Board(bench) }
    func updateNSView(_ board: Board, context: Context) { board.refresh(picture, level.edition) }
}

/// The page of a plan with the walls read on it, corrected with the mouse or the trackpad.
@MainActor
final class Board: NSView {
    private let bench: Bench
    private let page = CALayer()
    private let ink = Ink()
    private var shown = ("", 0)
    /// The part of the page on screen, in its pixels.
    private var view: CGRect?
    private var gesture: Gesture?
    private var spaceIsDown = false

    private enum Handle { case start, end, from, to }
    private enum Hit {
        case handle(Handle), room(Int), unnamed(CGPoint), opening(Int, Int), wall(Int), stair(Int), skylight(Int)
    }
    private enum Move {
        case pan(CGPoint)
        case name(CGPoint, Int?)
        case hole(Int, Double, Double)
        case line
        case across(Int), handle(Handle, Pick), slide(Int, Int), label(Int), stair(Int), skylight(Int)
    }
    private struct Gesture {
        var move: Move
        let start: CGPoint
        let before: Sketch
        var kept = false
    }

    /// Drawn above the page, without taking its clicks.
    private final class Ink: NSView {
        weak var board: Board?
        override var isFlipped: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func draw(_ dirty: NSRect) { board?.drawInk() }
    }

    init(_ bench: Bench) {
        self.bench = bench
        super.init(frame: .zero)
        wantsLayer = true
        layer?.masksToBounds = true
        page.contentsGravity = .resize
        page.minificationFilter = .trilinear
        page.actions = ["bounds": NSNull(), "position": NSNull(), "contents": NSNull()]
        layer?.addSublayer(page)
        ink.board = self
        ink.autoresizingMask = [.width, .height]
        addSubview(ink)
        bench.board = self
        setAccessibilityRole(.image)
        setAccessibilityLabel(tr("Plan à corriger"))
    }
    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func viewDidMoveToWindow() {
        bench.undo = window?.undoManager
        window?.makeFirstResponder(self)
    }

    func refresh(_ picture: String, _ edition: Int) {
        if shown != (picture, edition) {
            shown = (picture, edition)
            let source = CGImageSourceCreateWithURL(URL(filePath: picture) as CFURL, nil)
            page.contents = source.flatMap { CGImageSourceCreateImageAtIndex($0, 0, nil) }
        }
        window?.invalidateCursorRects(for: self)
        ink.needsDisplay = true
    }

    #if PROBE
    var testBench: Bench { bench }
    #endif

    // MARK: View

    /// Pixels of the page in one point of the screen.
    var unit: Double { (view?.width ?? 1) / max(1, bounds.width) }

    override func layout() {
        super.layout()
        ink.frame = bounds
        guard bounds.width > 1, bounds.height > 1 else { return }
        if let view, !fitted { look(view.midX, view.midY, view.width) } else { frameAll() }
    }

    /// The whole home stays in view when the window changes, until the user moves around.
    private var fitted = true

    private func look(_ x: Double, _ y: Double, _ width: Double) {
        fitted = false
        let ratio = bounds.height / max(1, bounds.width)
        let most = 4 * max(bench.level.width, bench.level.height / max(ratio, 0.01))
        let width = width.within(60, most)
        view = CGRect(x: x - width / 2, y: y - width * ratio / 2, width: width, height: width * ratio)
        page.frame = CGRect(origin: screen(.zero), size: CGSize(width: bench.level.width / unit, height: bench.level.height / unit))
        ink.needsDisplay = true
    }

    func show(_ area: CGRect, margin: Double = 0.08) {
        guard bounds.width > 1 else { return }
        let width = max(area.width, area.height * bounds.width / max(1, bounds.height), 40) * (1 + 2 * margin)
        look(area.midX, area.midY, width)
    }

    func frameAll() {
        defer { fitted = true }
        let points = bench.sketch.walls.flatMap { [$0.start, $0.end] }
        guard points.count >= 4 else { return show(CGRect(x: 0, y: 0, width: bench.level.width, height: bench.level.height), margin: 0.02) }
        let (xs, ys) = (points.map(\.x), points.map(\.y))
        show(CGRect(x: xs.min()!, y: ys.min()!, width: xs.max()! - xs.min()!, height: ys.max()! - ys.min()!))
    }

    func zoom(_ factor: Double, at point: CGPoint? = nil) {
        guard let view else { return }
        let p = point ?? CGPoint(x: view.midX, y: view.midY)
        look(p.x - (p.x - view.midX) * factor, p.y - (p.y - view.midY) * factor, view.width * factor)
    }

    private func at(_ event: NSEvent) -> CGPoint {
        let p = convert(event.locationInWindow, from: nil)
        return CGPoint(x: (view?.minX ?? 0) + p.x * unit, y: (view?.minY ?? 0) + p.y * unit)
    }
    /// Place of a point of the page on screen.
    func screen(_ p: CGPoint) -> CGPoint {
        CGPoint(x: (p.x - (view?.minX ?? 0)) / unit, y: (p.y - (view?.minY ?? 0)) / unit)
    }
    private func screen(_ r: CGRect) -> CGRect {
        CGRect(origin: screen(r.origin), size: CGSize(width: r.width / unit, height: r.height / unit))
    }

    // MARK: Drawing

    private struct Label {
        let at: CGPoint
        let name: String
        let area: Double?
        let hit: Hit
        var lost = false
        var picked = false
    }

    private var labels: [Label] {
        let (rooms, spaces) = (bench.sketch.rooms, bench.spaces)
        var written = Set<Int>()
        let named = rooms.enumerated().map { r, room in
            let space = spaces.firstIndex { $0.floor.contains { CGRect($0).contains(room.at) } }
            let first = space.map { written.insert($0).inserted } ?? false
            return Label(at: room.at, name: room.name.said.typeset, area: first ? spaces[space!].area : nil,
                         hit: .room(r), lost: space == nil, picked: bench.picked == .room(r))
        }
        let unnamed = spaces.filter(\.name.isEmpty).compactMap { space -> Label? in
            guard let heart = space.floor.map(CGRect.init).max(by: { min($0.width, $0.height) < min($1.width, $1.height) }) else { return nil }
            let at = CGPoint(x: heart.midX, y: heart.midY)
            return Label(at: at, name: tr("À nommer"), area: space.area, hit: .unnamed(at), lost: true)
        }
        return named + unnamed
    }

    private func text(_ label: Label) -> (NSAttributedString, CGRect) {
        let centred = NSMutableParagraphStyle()
        centred.alignment = .center
        let color: NSColor = label.picked ? .white : label.lost ? .systemRed : .black
        let text = NSMutableAttributedString(string: label.name, attributes: [.font: NSFont.systemFont(ofSize: 12.5, weight: .semibold)])
        if let area = label.area {
            text.append(NSAttributedString(string: "\n" + area.squareMetres, attributes: [.font: NSFont.monospacedDigitSystemFont(ofSize: 11.5, weight: .regular)]))
        }
        text.addAttributes([.foregroundColor: color, .paragraphStyle: centred], range: NSRange(location: 0, length: text.length))
        let (size, at) = (text.size(), screen(label.at))
        return (text, CGRect(x: at.x - size.width / 2 - 6, y: at.y - size.height / 2 - 3, width: size.width + 12, height: size.height + 6))
    }

    private func drawInk() {
        guard view != nil, let context = NSGraphicsContext.current?.cgContext else { return }
        for room in bench.spaces {
            let color: NSColor = room.name.isEmpty ? .systemRed : room.outdoors ? .systemGray : .controlAccentColor
            color.withAlphaComponent(room.name.isEmpty ? 0.16 : 0.1).setFill()
            for box in room.floor { context.fill(screen(CGRect(box)).insetBy(dx: -0.3, dy: -0.3)) }
        }
        if bench.showsBelow, let marks = bench.marks { draw(below: marks, context) }
        for (w, wall) in bench.sketch.walls.enumerated() {
            NSColor.controlAccentColor.withAlphaComponent(bench.picked == .wall(w) ? 0.95 : 0.6).setFill()
            context.fill(screen(wall.box(0, wall.span, wall.thickness)))
        }
        for (w, wall) in bench.sketch.walls.enumerated() {
            for (o, opening) in wall.openings.enumerated() { draw(opening, wall, bench.picked == .opening(w, o), context) }
        }
        drawStairs(context)
        drawRoof(context)
        for label in labels {
            let (text, box) = text(label)
            (label.picked ? NSColor.controlAccentColor : NSColor.white.withAlphaComponent(0.86)).setFill()
            NSBezierPath(roundedRect: box, xRadius: 6, yRadius: 6).fill()
            text.draw(in: box.insetBy(dx: 6, dy: 3))
        }
        drawMarks(context)
    }

    /// The level below, to see that the walls stand on one another.
    private func draw(below marks: Check.Level, _ context: CGContext) {
        let color = NSColor.systemPurple
        for wall in marks.below {
            let box = screen(CGRect(wall))
            color.withAlphaComponent(0.16).setFill()
            context.fill(box)
            color.withAlphaComponent(0.55).setStroke()
            context.setLineWidth(1)
            context.stroke(box)
        }
        outline(marks.arrivals, color.withAlphaComponent(0.6), context)
    }

    private func outline(_ steps: [[CGPoint]], _ color: NSColor, _ context: CGContext) {
        for step in steps { context.addLines(between: step.map(screen)); context.closePath() }
        color.setStroke()
        context.setLineWidth(1)
        context.strokePath()
    }

    private func drawStairs(_ context: CGContext) {
        for (s, stair) in bench.sketch.stairs.enumerated() {
            let steps = bench.marks.flatMap { $0.stairs.indices.contains(s) ? $0.stairs[s] : nil } ?? []
            let picked = bench.picked == .stair(s)
            let color: NSColor = steps.isEmpty ? .systemRed : .systemBrown
            let box = screen(stair.box)
            color.withAlphaComponent(picked ? 0.3 : 0.16).setFill()
            context.fill(box)
            context.saveGState()
            color.setStroke()
            context.setLineWidth(picked ? 2.5 : 1.5)
            context.setLineDash(phase: 0, lengths: [5, 3])
            context.stroke(box)
            context.restoreGState()
            outline(steps, color, context)
            // From the first step to the last.
            let middle = steps.map { step in CGPoint(x: step.map(\.x).reduce(0, +) / Double(step.count), y: step.map(\.y).reduce(0, +) / Double(step.count)) }.map(screen)
            guard middle.count > 1, let last = middle.last else { continue }
            let before = middle[middle.count - 2]
            let angle = atan2(last.y - before.y, last.x - before.x)
            context.addLines(between: middle)
            for side in [-1.0, 1] {
                context.move(to: last)
                context.addLine(to: CGPoint(x: last.x - 10 * cos(angle + side * 0.5), y: last.y - 10 * sin(angle + side * 0.5)))
            }
            context.setLineWidth(2.5)
            context.strokePath()
        }
    }

    private func drawRoof(_ context: CGContext) {
        // Inside the rooms only: the slopes start from the box around the home.
        let floors = bench.spaces.flatMap(\.floor).map { screen(CGRect($0)) }
        context.saveGState()
        if !floors.isEmpty { context.clip(to: floors) }
        for part in bench.lowParts {
            NSColor.systemIndigo.withAlphaComponent(0.12).setFill()
            context.fill(screen(part))
        }
        context.restoreGState()
        for (s, window) in bench.sketch.skylights.enumerated() {
            let box = screen(bench.box(window)).insetBy(dx: -1, dy: -1)
            NSColor.systemBlue.withAlphaComponent(bench.picked == .skylight(s) ? 0.75 : 0.35).setFill()
            context.fill(box)
            NSColor.systemBlue.setStroke()
            context.setLineWidth(2)
            context.stroke(box)
            context.move(to: CGPoint(x: box.minX, y: box.minY))
            context.addLine(to: CGPoint(x: box.maxX, y: box.maxY))
            context.move(to: CGPoint(x: box.maxX, y: box.minY))
            context.addLine(to: CGPoint(x: box.minX, y: box.maxY))
            context.setLineWidth(1)
            context.strokePath()
        }
    }

    private func draw(_ opening: Sketch.Opening, _ wall: Sketch.Wall, _ picked: Bool, _ context: CGContext) {
        let box = screen(wall.box(opening.from, opening.to, wall.thickness + 2 * unit))
        NSColor.white.setFill()
        context.fill(box)
        opening.kind.color.withAlphaComponent(picked ? 1 : 0.7).setFill()
        context.fill(box)
        guard opening.kind.turns else { return }
        let (hinge, free) = opening.hingeEnd ? (opening.to, opening.from) : (opening.from, opening.to)
        let width = opening.to - opening.from
        let (h, f, tip) = (screen(wall.place(hinge)), screen(wall.place(free)), screen(wall.place(hinge, opening.positive ? width : -width)))
        let angle = { (p: CGPoint) in atan2(p.y - h.y, p.x - h.x) }
        let cross = (f.x - h.x) * (tip.y - h.y) - (f.y - h.y) * (tip.x - h.x)
        context.move(to: h)
        context.addLine(to: tip)
        context.addArc(center: h, radius: width / unit, startAngle: angle(tip), endAngle: angle(f), clockwise: cross > 0)
        opening.kind.color.setStroke()
        context.setLineWidth(2)
        context.strokePath()
    }

    private func drawMarks(_ context: CGContext) {
        if let line = bench.draft, bench.tool == .stairs {
            let box = screen(CGRect([line.a, line.b]).standardized)
            NSColor.systemBrown.withAlphaComponent(0.25).setFill()
            context.fill(box)
            NSColor.systemBrown.setStroke()
            context.setLineWidth(2)
            context.stroke(box)
        } else if let line = bench.draft {
            let (a, b) = (screen(line.a), screen(line.b))
            context.setLineWidth(bench.tool == .wall ? max(bench.lineThickness / unit, 3) : 2.5)
            NSColor.controlAccentColor.withAlphaComponent(bench.tool == .wall ? 0.55 : 1).setStroke()
            context.move(to: a)
            context.addLine(to: b)
            context.strokePath()
            guard bench.tool != .straight else { return }
            let text = NSAttributedString(string: "\((line.length / bench.scale).digits(2)) m", attributes: [
                .font: NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .semibold), .foregroundColor: NSColor.white])
            let size = text.size()
            let box = CGRect(x: (a.x + b.x - size.width) / 2 - 6, y: (a.y + b.y) / 2 - size.height - 14, width: size.width + 12, height: size.height + 4)
            NSColor.black.withAlphaComponent(0.75).setFill()
            NSBezierPath(roundedRect: box, xRadius: 5, yRadius: 5).fill()
            text.draw(at: CGPoint(x: box.minX + 6, y: box.minY + 2))
        }
        for (_, point) in handles {
            let dot = NSBezierPath(ovalIn: CGRect(origin: screen(point), size: .zero).insetBy(dx: -6, dy: -6))
            NSColor.white.setFill()
            dot.fill()
            NSColor.controlAccentColor.setStroke()
            dot.lineWidth = 2.5
            dot.stroke()
        }
    }

    private var handles: [(Handle, CGPoint)] {
        switch bench.picked {
        case .wall(let w):
            let wall = bench.sketch.walls[w]
            return [(.start, wall.start), (.end, wall.end)]
        case .opening(let w, let o):
            let (wall, opening) = (bench.sketch.walls[w], bench.sketch.walls[w].openings[o])
            return [(.from, wall.place(opening.from)), (.to, wall.place(opening.to))]
        case .stair(let s):
            let stair = bench.sketch.stairs[s]
            return [(.start, stair.low), (.end, stair.high)]
        default: return []
        }
    }

    // MARK: Mouse

    private func hit(_ p: CGPoint) -> Hit? {
        let point = screen(p)
        if let handle = handles.first(where: { hypot(screen($0.1).x - point.x, screen($0.1).y - point.y) < 10 }) { return .handle(handle.0) }
        if let label = labels.last(where: { text($0).1.contains(point) }) { return label.hit }
        for (w, wall) in bench.sketch.walls.enumerated().reversed() {
            if let o = wall.openings.lastIndex(where: { wall.box($0.from, $0.to, max(wall.thickness, 16 * unit)).contains(p) }) { return .opening(w, o) }
        }
        if let s = bench.sketch.skylights.lastIndex(where: { bench.box($0).insetBy(dx: -4 * unit, dy: -4 * unit).contains(p) }) { return .skylight(s) }
        if let w = bench.sketch.walls.lastIndex(where: { $0.box(0, $0.span, max($0.thickness, 14 * unit)).contains(p) }) { return .wall(w) }
        return bench.sketch.stairs.lastIndex { $0.box.contains(p) }.map(Hit.stair)
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        guard view != nil, bench.busy == nil else { return }
        let p = at(event)
        guard let move = begin(p, event) else { return }
        gesture = Gesture(move: move, start: p, before: bench.sketch)
    }

    private func begin(_ p: CGPoint, _ event: NSEvent) -> Move? {
        let pan = Move.pan(event.locationInWindow)
        if spaceIsDown { return pan }
        let found = hit(p)
        switch bench.tool {
        case .pick:
            switch found {
            case .handle(let handle): return bench.picked.map { .handle(handle, $0) }
            case .opening(let w, let o):
                bench.picked = .opening(w, o)
                return .slide(w, o)
            case .wall(let w):
                bench.picked = .wall(w)
                return .across(w)
            case .room(let r):
                if event.clickCount == 2 { return .name(bench.sketch.rooms[r].at, r) }
                bench.picked = .room(r)
                return .label(r)
            case .stair(let s):
                bench.picked = .stair(s)
                return .stair(s)
            case .skylight(let s):
                bench.picked = .skylight(s)
                return .skylight(s)
            case .unnamed(let at): return .name(at, nil)
            case nil:
                bench.picked = nil
                return pan
            }
        case .room:
            if case .room(let r) = found { return .name(bench.sketch.rooms[r].at, r) }
            return .name(p, nil)
        case .opening:
            guard let wall = bench.wall(under: p, reach: 14 * unit) else {
                bench.store.problem = tr("Cliquez sur un mur, ou tracez d’abord le mur avec l’outil Mur.")
                return nil
            }
            return .hole(wall.index, wall.t, wall.t)
        case .skylight:
            bench.addSkylight(at: p)
            return nil
        case .wall, .stairs, .scale, .straight:
            bench.draft = Line(a: p, b: p)
            return .line
        }
    }

    override func mouseDragged(with event: NSEvent) {
        guard var now = gesture else { return }
        let p = at(event)
        switch now.move {
        case .pan(let last):
            let next = event.locationInWindow
            if let view { look(view.midX - (next.x - last.x) * unit, view.midY + (next.y - last.y) * unit, view.width) }
            now.move = .pan(next)
        case .hole(let w, let from, _): now.move = .hole(w, from, bench.sketch.walls[w].local(p).t)
        case .line:
            guard let a = bench.draft?.a else { return }
            let flat = abs(p.x - a.x) >= abs(p.y - a.y)
            bench.draft?.b = [.straight, .stairs].contains(bench.tool) ? p : flat ? CGPoint(x: p.x, y: a.y) : CGPoint(x: a.x, y: p.y)
        case .name: return
        case .across, .handle, .slide, .label, .stair, .skylight:
            if !now.kept {
                guard hypot(p.x - now.start.x, p.y - now.start.y) >= 3 * unit else { return }
                now.kept = true
                bench.keep()
            }
            shift(now, to: p)
        }
        gesture = now
    }

    private func shift(_ now: Gesture, to p: CGPoint) {
        let by = CGPoint(x: p.x - now.start.x, y: p.y - now.start.y)
        switch now.move {
        case .label(let r): bench.drag { $0.rooms[r].at = CGPoint(x: now.before.rooms[r].at.x + by.x, y: now.before.rooms[r].at.y + by.y) }
        case .across(let w):
            let old = now.before.walls[w]
            let to = bench.snap(old.across + (old.isLevel ? by.y : by.x), level: old.isLevel, reach: 5 * unit, except: w)
            bench.drag { sketch in
                if old.isLevel { (sketch.walls[w].start.y, sketch.walls[w].end.y) = (to, to) }
                else { (sketch.walls[w].start.x, sketch.walls[w].end.x) = (to, to) }
            }
        case .slide(let w, let o): slide(now.before.walls[w], w, o, nil, by)
        case .handle(let handle, .opening(let w, let o)): slide(now.before.walls[w], w, o, handle, by)
        case .handle(let handle, .wall(let w)): stretch(now.before.walls[w], w, handle, p)
        case .handle(let handle, .stair(let s)):
            let (old, least) = (now.before.stairs[s], 0.5 * bench.scale)
            bench.drag { sketch in
                if handle == .start {
                    sketch.stairs[s].low = CGPoint(x: min(old.low.x + by.x, old.high.x - least), y: min(old.low.y + by.y, old.high.y - least))
                } else {
                    sketch.stairs[s].high = CGPoint(x: max(old.high.x + by.x, old.low.x + least), y: max(old.high.y + by.y, old.low.y + least))
                }
            }
        case .stair(let s):
            let old = now.before.stairs[s]
            bench.drag { sketch in
                sketch.stairs[s].low = CGPoint(x: old.low.x + by.x, y: old.low.y + by.y)
                sketch.stairs[s].high = CGPoint(x: old.high.x + by.x, y: old.high.y + by.y)
            }
        case .skylight(let s):
            let old = now.before.skylights[s].at
            bench.drag { $0.skylights[s].at = CGPoint(x: old.x + by.x, y: old.y + by.y) }
        default: break
        }
    }

    /// Move one end of a wall. Its openings stay where they are on the page.
    private func stretch(_ old: Sketch.Wall, _ w: Int, _ handle: Handle, _ p: CGPoint) {
        let to = bench.snap(old.isLevel ? p.x : p.y, level: !old.isLevel, reach: 8 * unit)
        let first = old.isLevel ? old.start.x : old.start.y
        let least = 0.15 * bench.scale
        var wall = old
        if handle == .end {
            let end = max(to, first + max(least, old.openings.map(\.to).max() ?? 0))
            if old.isLevel { wall.end.x = end } else { wall.end.y = end }
        } else {
            let room = max(least, old.span - (old.openings.map(\.from).min() ?? old.span))
            let start = min(to, first + old.span - room)
            if old.isLevel { wall.start.x = start } else { wall.start.y = start }
            for o in wall.openings.indices {
                wall.openings[o].from += first - start
                wall.openings[o].to += first - start
            }
        }
        bench.drag { $0.walls[w] = wall }
    }

    /// Move an opening along its wall, or one of its sides.
    private func slide(_ wall: Sketch.Wall, _ w: Int, _ o: Int, _ handle: Handle?, _ by: CGPoint) {
        let old = wall.openings[o]
        let shift = Double(wall.isLevel ? by.x : by.y)
        let low = max(0, wall.openings.filter { $0.to <= old.from }.map { $0.to + 1 }.max() ?? 0)
        let high = min(wall.span, wall.openings.filter { $0.from >= old.to }.map { $0.from - 1 }.min() ?? wall.span)
        let least = 0.3 * bench.scale
        bench.drag { sketch in
            switch handle {
            case .from: sketch.walls[w].openings[o].from = (old.from + shift).within(low, old.to - least)
            case .to: sketch.walls[w].openings[o].to = (old.to + shift).within(old.from + least, high)
            default:
                let by = shift.within(low - old.from, high - old.to)
                sketch.walls[w].openings[o].from = old.from + by
                sketch.walls[w].openings[o].to = old.to + by
            }
        }
    }

    override func mouseUp(with event: NSEvent) {
        guard let done = gesture else { return }
        gesture = nil
        switch done.move {
        case .pan: break
        case .name(let at, let room): choose(at, room)
        case .hole(let w, let from, let to):
            if case .opening(let kind) = bench.tool { Task { await bench.addOpening(kind, wall: w, from: from, to: to) } }
        case .line: finish()
        case .across, .handle, .slide, .label, .stair, .skylight: if done.kept { bench.changed() }
        }
    }

    private func finish() {
        guard let line = bench.draft else { return }
        if bench.tool == .wall {
            bench.draft = nil
            Task { await bench.addWall(line, unit: unit) }
        } else if bench.tool == .stairs {
            bench.draft = nil
            bench.addStair(line)
        } else if line.length < 20 * unit {
            bench.draft = nil
        } else if bench.tool == .scale {
            bench.asksLength = true
        } else {
            let angle = atan2(line.b.y - line.a.y, line.b.x - line.a.x) * 180 / .pi
            bench.read(page: bench.level.page, turn: bench.level.turn + (angle / 90).rounded() * 90 - angle)
        }
    }

    /// Ask for the name of a room, in a menu where it stands.
    func choose(_ point: CGPoint, _ room: Int?) {
        let menu = NSMenu()
        for name in Bench.names {
            if name == "Extérieur" { menu.addItem(.separator()) }
            let item = NSMenuItem(title: name.said.typeset, action: #selector(named), keyEquivalent: "")
            item.target = self
            item.representedObject = { [bench] in bench.name(name, at: point, room: room) }
            menu.addItem(item)
        }
        menu.popUp(positioning: nil, at: screen(point), in: self)
    }
    @objc private func named(_ item: NSMenuItem) { (item.representedObject as? () -> Void)?() }

    override func rightMouseDown(with event: NSEvent) {
        guard bench.busy == nil else { return }
        switch hit(at(event)) {
        case .room(let r): choose(bench.sketch.rooms[r].at, r)
        case .unnamed(let at): choose(at, nil)
        default: choose(at(event), nil)
        }
    }

    override func scrollWheel(with event: NSEvent) {
        guard let view else { return }
        // A trackpad moves the page; the wheel of a mouse brings it closer.
        if event.hasPreciseScrollingDeltas && !event.modifierFlags.contains(.command) {
            look(view.midX - event.scrollingDeltaX * unit, view.midY - event.scrollingDeltaY * unit, view.width)
        } else {
            zoom(exp(-Double(event.scrollingDeltaY).within(-20, 20) * (event.hasPreciseScrollingDeltas ? 0.012 : 0.09)), at: at(event))
        }
    }
    override func magnify(with event: NSEvent) { zoom(1 / max(0.2, 1 + event.magnification), at: at(event)) }

    // MARK: Keyboard

    override func keyDown(with event: NSEvent) {
        let key = event.charactersIgnoringModifiers?.lowercased().first
        guard event.modifierFlags.isDisjoint(with: [.command, .control, .option]), let key else { return super.keyDown(with: event) }
        switch key {
        case " ": spaceIsDown = true
        case "\u{1b}": if bench.picked != nil { bench.picked = nil } else { bench.tool = .pick }
        case "\u{7f}", "\u{f728}": bench.erase()
        default:
            guard let tool = Tool.allCases.first(where: { $0.key == key }) else { return super.keyDown(with: event) }
            bench.tool = tool
        }
    }
    override func keyUp(with event: NSEvent) { if event.charactersIgnoringModifiers == " " { spaceIsDown = false } }

    override func resetCursorRects() { addCursorRect(bounds, cursor: bench.tool == .pick ? .arrow : .crosshair) }
}
