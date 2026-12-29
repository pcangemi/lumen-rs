import SwiftUI

/// The rules behind the arrangement of a room, and what the room allowed.
struct MeasuresView: View {
    let drawing: Drawing
    let room: Int

    var body: some View {
        let name = drawing.rooms[room].name
        let found = drawing.arranged.first { $0.room == name }
        let measures = (found?.measures ?? []).sorted { !$0.isShort && $1.isShort }
        Form {
            if let found, !measures.isEmpty {
                SwiftUI.Section {
                    ForEach(measures, id: \.text) { line($0) }
                } header: { Text("Pourquoi cet agencement : \(name)") } footer: {
                    Text("Lumen a comparé \(found.places.formatted(.number.locale(Language.current.locale))) emplacements de meubles et gardé la combinaison qui respecte le mieux ces règles. En orange, ce que la pièce ne permet pas d’atteindre. Ces mesures guident le placement, elles ne valent pas attestation de conformité.")
                }
            } else {
                SwiftUI.Section("Pourquoi cet agencement : \(name)") {
                    Text("Aucun meuble à placer selon des règles dans cette pièce.").foregroundStyle(.secondary)
                }
            }
        }
        .formStyle(.grouped)
    }

    private func line(_ measure: Drawing.Measure) -> some View {
        let source = Self.sources[measure.source] ?? measure.source
        let goal = measure.unit.isEmpty ? source : tr("Recommandé : \(measure.wanted.digits(2)) \(measure.unit), \(source)")
        return LabeledContent {
            Text(measure.shown).monospacedDigit().foregroundStyle(measure.isShort ? AnyShapeStyle(.orange) : AnyShapeStyle(.primary))
        } label: {
            Text(Self.rules[measure.text] ?? measure.text)
            Text(goal)
        }
    }

    private static let rules = [
        "route between the doors and to the balcony": tr("Passage entre les portes et vers les baies"),
        "way to every seat, bed and cupboard": tr("Accès à chaque siège, lit et rangement"),
        "passage beside the bed": tr("Passage à côté du lit"),
        "passage at the foot of the bed": tr("Passage au pied du lit"),
        "free depth before a cupboard": tr("Recul devant les rangements"),
        "room to sit down at the desk": tr("Recul pour s’asseoir au bureau"),
        "room behind the dining chairs": tr("Espace derrière les chaises"),
        "passage between coffee table and television": tr("Passage entre table basse et télévision"),
        "viewing distance suits the screen": tr("Distance entre canapé et écran"),
        "windows beside the screen, not behind or facing it": tr("Écran à l’abri des reflets"),
        "daylight from the side of the desk": tr("Lumière du jour sur le côté du bureau"),
        "nobody walks between sofa and television": tr("Personne ne passe devant l’écran"),
        "the door is in sight from sofa and bed": tr("Porte visible depuis le canapé et le lit"),
        "dining table close to the kitchen": tr("Table proche de la cuisine"),
        "daylight on the dining table": tr("Lumière du jour sur la table"),
        "seats at the table for the household": tr("Places à table"),
        "seats in the living room": tr("Places au salon"),
        "bed for the sleepers": tr("Taille du lit"),
        "bedside tables": tr("Tables de chevet"),
        "wardrobe for the sleepers": tr("Penderie"),
        "place to work": tr("Coin bureau"),
        "shelves and sideboard": tr("Bibliothèque et buffet"),
        "furniture centred on what it faces": tr("Meubles centrés"),
        "no lost gap between furniture and wall": tr("Aucun recoin perdu"),
        "open floor": tr("Sol dégagé"),
        "sofa with its back to a wall": tr("Canapé adossé à un mur"),
        "space between pieces that do not belong together": tr("Espace entre les ensembles"),
        "coffee table in proportion with the sofa": tr("Table basse à l’échelle du canapé"),
        "work aisle before the kitchen units": tr("Recul devant la cuisine"),
        "length of worktop for the household": tr("Longueur de plan de travail"),
        "windows left to the living area": tr("Fenêtres laissées au séjour"),
        "kitchen where the drawing has it": tr("Cuisine à l’endroit prévu par le plan"),
        "kitchen and toilet out of sight from the door": tr("Cuisine et WC discrets depuis l’entrée"),
        "bath or shower for the household": tr("Baignoire ou douche"),
        "room to step out of the bath or shower": tr("Recul à la sortie du bain"),
        "washbasin for the household": tr("Lavabo"),
        "room before the washbasin or the washing machine": tr("Recul devant le lavabo et le lave-linge"),
        "room before the toilet": tr("Recul devant les WC"),
        "washing machine": tr("Lave-linge"),
        "shoe cabinet in the hall": tr("Rangement dans l’entrée"),
        "bed for two entered from both sides": tr("Lit accessible des deux côtés"),
        "wall between tall furniture and a window": tr("Mur entre un meuble haut et la fenêtre"),
        "furniture near what it goes with": tr("Meubles près de ce qu’ils accompagnent"),
        "floor that has a use": tr("Chaque partie de la pièce a un usage"),
        "island in a large open kitchen": tr("Îlot dans une grande cuisine ouverte"),
    ]
    private static let sources = [
        "the drawing": tr("le plan"),
        "French accessibility order of 24 December 2015": tr("arrêté accessibilité du 24 décembre 2015"),
        "NKBA kitchen planning guidelines": tr("recommandations NKBA pour les cuisines"),
        "INRS ED 6538, screen work": tr("INRS ED 6538, travail sur écran"),
        "30 to 40 degree field of view (SMPTE, THX)": tr("angle de vision SMPTE et THX"),
        "common practice": tr("usage courant"),
        "needs of the household": tr("besoins du foyer"),
    ]
}

private extension Drawing.Measure {
    var isShort: Bool { value < wanted - 0.005 }
    var shown: String {
        if !unit.isEmpty { return "\(value.digits(2)) \(unit)" }
        return value >= 0.995 ? tr("Oui") : value < 0.05 ? tr("Non") : (value * 100).digits(0) + (Language.current == .french ? " %" : "%")
    }
}
