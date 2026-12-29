import SwiftUI

/// Where a plan is dropped.
struct ReceptionView: View {
    @Environment(Store.self) private var store
    @State private var over = false

    var body: some View {
        VStack(spacing: 16) {
            if let name = store.reading {
                ProgressView().controlSize(.large)
                Text("Lecture de \(name)").font(.title2.weight(.semibold))
                Text("Lumen cherche les murs, les ouvertures et le nom des pièces.").foregroundStyle(.secondary)
            } else {
                Image(systemName: "doc.viewfinder").font(.system(size: 52, weight: .light)).foregroundStyle(.tint)
                Text("Déposez un plan ici").font(.title.weight(.semibold))
                Text("PDF, image ou photo d’un plan vu de dessus. Lumen repère les murs, les portes, les fenêtres et le nom des pièces ; vous corrigez ce qui lui a échappé, puis il meuble le logement et le photographie. Le fichier reste sur ce Mac.")
                    .multilineTextAlignment(.center).foregroundStyle(.secondary).frame(maxWidth: 460)
                Button("Choisir un fichier…") { store.chooseFile() }.buttonStyle(.borderedProminent).controlSize(.large)
            }
        }
        .padding(40)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background { RoundedRectangle(cornerRadius: 16).strokeBorder(over ? AnyShapeStyle(.tint) : AnyShapeStyle(.quaternary), style: StrokeStyle(lineWidth: 2, dash: [8, 6])) }
        .padding(24)
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first(where: \.isFileURL) else { return false }
            store.read(url)
            return true
        } isTargeted: { over = $0 }
        .navigationTitle("Importer un plan")
    }
}

struct BenchLoader: View {
    let id: String
    @Environment(Store.self) private var store
    @State private var bench: Bench?
    @State private var failure: String?

    var body: some View {
        Group {
            if let bench { BenchView(bench: bench) }
            else if let failure { ContentUnavailableView("Ce plan ne s’ouvre pas", systemImage: "exclamationmark.triangle", description: Text(failure)) }
            else { ProgressView() }
        }
        .task {
            do { bench = Bench(try await Engine.call("import", ["id": id]), store: store) }
            catch { failure = error.localizedDescription }
        }
        .onDisappear { bench?.leave() }
    }
}

/// The page with its tools, and what remains to correct.
struct BenchView: View {
    @Bindable var bench: Bench
    @State private var length: Double?
    @State private var discards = false
    @State private var removes = false
    @State private var turning: (() -> Void)?

    var body: some View {
        VStack(spacing: 0) {
            LevelBar(bench: bench)
            Divider()
            board
        }
        .background(Color(nsColor: .underPageBackgroundColor))
        .inspector(isPresented: .constant(true)) {
            BenchPanel(bench: bench, discards: $discards, removes: $removes, reread: reread)
                .inspectorColumnWidth(min: 290, ideal: 330, max: 420)
        }
        .toolbar {
            ToolbarItem(placement: .principal) {
                Picker("Outil", selection: $bench.tool) {
                    ForEach(Tool.allCases) { tool in
                        Label(tool.name, systemImage: tool.symbol).tag(tool).help("\(tool.name) (\(String(tool.key).uppercased()))")
                    }
                }
                .pickerStyle(.segmented).labelStyle(.iconOnly)
            }
            ToolbarItem {
                Button { reread { bench.read(page: bench.level.page, turn: bench.level.turn + 90) } } label: { Label("Pivoter", systemImage: "rotate.right") }
                    .help("Tourner la page d’un quart de tour")
            }
        }
        .navigationTitle("Vérifier le plan")
        .navigationSubtitle(bench.level.file)
        .disabled(bench.busy != nil)
        .alert("Quelle est cette longueur ?", isPresented: $bench.asksLength) {
            TextField("Distance réelle en mètres", value: $length, format: .number.locale(Language.current.locale))
            Button("Régler l’échelle") {
                if let length, length > 0.05, let line = bench.draft { bench.rescale(line.length / length, from: "Distance que vous avez indiquée") }
                length = nil
                bench.tool = .pick
            }
            Button("Annuler", role: .cancel) { bench.draft = nil }
        } message: { Text("Distance réelle du trait que vous venez de tracer, en mètres.") }
        .confirmationDialog("Relire le plan ?", isPresented: Binding { turning != nil } set: { if !$0 { turning = nil } }) {
            Button("Relire") { turning?(); turning = nil }
        } message: { Text("Les corrections déjà faites sur ce niveau seront perdues.") }
        .confirmationDialog("Supprimer ce plan ?", isPresented: $discards) {
            Button("Supprimer", role: .destructive) { bench.store.remove(bench.plan.id) }
        } message: { Text("Le dessin, le logement meublé et ses photos seront effacés de ce Mac.") }
        .confirmationDialog("Retirer « \(bench.level.name.said) » ?", isPresented: $removes) {
            Button("Retirer", role: .destructive) { bench.removeLevel() }
        } message: { Text("Le dessin de ce niveau et ses corrections seront effacés. Les autres niveaux restent.") }
    }

    private var board: some View {
        BoardView(bench)
            .overlay(alignment: .top) {
                Text(bench.tool.hint).font(.callout)
                    .padding(.horizontal, 12).padding(.vertical, 6)
                    .background(.regularMaterial, in: .capsule)
                    .padding(10)
                    .allowsHitTesting(false)
            }
            .overlay(alignment: .bottomLeading) {
                ControlGroup {
                    Button { bench.board?.zoom(1.35) } label: { Label("Réduire", systemImage: "minus.magnifyingglass") }
                    Button { bench.board?.frameAll() } label: { Label("Tout voir", systemImage: "arrow.up.left.and.down.right.magnifyingglass") }
                    Button { bench.board?.zoom(1 / 1.35) } label: { Label("Agrandir", systemImage: "plus.magnifyingglass") }
                }
                .labelStyle(.iconOnly).fixedSize().padding(12)
            }
            .overlay {
                if let busy = bench.busy {
                    ProgressView(busy).padding(24).background(.regularMaterial, in: .rect(cornerRadius: 14))
                }
            }
    }

    /// Reading again forgets the corrections, so ask first when there are some.
    private func reread(_ action: @escaping () -> Void) {
        if bench.undo?.canUndo ?? false { turning = action } else { action() }
    }
}

/// The levels of the home, and the ways to add one.
private struct LevelBar: View {
    @Bindable var bench: Bench

    var body: some View {
        HStack(spacing: 12) {
            if bench.levels.count > 1 {
                Picker("Niveau", selection: $bench.shown) {
                    ForEach(Array(bench.levels.enumerated()), id: \.element.key) { place, level in Text(level.name.said).tag(place) }
                }
                .pickerStyle(.segmented).labelsHidden().fixedSize()
                if bench.shown > 0 {
                    Toggle("Niveau du dessous", isOn: $bench.showsBelow).toggleStyle(.checkbox)
                        .help("Montrer en violet les murs et l’escalier du niveau du dessous")
                }
            } else {
                Text("Un étage, des combles, une mezzanine ?").foregroundStyle(.secondary)
            }
            Spacer()
            Menu {
                Button("À partir des murs de « \(bench.level.name.said) »") { bench.addLevelAbove() }
                Button("Depuis un autre fichier…") { choose() }
                if bench.level.pages > 1 {
                    Menu("Depuis une page de ce document") {
                        ForEach(1...bench.level.pages, id: \.self) { page in Button("Page \(page)") { bench.addLevel(page: page) } }
                    }
                }
                Button("Un autre dessin de cette page") { bench.addLevel(page: bench.level.page) }
            } label: { Label("Ajouter un niveau", systemImage: "square.3.layers.3d") }
                .fixedSize()
        }
        .padding(.horizontal, 14).padding(.vertical, 8)
        .background(.bar)
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = Paper.types
        panel.message = tr("Choisissez le PDF, l’image ou la photo qui montre ce niveau.")
        panel.prompt = tr("Ajouter")
        if panel.runModal() == .OK, let url = panel.url { bench.addLevel(page: nil, of: url) }
    }
}

private struct BenchPanel: View {
    @Bindable var bench: Bench
    @Binding var discards: Bool
    @Binding var removes: Bool
    let reread: (@escaping () -> Void) -> Void

    var body: some View {
        Form {
            picked
            SwiftUI.Section(bench.check.problems.isEmpty ? "Tout est fermé et nommé" : bench.blocking > 0 ? "À corriger" : "À vérifier") {
                ForEach(Array(bench.check.problems.enumerated()), id: \.offset) { _, problem in line(problem) }
            }
            level
            roof
            scale
            rooms
            SwiftUI.Section("Logement") {
                TextField("Nom", text: $bench.title, prompt: Text(bench.check.area > 0 ? "\(bench.check.kind) \(Int(bench.check.area.rounded())) m²".said(levels: bench.levels.count) : tr("T3 centre-ville")))
                Picker("Type", selection: $bench.house) {
                    Text("Appartement").tag(false)
                    Text("Maison").tag(true)
                }
                Button("Supprimer ce plan…", role: .destructive) { discards = true }
            }
        }
        .formStyle(.grouped)
        .safeAreaInset(edge: .bottom) {
            VStack(spacing: 6) {
                Button { bench.furnish() } label: { Text("Meubler ce logement").frame(maxWidth: .infinity) }
                    .buttonStyle(.borderedProminent).controlSize(.large).disabled(!bench.check.ready)
                if bench.blocking > 0 {
                    Text(bench.blocking == 1 ? "Reste une correction à faire." : "Restent \(bench.blocking) corrections à faire.")
                        .font(.callout).foregroundStyle(.secondary)
                }
            }
            .padding(14)
            .background(.bar)
        }
    }

    private func line(_ problem: Check.Problem) -> some View {
        Button {
            if bench.levels.indices.contains(problem.level) { bench.shown = problem.level }
            guard let at = problem.at else { return }
            let r = 2.2 * bench.scale
            bench.board?.show(CGRect(x: at.x - r, y: at.y - r, width: 2 * r, height: 2 * r), margin: 0)
        } label: {
            Label {
                VStack(alignment: .leading, spacing: 2) {
                    Text(problem.text.typeset).multilineTextAlignment(.leading)
                    if bench.levels.count > 1, bench.levels.indices.contains(problem.level) {
                        Text(bench.levels[problem.level].name.said).font(.caption).foregroundStyle(.secondary)
                    }
                }
            } icon: {
                Image(systemName: problem.blocking ? "exclamationmark.circle.fill" : "questionmark.circle").foregroundStyle(problem.blocking ? .red : .orange)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(problem.at == nil ? "" : tr("Montrer l’endroit"))
    }

    // MARK: What is selected

    @ViewBuilder private var picked: some View {
        switch bench.picked {
        case .room(let r) where bench.sketch.rooms.indices.contains(r):
            let room = bench.sketch.rooms[r]
            SwiftUI.Section(room.name.said.typeset) {
                Amount(title: tr("Surface écrite sur le plan"), unit: "m²", value: room.area ?? 0, digits: 2) { value in bench.edit { $0.rooms[r].area = value } }
                HStack {
                    Button("Renommer") { bench.board?.choose(room.at, r) }
                    erase
                }
            }
        case .opening(let w, let o) where bench.sketch.walls.indices.contains(w) && bench.sketch.walls[w].openings.indices.contains(o):
            let (wall, opening) = (bench.sketch.walls[w], bench.sketch.walls[w].openings[o])
            SwiftUI.Section(opening.kind.name) {
                Picker("Type", selection: Binding { opening.kind } set: { kind in bench.edit { $0.walls[w].openings[o].kind = kind } }) {
                    ForEach(Kind.allCases) { Text($0.name).tag($0) }
                }
                Amount(title: tr("Largeur"), unit: "cm", value: (opening.to - opening.from) / bench.scale * 100, digits: 0) { value in
                    let (half, middle) = (value.within(30, 600) * bench.scale / 200, (opening.from + opening.to) / 2)
                    bench.edit { sketch in
                        sketch.walls[w].openings[o].from = max(0, middle - half)
                        sketch.walls[w].openings[o].to = min(wall.span, middle + half)
                    }
                }
                if opening.kind.turns {
                    Button("Ouvrir de l’autre côté") { bench.edit { $0.walls[w].openings[o].positive.toggle() } }
                    Button("Inverser les gonds") { bench.edit { $0.walls[w].openings[o].hingeEnd.toggle() } }
                }
                erase
            }
        case .wall(let w) where bench.sketch.walls.indices.contains(w):
            let wall = bench.sketch.walls[w]
            SwiftUI.Section("Mur de \((wall.span / bench.scale).digits(2)) m") {
                Amount(title: tr("Épaisseur"), unit: "cm", value: wall.thickness / bench.scale * 100, digits: 0) { value in
                    bench.edit { $0.walls[w].thickness = value.within(4, 60) * bench.scale / 100 }
                }
                erase
            }
        case .stair(let s) where bench.sketch.stairs.indices.contains(s):
            let stair = bench.sketch.stairs[s]
            SwiftUI.Section("Escalier") {
                Picker("Forme", selection: Binding { stair.shape } set: { shape in bench.edit { $0.stairs[s].shape = shape } }) {
                    ForEach(Sketch.Stair.Shape.allCases) { Text($0.name).tag($0) }
                }
                Button("Tourner d’un quart de tour") { bench.edit { $0.stairs[s].climb = (stair.climb + 1) % 4 } }
                if stair.shape != .straight {
                    Button("Tourner de l’autre côté") { bench.edit { $0.stairs[s].left.toggle() } }
                    Amount(title: tr("Largeur des marches"), unit: "cm", value: (stair.width ?? 0.9) * 100, digits: 0) { value in
                        bench.edit { $0.stairs[s].width = value.within(50, 200) / 100 }
                    }
                }
                Text("La flèche monte vers l’étage.").foregroundStyle(.secondary)
                erase
            }
        case .skylight(let s) where bench.sketch.skylights.indices.contains(s):
            let window = bench.sketch.skylights[s]
            SwiftUI.Section("Fenêtre de toit") {
                Amount(title: tr("Largeur"), unit: "cm", value: window.width * 100, digits: 0) { value in bench.edit { $0.skylights[s].width = value.within(30, 250) / 100 } }
                Amount(title: tr("Hauteur"), unit: "cm", value: window.length * 100, digits: 0) { value in bench.edit { $0.skylights[s].length = value.within(30, 250) / 100 } }
                erase
            }
        default: EmptyView()
        }
    }

    // MARK: Level and roof

    private var level: some View {
        SwiftUI.Section(bench.levels.count > 1 ? "Niveau « \(bench.level.name.said) »" : "Niveau") {
            if bench.levels.count > 1 {
                NameField(name: bench.level.name.said) { name in bench.editLevel { $0.name = name } }
            }
            Amount(title: tr("Hauteur sous plafond"), unit: "m", value: bench.level.ceiling, digits: 2) { value in bench.editLevel { $0.ceiling = value.within(2, 6) } }
            if bench.level.pages > 1 {
                Picker("Page du document", selection: Binding { bench.level.page } set: { page in reread { bench.read(page: page, turn: 0) } }) {
                    ForEach(1...bench.level.pages, id: \.self) { Text("\($0) sur \(bench.level.pages)").tag($0) }
                }
            }
            if bench.levels.count > 1 {
                if bench.shown > 0 {
                    LabeledContent("Caler sur le dessous") {
                        ControlGroup {
                            Button { bench.nudge(-0.05, 0) } label: { Label("Vers la gauche", systemImage: "arrow.left") }
                            Button { bench.nudge(0, -0.05) } label: { Label("Vers le haut", systemImage: "arrow.up") }
                            Button { bench.nudge(0, 0.05) } label: { Label("Vers le bas", systemImage: "arrow.down") }
                            Button { bench.nudge(0.05, 0) } label: { Label("Vers la droite", systemImage: "arrow.right") }
                        }
                        .labelStyle(.iconOnly).fixedSize()
                    }
                    .help("Lumen superpose les murs des deux niveaux. Corrigez ici de 5 cm en 5 cm si le calage n’est pas juste.")
                    if bench.level.shift != .zero { Button("Revenir au calage automatique") { bench.editLevel { $0.shift = .zero } } }
                }
                HStack {
                    Button("Monter") { bench.moveLevel(by: 1) }.disabled(bench.shown == bench.levels.count - 1)
                    Button("Descendre") { bench.moveLevel(by: -1) }.disabled(bench.shown == 0)
                }
                .help("Changer l’ordre des niveaux")
                Button("Retirer ce niveau…", role: .destructive) { removes = true }
            }
        }
    }

    private var roof: some View {
        SwiftUI.Section("Toit") {
            Toggle("Ce niveau est sous les toits", isOn: Binding { bench.sketch.roof != nil } set: { on in
                let usual = bench.usualRoof
                bench.edit { sketch in
                    sketch.roof = on ? usual : nil
                    if !on { sketch.skylights = [] }
                }
            })
            .disabled(bench.sketch.walls.isEmpty)
            if let roof = bench.sketch.roof {
                LabeledContent("Pentes") {
                    HStack(spacing: 10) {
                        ForEach(Array([tr("Haut"), tr("Droite"), tr("Bas"), tr("Gauche")].enumerated()), id: \.offset) { side, name in
                            Toggle(name, isOn: Binding { roof.sides[side] } set: { on in bench.edit { $0.roof?.sides[side] = on } }).toggleStyle(.checkbox)
                        }
                    }
                    .font(.callout)
                }
                Amount(title: tr("Hauteur au pied de la pente"), unit: "m", value: roof.foot, digits: 2) { value in bench.edit { $0.roof?.foot = value.within(0, 3) } }
                Amount(title: tr("Inclinaison"), unit: "°", value: roof.pitch, digits: 0) { value in bench.edit { $0.roof?.pitch = value.within(10, 75) } }
                Text("La zone teintée est à moins de 1,80 m de haut : elle ne compte pas dans la surface habitable.").foregroundStyle(.secondary)
            }
        }
    }

    private var erase: some View { Button("Supprimer", role: .destructive) { bench.erase() } }

    // MARK: Scale and rooms

    private var scale: some View {
        SwiftUI.Section("Échelle") {
            Text(bench.sketch.scaleFrom.isEmpty ? tr("Non vérifiée") : bench.sketch.scaleFrom.said.typeset)
            if let better = bench.marks?.betterScale {
                let gap = abs(better / bench.scale - 1) * 100
                Text(better > bench.scale ? "Les surfaces écrites donnent une échelle \(gap.digits(1)) % plus grande." : "Les surfaces écrites donnent une échelle \(gap.digits(1)) % plus petite.").foregroundStyle(.orange)
                Button("Corriger l’échelle") { bench.rescale(better, from: "Déduite des surfaces écrites sur le plan") }
            }
            Button("Indiquer une distance connue") { bench.tool = .scale }
        }
    }

    @ViewBuilder private var rooms: some View {
        let rooms = bench.check.rooms.filter { !$0.name.isEmpty && !$0.outdoors }
        if !rooms.isEmpty {
            SwiftUI.Section {
                Grid(alignment: .trailing, horizontalSpacing: 14, verticalSpacing: 7) {
                    GridRow {
                        Text("Pièce").gridColumnAlignment(.leading)
                        Text("Mesuré")
                        Text("Écrit")
                    }.font(.callout).foregroundStyle(.secondary)
                    ForEach(Array(rooms.enumerated()), id: \.offset) { r, room in
                        if bench.levels.count > 1, r == 0 || rooms[r - 1].level != room.level, bench.levels.indices.contains(room.level) {
                            Text(bench.levels[room.level].name.said).font(.callout.weight(.semibold)).padding(.top, r == 0 ? 0 : 4)
                                .gridCellColumns(3).frame(maxWidth: .infinity, alignment: .leading)
                        }
                        GridRow {
                            Text(room.name.said.typeset).frame(maxWidth: .infinity, alignment: .leading)
                            Text(room.area.digits(2))
                            Text(room.written?.digits(2) ?? "")
                        }
                        .foregroundStyle(room.isOff ? AnyShapeStyle(.orange) : AnyShapeStyle(.primary))
                    }
                }
                .monospacedDigit()
            } header: { Text("Pièces, \(bench.check.area.squareMetres)") }
        }
    }
}

/// The name of a level, taken into account when the person validates it.
private struct NameField: View {
    let name: String
    let change: (String) -> Void
    @State private var typed = ""
    @FocusState private var focused: Bool

    var body: some View {
        TextField("Nom", text: $typed).focused($focused).onSubmit(send)
            .onChange(of: focused) { if !focused { send() } }
            .onChange(of: name, initial: true) { typed = name }
    }
    private func send() {
        let clean = typed.trimmingCharacters(in: .whitespaces)
        if clean.isEmpty { typed = name } else if clean != name { change(clean) }
    }
}

/// A number with its unit, taken into account when the person validates it.
private struct Amount: View {
    let title: String
    let unit: String
    let value: Double
    let digits: Int
    let change: (Double) -> Void
    @State private var typed: Double?
    @FocusState private var focused: Bool

    var body: some View {
        LabeledContent(title) {
            HStack(spacing: 5) {
                TextField(title, value: $typed, format: .number.precision(.fractionLength(0...digits)).grouping(.never).locale(Language.current.locale))
                    .labelsHidden().multilineTextAlignment(.trailing).frame(width: 70).focused($focused).onSubmit(send)
                Text(unit).foregroundStyle(.secondary)
            }
        }
        .onChange(of: focused) { if !focused { send() } }
        .onChange(of: value, initial: true) { typed = value > 0 ? value : nil }
    }
    private func send() {
        let step = pow(10, -Double(digits)) / 2
        if let typed, typed > 0 { if abs(typed - value) >= step { change(typed) } } else { typed = value > 0 ? value : nil }
    }
}
