import AppKit
import PDFKit
import UniformTypeIdentifiers
import Vision

/// Opens the file of a plan, whatever its kind, and draws one page of it for the engine.
enum Paper {
    static let types: [UTType] = [.pdf, .image]
    /// Longest side given to the engine, in pixels.
    private static let longest = 4200.0

    /// Draw a page in a temporary file for as long as `use` runs. Without a number, the page of a
    /// document that names the most rooms.
    static func draw<T>(_ url: URL, page: Int?, use: (Raster) async throws -> T) async throws -> T {
        let folder = FileManager.default.temporaryDirectory.appending(path: "lumen-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let raster = try await Task.detached(priority: .userInitiated) { try raster(url, page: page, in: folder) }.value
        return try await use(raster)
    }

    static func raster(_ url: URL, page number: Int?, in folder: URL) throws -> Raster {
        let data = try Data(contentsOf: url, options: .mappedIfSafe)
        let picture = folder.appending(path: "page.png")
        var (words, dpi, pages, index) = ([Word](), Double?.none, 1, 1)
        let image: CGImage
        if data.prefix(1024).range(of: Data("%PDF".utf8)) != nil {
            guard let document = PDFDocument(data: data), document.pageCount > 0 else {
                throw EngineError(message: tr("Ce PDF ne s’ouvre pas"))
            }
            guard !document.isLocked else { throw EngineError(message: tr("Ce PDF est protégé par un mot de passe")) }
            pages = document.pageCount
            index = min(max(number ?? likely(document), 1), pages)
            guard let page = document.page(at: index - 1) else { throw EngineError(message: tr("Cette page n’existe pas")) }
            let resolution: Double
            (image, words, resolution) = try drawn(page)
            dpi = resolution
        } else {
            (image, dpi) = try photograph(data)
        }
        // A scan has no text of its own.
        if words.count < 8 { words += recognised(image) }
        guard let file = CGImageDestinationCreateWithURL(picture as CFURL, UTType.png.identifier as CFString, 1, nil) else {
            throw EngineError(message: tr("Cette page ne s’affiche pas"))
        }
        CGImageDestinationAddImage(file, image, nil)
        guard CGImageDestinationFinalize(file) else { throw EngineError(message: tr("Cette page ne s’affiche pas")) }
        return Raster(picture: picture.path, dpi: dpi, words: words, page: index, pages: pages)
    }

    private static func likely(_ document: PDFDocument) -> Int {
        // Words that a plan of a home shows.
        let names = ["séjour", "sejour", "chambre", "cuisine", "wc", "entrée", "sdb", "salle de bain", "salle d", "dégagement", "loggia", "balcon", // not shown
                     "living", "bedroom", "kitchen", "bathroom", "hallway", "balcony"] // not shown
        let scores = (0..<min(document.pageCount, 60)).map { index in
            let text = document.page(at: index)?.string?.lowercased() ?? ""
            return names.filter(text.contains).count
        }
        return (scores.firstIndex(of: scores.max() ?? 0) ?? 0) + 1
    }

    private static func canvas(_ width: Int, _ height: Int) throws -> CGContext {
        guard width > 0, height > 0, let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        else { throw EngineError(message: tr("Cette page ne s’affiche pas")) }
        context.setFillColor(CGColor(gray: 1, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        context.interpolationQuality = .high
        return context
    }

    // MARK: PDF

    private static func drawn(_ page: PDFPage) throws -> (CGImage, [Word], Double) {
        // From the box and rotation of the page to its upright sheet, with the origin below.
        let upright = page.transform(for: .cropBox)
        let sheet = page.bounds(for: .cropBox).applying(upright).standardized
        let long = max(sheet.width, sheet.height)
        guard long > 1 else { throw EngineError(message: tr("Cette page est vide")) }
        // 200 dots per inch show the lines of a sales plan; small sheets need more.
        let dpi = min(max(200, 1800 * 72 / long), longest * 72 / long)
        let scale = dpi / 72
        let (width, height) = (Int((sheet.width * scale).rounded()), Int((sheet.height * scale).rounded()))
        let context = try canvas(width, height)
        context.scaleBy(x: scale, y: scale)
        context.translateBy(x: -sheet.minX, y: -sheet.minY)
        page.draw(with: .cropBox, to: context)
        guard let image = context.makeImage() else { throw EngineError(message: tr("Cette page ne s’affiche pas")) }
        let place = { (box: CGRect) in
            let box = box.applying(upright).standardized
            return CGRect(x: (box.minX - sheet.minX) * scale, y: (sheet.maxY - box.maxY) * scale, width: box.width * scale, height: box.height * scale)
        }
        return (image, words(of: page, place: place), dpi)
    }

    private static func words(of page: PDFPage, place: (CGRect) -> CGRect) -> [Word] {
        let text = (page.string ?? "") as NSString
        var words: [Word] = []
        var start = 0
        let blank = CharacterSet.whitespacesAndNewlines
        for i in 0...text.length {
            let ends = i == text.length || UnicodeScalar(text.character(at: i)).map(blank.contains) ?? false
            guard ends else { continue }
            defer { start = i + 1 }
            guard i > start else { continue }
            let range = NSRange(location: start, length: i - start)
            guard let box = page.selection(for: range)?.bounds(for: page), !box.isEmpty, !box.isInfinite else { continue }
            words.append(Word(text.substring(with: range), place(box)))
        }
        return words
    }

    // MARK: Images

    private static func photograph(_ data: Data) throws -> (CGImage, Double?) {
        let options = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                       kCGImageSourceThumbnailMaxPixelSize: Int(longest)] as CFDictionary
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options)
        else { throw EngineError(message: tr("Ce fichier n’est ni un PDF ni une image")) }
        let context = try canvas(image.width, image.height)
        context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        guard let flat = context.makeImage() else { throw EngineError(message: tr("Cette image ne s’affiche pas")) }
        // Cameras write a resolution that means nothing: only believe the size of a real sheet.
        let facts = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        let across = [kCGImagePropertyPixelWidth, kCGImagePropertyPixelHeight].compactMap { facts?[$0] as? Double }.max() ?? 0
        let written = facts?[kCGImagePropertyDPIWidth] as? Double ?? 0
        let sheet = written > 0 ? across / written : 0
        let real = written >= 100 && (8...50).contains(sheet)
        return (flat, real ? written * Double(max(image.width, image.height)) / across : nil)
    }

    /// Read a word that nobody sees: macOS prepares its recognition of text at the first use after
    /// an installation, for nearly a minute, and the first plan would wait for it.
    static func prepare() async {
        await Task.detached(priority: .utility) {
            guard let context = try? canvas(400, 120) else { return }
            let word = NSAttributedString(string: "Plan 12", attributes: [.font: NSFont.systemFont(ofSize: 60)]) // not shown
            context.textPosition = CGPoint(x: 40, y: 40)
            CTLineDraw(CTLineCreateWithAttributedString(word), context)
            if let image = context.makeImage() { _ = read(image) }
        }.value
    }

    /// Text of an image, read on this Mac: level lines, then those that climb the page.
    private static func recognised(_ image: CGImage) -> [Word] {
        let (width, height) = (Double(image.width), Double(image.height))
        // The shape of the line tells which way it runs: a figure alone is higher than wide.
        let level = read(image).filter { $0.line.width > 0.8 * $0.line.height }
        var words = level.map { Word($0.text, $0.box) }
        if let context = try? canvas(image.height, image.width) {
            context.translateBy(x: 0, y: width)
            context.rotate(by: -.pi / 2)
            context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            if let turned = context.makeImage() {
                words += read(turned).filter { $0.line.width > 1.3 * $0.line.height }.map { word in
                    let box = word.box
                    return Word(word.text, CGRect(x: box.minY, y: height - box.maxX, width: box.height, height: box.width))
                }
            }
        }
        return words
    }

    /// The words of a picture, looked for at twice its size when it is small: those of a
    /// screenshot are hardly ten pixels high.
    private static func read(_ image: CGImage) -> [(text: String, box: CGRect, line: CGRect)] {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.recognitionLanguages = ["fr-FR"]
        request.usesLanguageCorrection = false
        let small = max(image.width, image.height) < 2600
        let large = small ? try? canvas(2 * image.width, 2 * image.height) : nil
        large?.draw(image, in: CGRect(x: 0, y: 0, width: 2 * image.width, height: 2 * image.height))
        try? VNImageRequestHandler(cgImage: large?.makeImage() ?? image).perform([request])
        let (width, height) = (Double(image.width), Double(image.height))
        // A doubtful word is kept when it reads as what plans say: a short name or an area.
        let expected = { (text: String) in
            text.wholeMatch(of: /(?i)w\.?[cс]\.?|\(?\d{1,3}[.,]\d{1,2}\s*m?.?\)?/) != nil
        }
        return (request.results ?? []).compactMap { $0.topCandidates(1).first }.filter { $0.confidence > 0.3 || expected($0.string) }.flatMap { line -> [(text: String, box: CGRect, line: CGRect)] in
            let place = { (part: Range<String.Index>) -> CGRect? in
                guard let box = try? line.boundingBox(for: part)?.boundingBox else { return nil }
                return CGRect(x: box.minX * width, y: (1 - box.maxY) * height, width: box.width * width, height: box.height * height)
            }
            guard let whole = place(line.string.startIndex..<line.string.endIndex) else { return [] }
            return line.string.split(separator: " ").compactMap { part in
                place(part.startIndex..<part.endIndex).map { (String(part), $0, whole) }
            }
        }
    }
}

private extension Word {
    init(_ text: String, _ box: CGRect) {
        self.init(text: text, low: box.origin, high: CGPoint(x: box.maxX, y: box.maxY))
    }
}
