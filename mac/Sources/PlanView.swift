import SwiftUI

/// A furnished plan drawn like an architect would: walls in solid ink, doors with their swing,
/// furniture as outlines.
struct PlanView: View {
    let drawing: Drawing
    /// The storey that is drawn. All share one sheet, so that walls stay in place from one to the next.
    var level = 0
    var names = false
    var furnished = true
    var picked: Int?
    var pick: ((Int) -> Void)?
    @State private var hovered: Int?

    private var sheet: CGRect { Self.sheet(drawing, around: names ? 0.25 : 0.1) }

    /// The part of the plan that is drawn, with some metres around the walls.
    static func sheet(_ drawing: Drawing, around margin: Double = 0.1) -> CGRect {
        CGRect(drawing.bounds).insetBy(dx: -margin, dy: -margin)
    }

    var body: some View {
        GeometryReader { place in
            let fit = Fit(sheet, in: place.size)
            Canvas { context, _ in draw(context, fit) }
                .contentShape(Rectangle())
                .gesture(SpatialTapGesture().onEnded { if let room = room(at: fit.back($0.location)) { pick?(room) } }, isEnabled: pick != nil)
                .onContinuousHover { phase in
                    guard pick != nil else { return }
                    if case .active(let at) = phase { hovered = room(at: fit.back(at)) } else { hovered = nil }
                }
        }
        .aspectRatio(sheet.width / sheet.height, contentMode: .fit)
        .accessibilityElement()
        .accessibilityLabel("Plan : \(drawing.name)\(storey.name.isEmpty ? "" : ", \(storey.name)")")
        .accessibilityChildren {
            if let pick {
                ForEach(drawing.rooms(on: level), id: \.self) { i in
                    Button("\(drawing.rooms[i].name), \(drawing.rooms[i].area.squareMetres)") { pick(i) }
                }
            }
        }
    }

    private var storey: Drawing.Level { drawing.levels[level] }

    private func room(at point: CGPoint) -> Int? {
        drawing.rooms(on: level).first { drawing.rooms[$0].floor.contains { CGRect($0).contains(point) } }
    }

    // MARK: Drawing, in metres

    private func draw(_ screen: GraphicsContext, _ fit: Fit) {
        var context = screen
        context.concatenate(fit.transform)
        let ink = GraphicsContext.Shading.color(.primary)
        for i in drawing.rooms(on: level) {
            let floor = area(drawing.rooms[i].floor)
            context.fill(floor, with: .color(Color(nsColor: .textBackgroundColor)))
            if i == picked { context.fill(floor, with: .color(.accentColor.opacity(0.2))) }
            else if i == hovered { context.fill(floor, with: .color(.accentColor.opacity(0.09))) }
        }
        if !storey.low.isEmpty { drawLowParts(context) }
        // Stairs that arrive are drawn under those that go on from there.
        for stair in storey.stairs where !stair.up { draw(stair, context) }
        for hole in holes { draw(hole: hole, context) }
        for stair in storey.stairs where stair.up { draw(stair, context) }
        if furnished {
            for item in drawing.furniture where item.level == level { draw(item, context) }
        }
        // As one shape, or the corners would be darker.
        var walls = Path()
        let here = drawing.walls.filter { $0.level == level }
        here.forEach { walls.addPath(band($0.start, $0.end, $0.thickness)) }
        context.fill(walls, with: ink)
        for wall in here {
            for opening in wall.openings { draw(opening, wall.thickness, context) }
        }
        for window in storey.roofWindows {
            let pane = Path(CGRect(window))
            context.fill(pane, with: .color(.accentColor.opacity(0.14)))
            context.stroke(pane, with: .color(.accentColor), style: StrokeStyle(lineWidth: 0.03, dash: [0.12, 0.07]))
        }
        if names { drawing.rooms(on: level).forEach { name(drawing.rooms[$0], screen, fit) } }
    }

    private func area(_ parts: [[CGPoint]]) -> Path {
        Path { path in parts.forEach { path.addRect(CGRect($0).insetBy(dx: -0.005, dy: -0.005)) } }
    }

    // MARK: Between two levels

    /// Holes that open on the room below. Those over a stair show its steps instead.
    private var holes: [CGRect] {
        let steps = storey.stairs.filter { !$0.up }.flatMap(\.steps).map(closed)
        return storey.holes.map { CGRect($0) }.filter { hole in
            !steps.contains { $0.contains(CGPoint(x: hole.midX, y: hole.midY)) }
        }
    }

    private func closed(_ points: [CGPoint]) -> Path {
        Path { path in
            path.addLines(points)
            path.closeSubpath()
        }
    }

    private func draw(hole: CGRect, _ context: GraphicsContext) {
        let edge = Path(hole)
        context.fill(edge, with: .color(Color(nsColor: .textBackgroundColor).opacity(0.5)))
        let cross = Path { path in
            path.move(to: CGPoint(x: hole.minX, y: hole.minY))
            path.addLine(to: CGPoint(x: hole.maxX, y: hole.maxY))
            path.move(to: CGPoint(x: hole.maxX, y: hole.minY))
            path.addLine(to: CGPoint(x: hole.minX, y: hole.maxY))
        }
        context.stroke(cross, with: .color(.secondary), style: StrokeStyle(lineWidth: 0.012, dash: [0.1, 0.08]))
        context.stroke(edge, with: .color(.secondary), lineWidth: 0.02)
    }

    /// Steps, with an arrow that climbs them. From above, they only show through the hole.
    private func draw(_ stair: Drawing.Stair, _ screen: GraphicsContext) {
        var context = screen
        if !stair.up { context.clip(to: area(storey.holes)) }
        for step in stair.steps {
            let outline = closed(step)
            context.fill(outline, with: .color(Color(nsColor: .textBackgroundColor)))
            context.stroke(outline, with: .color(.secondary.opacity(stair.up ? 1 : 0.6)), lineWidth: 0.014)
        }
        guard stair.line.count > 1, let first = stair.line.first, let last = stair.line.last else { return }
        let before = stair.line[stair.line.count - 2]
        let long = max(hypot(last.x - before.x, last.y - before.y), 1e-6)
        let (dx, dy) = ((last.x - before.x) / long, (last.y - before.y) / long)
        let arrow = Path { path in
            path.addLines(stair.line)
            path.move(to: CGPoint(x: last.x - 0.17 * dx - 0.1 * dy, y: last.y - 0.17 * dy + 0.1 * dx))
            path.addLine(to: last)
            path.addLine(to: CGPoint(x: last.x - 0.17 * dx + 0.1 * dy, y: last.y - 0.17 * dy - 0.1 * dx))
        }
        let ink = GraphicsContext.Shading.color(.primary.opacity(stair.up ? 0.85 : 0.45))
        context.stroke(arrow, with: ink, style: StrokeStyle(lineWidth: 0.025, lineJoin: .round))
        context.fill(Path(ellipseIn: CGRect(x: first.x - 0.05, y: first.y - 0.05, width: 0.1, height: 0.1)), with: ink)
    }

    /// Where the roof comes lower than 1.80 m: that floor does not count in the living area.
    private func drawLowParts(_ context: GraphicsContext) {
        let low = area(storey.low)
        var inside = context
        inside.clip(to: low)
        let box = low.boundingRect
        let lines = Path { path in
            for x in stride(from: box.minX - box.height, to: box.maxX, by: 0.22) {
                path.move(to: CGPoint(x: x, y: box.maxY))
                path.addLine(to: CGPoint(x: x + box.height, y: box.minY))
            }
        }
        inside.stroke(lines, with: .color(.secondary.opacity(0.35)), lineWidth: 0.012)
    }

    private func band(_ a: CGPoint, _ b: CGPoint, _ thick: Double) -> Path {
        let long = max(hypot(b.x - a.x, b.y - a.y), 1e-6)
        let (nx, ny) = (-(b.y - a.y) / long * thick / 2, (b.x - a.x) / long * thick / 2)
        return Path { path in
            path.addLines([CGPoint(x: a.x + nx, y: a.y + ny), CGPoint(x: b.x + nx, y: b.y + ny),
                           CGPoint(x: b.x - nx, y: b.y - ny), CGPoint(x: a.x - nx, y: a.y - ny)])
            path.closeSubpath()
        }
    }

    private func draw(_ opening: Drawing.Opening, _ thick: Double, _ context: GraphicsContext) {
        let (a, b) = (opening.start, opening.end)
        context.fill(band(a, b, thick + 0.02), with: .color(Color(nsColor: .textBackgroundColor)))
        if opening.kind == "glazing" {
            context.stroke(band(a, b, thick), with: .color(.secondary), lineWidth: 0.015)
            context.stroke(Path { $0.move(to: a); $0.addLine(to: b) }, with: .color(.accentColor), lineWidth: 0.045)
        } else if opening.kind != "passage" {
            let width = hypot(b.x - a.x, b.y - a.y)
            let hinge = opening.hinge
            let free = hypot(hinge.x - a.x, hinge.y - a.y) < 0.001 ? b : a
            let tip = CGPoint(x: hinge.x + opening.swing.x * width, y: hinge.y + opening.swing.y * width)
            let angle = { (p: CGPoint) in Angle(radians: atan2(p.y - hinge.y, p.x - hinge.x)) }
            let cross = (free.x - hinge.x) * (tip.y - hinge.y) - (free.y - hinge.y) * (tip.x - hinge.x)
            let arc = Path { $0.addArc(center: hinge, radius: width, startAngle: angle(free), endAngle: angle(tip), clockwise: cross < 0) }
            context.stroke(arc, with: .color(.secondary), lineWidth: 0.012)
            context.stroke(Path { $0.move(to: hinge); $0.addLine(to: tip) }, with: .color(.primary), lineWidth: 0.04)
        }
    }

    private func name(_ room: Drawing.Room, _ screen: GraphicsContext, _ fit: Fit) {
        // The largest rectangle of the room, where its name fits best.
        guard let heart = room.floor.map(CGRect.init).max(by: { $0.width * $0.height < $1.width * $1.height }) else { return }
        let size = (0.26 * fit.scale).within(8, 15)
        let words = room.name.replacing(" / ", with: " /\n").split(separator: "\n").map { Text($0).font(.system(size: size, weight: .semibold)) }
        let lines = (words + [Text(room.area.squareMetres).font(.system(size: size * 0.92)).foregroundStyle(.secondary)])
            .map { screen.resolve($0) }
        let sizes = lines.map { $0.measure(in: CGSize(width: 1000, height: 1000)) }
        let (wide, high) = (sizes.map(\.width).max() ?? 1, sizes.map(\.height).reduce(0, +))
        let shrink = min(1, max(0.62, (heart.width * fit.scale - 4) / wide))
        let at = fit.point(CGPoint(x: heart.midX, y: heart.midY))
        // Names stay readable above the furniture.
        let box = CGRect(x: at.x - wide * shrink / 2, y: at.y - high * shrink / 2, width: wide * shrink, height: high * shrink)
        screen.fill(Path(roundedRect: box.insetBy(dx: -4, dy: -1), cornerRadius: 4), with: .color(Color(nsColor: .textBackgroundColor).opacity(0.72)))
        var small = screen
        small.translateBy(x: at.x, y: at.y)
        small.scaleBy(x: shrink, y: shrink)
        var top = -high / 2
        for (line, size) in zip(lines, sizes) {
            small.draw(line, at: CGPoint(x: 0, y: top), anchor: .top)
            top += size.height
        }
    }

    // MARK: Furniture, around its centre with the front toward +y

    private func draw(_ item: Drawing.Item, _ context: GraphicsContext) {
        let (w, d) = (item.size[0], item.size[1])
        // Things hung above the furniture would hide it.
        guard w > 0, d > 0, !item.model.contains(/wall-(60|120)|hood|mirror|picture|lamp|pendant/) else { return }
        var context = context
        context.translateBy(x: item.center.x, y: item.center.y)
        context.rotate(by: .degrees(-item.yaw))
        for part in Self.symbol(item.model, w, d) {
            context.fill(part.path, with: .color(Color(nsColor: .textBackgroundColor).opacity(part.filled ? 0.9 : 0)))
            context.stroke(part.path, with: .color(.secondary), lineWidth: 0.016)
        }
    }

    private struct Part {
        let path: Path
        var filled = true
    }

    private static func symbol(_ model: String, _ w: Double, _ d: Double) -> [Part] {
        func box(_ x: Double, _ y: Double, _ wide: Double, _ high: Double, _ r: Double = 0) -> Part {
            Part(path: Path(roundedRect: CGRect(x: x, y: y, width: max(wide, 0.01), height: max(high, 0.01)), cornerRadius: r))
        }
        func line(_ points: [Double]...) -> Part {
            Part(path: Path { path in
                for p in points {
                    path.move(to: CGPoint(x: p[0], y: p[1]))
                    path.addLine(to: CGPoint(x: p[2], y: p[3]))
                }
            }, filled: false)
        }
        func round(_ x: Double, _ y: Double, _ r: Double, _ ry: Double? = nil) -> Part {
            Part(path: Path(ellipseIn: CGRect(x: x - r, y: y - (ry ?? r), width: 2 * r, height: 2 * (ry ?? r))))
        }
        let whole = box(-w / 2, -d / 2, w, d, 0.02)
        let crossed = line([-w / 2, -d / 2, w / 2, d / 2], [w / 2, -d / 2, -w / 2, d / 2])
        switch model {
        case _ where model.contains(/(^|-)bed(-|$)/):
            let two = w > 1.3
            let wide = two ? w * 0.4 : w * 0.66
            return [box(-w / 2, -d / 2, w, d, 0.05)] + (two ? [-w / 4, w / 4] : [0]).map { box($0 - wide / 2, -d / 2 + 0.12, wide, 0.36, 0.08) }
                + [line([-w / 2, -d / 2 + 0.66, w / 2, -d / 2 + 0.66])]
        case _ where model.contains("sofa"):
            let seats = max(2, Int(((w - 0.3) / 0.75).rounded()))
            let inner = w - 0.36
            return [box(-w / 2, -d / 2, w, d, 0.08), box(-inner / 2, -d / 2 + 0.24, inner, d - 0.26, 0.05)] + (1..<seats).map {
                let x = -inner / 2 + inner * Double($0) / Double(seats)
                return line([x, -d / 2 + 0.24, x, d / 2 - 0.02])
            }
        case _ where model.contains("armchair"):
            return [box(-w / 2, -d / 2, w, d, 0.12), box(-w / 2 + 0.1, -d / 2 + 0.18, w - 0.2, d - 0.2, 0.08)]
        case _ where model.contains("chair"):
            return [box(-w / 2, -d / 2, w, d, 0.09), line([-w / 2 + 0.05, -d / 2 + 0.1, w / 2 - 0.05, -d / 2 + 0.1])]
        case _ where model.contains("stockholm-coffee") || model.contains("round") || model.contains("tulip") || model.contains("travertine"):
            return [round(0, 0, w / 2, d / 2)]
        case _ where model.hasPrefix("pax") || model.hasPrefix("wardrobe"):
            return [whole, crossed]
        case "black-sink":
            return [box(-w / 2 + 0.03, -d / 2 + 0.05, w - 0.06, d - 0.1, 0.05), round(0, -d / 2 + 0.1, 0.025)]
        case _ where model.contains("hob"):
            return [whole] + [(-1.0, -1.0), (1, -1), (-1, 1), (1, 1)].map { round($0.0 * w / 4.4, $0.1 * d / 4.4, 0.08) }
        case _ where model.contains("fridge"):
            return [whole, line([-w / 2, d / 2 - 0.07, w / 2, d / 2 - 0.07], [0, -d / 2 + 0.1, 0, d / 2 - 0.17],
                                [-0.12, -d / 2 + 0.17, 0.12, d / 2 - 0.24], [0.12, -d / 2 + 0.17, -0.12, d / 2 - 0.24])]
        case _ where model.contains("washer"):
            return [whole, round(0, 0.02, 0.19), round(0, 0.02, 0.03)]
        case _ where model.contains("toilet"):
            return [box(-w / 2, -d / 2, w, 0.14, 0.02), round(0, 0.06, w / 2 - 0.01, d / 2 - 0.08)]
        case _ where model.contains("bathtub"):
            return [whole, box(-w / 2 + 0.07, -d / 2 + 0.07, w - 0.14, d - 0.14, 0.22), round(w / 2 - 0.24, 0, 0.03)]
        case _ where model.contains("shower"):
            return [whole, crossed, round(0, 0, 0.05)]
        case _ where model.contains("washbasin"):
            return [whole, box(-w * 0.34, -d / 2 + 0.1, w * 0.68, d - 0.17, 0.08), round(0, -d / 2 + 0.06, 0.02)]
        case _ where model.contains("billy") || model.contains("bookcase") || model.contains("kallax"):
            return [whole, line([-w / 2, d / 2, w / 2, -d / 2])]
        case _ where model.contains("television"):
            return [box(-w / 2, -0.03, w, 0.06, 0.02)]
        default:
            return [whole]
        }
    }
}

/// Chooses the storey that a plan shows. Homes on one level have none to choose.
struct LevelPicker: View {
    let drawing: Drawing
    @Binding var level: Int

    var body: some View {
        if drawing.levels.count > 1 {
            Picker("Niveau", selection: $level) {
                ForEach(drawing.levels.indices, id: \.self) { Text(drawing.levels[$0].name).tag($0) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .help("Niveau affiché sur le plan")
        }
    }
}

/// Places a sheet at the centre of a view.
struct Fit {
    let scale: Double
    let origin: CGPoint

    init(_ sheet: CGRect, in size: CGSize) {
        scale = max(min(size.width / sheet.width, size.height / sheet.height), 1e-6)
        origin = CGPoint(x: size.width / 2 - sheet.midX * scale, y: size.height / 2 - sheet.midY * scale)
    }
    var transform: CGAffineTransform { CGAffineTransform(a: scale, b: 0, c: 0, d: scale, tx: origin.x, ty: origin.y) }
    func point(_ p: CGPoint) -> CGPoint { p.applying(transform) }
    func back(_ p: CGPoint) -> CGPoint { CGPoint(x: (p.x - origin.x) / scale, y: (p.y - origin.y) / scale) }
}

extension CGRect {
    /// A rectangle given by its lowest and highest corners.
    init(_ corners: [CGPoint]) {
        self.init(x: corners[0].x, y: corners[0].y, width: corners[1].x - corners[0].x, height: corners[1].y - corners[0].y)
    }
}
