// Contains code ported from Cotabby (https://github.com/FuJacob/cotabby),
// copyright the Cotabby authors, under the GNU AGPL v3.0
// (LICENSES/AGPL-3.0.txt). Modified for LokalBot since 23 June 2026.
// See THIRD_PARTY_NOTICES.md.

import Foundation

enum CotypingEmoji {
    struct Match: Equatable, Sendable {
        let typedLength: Int
        let glyph: String
        let shortcode: String
        var matchRange: Range<Int>?
    }

    static func match(trailing precedingText: String) -> Match? {
        matches(trailing: precedingText, limit: 1).first
    }

    static func matches(trailing precedingText: String, limit: Int = 5) -> [Match] {
        guard limit > 0, let token = scanTrailingToken(in: precedingText) else { return [] }
        if !token.closed, token.query.count < 2 { return [] }
        let hits = rankedMatches(for: token.query, exactOnly: token.closed, limit: limit)
        return hits.map { hit in
            Match(
                typedLength: token.typedLength,
                glyph: hit.glyph,
                shortcode: hit.shortcode,
                matchRange: hit.matchRange)
        }
    }

    static func trailingTokenLength(in precedingText: String) -> Int? {
        scanTrailingToken(in: precedingText)?.typedLength
    }

    private struct Token { let query: String; let typedLength: Int; let closed: Bool }

    private static func scanTrailingToken(in text: String) -> Token? {
        let chars = Array(text)
        guard !chars.isEmpty else { return nil }
        var end = chars.count
        var closed = false
        if chars[end - 1] == ":" {
            closed = true
            end -= 1
        }
        var start = end
        while start > 0, isNameCharacter(chars[start - 1]) { start -= 1 }
        let query = String(chars[start..<end])
        guard !query.isEmpty, start > 0, chars[start - 1] == ":" else { return nil }
        let colonIndex = start - 1
        if colonIndex > 0, !chars[colonIndex - 1].isWhitespace { return nil }
        return Token(query: query, typedLength: query.count + (closed ? 2 : 1), closed: closed)
    }

    private static func isNameCharacter(_ character: Character) -> Bool {
        character.isLetter || character.isNumber || character == "_" || character == "+" || character == "-"
    }

    private static func rankedMatches(
        for rawQuery: String,
        exactOnly: Bool,
        limit: Int
    ) -> [(glyph: String, shortcode: String, matchRange: Range<Int>?)] {
        let query = rawQuery.lowercased()
        var results: [(glyph: String, shortcode: String, matchRange: Range<Int>?)] = []
        var seen = Set<String>()
        func append(_ shortcode: String, _ glyph: String, _ range: Range<Int>?) {
            guard seen.insert(shortcode).inserted else { return }
            results.append((glyph, shortcode, range))
        }
        let resolved = synonyms[query] ?? query
        if let glyph = lookup(resolved) {
            let range = highlightRange(of: query, in: resolved) ?? (0..<resolved.count)
            append(resolved, glyph, range)
        }
        if let entry = catalog.first(where: { $0.0 == query }) {
            append(entry.0, entry.1, 0..<entry.0.count)
        }
        guard !exactOnly else { return Array(results.prefix(limit)) }
        for entry in catalog where entry.0.hasPrefix(query) {
            append(entry.0, entry.1, 0..<query.count)
            if results.count >= limit { return results }
        }
        for (alias, target) in synonyms.sorted(by: { $0.key < $1.key }) where alias.hasPrefix(query) {
            if let glyph = lookup(target) {
                append(target, glyph, highlightRange(of: query, in: target))
                if results.count >= limit { return results }
            }
        }
        for entry in catalog {
            guard let range = highlightRange(of: query, in: entry.0), range.lowerBound > 0 else { continue }
            append(entry.0, entry.1, range)
            if results.count >= limit { return results }
        }
        return results
    }

    private static func highlightRange(of query: String, in shortcode: String) -> Range<Int>? {
        guard !query.isEmpty, let range = shortcode.range(of: query) else { return nil }
        let start = shortcode.distance(from: shortcode.startIndex, to: range.lowerBound)
        let end = shortcode.distance(from: shortcode.startIndex, to: range.upperBound)
        return start..<end
    }

    private static func lookup(_ shortcode: String) -> String? {
        catalog.first { $0.0 == shortcode }?.1
    }

    private static let synonyms: [String: String] = [
        "thumbsup": "+1", "thumbsdown": "-1", "lol": "joy", "lmao": "rofl",
        "omg": "scream", "ty": "pray", "thanks": "pray", "love": "heart",
        "yes": "white_check_mark", "no": "x", "celebrate": "tada", "party": "tada",
        "congrats": "tada", "idea": "bulb", "done": "white_check_mark",
        "command": "cmd", "option": "opt", "alt": "opt", "control": "ctrl",
        "escape": "esc", "return": "ret", "enter": "ret", "delete": "del", "backspace": "del",
    ]

    static let catalog: [(String, String)] = [
        ("joy", "😂"), ("rofl", "🤣"), ("smile", "😄"), ("smiley", "😃"), ("grin", "😁"),
        ("laughing", "😆"), ("sweat_smile", "😅"), ("slightly_smiling_face", "🙂"),
        ("wink", "😉"), ("blush", "😊"), ("heart_eyes", "😍"), ("kissing_heart", "😘"),
        ("yum", "😋"), ("stuck_out_tongue", "😛"), ("stuck_out_tongue_winking_eye", "😜"),
        ("sunglasses", "😎"), ("nerd_face", "🤓"), ("thinking", "🤔"), ("neutral_face", "😐"),
        ("expressionless", "😑"), ("smirk", "😏"), ("unamused", "😒"), ("roll_eyes", "🙄"),
        ("grimacing", "😬"), ("relieved", "😌"), ("pensive", "😔"), ("sleepy", "😪"),
        ("sleeping", "😴"), ("mask", "😷"), ("sob", "😭"), ("cry", "😢"), ("disappointed", "😞"),
        ("worried", "😟"), ("confused", "😕"), ("fearful", "😨"), ("weary", "😩"),
        ("tired_face", "😫"), ("scream", "😱"), ("angry", "😠"), ("rage", "😡"),
        ("triumph", "😤"), ("flushed", "😳"), ("astonished", "😲"), ("open_mouth", "😮"),
        ("exploding_head", "🤯"), ("partying_face", "🥳"), ("pleading_face", "🥺"),
        ("cowboy_hat_face", "🤠"), ("smiling_imp", "😈"), ("skull", "💀"), ("ghost", "👻"),
        ("alien", "👽"), ("robot", "🤖"), ("poop", "💩"), ("clown_face", "🤡"),
        ("heart", "❤️"), ("orange_heart", "🧡"), ("yellow_heart", "💛"), ("green_heart", "💚"),
        ("blue_heart", "💙"), ("purple_heart", "💜"), ("black_heart", "🖤"), ("broken_heart", "💔"),
        ("two_hearts", "💕"), ("sparkling_heart", "💖"), ("heartpulse", "💗"), ("heartbeat", "💓"),
        ("cupid", "💘"), ("gift_heart", "💝"),
        ("+1", "👍"), ("-1", "👎"), ("ok_hand", "👌"), ("punch", "👊"), ("fist", "✊"),
        ("v", "✌️"), ("wave", "👋"), ("raised_hands", "🙌"), ("pray", "🙏"), ("clap", "👏"),
        ("muscle", "💪"), ("point_up", "☝️"), ("point_down", "👇"), ("point_left", "👈"),
        ("point_right", "👉"), ("handshake", "🤝"), ("writing_hand", "✍️"), ("nail_care", "💅"),
        ("fire", "🔥"), ("star", "⭐"), ("star2", "🌟"), ("sparkles", "✨"), ("zap", "⚡"),
        ("boom", "💥"), ("dizzy", "💫"), ("sweat_drops", "💦"), ("droplet", "💧"), ("dash", "💨"),
        ("100", "💯"), ("white_check_mark", "✅"), ("heavy_check_mark", "✔️"), ("x", "❌"),
        ("warning", "⚠️"), ("question", "❓"), ("exclamation", "❗"), ("eyes", "👀"), ("brain", "🧠"),
        ("tada", "🎉"), ("confetti_ball", "🎊"), ("balloon", "🎈"), ("gift", "🎁"),
        ("trophy", "🏆"), ("medal", "🏅"), ("crown", "👑"), ("gem", "💎"), ("rocket", "🚀"),
        ("bulb", "💡"), ("lock", "🔒"), ("key", "🔑"), ("mag", "🔍"),
        ("coffee", "☕"), ("beer", "🍺"), ("beers", "🍻"), ("pizza", "🍕"), ("hamburger", "🍔"),
        ("birthday", "🎂"), ("sunny", "☀️"), ("moon", "🌙"), ("rainbow", "🌈"),
        ("snowflake", "❄️"), ("dog", "🐶"), ("cat", "🐱"),
        ("musical_note", "🎵"), ("notes", "🎶"), ("calendar", "📅"), ("email", "📧"),
        ("phone", "📱"), ("computer", "💻"), ("checkered_flag", "🏁"),
        ("cmd", "⌘"), ("opt", "⌥"), ("shift", "⇧"), ("ctrl", "⌃"),
        ("esc", "⎋"), ("tab", "⇥"), ("ret", "↩"), ("del", "⌫"), ("capslock", "⇪"),
        ("up", "↑"), ("down", "↓"), ("left", "←"), ("right", "→"),
    ]
}
