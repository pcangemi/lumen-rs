import Foundation

struct EngineError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

struct Nothing: Codable {}

/// The renderer, linked in the app. Its commands take and give JSON, and block until they are done.
enum Engine {
    private static let direct = DispatchQueue(label: "lumen.engine", qos: .userInitiated, attributes: .concurrent)
    /// Drawings for the cards of a list, few at a time: the page that someone waits for goes first.
    private static let patient: OperationQueue = {
        let queue = OperationQueue()
        queue.maxConcurrentOperationCount = 2
        queue.qualityOfService = .utility
        return queue
    }()

    private struct Answer<T: Decodable>: Decodable {
        let value: T?
        let error: String?
    }

    static func open(resources: URL?, data: URL) throws {
        let _: Nothing? = try read(lumen_open(resources?.path, data.path, Language.current.rawValue))
    }

    /// Runs a command and gives its value, or nil when it has none.
    static func ask<T: Decodable>(_ command: String, _ input: some Encodable = Nothing(), patient waits: Bool = false) async throws -> T? {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        let text = String(decoding: try encoder.encode(input), as: UTF8.self)
        return try await withCheckedThrowingContinuation { done in
            // Without an activity, macOS all but stops an app whose window is behind another one.
            let work: @Sendable () -> Void = {
                ProcessInfo.processInfo.performActivity(options: .userInitiatedAllowingIdleSystemSleep, reason: tr("Lumen prépare un logement")) {
                    done.resume(with: Result { try read(lumen_call(command, text)) as T? })
                }
            }
            if waits { patient.addOperation(work) } else { direct.async(execute: work) }
        }
    }

    static func call<T: Decodable>(_ command: String, _ input: some Encodable = Nothing(), patient: Bool = false) async throws -> T {
        guard let value: T = try await ask(command, input, patient: patient) else {
            throw EngineError(message: tr("Lumen n’a rien répondu"))
        }
        return value
    }

    static func run(_ command: String, _ input: some Encodable = Nothing()) async throws {
        let _: Nothing? = try await ask(command, input)
    }

    /// Runs commands in the order they are given, without waiting for them.
    static func tell(_ command: String, _ input: some Encodable, or failed: @escaping @Sendable (Error) -> Void) {
        guard let data = try? JSONEncoder().encode(input) else { return }
        let text = String(decoding: data, as: UTF8.self)
        orders.async { do { let _: Nothing? = try read(lumen_call(command, text)) } catch { failed(error) } }
    }
    private static let orders = DispatchQueue(label: "lumen.orders", qos: .userInteractive)

    /// The photograph under way, as it is now.
    static func preview() -> Data? {
        var length = 0
        guard let bytes = lumen_preview(&length) else { return nil }
        defer { lumen_free_bytes(bytes, length) }
        return Data(bytes: bytes, count: length)
    }

    private static func read<T: Decodable>(_ reply: UnsafeMutablePointer<CChar>?) throws -> T? {
        guard let reply else { throw EngineError(message: tr("Lumen n’a rien répondu")) }
        defer { lumen_free(reply) }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let answer = try decoder.decode(Answer<T>.self, from: Data(bytes: reply, count: strlen(reply)))
        if let error = answer.error { throw EngineError(message: error.typeset) }
        return answer.value
    }
}
