import SwiftUI

@main
struct LumenApp: App {
    @NSApplicationDelegateAdaptor private var delegate: Delegate
    @State private var store = Store()
    @FocusedValue(\.homePage) private var home

    var body: some Scene {
        Window("Lumen", id: "main") {
            MainView()
                .environment(store)
                .environment(\.locale, Language.current.locale)
                .frame(minWidth: 860, minHeight: 560)
                .task {
                    delegate.store = store
                    await store.start()
                    #if PROBE
                    await Probe.run(store)
                    #endif
                }
                .task { await Paper.prepare() }
                .onOpenURL { store.read($0) }
        }
        .defaultSize(width: 1320, height: 860)
        .commands {
            CommandGroup(after: .appSettings) {
                Picker("Langue", selection: Binding { Language.current } set: { $0.choose() }) {
                    ForEach(Language.allCases) { Text(verbatim: $0.name).tag($0) }
                }
            }
            CommandGroup(replacing: .newItem) {
                Button("Importer un plan…") { store.chooseFile() }.keyboardShortcut("o")
            }
            CommandGroup(replacing: .saveItem) {
                Button("Exporter la photo…") { home?.export() }.keyboardShortcut("e").disabled(home?.photo == nil)
                Button("Exporter toutes les photos…") { home?.exportAll() }
                    .keyboardShortcut("e", modifiers: [.command, .shift]).disabled(home?.photos.isEmpty ?? true)
            }
            CommandGroup(before: .sidebar) {
                Button("Catalogue") { store.show(.catalogue) }.keyboardShortcut("1")
                Button("Mes plans") { store.show(.mine) }.keyboardShortcut("2")
                Divider()
            }
            CommandMenu("Visite") {
                Button("Visiter le logement") { home?.visit() }.keyboardShortcut("v", modifiers: [.command, .shift]).disabled(home == nil)
            }
            CommandMenu("Photos") {
                Button("Photographier cette pièce") { home?.shoot() }.keyboardShortcut("r").disabled(!(home?.canShoot ?? false))
                Button("Photographier toutes les pièces") { home?.shootAll() }
                    .keyboardShortcut("r", modifiers: [.command, .shift]).disabled(home?.missing.isEmpty ?? true)
                Divider()
                Button("Arrêter toutes les photos") { store.cancelAll() }.keyboardShortcut(".").disabled(store.openJobs.isEmpty)
            }
        }
    }
}

final class Delegate: NSObject, NSApplicationDelegate {
    weak var store: Store?
    /// Open the app again once it has quit.
    static var startsAgain = false

    func applicationWillTerminate(_ notification: Notification) {
        guard Self.startsAgain else { return }
        let kept = ProcessInfo.processInfo.environment.filter { $0.key.hasPrefix("LUMEN_") }
        let open = Process()
        open.executableURL = URL(filePath: "/usr/bin/open")
        open.arguments = ["-n", Bundle.main.bundlePath] + kept.flatMap { ["--env", "\($0.key)=\($0.value)"] }
        try? open.run()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let count = store?.openJobs.count, count > 0 else { return .terminateNow }
        let alert = NSAlert()
        alert.messageText = count == 1 ? tr("Une photo est en cours") : tr("\(count) photos sont en cours")
        alert.informativeText = tr("Si vous quittez Lumen maintenant, elles ne seront pas terminées. Celles déjà prises sont gardées.")
        alert.addButton(withTitle: tr("Continuer les photos"))
        alert.addButton(withTitle: tr("Quitter"))
        guard alert.runModal() == .alertFirstButtonReturn else { return .terminateNow }
        Self.startsAgain = false
        return .terminateCancel
    }
}

struct MainView: View {
    @Environment(Store.self) private var store

    var body: some View {
        @Bindable var store = store
        NavigationSplitView(columnVisibility: $store.columns) {
            Sidebar()
        } detail: {
            NavigationStack(path: $store.path) {
                Group {
                    switch store.section {
                    case .mine: HomesView(origin: .imported)
                    case .importing: ReceptionView()
                    default: HomesView(origin: .catalogue)
                    }
                }
                .navigationDestination(for: Route.self) { route in
                    switch route {
                    case .home(let id): HomeView(id: id).id(id)
                    case .bench(let id): BenchLoader(id: id).id(id)
                    case .arrange(let id): ArrangeView(id: id).id(id)
                    case .visit(let id, let room): VisitView(id: id, room: room).id(id)
                    }
                }
            }
        }
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first(where: \.isFileURL) else { return false }
            store.read(url)
            return true
        }
        .alert("Lumen n’a pas pu terminer", isPresented: Binding { store.problem != nil } set: { if !$0 { store.problem = nil } }) {
            Button("OK") {}
        } message: { Text(store.problem ?? "") }
    }
}

private struct Sidebar: View {
    @Environment(Store.self) private var store

    var body: some View {
        List {
            SwiftUI.Section("Logements") {
                row(tr("Catalogue"), "square.grid.2x2", .catalogue)
                row(tr("Mes plans"), "house", .mine, count: store.cards.count { $0.origin == .imported })
                row(tr("Importer un plan"), "square.and.arrow.down", .importing)
            }
            if !store.drafts.isEmpty {
                SwiftUI.Section("À terminer") {
                    ForEach(store.drafts) { draft in
                        SidebarRow(title: draft.name, image: "pencil.and.ruler", active: store.path.first == .bench(draft.id)) {
                            Task { await store.go(.importing, .bench(draft.id)) }
                        }
                        .contextMenu { Button("Supprimer ce plan", role: .destructive) { store.remove(draft.id) } }
                    }
                }
            }
        }
        .navigationSplitViewColumnWidth(min: 190, ideal: 215, max: 300)
        .safeAreaInset(edge: .bottom) { Progress() }
    }

    private func row(_ title: String, _ image: String, _ part: Section, count: Int = 0) -> some View {
        // A draft has its own row.
        let draft = store.drafts.contains { store.path.first == .bench($0.id) }
        return SidebarRow(title: title, image: image, count: count, active: store.section == part && !draft) { store.show(part) }
    }
}

/// A row that shows where one is and always answers a click. The selection of a list does neither:
/// it is lost when rows come and go, and nothing happens when the chosen row is clicked again, as
/// one does to leave a home for the list that it came from.
private struct SidebarRow: View {
    let title: String
    let image: String
    var count = 0
    let active: Bool
    let action: () -> Void
    @Environment(\.controlActiveState) private var window
    @State private var over = false

    var body: some View {
        let strong = active && window != .inactive
        Button(action: action) {
            HStack(spacing: 6) {
                Label {
                    Text(title).lineLimit(1).fontWeight(active ? .semibold : .regular)
                } icon: {
                    Image(systemName: image).foregroundStyle(strong ? AnyShapeStyle(.white) : AnyShapeStyle(.tint))
                }
                Spacer(minLength: 0)
                if count > 0 { Text("\(count)").font(.callout).monospacedDigit().opacity(0.7) }
            }
            .foregroundStyle(strong ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
            .padding(.horizontal, 8).padding(.vertical, 6)
            .background(RoundedRectangle(cornerRadius: 8).fill(fill(strong)))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { over = $0 }
        .listRowInsets(EdgeInsets())
        .accessibilityAddTraits(active ? .isSelected : [])
    }

    private func fill(_ strong: Bool) -> AnyShapeStyle {
        if strong { return AnyShapeStyle(Color.accentColor) }
        if active { return AnyShapeStyle(.quaternary) }
        return over ? AnyShapeStyle(.quinary) : AnyShapeStyle(.clear)
    }
}

/// The photographs under way, wherever the person is.
private struct Progress: View {
    @Environment(Store.self) private var store

    var body: some View {
        let jobs = store.openJobs
        if let now = jobs.first(where: { $0.step != .waiting }) ?? jobs.first { button(now, jobs.count) }
    }

    private func button(_ now: Job, _ count: Int) -> some View {
        Button { Task { await store.go(store.card(now.home)?.origin == .imported ? .mine : .catalogue, .home(now.home)) } } label: {
            VStack(alignment: .leading, spacing: 6) {
                Text(count == 1 ? "1 photo en cours" : "\(count) photos en cours").fontWeight(.semibold)
                Text(store.card(now.home)?.title ?? "").font(.callout).foregroundStyle(.secondary).lineLimit(1)
                ProgressView(value: now.progress)
            }
            .padding(12)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("Voir la photo en cours")
    }
}

/// An image file, read again when `version` changes and decoded away from the interface.
struct Picture: View {
    let url: URL
    let version: Int
    var side = 1600
    @State private var image: NSImage?

    var body: some View {
        ZStack {
            if let image { Image(nsImage: image).resizable().aspectRatio(contentMode: .fill) } else { Color.clear }
        }
        .task(id: "\(url.path) \(version) \(side)") { image = await Self.load(url, version, side) }
    }

    nonisolated(unsafe) private static let kept: NSCache<NSString, NSImage> = {
        let cache = NSCache<NSString, NSImage>()
        cache.totalCostLimit = 400 << 20
        return cache
    }()

    private static func load(_ url: URL, _ version: Int, _ side: Int) async -> NSImage? {
        let key = "\(url.path) \(version) \(side)" as NSString
        if let known = kept.object(forKey: key) { return known }
        return await Task.detached(priority: .userInitiated) {
            let options = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceShouldCacheImmediately: true,
                           kCGImageSourceThumbnailMaxPixelSize: side] as CFDictionary
            guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
                  let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options) else { return nil }
            let made = NSImage(cgImage: image, size: NSSize(width: image.width, height: image.height))
            kept.setObject(made, forKey: key, cost: image.width * image.height * 4)
            return made
        }.value
    }
}
