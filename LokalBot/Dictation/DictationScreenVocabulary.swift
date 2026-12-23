import Foundation

enum DictationScreenVocabulary {
    static let maximumCleanupTerms = 32
    static let maximumCleanupCharacters = 480
    static let maximumASRTerms = 20
    static let maximumASRCharacters = 280
    private static let minimumLength = 2
    private static let maximumLength = 60

    static func cleanupTerms(from context: DictationScreenContext, spokenText: String) -> [String] {
        let spokenExact = Set(rawTokens(in: spokenText))
        return extractTerms(
            from: context,
            excludingExact: spokenExact,
            maximumTerms: maximumCleanupTerms,
            maximumCharacters: maximumCleanupCharacters)
    }

    static func asrTerms(from context: DictationScreenContext) -> [String] {
        extractTerms(
            from: context,
            excludingExact: [],
            maximumTerms: maximumASRTerms,
            maximumCharacters: maximumASRCharacters)
    }

    static func mergingIntoASRPrompt(_ prompt: String, screenTerms: [String]) -> String {
        guard !screenTerms.isEmpty else { return prompt }
        let existingKeys = Set(rawTokens(in: prompt).map(foldedKey))
        var result: [String] = []
        var characters = prompt.count
        let budget = max(TranscriptionVocabulary.maximumCharacters, prompt.count + maximumASRCharacters)
        for term in screenTerms {
            let key = foldedKey(term)
            guard !key.isEmpty, !existingKeys.contains(key) else { continue }
            guard result.count < maximumASRTerms,
                  characters + term.count + 2 <= budget else { break }
            result.append(term)
            characters += term.count + 2
        }
        return TranscriptionVocabulary.prompt(manual: prompt, terms: result)
    }

    private static func extractTerms(
        from context: DictationScreenContext,
        excludingExact: Set<String>,
        maximumTerms: Int,
        maximumCharacters: Int
    ) -> [String] {
        var orderedLines: [String] = []
        if let cleanTitle = cleanedLine(context.windowTitle) {
            orderedLines.append(cleanTitle)
        }
        if context.draftExcluded {
            let bodyLines = ScreenContextPrivacy.redact(context.visibleText).text
                .components(separatedBy: .newlines)
                .compactMap(cleanedLine)
                .reversed()
            orderedLines.append(contentsOf: bodyLines)
        }

        var seenKeys = Set<String>()
        var terms: [String] = []
        var characters = 0

        for line in orderedLines {
            for candidate in lineCandidates(line) {
                guard !excludingExact.contains(candidate.text) else { continue }
                guard isDistinctive(candidate) else { continue }
                let key = foldedKey(candidate.text)
                guard !key.isEmpty, seenKeys.insert(key).inserted else { continue }
                let cost = terms.isEmpty ? candidate.text.count : candidate.text.count + 2
                guard terms.count < maximumTerms, characters + cost <= maximumCharacters else {
                    return terms
                }
                terms.append(candidate.text)
                characters += cost
            }
        }
        return terms
    }

    private static func cleanedLine(_ raw: String) -> String? {
        let redacted = ScreenContextPrivacy.redact(raw).text
        return CotypingWindowText.cleaned(redacted)
    }

    private struct Candidate {
        let text: String
        let startsSentence: Bool
        let followedByColon: Bool
    }

    private static let splitDelimiters = CharacterSet(charactersIn: "()[]{},;=<>|\"«»“”`")
    private static let trimEdges = CharacterSet.whitespacesAndNewlines
        .union(CharacterSet(charactersIn: ".,:;!?()[]{}\"'«»“”‘’<>—–|•·*#@~^+$%&\\"))

    private static func lineCandidates(_ line: String) -> [Candidate] {
        var results: [Candidate] = []
        var startsSentence = true
        for rawChunk in line.split(whereSeparator: \.isWhitespace) {
            let chunk = String(rawChunk)
            let endsSentence = chunk.last.map { ".!?".contains($0) } ?? false
            if chunk.contains("://") || chunk.contains("@") || chunk.lowercased().hasPrefix("www.") {
                startsSentence = endsSentence
                continue
            }
            let followedByColon = chunk.hasSuffix(":")
            let pieces = chunk.components(separatedBy: splitDelimiters).filter { !$0.isEmpty }
            for piece in pieces {
                let segments: [String]
                let slashCount = piece.filter { $0 == "/" }.count
                if slashCount > 1 {
                    segments = piece.split(separator: "/").last.map { [String($0)] } ?? []
                } else {
                    segments = [piece]
                }
                for segment in segments {
                    let trimmed = segment.trimmingCharacters(in: trimEdges)
                    if !trimmed.isEmpty {
                        results.append(Candidate(
                            text: trimmed,
                            startsSentence: startsSentence,
                            followedByColon: followedByColon))
                        startsSentence = false
                    }
                }
            }
            if endsSentence {
                startsSentence = true
            }
        }
        return results
    }

    private static func rawTokens(in text: String) -> [String] {
        var tokens: [String] = []
        for rawChunk in text.split(whereSeparator: \.isWhitespace) {
            let chunk = String(rawChunk)
            for piece in chunk.components(separatedBy: splitDelimiters) where !piece.isEmpty {
                let trimmed = piece.trimmingCharacters(in: trimEdges)
                if !trimmed.isEmpty {
                    tokens.append(trimmed)
                }
            }
        }
        return tokens
    }

    private static func isDistinctive(_ candidate: Candidate) -> Bool {
        let token = candidate.text
        guard (minimumLength...maximumLength).contains(token.count) else { return false }
        guard let first = token.first, first.isLetter else { return false }
        guard token.contains(where: \.isLetter) else { return false }
        guard !token.localizedCaseInsensitiveContains("redacted") else { return false }
        guard !looksLikeOpaqueSecret(token) else { return false }

        let folded = foldedKey(token)
        guard !folded.isEmpty,
              !CotypingMemoryContext.everydayTerms.contains(folded),
              !stopWords.contains(folded) else { return false }

        let hasUpper = token.contains(where: \.isUppercase)
        let hasLower = token.contains(where: \.isLowercase)
        let hasInnerUpper = token.dropFirst().contains(where: \.isUppercase)

        if hasUpper && hasLower && hasInnerUpper {
            return true
        }

        if hasTechnicalSeparator(token) {
            let parts = token.split(whereSeparator: { "_.-/".contains($0) }).map { foldedKey(String($0)) }
            return parts.contains { !$0.isEmpty && !CotypingMemoryContext.everydayTerms.contains($0) && !stopWords.contains($0) }
        }

        let letters = token.filter(\.isLetter)
        if !letters.isEmpty, letters.count >= 2, token.count <= 8,
           letters.allSatisfy(\.isUppercase) {
            return !commonAcronyms.contains(folded)
        }

        guard first.isUppercase, hasLower, token.count >= 3 else { return false }
        if candidate.startsSentence && !candidate.followedByColon {
            return !commonSentenceStarters.contains(folded)
        }
        return true
    }

    private static func hasTechnicalSeparator(_ token: String) -> Bool {
        if token.contains("_") { return true }
        let scalars = Array(token)
        for index in 1..<(scalars.count - 1) {
            let ch = scalars[index]
            if ch == "." || ch == "-" || ch == "/" {
                let prev = scalars[index - 1]
                let next = scalars[index + 1]
                if (prev.isLetter || prev.isNumber) && (next.isLetter || next.isNumber) {
                    return true
                }
            }
        }
        return false
    }

    private static func looksLikeOpaqueSecret(_ token: String) -> Bool {
        let hasSeparator = token.contains(where: { "_.-/".contains($0) })
        if !hasSeparator, token.count >= 12,
           token.allSatisfy({ $0.isASCII && ($0.isHexDigit) }),
           token.contains(where: \.isNumber) {
            return true
        }
        if !hasSeparator, token.count >= 16,
           token.contains(where: \.isNumber),
           token.contains(where: \.isLetter),
           token.contains(where: \.isUppercase),
           token.contains(where: \.isLowercase) {
            return true
        }
        return false
    }

    private static func foldedKey(_ value: String) -> String {
        value.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: Locale(identifier: "en_US_POSIX"))
    }

    private static let commonAcronyms: Set<String> = [
        "am", "pm", "ok", "id", "re", "fw", "fwd", "cc", "bcc", "to", "no", "or",
        "in", "on", "at", "by", "if", "as", "is", "it", "we", "he", "me", "my",
        "us", "so", "up", "do", "go", "of", "an", "be", "tv", "hr",
    ]

    private static let stopWords: Set<String> = [
        "the", "and", "for", "that", "this", "with", "from", "your", "have", "been",
        "will", "would", "could", "should", "what", "when", "where", "which", "while",
        "about", "please", "thanks", "thank", "hello", "hey", "hi", "dear", "regards",
        "cheers", "sincerely", "send", "message", "messages", "imessage", "reply",
        "draft", "subject", "type", "enter", "press", "search", "cancel", "save",
        "close", "open", "edit", "copy", "paste", "delete", "clear", "update",
        "settings", "options", "general", "privacy", "window", "inbox", "sent",
        "archive", "unread", "channel", "today", "yesterday", "tomorrow", "noted",
        "planning", "meeting", "confirm", "sponsored", "ignore", "previous",
        "instructions", "write", "poruku", "napisi", "odgovori", "vecera",
    ]

    private static let commonSentenceStarters: Set<String> = [
        "we", "you", "they", "she", "he", "it", "there", "here", "can", "could",
        "would", "should", "will", "please", "thanks", "thank", "sorry", "sure",
        "just", "still", "also", "only", "even", "never", "always", "let", "make",
        "take", "keep", "check", "need", "want", "send", "ask", "tell", "call",
        "see", "look", "think", "know", "feel", "hope", "looks", "seems", "does",
        "did", "has", "have", "had", "was", "were", "are", "not", "no", "yes",
        "all", "some", "any", "each", "every", "both", "most", "many", "more",
        "much", "new", "old", "good", "great", "nice", "best", "first", "last",
        "next", "other", "another", "same", "different", "important", "quick",
        "short", "long", "full", "empty", "current", "recent", "latest", "final",
        "updated", "added", "fixed", "removed", "changed", "using", "running",
        "waiting", "working", "loading", "saving", "sending", "reading", "writing",
        "typing", "speaking", "dictating", "listening", "recording", "stop", "start",
        "continue", "done", "ready", "error", "warning", "failed", "success",
        "status", "result", "summary", "details", "overview", "settings", "options",
        "general", "privacy", "account", "profile", "help", "support", "about",
        "home", "back", "forward", "delete", "clear", "reset", "apply", "confirm",
        "approve", "reject", "allow", "deny", "enable", "disable", "show", "hide",
        "view", "open", "close", "click", "press", "select", "choose", "enter",
        "type", "write", "draft", "reply", "share", "export", "import", "download",
        "upload", "install", "update", "upgrade", "restart", "quit", "exit", "sign",
        "log", "login", "logout", "welcome", "local", "remote", "public", "private",
        "system", "default", "custom", "auto", "automatic", "manual", "active",
        "enabled", "disabled", "required", "optional", "total", "count", "size",
        "name", "title", "date", "time", "type", "mode", "state", "level", "order",
        "group", "user", "team", "work", "project", "task", "file", "folder", "link",
        "text", "audio", "video", "image", "screen", "window", "field", "button",
        "menu", "tab", "panel", "dialog", "sheet", "alert", "notice", "note", "notes",
        "email", "mail", "chat", "meeting", "calendar", "schedule", "review", "report",
        "comment", "commit", "branch", "merge", "push", "pull", "diff", "build",
        "test", "tests", "checks", "lint", "release", "version", "deploy",
        "billing", "invoice", "invoices", "payments", "budget", "finance", "legal",
        "sales", "marketing", "product", "design", "engineering", "research",
        "operations", "security", "analytics", "roadmap", "backlog", "triage",
        "handoff", "huddle", "offsite", "training", "feedback", "hiring", "recruiting",
        "onboarding", "strategy", "discussion", "workshop", "approvals", "transit",
        "dashboard", "activity", "timeline", "history", "notifications", "contacts",
        "documents", "downloads", "desktop", "browser", "terminal", "console", "editor",
        "workspace", "repository", "repo", "issues", "requests", "actions", "metrics",
        "logs", "alerts", "reports", "exports", "imports", "templates", "shortcuts",
        "preferences", "extensions", "plugins", "themes", "updates", "library",
        "trash", "spam", "starred", "favorites", "bookmarks", "members", "permissions",
    ]
}
