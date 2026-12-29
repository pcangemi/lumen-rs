import SwiftUI

/// Furniture that someone moves, turns, replaces, adds or takes away on the plan. The engine
/// checks each gesture in three dimensions and keeps it at once.
@MainActor @Observable
final class Arranger {
    let id: String
    private(set) var state: Arranged?
    private(set) var failure: String?
    private(set) var busy = false
    /// Why the last gesture was refused, for a few seconds.
    private(set) var refused: String?
    var picked: String?
    /// A model to stand where the next click falls.
    var adding: Arranged.Model? { didSet { if adding != nil { picked = nil } } }
    @ObservationIgnored weak var undo: UndoManager?
    @ObservationIgnored private var touched = false

    init(_ id: String) { self.id = id }

    var piece: Arranged.Piece? { state?.items.first { $0.id == picked } }
    func family(_ id: String?) -> Arranged.Family? { state?.families.first { $0.id == id } }

    func open() async {
        do { state = try await Engine.call("arrange.open", ["id": id]) } catch { failure = error.localizedDescription }
    }

    func leave(_ store: Store) {
        undo?.removeAllActions(withTarget: self)
        let touched = touched
        store.attempt { [id] in
            try await Engine.run("arrange.close")
            if touched {
                try await store.load(id)
                try await store.refresh()
            }
        }
    }

    private struct Place: Encodable {
        let model: String
        let center: CGPoint
        let yaw: Double
    }
    private struct Gesture: Encodable {
        let id: String
        let level: Int
        let item: String?
        let now: Place?
    }

    func put(_ piece: Arranged.Piece, model: String? = nil, center: CGPoint? = nil, yaw: Double? = nil) {
        let now = Place(model: model ?? piece.model, center: center ?? piece.center, yaw: yaw ?? piece.yaw)
        send("arrange", Gesture(id: id, level: piece.level, item: piece.id, now: now))
    }

    func remove(_ piece: Arranged.Piece) {
        picked = nil
        send("arrange", Gesture(id: id, level: piece.level, item: piece.id, now: nil))
    }

    func add(_ model: Arranged.Model, level: Int, center: CGPoint, yaw: Double) {
        adding = nil
        let known = Set(state?.items.map(\.id) ?? [])
        send("arrange", Gesture(id: id, level: level, item: nil, now: Place(model: model.id, center: center, yaw: yaw))) { [self] in
            picked = state?.items.first { !known.contains($0.id) }?.id
        }
    }

    func reset() {
        picked = nil
        send("arrange.reset", ["id": id])
    }

    private func send(_ command: String, _ input: some Encodable & Sendable, then: @escaping () -> Void = {}) {
        guard !busy else { return }
        Task {
            guard let answer = await ask(command, input), answer.refused == nil else { return }
            then()
            remember(back: true)
        }
    }

    /// The opposite step has to be recorded at once, for the undo manager to know which way it goes.
    private func remember(back: Bool) {
        undo?.registerUndo(withTarget: self) { arranger in
            arranger.remember(back: !back)
            Task { _ = await arranger.ask(back ? "arrange.undo" : "arrange.redo", ["id": arranger.id]) }
        }
        undo?.setActionName(tr("l’aménagement"))
    }

    private func ask(_ command: String, _ input: some Encodable & Sendable) async -> Arranged? {
        busy = true
        defer { busy = false }
        do {
            let answer: Arranged = try await Engine.call(command, input)
            state = answer
            if let why = answer.refused { say(why) } else { (refused, touched) = (nil, true) }
            return answer
        } catch {
            say(error.localizedDescription)
            return nil
        }
    }

    private func say(_ why: String) {
        refused = why
        Task {
            try? await Task.sleep(for: .seconds(5))
            if refused == why { refused = nil }
        }
    }
}

struct ArrangeView: View {
    let id: String
    @Environment(Store.self) private var store
    @Environment(\.undoManager) private var undo
    @State private var arranger: Arranger
    @State private var level: Int?

    init(id: String) {
        self.id = id
        _arranger = State(initialValue: Arranger(id))
    }

    var body: some View {
        Group {
            if let state = arranger.state, let home = store.homes[id] {
                let shown = level ?? home.drawing.rooms[store.card(id)?.main ?? 0].level
                VStack(spacing: 12) {
                    LevelPicker(drawing: home.drawing, level: Binding { shown } set: { (level, arranger.picked) = ($0, nil) })
                        .frame(maxWidth: 420)
                    ArrangeBoard(arranger: arranger, state: state, drawing: home.drawing, level: shown)
                }
                .padding(20)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .inspector(isPresented: .constant(true)) {
                    ArrangePanel(arranger: arranger, state: state, drawing: home.drawing).inspectorColumnWidth(min: 270, ideal: 310, max: 400)
                }
                .toolbar { tools(state) }
            } else if let failure = arranger.failure {
                FailureView(title: tr("L’aménagement ne s’ouvre pas"), why: failure, id: id)
            } else {
                ProgressView("Lumen sort les meubles…")
            }
        }
        .navigationTitle("Modifier l’aménagement")
        .navigationSubtitle(store.card(id)?.title ?? "")
        .task {
            #if PROBE
            Probe.arranger = arranger
            #endif
            if store.homes[id] == nil { store.attempt { try await store.load(id) } }
            await arranger.open()
        }
        .onChange(of: undo, initial: true) { arranger.undo = undo }
        .onDisappear { arranger.leave(store) }
    }

    @ToolbarContentBuilder
    private func tools(_ state: Arranged) -> some ToolbarContent {
        // Read again after each gesture, since the undo manager does not tell.
        let _ = (state.items.count, arranger.busy)
        ToolbarItemGroup {
            Button { undo?.undo() } label: { Label("Annuler", systemImage: "arrow.uturn.backward") }
                .help("Annuler le dernier geste").disabled(!(undo?.canUndo ?? false) || arranger.busy)
            Button { undo?.redo() } label: { Label("Rétablir", systemImage: "arrow.uturn.forward") }
                .help("Refaire le geste annulé").disabled(!(undo?.canRedo ?? false) || arranger.busy)
            Button { arranger.reset() } label: { Label("Aménagement de Lumen", systemImage: "wand.and.sparkles").labelStyle(.titleAndIcon) }
                .help("Revenir à l’aménagement proposé par Lumen").disabled(!state.changed || arranger.busy)
        }
        ToolbarItem(placement: .primaryAction) {
            Button { store.path.append(.visit(id, arranger.piece?.room ?? store.card(id)?.main ?? 0)) } label: {
                Label("Visiter", systemImage: "figure.walk").labelStyle(.titleAndIcon)
            }
            .help("Voir le résultat en se déplaçant dans le logement").disabled(arranger.busy)
        }
    }
}

/// The plan, with furniture that follows the mouse.
private struct ArrangeBoard: View {
    @Bindable var arranger: Arranger
    let state: Arranged
    let drawing: Drawing
    let level: Int
    /// How far the picked piece is from its place, in metres.
    @State private var drift = CGSize.zero
    @State private var held: String?
    /// Where the piece to add would stand.
    @State private var ghost: (center: CGPoint, yaw: Double)?
    @FocusState private var focused: Bool

    private var here: [Arranged.Piece] { state.items.filter { $0.level == level } }
    private var floor: Floor { Floor(drawing, level) }

    var body: some View {
        let plan = moved
        PlanView(drawing: plan, level: level)
            .overlay {
                GeometryReader { place in
                    let fit = Fit(PlanView.sheet(drawing), in: place.size)
                    Canvas { context, _ in mark(context, fit) }
                        .contentShape(Rectangle())
                        .gesture(drag(fit))
                        .onContinuousHover { phase in
                            guard let model = arranger.adding, case .active(let at) = phase else { return ghost = nil }
                            ghost = floor.settle(fit.back(at), model.size)
                        }
                }
            }
            .focusable().focusEffectDisabled().focused($focused)
            .onAppear { focused = true }
            .onKeyPress(phases: [.down, .repeat], action: press)
            // Under the plan rather than on it, where they would take the clicks.
            .padding(.bottom, 44)
            .overlay(alignment: .bottom) { answer }
            .accessibilityChildren {
                ForEach(here.filter { !$0.raised }) { piece in
                    Button(piece.title) { arranger.picked = piece.id }
                }
            }
    }

    // MARK: What is shown

    /// The plan with the pieces as they stand, or as they follow the mouse.
    private var moved: Drawing {
        var plan = drawing
        let going = group(arranger.piece)
        plan.furniture = state.items.map { piece in
            let by = going.contains(piece.id) ? drift : .zero
            return Drawing.Item(model: piece.model, level: piece.level, center: piece.center + by, size: piece.size, yaw: piece.yaw)
        }
        return plan
    }

    /// A piece, what goes with it and what rests on them.
    private func group(_ piece: Arranged.Piece?) -> Set<String> {
        guard let piece else { return [] }
        var all = Set([piece.id] + piece.with)
        for item in state.items where item.carrier.map(all.contains) ?? false { all.insert(item.id) }
        return all
    }

    private func outline(_ center: CGPoint, _ size: [Double], _ yaw: Double, _ fit: Fit) -> Path {
        let around = CGAffineTransform(translationX: center.x, y: center.y).rotated(by: -yaw * .pi / 180).concatenating(fit.transform)
        return Path(roundedRect: CGRect(x: -size[0] / 2, y: -size[1] / 2, width: size[0], height: size[1]).insetBy(dx: -0.03, dy: -0.03), cornerRadius: 0.05)
            .applying(around)
    }

    private func mark(_ context: GraphicsContext, _ fit: Fit) {
        if let piece = arranger.piece, piece.level == level {
            for item in here where piece.with.contains(item.id) && !item.raised {
                context.stroke(outline(item.center + drift, item.size, item.yaw, fit), with: .color(.accentColor.opacity(0.45)), style: StrokeStyle(lineWidth: 1.5, dash: [4, 3]))
            }
            let path = outline(piece.center + drift, piece.size, piece.yaw, fit)
            let color = floor.holds(piece.center + drift) ? Color.accentColor : .red
            context.fill(path, with: .color(color.opacity(0.16)))
            context.stroke(path, with: .color(color), lineWidth: 2)
        }
        if let model = arranger.adding, let ghost {
            let path = outline(ghost.center, model.size, ghost.yaw, fit)
            context.fill(path, with: .color(.accentColor.opacity(0.25)))
            context.stroke(path, with: .color(.accentColor), lineWidth: 2)
        }
    }

    @ViewBuilder private var answer: some View {
        if arranger.busy {
            ProgressView().controlSize(.small).capsule()
        } else if let why = arranger.refused {
            Label(why, systemImage: "hand.raised").capsule()
        } else if let model = arranger.adding {
            HStack {
                Text("Cliquez sur le plan pour poser : \(model.name)")
                Button("Annuler") { arranger.adding = nil }.buttonStyle(.link)
            }
            .capsule()
        }
    }

    // MARK: Gestures

    private func piece(at point: CGPoint) -> Arranged.Piece? {
        let under = here.filter { !$0.raised && $0.covers(point) }
        // A chair under a table, rather than the table.
        return under.min { $0.size[0] * $0.size[1] < $1.size[0] * $1.size[1] }
    }

    private func drag(_ fit: Fit) -> some Gesture {
        DragGesture(minimumDistance: 0)
            .onChanged { value in
                guard !arranger.busy, arranger.adding == nil else { return }
                if held == nil {
                    focused = true
                    let start = fit.back(value.startLocation)
                    // The piece already chosen keeps the hand, even under another one.
                    let same = arranger.piece.flatMap { $0.level == level && $0.covers(start) ? $0 : nil }
                    let found = same ?? piece(at: start)
                    arranger.picked = found?.id
                    held = found?.id ?? ""
                }
                guard let piece = arranger.piece, held == piece.id,
                      hypot(value.translation.width, value.translation.height) > 3 else { return }
                let to = CGPoint(x: piece.center.x + value.translation.width / fit.scale, y: piece.center.y + value.translation.height / fit.scale)
                let snapped = floor.snap(to, piece.footprint)
                drift = CGSize(width: snapped.x - piece.center.x, height: snapped.y - piece.center.y)
            }
            .onEnded { value in
                defer { (held, drift) = (nil, .zero) }
                if let model = arranger.adding {
                    let place = floor.settle(fit.back(value.location), model.size)
                    ghost = nil
                    return arranger.add(model, level: level, center: place.center, yaw: place.yaw)
                }
                guard let piece = arranger.piece, held == piece.id, drift != .zero else { return }
                arranger.put(piece, center: piece.center + drift)
            }
    }

    private func press(_ key: KeyPress) -> KeyPress.Result {
        if key.key == .escape {
            (arranger.adding, arranger.picked) = (nil, nil)
            return .handled
        }
        guard let piece = arranger.piece else { return .ignored }
        // The key above Return sends one or the other of these characters.
        if ["\u{8}", "\u{7f}"].contains(key.characters) || key.key == .deleteForward {
            arranger.remove(piece)
            return .handled
        }
        let step = key.modifiers.contains(.shift) ? 0.2 : 0.05
        switch key.key {
        case .leftArrow: arranger.put(piece, center: piece.center + CGSize(width: -step, height: 0))
        case .rightArrow: arranger.put(piece, center: piece.center + CGSize(width: step, height: 0))
        case .upArrow: arranger.put(piece, center: piece.center + CGSize(width: 0, height: -step))
        case .downArrow: arranger.put(piece, center: piece.center + CGSize(width: 0, height: step))
        case "r": arranger.put(piece, yaw: piece.yaw + 90)
        default: return .ignored
        }
        return .handled
    }
}

/// The floor of a storey, to stand furniture along its walls.
private struct Floor {
    private struct Side {
        let upright: Bool
        let at: Double
        let from: Double
        let to: Double
        /// Towards the room.
        let inward: Double
    }
    private let parts: [CGRect]
    private let sides: [Side]

    init(_ drawing: Drawing, _ level: Int) {
        let rooms = drawing.rooms(on: level).map { drawing.rooms[$0].floor.map { CGRect($0) } }
        parts = rooms.flatMap { $0 }
        // The edge between two parts of one room is no wall.
        sides = rooms.flatMap { room in
            room.flatMap { r in
                [Side(upright: true, at: r.minX, from: r.minY, to: r.maxY, inward: 1), Side(upright: true, at: r.maxX, from: r.minY, to: r.maxY, inward: -1),
                 Side(upright: false, at: r.minY, from: r.minX, to: r.maxX, inward: 1), Side(upright: false, at: r.maxY, from: r.minX, to: r.maxX, inward: -1)]
            }.filter { side in
                let (out, middle) = (side.at - side.inward * 0.02, (side.from + side.to) / 2)
                return !room.contains { $0.contains(side.upright ? CGPoint(x: out, y: middle) : CGPoint(x: middle, y: out)) }
            }
        }
    }

    func holds(_ point: CGPoint) -> Bool { parts.contains { $0.contains(point) } }

    /// A place against the nearest walls, when there are some within a hand of it.
    func snap(_ center: CGPoint, _ size: CGSize) -> CGPoint {
        func pull(_ upright: Bool, _ value: Double, _ across: Double, _ half: Double) -> Double {
            let near = sides.filter { $0.upright == upright && $0.from < across && across < $0.to }
                .map { $0.at + $0.inward * (half + 0.005) }
                .min { abs($0 - value) < abs($1 - value) }
            return near.flatMap { abs($0 - value) < 0.12 ? $0 : nil } ?? value
        }
        return CGPoint(x: pull(true, center.x, center.y, size.width / 2), y: pull(false, center.y, center.x, size.height / 2))
    }

    /// Where a new piece goes for a click: its back to the wall when there is one close by.
    func settle(_ point: CGPoint, _ size: [Double]) -> (center: CGPoint, yaw: Double) {
        let near = sides.compactMap { side -> (Side, Double)? in
            let (value, across) = side.upright ? (point.x, point.y) : (point.y, point.x)
            let far = (value - side.at) * side.inward
            return side.from < across && across < side.to && far >= 0 && far < size[1] / 2 + 0.6 ? (side, far) : nil
        }.min { $0.1 < $1.1 }?.0
        guard let side = near else { return (point, 0) }
        let yaw: Double = side.upright ? (side.inward > 0 ? 90 : 270) : (side.inward > 0 ? 0 : 180)
        let at = side.at + side.inward * (size[1] / 2 + 0.005)
        let center = side.upright ? CGPoint(x: at, y: point.y) : CGPoint(x: point.x, y: at)
        return (snap(center, side.upright ? CGSize(width: size[1], height: size[0]) : CGSize(width: size[0], height: size[1])), yaw)
    }
}

/// What can be done with the chosen piece; otherwise, what can be added.
private struct ArrangePanel: View {
    @Bindable var arranger: Arranger
    let state: Arranged
    let drawing: Drawing

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                if let piece = arranger.piece { chosen(piece) } else { shelves }
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .disabled(arranger.busy)
    }

    @ViewBuilder private func chosen(_ piece: Arranged.Piece) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(piece.title).font(.title3.weight(.semibold))
            Text(([piece.room.map { drawing.rooms[$0].name }, "\(Int((piece.size[0] * 100).rounded())) × \(Int((piece.size[1] * 100).rounded())) cm"] as [String?])
                .compactMap { $0 }.joined(separator: ", ")).foregroundStyle(.secondary)
        }
        HStack {
            Button { arranger.put(piece, yaw: piece.yaw + 90) } label: { Label("Tourner", systemImage: "rotate.left") }.help("Tourner d’un quart de tour (R)")
            Button(role: .destructive) { arranger.remove(piece) } label: { Label("Retirer", systemImage: "trash") }.help("Retirer ce meuble (⌫)")
        }
        if let family = arranger.family(piece.family), family.models.count > 1 {
            shelf(tr("Remplacer par"), family.models, chosen: piece.model) { model in
                if model.id != piece.model { arranger.put(piece, model: model.id) }
            }
        }
        // The chairs of a table, the mirror over a washbasin.
        ForEach(companions(piece)) { other in
            if let family = arranger.family(other.family), family.id != piece.family, family.models.count > 1 {
                shelf(family.name, family.models, chosen: other.model) { model in
                    if model.id != other.model { arranger.put(other, model: model.id) }
                }
            }
        }
        Text("Glissez le meuble sur le plan, ou déplacez-le avec les flèches.").font(.callout).foregroundStyle(.secondary)
    }

    /// One piece of each family that goes with this one.
    private func companions(_ piece: Arranged.Piece) -> [Arranged.Piece] {
        var seen = Set<String>()
        return state.items.filter { piece.with.contains($0.id) && ($0.family.map { seen.insert($0).inserted } ?? false) }
    }

    @ViewBuilder private var shelves: some View {
        Text("Cliquez sur un meuble du plan pour le déplacer, le tourner, le remplacer ou le retirer. Pour en ajouter un, choisissez-le ici.")
            .font(.callout).foregroundStyle(.secondary)
        // A mirror hangs over a washbasin, and is chosen with it.
        ForEach(state.families.filter { $0.id != "mirror" }) { family in
            shelf(family.name, family.models, chosen: arranger.adding?.id) { arranger.adding = $0 }
        }
    }

    private func shelf(_ title: String, _ models: [Arranged.Model], chosen: String?, choose: @escaping (Arranged.Model) -> Void) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.headline)
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 112, maximum: 170), spacing: 10, alignment: .top)], alignment: .leading, spacing: 12) {
                ForEach(models) { model in
                    Button { choose(model) } label: {
                        VStack(alignment: .leading, spacing: 4) {
                            Rectangle().fill(.quaternary.opacity(0.6)).aspectRatio(1.5, contentMode: .fit)
                                .overlay { if let picture = model.picture { Picture(url: URL(filePath: picture), version: 0, side: 360) } }
                                .clipShape(.rect(cornerRadius: 8))
                                .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(Color.accentColor, lineWidth: model.id == chosen ? 3 : 0) }
                            Text(model.name).font(.callout).lineLimit(2, reservesSpace: false).multilineTextAlignment(.leading)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(model.id == chosen ? .isSelected : [])
                }
            }
        }
    }
}

private extension View {
    func capsule() -> some View {
        padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: .capsule).padding(12)
    }
}

private func + (point: CGPoint, by: CGSize) -> CGPoint { CGPoint(x: point.x + by.width, y: point.y + by.height) }
