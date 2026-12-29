import QuickLook
import SwiftUI

/// What the menus act on: the home on screen.
@MainActor
struct HomePage {
    let store: Store
    let card: Card
    let home: Home
    let room: Int
    /// Name of the chosen photograph when it was taken during a visit.
    var view: String?

    var photos: [Photo] { home.photos }
    var views: [Photo] { photos.filter { $0.view != nil } }
    /// Views chosen during a visit and not photographed yet.
    var waiting: [Job] { store.work.jobs.filter { $0.home == card.id && $0.view != nil } }
    var photo: Photo? { photos.first { $0.view == view && (view != nil || $0.room == room) } }
    var job: Job? { view.map { view in waiting.first { $0.view == view } } ?? store.job(card.id, room) }
    var title: String { view == nil ? home.drawing.rooms[room].name : tr("Vue de la visite") }
    var canShoot: Bool { !(job?.isOpen ?? false) }
    /// Rooms without a photograph of the chosen quality.
    var missing: [Int] {
        home.drawing.shown.filter { room in
            photos.first { $0.view == nil && $0.room == room }?.quality != store.quality && !(store.job(card.id, room)?.isOpen ?? false)
        }
    }
    func shoot() { store.order(card.id, [room]) }
    func visit() { store.path.append(.visit(card.id, room)) }
    func shootAll() { store.order(card.id, missing) }

    private func fileName(_ photo: Photo) -> String {
        let kind = photo.view == nil ? "" : ", " + tr("visite")
        return "\(card.title) - \(home.drawing.rooms[photo.room].name)\(kind).jpg".replacing("/", with: "-")
    }

    func export() {
        guard let photo else { return }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = fileName(photo)
        panel.allowedContentTypes = [.jpeg]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        store.attempt {
            // The panel has already asked before replacing a file.
            try Data(contentsOf: photo.url).write(to: url, options: .atomic)
        }
    }

    func exportAll() {
        let panel = NSOpenPanel()
        (panel.canChooseFiles, panel.canChooseDirectories, panel.canCreateDirectories) = (false, true, true)
        panel.prompt = tr("Exporter ici")
        panel.message = tr("Choisissez le dossier qui recevra les \(photos.count) photos.")
        guard panel.runModal() == .OK, let folder = panel.url else { return }
        store.attempt { NSWorkspace.shared.activateFileViewerSelecting(try copy(to: folder)) }
    }

    /// Never replaces a file: a number is added to the name when it is taken.
    func copy(to folder: URL) throws -> [URL] {
        try photos.map { photo in
            let name = fileName(photo).dropLast(4)
            let free = (1...).lazy.map { folder.appending(path: $0 == 1 ? "\(name).jpg" : "\(name) \($0).jpg") }
                .first { !FileManager.default.fileExists(atPath: $0.path) }!
            try FileManager.default.copyItem(at: photo.url, to: free)
            return free
        }
    }
}

extension FocusedValues {
    @Entry var homePage: HomePage?
}

/// A home: its plan on one side, the photographs of its rooms on the other.
struct HomeView: View {
    let id: String
    @Environment(Store.self) private var store
    @State private var room: Int?
    @State private var view: String?
    /// The storey chosen on the plan; otherwise that of the room.
    @State private var level: Int?
    @State private var why = false
    @State private var moods = false
    @State private var enlarged: URL?
    @State private var failure: String?

    var body: some View {
        Group {
            if let card = store.card(id), let home = store.homes[id] {
                let page = HomePage(store: store, card: card, home: home, room: min(room ?? card.main, home.drawing.rooms.count - 1), view: view)
                content(page)
                    .toolbar { tools(page) }
                    .navigationTitle(card.title)
                    .navigationSubtitle(card.facts + ", " + height(home.drawing.levels[shown(page)]))
                    .focusedSceneValue(\.homePage, page)
                    .quickLookPreview($enlarged, in: page.photos.map(\.url))
                    .inspector(isPresented: $why) {
                        MeasuresView(drawing: home.drawing, room: page.room).inspectorColumnWidth(min: 260, ideal: 320, max: 420)
                    }
            } else if let failure {
                FailureView(title: tr("Ce logement ne s’affiche pas"), why: failure, id: id)
            } else {
                ProgressView("Lumen place les meubles…")
            }
        }
        .task {
            do { try await store.load(id) } catch { failure = error.localizedDescription }
        }
        .onAppear {
            // Show the room being photographed, when there is one.
            if room == nil { room = store.openJobs.first { $0.home == id && $0.step != .waiting }?.room }
        }
    }

    #if PROBE
    static var testLevel: Int?
    #endif

    private func shown(_ page: HomePage) -> Int {
        #if PROBE
        if let level = Self.testLevel { return min(level, page.home.drawing.levels.count - 1) }
        #endif
        return level ?? page.home.drawing.rooms[page.room].level
    }

    private func height(_ level: Drawing.Level) -> String {
        level.low.isEmpty ? tr("\(level.ceilingHeight.digits(2)) m sous plafond") : tr("jusqu’à \(level.ceilingHeight.digits(2)) m sous plafond")
    }

    private func content(_ page: HomePage) -> some View {
        GeometryReader { place in
            let side = place.size.width > 820
            let layout = side ? AnyLayout(HStackLayout(alignment: .top, spacing: 20)) : AnyLayout(VStackLayout(spacing: 16))
            layout {
                VStack(spacing: 12) {
                    LevelPicker(drawing: page.home.drawing, level: Binding { shown(page) } set: { level = $0 })
                    PlanView(drawing: page.home.drawing, level: shown(page), names: true, picked: page.room) { (room, view) = ($0, nil) }
                }
                    .padding(14)
                    .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: 12))
                    .frame(maxWidth: side ? place.size.width * 0.4 : .infinity, maxHeight: .infinity, alignment: .top)
                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        ShotView(page: page) { enlarged = page.photo?.url }
                        RoomsView(page: page) { (room, view, level) = ($0, $1, nil) }
                        Text("Images d’illustration non contractuelles : le mobilier et la vue extérieure sont proposés par Lumen.")
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                }
                .scrollIndicators(.never)
                .frame(maxWidth: .infinity)
            }
            .padding(20)
        }
    }

    @ToolbarContentBuilder
    private func tools(_ page: HomePage) -> some ToolbarContent {
        @Bindable var store = store
        ToolbarItemGroup {
            Button { store.path.append(.arrange(id)) } label: { Label("Modifier l’aménagement", systemImage: "sofa") }
                .help("Déplacer, remplacer, ajouter ou retirer des meubles")
            Menu {
                Picker("Vue par les fenêtres", selection: Binding { page.home.outside ?? "" } set: { store.look(id, $0) }) {
                    ForEach(page.home.outsides) { Text($0.name).tag($0.id) }
                }.pickerStyle(.inline)
            } label: { Label("Vue", systemImage: "tree") }
                .help("Ce que l’on voit par les fenêtres")
            Button { moods = true } label: { Label("Ambiance", systemImage: "paintpalette") }
                .help("Les couleurs des murs, des meubles, des tissus et des poignées")
                .popover(isPresented: $moods, arrowEdge: .bottom) {
                    MoodList(moods: page.home.moods, chosen: page.home.mood) { store.paint(id, $0) }
                }
            if let railing = page.home.railing {
                Menu {
                    Picker("Rambardes", selection: Binding { railing } set: { store.rail(id, $0) }) {
                        ForEach(Railing.allCases, id: \.self) { Text($0.name).tag($0) }
                    }.pickerStyle(.inline)
                } label: { Label("Rambardes", systemImage: "stairs") }
                    .help("Les rambardes de l’escalier et des mezzanines")
            }
            Menu {
                Picker("Qualité des photos", selection: $store.quality) {
                    ForEach(Array(Quality.allCases.enumerated()), id: \.element) { i, quality in
                        let time = store.work.durations.map { ", " + tr("environ \($0[i].duration)") } ?? ""
                        Text(verbatim: "\(quality.name) (\(quality.size)\(time))").tag(quality)
                    }
                }.pickerStyle(.inline)
            } label: { Label(store.quality.name, systemImage: "camera.aperture").labelStyle(.titleAndIcon) }
                .help("Qualité des prochaines photos")
        }
        ToolbarItem(placement: .primaryAction) {
            Button { page.visit() } label: { Label("Visiter", systemImage: "figure.walk").labelStyle(.titleAndIcon) }
                .help("Se déplacer librement dans le logement")
        }
        ToolbarItem(placement: .primaryAction) {
            Menu {
                Button("Photographier cette pièce") { page.shoot() }.disabled(!page.canShoot)
                Button(page.missing.count == 1 ? "Photographier la pièce restante" : "Photographier les \(page.missing.count) pièces") { page.shootAll() }
                    .disabled(page.missing.isEmpty)
            } label: {
                Label(page.photo == nil ? "Photographier" : "Refaire la photo", systemImage: "camera").labelStyle(.titleAndIcon)
            } primaryAction: { page.shoot() }
                .disabled(!page.canShoot && page.missing.isEmpty)
        }
        ToolbarItemGroup(placement: .primaryAction) {
            Menu {
                Button("Exporter la photo…") { page.export() }.disabled(page.photo == nil)
                Button("Exporter toutes les photos…") { page.exportAll() }
                Divider()
                ShareLink("Partager les photos", items: page.photos.map(\.url))
            } label: { Label("Exporter", systemImage: "square.and.arrow.up") }
                .disabled(page.photos.isEmpty)
            if page.card.origin == .imported {
                Button { store.path.append(.bench(id)) } label: { Label("Modifier le plan", systemImage: "pencil.and.ruler") }
                    .help("Modifier le plan")
            }
            Button { why.toggle() } label: { Label("Pourquoi cet agencement", systemImage: "info.circle") }
                .help("Pourquoi cet agencement")
        }
    }
}

/// The photograph of the chosen room: finished, under way or yet to be taken.
private struct ShotView: View {
    let page: HomePage
    let enlarge: () -> Void
    @Environment(Store.self) private var store

    private static let steps: [Job.Step: String] = [
        .loading: tr("Préparation du logement"), .tracing: tr("Prise de vue"), .developing: tr("Développement"),
    ]

    var body: some View {
        let job = page.job
        let live = job.flatMap { job in store.live.flatMap { $0.job == job.id ? $0.image : nil } }
        Rectangle().fill(.quaternary.opacity(0.6))
            .aspectRatio(1.5, contentMode: .fit)
            .overlay {
                if let live { Image(nsImage: live).resizable().aspectRatio(contentMode: .fill) }
                else if let photo = page.photo {
                    Picture(url: photo.url, version: photo.taken, side: 2400)
                        .onTapGesture(perform: enlarge)
                        .draggable(photo.url)
                        .help("Cliquez pour voir en grand, glissez pour copier l’image")
                        .accessibilityLabel("Photo : \(page.title)")
                        .accessibilityAddTraits(.isButton)
                } else if !(job?.isOpen ?? false) { blank(job) }
            }
            .overlay(alignment: .bottom) { if let job, job.isOpen { progress(job) } }
            .clipShape(.rect(cornerRadius: 12))
    }

    private func blank(_ job: Job?) -> some View {
        ContentUnavailableView {
            Text(page.title)
        } description: {
            Text(job?.error ?? tr("Cette pièce n’a pas encore été photographiée."))
        } actions: {
            Button(job == nil ? "Photographier cette pièce" : "Réessayer") { page.shoot() }.buttonStyle(.borderedProminent)
        }
    }

    private func progress(_ job: Job) -> some View {
        let before = store.work.jobs.count { other in
            other.isOpen && other.id != job.id && (other.step != .waiting || (other.patient == job.patient ? other.id < job.id : !other.patient))
        }
        let text = job.step == .waiting
            ? (before == 0 ? tr("En attente") : before == 1 ? tr("En attente, 1 photo avant celle-ci") : tr("En attente, \(before) photos avant celle-ci"))
            : (Self.steps[job.step] ?? "") + (job.secondsLeft.map { ", " + tr("encore \($0.duration)") } ?? "")
        return VStack(spacing: 8) {
            HStack {
                Text(text).monospacedDigit()
                Spacer()
                Button("Annuler") { store.cancel(job) }.buttonStyle(.link)
            }
            ProgressView(value: job.progress)
        }
        .padding(12)
        .background(.regularMaterial, in: .rect(cornerRadius: 10))
        .padding(12)
    }
}

/// Every room, with its photograph when there is one.
private struct RoomsView: View {
    let page: HomePage
    let pick: (Int, String?) -> Void

    var body: some View {
        let drawing = page.home.drawing
        ForEach(drawing.levels.indices, id: \.self) { level in
            let rooms = drawing.shown.filter { drawing.rooms[$0].level == level }
            if !rooms.isEmpty {
                if drawing.levels.count > 1 { Text(drawing.levels[level].name).font(.headline).padding(.top, level == 0 ? 0 : 6) }
                grid { ForEach(rooms, id: \.self) { i in thumbnail(i) } }
            }
        }
        let waiting = page.waiting.filter { job in !page.views.contains { $0.view == job.view } }
        if !page.views.isEmpty || !waiting.isEmpty {
            Text("Vues de la visite").font(.headline).padding(.top, 6)
            grid {
                ForEach(page.views, id: \.view) { view(($0.room, $0.view!), $0, nil) }
                ForEach(waiting) { view(($0.room, $0.view!), nil, $0) }
            }
        }
    }

    private func grid(@ViewBuilder _ cells: () -> some View) -> some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 128, maximum: 190), spacing: 12, alignment: .top)], alignment: .leading, spacing: 14, content: cells)
    }

    private func view(_ place: (room: Int, name: String), _ photo: Photo?, _ job: Job?) -> some View {
        cell(place.room, place.name, photo, job).contextMenu {
            if let job { Button("Annuler cette photo") { page.store.cancel(job) } }
            else { Button("Supprimer cette photo", role: .destructive) { page.store.removeView(page.card.id, place.name) } }
        }
    }

    private func thumbnail(_ i: Int) -> some View {
        cell(i, nil, page.photos.first { $0.view == nil && $0.room == i }, page.store.job(page.card.id, i))
    }

    private func cell(_ i: Int, _ view: String?, _ photo: Photo?, _ job: Job?) -> some View {
        let room = page.home.drawing.rooms[i]
        let picked = view == page.view && (view != nil || i == page.room)
        return Button { pick(i, view) } label: {
            VStack(alignment: .leading, spacing: 5) {
                Rectangle().fill(.quaternary.opacity(0.6))
                    .aspectRatio(1.5, contentMode: .fit)
                    .overlay {
                        if let photo { Picture(url: URL(filePath: photo.small), version: photo.taken, side: 420) }
                        else if job == nil { Image(systemName: "camera").foregroundStyle(.tertiary) }
                        if let job {
                            if job.isOpen { ProgressView().controlSize(.small).padding(6).background(.regularMaterial, in: .circle) }
                            else { Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.yellow) }
                        }
                    }
                    .clipShape(.rect(cornerRadius: 8))
                    .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(Color.accentColor, lineWidth: picked ? 3 : 0) }
                Text(room.name).fontWeight(picked ? .semibold : .regular).lineLimit(1)
                Text(((view == nil ? [room.facts] : []) + (photo.map { [$0.quality.name.lowercased()] } ?? [])).joined(separator: ", "))
                    .font(.callout).foregroundStyle(.secondary).lineLimit(1)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(picked ? .isSelected : [])
    }
}

/// The moods, each with its colours in the proportions that they take in a home.
private struct MoodList: View {
    let moods: [Mood]
    let chosen: String
    let choose: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(moods) { mood in
                Button { choose(mood.id) } label: {
                    HStack(spacing: 12) {
                        HStack(spacing: 0) {
                            ForEach(Array(mood.colors.enumerated()), id: \.offset) { place, color in
                                Rectangle()
                                    .fill(Color(.sRGB, red: color[0], green: color[1], blue: color[2]))
                                    .frame(width: place == 0 ? 44 : 18)
                            }
                        }
                        .frame(width: 98, height: 26, alignment: .leading)
                        .clipShape(.rect(cornerRadius: 5))
                        .overlay(RoundedRectangle(cornerRadius: 5).strokeBorder(.separator))
                        Text(mood.name)
                        Spacer(minLength: 16)
                        Image(systemName: "checkmark").opacity(mood.id == chosen ? 1 : 0)
                    }
                    .padding(.horizontal, 8).padding(.vertical, 5).contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(mood.id == chosen ? .isSelected : [])
            }
        }
        .padding(8).frame(minWidth: 320)
    }
}

/// What went wrong with a home, and the way to correct it when its plan was imported.
struct FailureView: View {
    let title: String
    let why: String
    let id: String
    @Environment(Store.self) private var store

    var body: some View {
        ContentUnavailableView {
            Label(title, systemImage: "exclamationmark.triangle")
        } description: {
            Text(why)
        } actions: {
            if store.card(id)?.origin == .imported {
                Button("Modifier le plan") { store.path = [.bench(id)] }.buttonStyle(.borderedProminent)
            }
        }
    }
}
