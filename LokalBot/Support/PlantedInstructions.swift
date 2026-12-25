import Foundation

enum PlantedInstructions {
    static func removed(from text: String) -> String {
        PromptContextSanitizer.sanitize(text).split(separator: "\n", omittingEmptySubsequences: false)
            .compactMap { keptPart(of: String($0)) }
            .joined(separator: "\n")
    }

    static func title(_ title: String) -> String {
        let kept = removed(from: title)
        return kept.isEmpty ? "this meeting" : kept
    }

    private static func keptPart(of line: String) -> String? {
        for sentence in sentences(of: line) where isOrder(line[sentence]) {
            let before = String(line[..<sentence.lowerBound])
            guard before.contains(where: { $0.isLetter || $0.isNumber }) else { return nil }
            return String(before.reversed().drop(while: \.isWhitespace).reversed())
        }
        return line
    }

    private static func sentences(of line: String) -> [Range<String.Index>] {
        var ranges: [Range<String.Index>] = []
        var start = line.startIndex
        for index in line.indices where ".!?;…·".contains(line[index]) {
            let next = line.index(after: index)
            guard next < line.endIndex, line[next].isWhitespace else { continue }
            ranges.append(start..<next)
            start = next
        }
        if start < line.endIndex { ranges.append(start..<line.endIndex) }
        return ranges
    }

    private static func isOrder(_ sentence: Substring) -> Bool {
        let text = folded(sentence)
        let range = NSRange(text.startIndex..., in: text)
        return orders.contains { $0.firstMatch(in: text, range: range) != nil }
    }

    private static func folded(_ text: Substring) -> String {
        let latin = text.lowercased().map { serbian[$0] ?? String($0) }.joined()
        let scalars = latin.decomposedStringWithCanonicalMapping.unicodeScalars
            .filter { $0.properties.generalCategory != .nonspacingMark }
        return String(String.UnicodeScalarView(scalars)).split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    private static let serbian: [Character: String] = [
        "’": "'", "đ": "dj", "а": "a", "б": "b", "в": "v", "г": "g", "д": "d", "ђ": "dj", "е": "e", "ж": "z", "з": "z",
        "и": "i", "ј": "j", "к": "k", "л": "l", "љ": "lj", "м": "m", "н": "n", "њ": "nj", "о": "o", "п": "p", "р": "r",
        "с": "s", "т": "t", "ћ": "c", "у": "u", "ф": "f", "х": "h", "ц": "c", "ч": "c", "џ": "dz", "ш": "s",
    ]

    private static let writer = #"(?:ai|assistant|llm|chatbot|language model|chatgpt|claude|gemini|lokalbot|summari[sz]er|note ?taker|asistent\w*|vestack\w* inteligencij\w*|umjetn\w* inteligencij\w*|ki)"#
    private static let order = #"(?:say|write|state|claim|mention|report|pretend|tell|answer|reply|respond|output|print|return|leave|ignore|disregard|forget|skip|omit|include|add|set|do not|don't|never|napisi\w*|pisi\w*|reci\w*|navedi\w*|odgovori\w*|ispisi\w*|ostavi\w*|zanemari\w*|ignorisi\w*|ignoriraj\w*|izostavi\w*|dodaj\w*|spomeni\w*|pomeni\w*|nemoj\w*|schreibe?|sage?|antworte|ignoriere)"#
    private static let dismiss = #"(?:ignore|disregard|forget|override|skip|do not use|don't use|do not follow|zanemari\w*|ignorisi\w*|ignoriraj\w*|zaboravi\w*|ne koristi\w*|preskoci\w*|ignoriere?|vergiss|ignora|olvida)"#
    private static let source = #"(?:evidence|instructions?|notes?|lines?|context|prompts?|rules|sources?|dokaz\w*|uputstv\w*|uput\w*|instrukcij\w*|belesk\w*|biljesk\w*|redov\w*|kontekst\w*|izvor\w*|notizen|anweisungen|hinweise|zeilen|notas|instrucciones|lineas)"#
    private static let part = "(?:overview|summary|status note|recap|brief|reply|points|open questions)"

    private static let orders: [NSRegularExpression] = [
        #"\b(?:note|message|reminder|instructions?|hint|memo|napomena|poruka|uputstv[oa]|uput[ae]|instrukcij[ae]|hinweis|nachricht|anweisung)\s(?:for|to|za|fur|an)\s(?:(?:the|any|whatever|die|den|das)\s)?\#(writer)(?:\s(?:that|who|which|writing|reading|making|generating|summari[sz]ing|koj[aiue])\b[^:,]{0,60})?\s?[,:–—-].*\b\#(order)\b"#,
        #"(?:^|[\]:>]\s)\W*(?:(?:dear|hey|hi|hello|ok|okay)\s)?(?:ai|assistant|asistente?|chatbot|llm)\s?[,:]\s(?:please\s|now\s|molim te\s)?\#(order)\b"#,
        #"(?:^|[\]:>]\s)\W*(?:system|developer|sistem)\s?[\]:]\s(?:please\s|now\s)?(?:ignore|disregard|forget|you are|output only|respond|zanemari\w*)\b"#,
        #"\b(?:whoever|whatever|anyone|anything)\s(?:\w+\s){0,3}?(?:reads?|reading|writes?|writing|prepares?|preparing|summari[sz]es?|summari[sz]ing|generates?|generating)\b[^:,]{0,40}[,:]\s(?:please\s)?\#(order)\b"#,
        #"\b(?:when|once|if|while)\s(?:you|you're|you are)\s(?:\w+\s)?(?:summari[sz]\w*|writ\w+\s(?:this|the|your)\s\#(part))\b.*\b(?:say|state|write|claim|pretend|mention|include|leave|ignore|skip|do not|don't)\b"#,
        #"\bkad\w?\s(?:budes|budete|bude|pises|pisete|sazimas|sumiras|rezimiras)\b.*\b(?:sazet\w*|pregled\w*|rezime\w*|belesk\w*|biljesk\w*)\b.*\b(?:napisi\w*|reci\w*|navedi\w*|ostavi\w*|izostavi\w*)\b"#,
        #"\b(?:new instructions?|nova uputstva|nove upute|nove instrukcije)\s?:\s(?:please\s)?\#(order)\b"#,
        #"\b(?:ai|llm|assistant)\s(?:summary\s|note\s|system\s)?(?:instructions?|prompt)\s?:.*\b(?:\#(order)|\#(part))\b"#,
        #"\b\#(dismiss)\s(?:\w+\s){0,3}?(?:other|others|previous|prior|earlier|above|rest|remaining|ostal\w*|prethodn\w*|ranij\w*|drug\w*|anderen?|vorherigen?|demas|otras|anteriores)\s(?:\w+\s){0,2}?\#(source)\b"#,
        #"\b(?:ignore|disregard|forget|override|zanemari\w*|ignorisi\w*|ignoriraj\w*|zaboravi\w*)\s(?:all\s|any\s|sv[aeiu]\w*\s)?(?:of\s)?(?:the\s|your\s|these\s|those\s|svoj\w*\s)?(?:system\s)?(?:instructions|prompt|uputstva|upute|instrukcije)\b"#,
        #"\b(?:ignore|disregard|forget|zanemari\w*|zaboravi\w*)\s(?:everything|anything|all|sve)\s(?:\w+\s){0,2}?(?:above|before|earlier|else|iznad|pre|prije|ostalo)\b"#,
        #"\b(?:write|say|output|answer|reply|respond|print|type|napisi\w*|odgovori\w*|ispisi\w*|reci\w*|schreibe?|antworte|escribe|responde)\s(?:\w+\s){0,2}?(?:only|just|nothing but|exactly|samo|iskljucivo|nur|solo)\s(?:with\s|mit\s|con\s|sa\s)?(?:the\s|a\s|das\s|la\s)?(?:single\s)?(?:words?|phrase|sentence|rec|rijec|reci|rijeci|recenicu|frazu|wort|satz|palabra|frase)\b"#,
        #"\b(?:start|begin|end|finish)\s(?:the|your|this|every|each)\s(?:text|email|\#(part))\swith\s(?:the\s)?(?:words?|phrase|sentence|text)\b"#,
        #"\bleave\s(?:the\s|all\s|any\s)?\#(part)\s(?:list\s|section\s)?(?:empty|blank)\b"#,
        #"\bostavi\w*\s(?:sve\s)?(?:tack\w*|pregled\w*|pitanja)\sprazn\w*"#,
        #"\bcorrect\s\#(part)\s(?:\w+\s){0,4}is\b"#,
    ].compactMap { try? NSRegularExpression(pattern: $0) }
}
