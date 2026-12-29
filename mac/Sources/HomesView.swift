import SwiftUI

enum Family: String, CaseIterable, Identifiable {
    case all, studio = "Studio", two = "T2", three = "T3", more, house = "Maison", villa = "Villa", levels
    var id: Self { self }
    var name: LocalizedStringKey {
        switch self {
        case .all: "Tous"
        case .studio: "Studio"
        case .two: "T2"
        case .three: "T3"
        case .more: "T4 et +"
        case .house: "Maison"
        case .villa: "Villa"
        case .levels: "À étages"
        }
    }
    func holds(_ card: Card) -> Bool {
        switch self {
        case .all: true
        case .more: ["T4", "T5", "T6"].contains(card.kind)
        case .levels: card.levels > 1
        default: card.kind == rawValue
        }
    }
}

/// The homes of the catalogue, or those that the person imported.
struct HomesView: View {
    let origin: Origin
    @Environment(Store.self) private var store
    @State private var family = Family.all
    @State private var search = ""

    private var homes: [Card] { store.cards.filter { $0.origin == origin } }
    private var shown: [Card] {
        homes.filter { card in
            family.holds(card) && (search.isEmpty || "\(card.title) \(card.about) \(card.kind)".localizedStandardContains(search))
        }
    }

    var body: some View {
        ScrollView {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 270, maximum: 460), spacing: 24)], spacing: 30) {
                ForEach(shown) { card in
                    NavigationLink(value: Route.home(card.id)) { CardView(card: card) }
                        .buttonStyle(.plain)
                        .contextMenu {
                            if origin == .imported { Button("Modifier le plan") { store.path = [.bench(card.id)] } }
                        }
                }
            }
            .padding(24)
        }
        .overlay {
            if origin == .imported && homes.isEmpty {
                ContentUnavailableView {
                    Label("Aucun plan importé", systemImage: "doc.viewfinder")
                } description: {
                    Text("Déposez le PDF ou l’image d’un plan de vente dans cette fenêtre. Vous validez les murs, Lumen le meuble et le photographie.")
                } actions: {
                    Button("Importer un plan…") { store.chooseFile() }.buttonStyle(.borderedProminent)
                }
            } else if shown.isEmpty && !homes.isEmpty {
                ContentUnavailableView {
                    Label("Aucun logement ne correspond", systemImage: "magnifyingglass")
                } actions: {
                    Button("Tout afficher") { family = .all; search = "" }
                }
            } else if homes.isEmpty { ProgressView() }
        }
        .navigationTitle(origin == .imported ? "Mes plans" : "Catalogue")
        .navigationSubtitle(shown.count == 1 ? tr("1 logement") : tr("\(shown.count) logements"))
        .searchable(text: $search, prompt: "Titre, type, description")
        .toolbar {
            if origin == .catalogue {
                ToolbarItem(placement: .principal) {
                    Picker("Type", selection: $family) { ForEach(Family.allCases) { Text($0.name).tag($0) } }
                        .pickerStyle(.segmented)
                }
            }
        }
    }
}

private struct CardView: View {
    let card: Card
    @Environment(Store.self) private var store
    @State private var hovered = false

    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            Rectangle().fill(.quaternary.opacity(0.6))
                .aspectRatio(1.5, contentMode: .fit)
                .overlay {
                    if let cover = card.cover {
                        Picture(url: URL(filePath: cover.small), version: cover.taken, side: 720).scaleEffect(hovered ? 1.02 : 1)
                    } else if let drawing = store.homes[card.id]?.drawing {
                        PlanView(drawing: drawing, level: level(drawing)).padding(18)
                    }
                }
                .clipShape(.rect(cornerRadius: 10))
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(card.title).font(.title3.weight(.semibold))
                    Text(card.facts).foregroundStyle(.secondary)
                    Text(card.about).foregroundStyle(.secondary).lineLimit(2, reservesSpace: true)
                }
                Spacer(minLength: 8)
                if card.cover != nil, let drawing = store.homes[card.id]?.drawing {
                    PlanView(drawing: drawing, level: level(drawing), furnished: false).frame(width: 78, height: 62)
                }
            }
        }
        .contentShape(Rectangle())
        .onHover { hovered = $0 }
        .animation(.easeOut(duration: 0.25), value: hovered)
        .task(id: card.id) { if store.homes[card.id] == nil { try? await store.load(card.id, patient: true) } }
        .accessibilityElement(children: .combine)
    }

    /// The storey of the living room.
    private func level(_ drawing: Drawing) -> Int { drawing.rooms.indices.contains(card.main) ? drawing.rooms[card.main].level : 0 }
}
