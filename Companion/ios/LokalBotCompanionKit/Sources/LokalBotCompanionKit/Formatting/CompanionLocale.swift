import Foundation

extension Locale {
    public static var companion: Locale {
        let current = Locale.current
        let resolved = current.writtenInAppScript
        return resolved == current ? .autoupdatingCurrent : resolved
    }

    var writtenInAppScript: Locale {
        guard ["sr", "cnr"].contains(language.languageCode?.identifier) else { return self }
        var components = Locale.Components(locale: self)
        components.languageComponents.languageCode = "sr"
        components.languageComponents.script = .latin
        return Locale(components: components)
    }
}
