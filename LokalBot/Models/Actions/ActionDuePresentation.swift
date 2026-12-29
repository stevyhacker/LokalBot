import Foundation

enum ActionDuePresentation {
    static func date(_ phrase: String?, spokenAt: Date) -> Date? {
        ActionDueResolver.resolve(phrase, spokenAt: spokenAt)
    }

    static func isExplicitDate(_ phrase: String) -> Bool {
        phrase.trimmingCharacters(in: .whitespacesAndNewlines)
            .range(of: #"^\d{4}-\d{2}-\d{2}$"#, options: .regularExpression) != nil
    }
}
