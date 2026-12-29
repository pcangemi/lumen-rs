import AppKit
import SwiftUI

/// The languages of the app. It follows the Mac, unless the person chooses one in the menu.
///
/// Texts are written in French in the code; `texts/en.json` gives their English version, and the
/// build stops when one is missing.
enum Language: String, CaseIterable, Identifiable {
    case english = "en", french = "fr"
    var id: Self { self }

    static let current: Self = Bundle.main.preferredLocalizations.first == "fr" ? .french : .english

    /// How each one calls itself.
    var name: String {
        switch self {
        case .english: "English"
        case .french: "Français" // not shown otherwise
        }
    }
    var locale: Locale { Locale(identifier: self == .french ? "fr_FR" : "en_US") }

    /// Read by macOS when the app starts, for its own menus and panels too.
    func keep() { UserDefaults.standard.set([rawValue], forKey: "AppleLanguages") }

    /// Speak it from the next launch on, and offer to start again now.
    @MainActor func choose() {
        guard self != .current else { return }
        keep()
        let alert = NSAlert()
        alert.messageText = tr("Relancer Lumen pour changer de langue ?")
        alert.informativeText = tr("La langue change au prochain lancement.")
        alert.addButton(withTitle: tr("Relancer"))
        alert.addButton(withTitle: tr("Plus tard"))
        if alert.runModal() == .alertFirstButtonReturn { Self.startAgain() }
    }
    @MainActor static func startAgain() {
        Delegate.startsAgain = true
        NSApp.terminate(nil)
    }
}

/// A text of the code in the language of the person, where SwiftUI does not translate by itself.
func tr(_ text: String.LocalizationValue) -> String { String(localized: text, locale: Language.current.locale) }

extension String {
    /// A name that plans keep in French, such as `Chambre 2`, as the person reads it.
    var said: String { said(levels: 1) }
    /// The title of a home depends on its number of levels.
    func said(levels: Int) -> String {
        if Language.current == .french { return self }
        guard let text = lumen_said(self, levels) else { return self }
        defer { lumen_free(text) }
        return String(cString: text)
    }
    /// With the apostrophe of books rather than that of keyboards.
    var typeset: String { replacing("'", with: "\u{2019}") }
}
