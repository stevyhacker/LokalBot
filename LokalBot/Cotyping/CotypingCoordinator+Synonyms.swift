import Foundation

extension CotypingCoordinator {
    func scheduleSelectionSynonymsIfNeeded(for focus: CotypingFocus) {
        let settings = settingsProvider()
        guard isRunning,
              settings.cotypingSelectionSynonyms,
              !isMeetingRecordingActive(),
              !isPausedForLowPowerMode,
              let selection = focus.selection,
              let selectedText = CotypingSynonyms.eligibleSelection(selection.selectedText) else {
            cancelSelectionSynonyms()
            return
        }
        guard CotypingAvailability.disabledReason(
            enabled: settings.cotypingEnabled,
            excludedApps: settings.cotypingExcludedAppList,
            excludedDomains: settings.cotypingExcludedDomainList,
            suggestInIntegratedTerminals: settings.cotypingSuggestInIntegratedTerminals,
            appOverrides: settings.cotypingAppOverrides,
            selfBundleID: selfBundleID,
            focus: CotypingFocus(
                appName: focus.appName,
                bundleID: focus.bundleID,
                capability: .supported,
                field: nil,
                focusIdentityKey: focus.focusIdentityKey,
                host: focus.host,
                isPrivateWindow: focus.isPrivateWindow,
                selection: selection)) == nil else {
            cancelSelectionSynonyms()
            return
        }
        if let current = session,
           case .synonym(let shownSelected) = current.kind,
           shownSelected == selectedText,
           current.field.focusIdentityKey == selection.focusIdentityKey {
            return
        }
        cancelSelectionSynonyms()
        synonymGeneration &+= 1
        let work = synonymGeneration
        let delayMs = max(
            CotypingSynonyms.minimumDelayMs,
            min(CotypingSynonyms.maximumDelayMs, settings.cotypingSelectionSynonymsDelayMs))
        synonymDwellTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(delayMs))
            guard let self, !Task.isCancelled, work == self.synonymGeneration else { return }
            await self.generateSelectionSynonyms(for: selection, work: work)
        }
    }

    func requestSynonymsNow(for selection: CotypingSelectionSnapshot) {
        cancelSelectionSynonyms()
        synonymGeneration &+= 1
        let work = synonymGeneration
        synonymDwellTask = Task { [weak self] in
            guard let self, !Task.isCancelled, work == self.synonymGeneration else { return }
            await self.generateSelectionSynonyms(for: selection, work: work)
        }
    }

    func cancelSelectionSynonyms() {
        synonymDwellTask?.cancel()
        synonymDwellTask = nil
        synonymGeneration &+= 1
    }

    private func generateSelectionSynonyms(
        for selection: CotypingSelectionSnapshot,
        work: UInt64
    ) async {
        guard isRunning, work == synonymGeneration else { return }
        guard let selectedText = CotypingSynonyms.eligibleSelection(selection.selectedText) else { return }
        let prompt = CotypingSynonyms.prompt(
            before: selection.precedingText,
            selected: selectedText,
            after: selection.trailingText,
            limit: CotypingSynonyms.defaultLimit)
        let request = CotypingRequest(
            prompt: prompt,
            prefixText: selection.precedingText,
            trailingText: selection.trailingText,
            isMultiLine: true,
            maxTokens: 48,
            maxWords: 20,
            temperature: 0.3,
            topP: 0.85,
            topK: 30,
            minP: 0.05,
            repeatPenalty: 1.1,
            seed: config.seed,
            generation: generation,
            currentWordOnly: false,
            useSmartQuotes: false,
            logitBoosts: [])
        do {
            let result = try await engine.generate(request)
            guard isRunning, work == synonymGeneration, !Task.isCancelled else { return }
            guard let liveSelection = focusTracker.focus.selection,
                  liveSelection.focusIdentityKey == selection.focusIdentityKey,
                  CotypingSynonyms.eligibleSelection(liveSelection.selectedText) == selectedText else {
                return
            }
            let candidates = CotypingSynonyms.parseCandidates(
                from: result.text,
                original: selectedText,
                limit: CotypingSynonyms.defaultLimit)
            guard !candidates.isEmpty else { return }
            let syntheticField = CotypingField(
                appName: selection.appName,
                bundleID: selection.bundleID,
                processID: selection.processID,
                role: selection.role,
                focusIdentityKey: selection.focusIdentityKey,
                precedingText: selection.precedingText,
                trailingText: selection.trailingText,
                selectionLength: selectedText.count,
                caretRect: selection.selectionRect,
                inputFrameRect: selection.inputFrameRect,
                isSecure: false,
                caretIsExact: selection.caretIsExact,
                fieldStyle: selection.fieldStyle)
            let pickerItems = candidates.map { word in
                CotypingPickerItem(label: word, insertion: word)
            }
            var newSession = CotypingSession(
                field: syntheticField,
                fullText: candidates[0],
                kind: .synonym(selectedText: selectedText))
            newSession.pickerItems = pickerItems
            presentPicker(newSession, items: pickerItems)
        } catch {
            return
        }
    }
}
