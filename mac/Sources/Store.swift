import AppKit
import Observation
import SwiftUI

enum Section: Hashable { case catalogue, mine, importing }

enum Route: Hashable {
    case home(String)
    case visit(String, Int)
    case bench(String)
    case arrange(String)
}

/// What the whole app shares: the homes, the photographs under way and where the person is.
@MainActor @Observable
final class Store {
    var section: Section? = .catalogue { didSet { if section != oldValue { path = [] } } }
    var path: [Route] = []
    var columns = NavigationSplitViewVisibility.automatic
    private(set) var cards: [Card] = []
    private(set) var imports: [ImportEntry] = []
    private(set) var homes: [String: Home] = [:]
    private(set) var work = Work()
    /// Latest view of the photograph under way.
    private(set) var live: (job: Int, view: Int, image: NSImage)?
    /// Name of the file being read.
    private(set) var reading: String?
    var problem: String?
    var quality = Quality(rawValue: UserDefaults.standard.string(forKey: "quality") ?? "") ?? .draft {
        didSet { UserDefaults.standard.set(quality.rawValue, forKey: "quality") }
    }

    @ObservationIgnored private var watching = false
    @ObservationIgnored private var awake: NSObjectProtocol?

    var drafts: [ImportEntry] { imports.filter { !$0.furnished } }
    var openJobs: [Job] { work.jobs.filter { $0.isOpen && !$0.patient } }

    func card(_ id: String) -> Card? { cards.first { $0.id == id } }
    func job(_ home: String, _ room: Int) -> Job? { work.jobs.first { $0.home == home && $0.view == nil && $0.room == room } }

    /// Run something and show what went wrong, if anything did.
    func attempt(_ action: @escaping () async throws -> Void) {
        Task { do { try await action() } catch { problem = error.localizedDescription } }
    }

    func start() async {
        do {
            let resources = Bundle.main.resourceURL?.appending(path: "Lumen")
            let carried = resources.flatMap { FileManager.default.fileExists(atPath: $0.path) ? $0 : nil }
            try Engine.open(resources: carried, data: Self.folder())
            try await refresh()
        } catch { problem = error.localizedDescription }
    }

    private static func folder() throws -> URL {
        if let chosen = ProcessInfo.processInfo.environment["LUMEN_DATA"] { return URL(filePath: chosen) }
        let support = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        let folder = support.appending(path: "Lumen")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder
    }

    func refresh() async throws {
        cards = try await Engine.call("homes")
        imports = try await Engine.call("imports")
    }

    // MARK: Homes

    private struct Ask: Encodable {
        let id: String
        var patient = false
    }

    func load(_ id: String, patient: Bool = false) async throws {
        homes[id] = try await Engine.call("home", Ask(id: id, patient: patient), patient: patient)
    }

    func look(_ id: String, _ outside: String) {
        struct Choice: Encodable { let id, outside: String }
        attempt { [self] in
            homes[id] = try await Engine.call("outside", Choice(id: id, outside: outside))
            try await refresh()
        }
    }

    func paint(_ id: String, _ mood: String) {
        struct Choice: Encodable { let id, mood: String }
        attempt { [self] in
            homes[id] = try await Engine.call("mood", Choice(id: id, mood: mood))
            try await refresh()
        }
    }

    func rail(_ id: String, _ railing: Railing) {
        struct Choice: Encodable {
            let id: String
            let railing: Railing
        }
        attempt { [self] in
            homes[id] = try await Engine.call("railing", Choice(id: id, railing: railing))
            try await refresh()
        }
    }

    // MARK: Photographs

    func order(_ id: String, _ rooms: [Int]) {
        struct Order: Encodable {
            let id: String
            let rooms: [Int]
            let quality: Quality
        }
        attempt { [self] in take(try await Engine.call("order", Order(id: id, rooms: rooms, quality: quality))) }
    }

    func cancel(_ job: Job) {
        attempt { [self] in take(try await Engine.call("cancel", ["job": job.id])) }
    }

    /// Keep the view of the visitor, to photograph it when the visit is over.
    func shootVisit() {
        attempt { [self] in take(try await Engine.call("visit.photo", ["quality": quality])) }
    }

    func removeView(_ id: String, _ view: String) {
        attempt { [self] in homes[id] = try await Engine.call("view.remove", ["id": id, "view": view]) }
    }

    func cancelAll() { openJobs.reversed().forEach(cancel) }

    private func take(_ next: Work) {
        let gone = Set(work.jobs.filter(\.isOpen).map(\.id)).subtracting(next.jobs.map(\.id))
        let done = Set(work.jobs.filter { gone.contains($0.id) }.map(\.home))
        work = next
        if !done.isEmpty {
            attempt { [self] in
                for id in done { try await load(id) }
                try await refresh()
            }
        }
        if let job = next.jobs.first(where: { $0.step == .tracing }), job.preview > 0 {
            if live?.job != job.id || live?.view != job.preview, let image = Engine.preview().flatMap(NSImage.init(data:)) {
                live = (job.id, job.preview, image)
            }
        } else { live = nil }
        watch()
    }

    /// Follow the photographs for as long as there are some.
    private func watch() {
        guard work.jobs.contains(where: \.isOpen) else {
            awake.map(ProcessInfo.processInfo.endActivity)
            awake = nil
            return
        }
        if awake == nil {
            awake = ProcessInfo.processInfo.beginActivity(options: .userInitiated, reason: tr("Photos en cours"))
        }
        guard !watching else { return }
        watching = true
        Task {
            try? await Task.sleep(for: .milliseconds(400))
            watching = false
            do { take(try await Engine.call("jobs")) } catch { problem = error.localizedDescription }
        }
    }

    // MARK: Plans

    func chooseFile() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = Paper.types
        panel.message = tr("Choisissez le PDF, l’image ou la photo d’un plan vu de dessus.")
        panel.prompt = tr("Importer")
        if panel.runModal() == .OK, let url = panel.url { read(url) }
    }

    func read(_ url: URL) {
        guard reading == nil else { return }
        reading = url.lastPathComponent
        section = .importing
        attempt { [self] in
            defer { reading = nil }
            struct New: Encodable {
                let original: String
                let raster: Raster
            }
            let opened: OpenImport = try await Paper.draw(url, page: nil) { raster in
                try await Engine.call("import.add", New(original: url.path, raster: raster))
            }
            try await refresh()
            path = [.bench(opened.import.id)]
        }
    }

    /// Furnish a corrected plan and show the home.
    func furnish(_ id: String) async throws {
        let _: Nothing? = try await Engine.ask("import.furnish", Ask(id: id))
        try await load(id)
        try await refresh()
        await go(.mine, .home(id))
    }

    /// The first page of a part of the app, from wherever one is.
    func show(_ part: Section) {
        section = part
        path = []
    }

    /// Open a page of another part of the app. A stack whose first page changes empties its path,
    /// so the page has to come after.
    func go(_ part: Section, _ route: Route) async {
        if section != part {
            section = part
            try? await Task.sleep(for: .milliseconds(60))
        }
        path = [route]
    }

    func remove(_ id: String) {
        attempt { [self] in
            section = .mine
            path = []
            try await Engine.run("import.remove", Ask(id: id))
            homes[id] = nil
            try await refresh()
        }
    }
}
