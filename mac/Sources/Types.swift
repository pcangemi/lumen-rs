import Foundation

// What the engine sends and receives. Points are arrays of two numbers, as CGPoint writes them.

enum Origin: String, Codable { case catalogue, imported }

enum Quality: String, Codable, CaseIterable, Identifiable {
    case draft, fine, print
    var id: Self { self }
    var name: String {
        switch self {
        case .draft: tr("Aperçu")
        case .fine: tr("Belle image")
        case .print: tr("Impression")
        }
    }
    var size: String {
        switch self {
        case .draft: "1200 × 800"
        case .fine: "1800 × 1200"
        case .print: "3000 × 2000"
        }
    }
}

struct Photo: Codable, Hashable {
    let room: Int
    let quality: Quality
    let width: Int
    let height: Int
    let taken: Int
    /// Name of a photograph taken during a visit; those of the rooms have none.
    let view: String?
    let path: String
    let small: String
    var url: URL { URL(filePath: path) }
}

struct Card: Codable, Identifiable, Hashable {
    let id: String
    let title: String
    let kind: String
    let area: Double
    let bedrooms: Int
    let about: String
    let main: Int
    let levels: Int
    let origin: Origin
    let photos: [Photo]

    /// The living room; failing that, whichever room has been photographed.
    var cover: Photo? { photos.first { $0.view == nil && $0.room == main } ?? photos.first }
    var facts: String {
        let rooms = bedrooms == 0 ? tr("pièce unique") : bedrooms == 1 ? tr("1 chambre") : tr("\(bedrooms) chambres")
        return "\(area.squareMetres), \(rooms)" + (levels > 1 ? ", " + tr("\(levels) niveaux") : "")
    }
}

struct Drawing: Codable {
    /// A storey, a mezzanine or the space under the roof.
    struct Level: Codable {
        /// Empty in a home on one level.
        let name: String
        let ceilingHeight: Double
        let stairs: [Stair]
        /// Rectangles without a floor, and those where less than 1.80 m is free under a slope.
        let holes: [[CGPoint]]
        let low: [[CGPoint]]
        let roofWindows: [[CGPoint]]
    }
    struct Stair: Codable {
        /// Outline of each step, from the first one up, and the line one walks on, upwards.
        let steps: [[CGPoint]]
        let line: [CGPoint]
        /// It leaves this level; otherwise it arrives there.
        let up: Bool
    }
    struct Opening: Codable {
        let kind: String
        let start: CGPoint
        let end: CGPoint
        let hinge: CGPoint
        let swing: CGPoint
    }
    struct Wall: Codable {
        let level: Int
        let start: CGPoint
        let end: CGPoint
        let thickness: Double
        let openings: [Opening]
    }
    struct Room: Codable {
        let name: String
        let level: Int
        /// Living area, under at least 1.80 m, and the whole floor.
        let area: Double
        let whole: Double
        let label: CGPoint
        let floor: [[CGPoint]]
        /// What the living area leaves out under a slope, when it matters.
        var facts: String { area.squareMetres + (whole - area > 0.3 ? ", " + tr("\(whole.squareMetres) au sol") : "") }
        /// Too small to stand in, and nothing to show.
        var isCloset: Bool { area < 3 && ["Placard", "Rangement", "Gaine"].contains { name.hasPrefix($0.said) } }
    }
    struct Item: Codable {
        let model: String
        let level: Int
        let center: CGPoint
        let size: [Double]
        let yaw: Double
    }
    struct Measure: Codable {
        let text: String
        let unit: String
        let value: Double
        let wanted: Double
        let source: String
    }
    struct Arrangement: Codable {
        let room: String
        let places: Int
        let measures: [Measure]
    }
    let name: String
    let bounds: [CGPoint]
    let levels: [Level]
    let walls: [Wall]
    let rooms: [Room]
    var furniture: [Item]
    let arranged: [Arrangement]
    /// Rooms worth a photograph.
    var shown: [Int] { rooms.indices.filter { !rooms[$0].isCloset } }
    func rooms(on level: Int) -> [Int] { rooms.indices.filter { rooms[$0].level == level } }
}

/// A home opened for changes to its furniture.
struct Arranged: Codable, Sendable {
    struct Piece: Codable, Identifiable {
        let id: String
        let level: Int
        let room: Int?
        let model: String
        let center: CGPoint
        /// Width, depth and height in its own axes.
        let size: [Double]
        let yaw: Double
        /// Hangs, or rests on another piece: it moves with that one only.
        let raised: Bool
        let carrier: String?
        let with: [String]
        let family: String?
        let title: String

        /// Width and height on the plan.
        var footprint: CGSize {
            let (sin, cos) = (abs(sin(yaw * .pi / 180)), abs(cos(yaw * .pi / 180)))
            return CGSize(width: size[0] * cos + size[1] * sin, height: size[0] * sin + size[1] * cos)
        }
        func covers(_ point: CGPoint) -> Bool {
            let angle = yaw * .pi / 180
            let (x, y) = (point.x - center.x, point.y - center.y)
            return abs(x * cos(angle) - y * sin(angle)) < size[0] / 2 && abs(x * sin(angle) + y * cos(angle)) < size[1] / 2
        }
    }
    struct Model: Codable, Identifiable {
        let id: String
        let name: String
        let picture: String?
        let size: [Double]
    }
    struct Family: Codable, Identifiable {
        let id: String
        let name: String
        let models: [Model]
    }
    let items: [Piece]
    let families: [Family]
    let refused: String?
    let changed: Bool
}

struct Outside: Codable, Identifiable, Hashable {
    let id: String
    let name: String
}

/// What stands along the stairs and the holes in a floor.
enum Railing: String, Codable, CaseIterable {
    case bars, glass, none
    var name: String {
        switch self {
        case .bars: tr("Barreaux")
        case .glass: tr("Verre")
        case .none: tr("Sans rambarde")
        }
    }
}

/// Colours that go together, for a whole home.
struct Mood: Codable, Identifiable, Hashable {
    let id: String
    let name: String
    /// Walls, wall of colour, bedroom and kitchen, from 0 to 1.
    let colors: [[Double]]
}

struct Home: Codable {
    let drawing: Drawing
    let photos: [Photo]
    let outside: String?
    let outsides: [Outside]
    let mood: String
    let moods: [Mood]
    /// Nothing in a home where one cannot fall.
    let railing: Railing?
}

struct Job: Codable, Identifiable {
    enum Step: String, Codable { case waiting, loading, tracing, developing, failed }
    let id: Int
    let home: String
    let room: Int
    let quality: Quality
    let step: Step
    let progress: Double
    let secondsLeft: Double?
    let error: String?
    let preview: Int
    let patient: Bool
    let view: String?
    var isOpen: Bool { step != .failed }
}

struct Work: Codable {
    var jobs: [Job] = []
    /// Seconds that a photograph of each quality takes on this Mac.
    var durations: [Double]?
}

// MARK: Imported plans, in pixels of their page

enum Kind: String, Codable, CaseIterable, Identifiable {
    case window, french, door, entrance, passage
    var id: Self { self }
    var name: String {
        switch self {
        case .window: tr("Fenêtre")
        case .french: tr("Porte-fenêtre")
        case .door: tr("Porte")
        case .entrance: tr("Porte d’entrée")
        case .passage: tr("Passage")
        }
    }
    /// Usual width in metres.
    var width: Double {
        switch self {
        case .window: 1.2
        case .french: 1.6
        case .door: 0.83
        case .entrance: 0.93
        case .passage: 0.9
        }
    }
    var turns: Bool { self == .door || self == .entrance }
}

struct Sketch: Codable, Equatable {
    struct Opening: Codable, Equatable {
        var kind: Kind
        var from: Double
        var to: Double
        var hingeEnd: Bool
        var positive: Bool
    }
    struct Wall: Codable, Equatable {
        var start: CGPoint
        var end: CGPoint
        var thickness: Double
        var openings: [Opening]
    }
    struct Room: Codable, Equatable {
        var name: String
        var at: CGPoint
        var area: Double?
    }
    struct Listed: Codable, Equatable {
        var name: String
        var area: Double
    }
    var pixelsPerMetre: Double
    var scaleFrom: String
    var walls: [Wall]
    var rooms: [Room]
    var listed: [Listed]?
    var unexplained: Double
    /// Stairs to the level above.
    var stairs: [Stair]
    /// Sloped ceilings, when the level is under the roof.
    var roof: Roof?
    var skylights: [Skylight]

    struct Stair: Codable, Equatable {
        enum Shape: String, Codable, CaseIterable, Identifiable {
            case straight, quarter, half
            var id: Self { self }
            var name: String {
                switch self {
                case .straight: tr("Droit")
                case .quarter: tr("Quart tournant")
                case .half: tr("Demi-tour")
                }
            }
        }
        var low: CGPoint
        var high: CGPoint
        var shape: Shape
        /// Where the first steps lead: up the page, then clockwise.
        var climb: Int
        var left: Bool
        /// Width of the steps in metres, for a stair that turns.
        var width: Double?
        var box: CGRect { CGRect(x: low.x, y: low.y, width: high.x - low.x, height: high.y - low.y) }
    }
    struct Roof: Codable, Equatable {
        /// Sides on which a slope comes down: top, right, bottom and left of the page.
        var sides: [Bool]
        /// Height of the ceiling along these walls, in metres.
        var foot: Double
        /// Degrees from the horizontal.
        var pitch: Double
    }
    struct Skylight: Codable, Equatable {
        var at: CGPoint
        /// In metres, along the wall and up the slope.
        var width: Double
        var length: Double
    }
}

struct Check: Codable {
    struct Room: Codable {
        let level: Int
        let name: String
        let area: Double
        let written: Double?
        let outdoors: Bool
        let floor: [[CGPoint]]
        /// The written area and the measured one disagree more than a surveyor would.
        var isOff: Bool { written.map { abs(area - $0) > max(0.04 * $0, 0.25) } ?? false }
    }
    struct Problem: Codable {
        let level: Int
        let text: String
        let at: CGPoint?
        let blocking: Bool
    }
    /// What a level adds to its page, in pixels.
    struct Level: Codable {
        let betterScale: Double?
        /// Outlines of the steps of each stair; none when it cannot be built.
        let stairs: [[[CGPoint]]]
        /// Walls of the level below, and steps that come from there.
        let below: [[CGPoint]]
        let arrivals: [[CGPoint]]
    }
    let rooms: [Room]
    let problems: [Problem]
    let area: Double
    let levels: [Level]
    let kind: String
    let ready: Bool
}

struct Import: Codable {
    /// A level of the home and the page that shows it.
    struct Level: Codable, Equatable, Identifiable {
        let key: Int
        var name: String
        let file: String
        let page: Int
        let pages: Int
        let turn: Double
        let width: Double
        let height: Double
        let edition: Int
        var ceiling: Double
        /// Metres by which it was moved over the level below.
        var shift: CGPoint
        var sketch: Sketch
        var id: Int { key }
    }
    let id: String
    let file: String
    let title: String
    let house: Bool
    /// The lowest first.
    let levels: [Level]
}

struct OpenImport: Codable {
    let `import`: Import
    let check: Check
    /// Files of each level.
    let files: [Files]
    struct Files: Codable {
        let original: String
        let picture: String
    }
}

struct ImportEntry: Codable, Identifiable {
    let id: String
    let file: String
    let title: String
    let furnished: Bool
    var name: String { title.isEmpty ? file : title }
}

struct Word: Codable {
    let text: String
    let low: CGPoint
    let high: CGPoint
}

struct Raster: Codable {
    let picture: String
    let dpi: Double?
    let words: [Word]
    let page: Int
    let pages: Int
}

// MARK: Numbers as people read them

extension Double {
    func digits(_ count: Int) -> String {
        formatted(.number.precision(.fractionLength(count)).locale(Language.current.locale))
    }
    var squareMetres: String { formatted(.number.precision(.fractionLength(0...1)).locale(Language.current.locale)) + " m²" }
    var duration: String {
        switch self {
        case ..<55: "\(Int(Swift.max(5, (self / 5).rounded() * 5))) s"
        case ..<3300: "\(Int(Swift.max(1, (self / 60).rounded()))) min"
        default: "\(Int(self / 3600)) h \(String(format: "%02d", Int(truncatingRemainder(dividingBy: 3600) / 60)))"
        }
    }
    func within(_ low: Double, _ high: Double) -> Double { Swift.min(Swift.max(self, low), Swift.max(low, high)) }
}
