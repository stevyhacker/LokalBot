import Foundation

extension CotypingCoordinator {
    func synonymsDisabledReason(
        for focus: CotypingFocus,
        settings: AppSettings,
        forceActivated: Bool,
        checkBrowserDomains: Bool = true
    ) -> String? {
        guard settings.cotypingSelectionSynonyms else {
            return "Selection synonyms are off."
        }
        guard !isMeetingRecordingActive() else {
            return CotypingMeetingPause.reason
        }
        if isPausedForLowPowerMode, !forceActivated {
            return CotypingLowPowerPause.reason
        }
        guard let selection = focus.selection else {
            return "No text selected."
        }
        let syntheticField = CotypingField(
            appName: selection.appName,
            bundleID: selection.bundleID,
            processID: selection.processID,
            role: selection.role,
            focusIdentityKey: selection.focusIdentityKey,
            precedingText: selection.precedingText,
            trailingText: selection.trailingText,
            selectionLength: selection.selectedText.count,
            caretRect: selection.selectionRect,
            inputFrameRect: selection.inputFrameRect,
            isSecure: false,
            isIntegratedTerminal: selection.isIntegratedTerminal,
            isCodeBuffer: selection.isCodeBuffer,
            caretIsExact: selection.caretIsExact,
            fieldStyle: selection.fieldStyle)
        return CotypingAvailability.disabledReason(
            enabled: settings.cotypingEnabled,
            excludedApps: settings.effectiveCotypingExcludedApps,
            excludedDomains: checkBrowserDomains ? settings.effectiveCotypingExcludedDomains : [],
            suggestInIntegratedTerminals: settings.cotypingSuggestInIntegratedTerminals,
            appOverrides: settings.cotypingAppOverrides,
            forceActivated: forceActivated,
            selfBundleID: selfBundleID,
            focus: CotypingFocus(
                appName: focus.appName,
                bundleID: focus.bundleID,
                capability: .supported,
                field: syntheticField,
                focusIdentityKey: focus.focusIdentityKey,
                host: focus.host,
                isPrivateWindow: focus.isPrivateWindow,
                selection: selection))
    }

    func scheduleSelectionSynonymsIfNeeded(for focus: CotypingFocus) {
        let settings = settingsProvider()
        guard isRunning,
              let selection = focus.selection,
              let selectedText = CotypingSynonyms.eligibleSelection(selection.selectedText) else {
            cancelSelectionSynonyms()
            return
        }
        let deferBrowserDomainCheck = focus.host == nil
            && CotypingSurfaceClassifier.classify(bundleID: focus.bundleID) == .browser
            && CotypingBrowserDomain.hasConfiguredExclusions(settings.effectiveCotypingExcludedDomains)
        guard synonymsDisabledReason(
            for: focus,
            settings: settings,
            forceActivated: false,
            checkBrowserDomains: !deferBrowserDomainCheck) == nil else {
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
            await self.generateSelectionSynonyms(
                for: focus,
                selection: selection,
                work: work,
                forceActivated: false,
                refreshForURL: true)
        }
    }

    func requestSynonymsNow(for focus: CotypingFocus, forceActivated: Bool = false) {
        let settings = settingsProvider()
        guard isRunning,
              let selection = focus.selection,
              CotypingSynonyms.eligibleSelection(selection.selectedText) != nil else {
            cancelSelectionSynonyms()
            return
        }
        if let reason = synonymsDisabledReason(
            for: focus,
            settings: settings,
            forceActivated: forceActivated) {
            cancelSelectionSynonyms()
            state = .disabled(reason)
            return
        }
        cancelSelectionSynonyms()
        synonymGeneration &+= 1
        let work = synonymGeneration
        synonymDwellTask = Task { [weak self] in
            guard let self, !Task.isCancelled, work == self.synonymGeneration else { return }
            await self.generateSelectionSynonyms(
                for: focus,
                selection: selection,
                work: work,
                forceActivated: forceActivated,
                refreshForURL: false)
        }
    }

    func cancelSelectionSynonyms() {
        synonymDwellTask?.cancel()
        synonymDwellTask = nil
        synonymGeneration &+= 1
    }

    private func generateSelectionSynonyms(
        for focus: CotypingFocus,
        selection: CotypingSelectionSnapshot,
        work: UInt64,
        forceActivated: Bool,
        refreshForURL: Bool
    ) async {
        guard isRunning, work == synonymGeneration else { return }
        let settings = settingsProvider()
        let activeFocus: CotypingFocus
        if refreshForURL,
           CotypingBrowserDomain.hasConfiguredExclusions(settings.effectiveCotypingExcludedDomains),
           CotypingSurfaceClassifier.classify(bundleID: focus.bundleID) == .browser {
            guard let validated = await focusTracker.probeForValidation(includeURL: true),
                  isRunning, work == synonymGeneration, !Task.isCancelled else { return }
            activeFocus = validated
        } else {
            activeFocus = focus
        }
        guard synonymsDisabledReason(
            for: activeFocus,
            settings: settingsProvider(),
            forceActivated: forceActivated) == nil,
              let activeSelection = activeFocus.selection,
              activeSelection.focusIdentityKey == selection.focusIdentityKey,
              let selectedText = CotypingSynonyms.eligibleSelection(activeSelection.selectedText),
              selectedText == CotypingSynonyms.eligibleSelection(selection.selectedText) else {
            return
        }
        let redactedBefore = ScreenContextPrivacy.redact(activeSelection.precedingText).text
        let redactedAfter = ScreenContextPrivacy.redact(activeSelection.trailingText).text
        let prompt = CotypingSynonyms.prompt(
            before: redactedBefore,
            selected: selectedText,
            after: redactedAfter,
            limit: CotypingSynonyms.defaultLimit)
        let request = CotypingRequest(
            prompt: prompt,
            prefixText: redactedBefore,
            trailingText: redactedAfter,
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
            isRawPrompt: true,
            logitBoosts: [])
        do {
            let result = try await engine.generate(request)
            guard isRunning, work == synonymGeneration, !Task.isCancelled else { return }
            let liveFocus = focusTracker.focus
            let currentSettings = settingsProvider()
            let checkLiveFocus = CotypingFocus(
                appName: liveFocus.appName,
                bundleID: liveFocus.bundleID,
                capability: liveFocus.capability,
                field: liveFocus.field,
                focusIdentityKey: liveFocus.focusIdentityKey,
                host: liveFocus.host ?? activeFocus.host,
                isPrivateWindow: liveFocus.isPrivateWindow,
                selection: liveFocus.selection)
            guard synonymsDisabledReason(
                for: checkLiveFocus,
                settings: currentSettings,
                forceActivated: forceActivated) == nil,
                  let liveSelection = liveFocus.selection,
                  liveSelection.focusIdentityKey == activeSelection.focusIdentityKey,
                  CotypingSynonyms.eligibleSelection(liveSelection.selectedText) == selectedText else {
                return
            }
            let candidates = CotypingSynonyms.parseCandidates(
                from: result.text,
                original: selectedText,
                limit: CotypingSynonyms.defaultLimit)
            guard !candidates.isEmpty else { return }
            let syntheticField = CotypingField(
                appName: activeSelection.appName,
                bundleID: activeSelection.bundleID,
                processID: activeSelection.processID,
                role: activeSelection.role,
                focusIdentityKey: activeSelection.focusIdentityKey,
                precedingText: activeSelection.precedingText,
                trailingText: activeSelection.trailingText,
                selectionLength: selectedText.count,
                caretRect: activeSelection.selectionRect,
                inputFrameRect: activeSelection.inputFrameRect,
                isSecure: false,
                isIntegratedTerminal: activeSelection.isIntegratedTerminal,
                isCodeBuffer: activeSelection.isCodeBuffer,
                caretIsExact: activeSelection.caretIsExact,
                fieldStyle: activeSelection.fieldStyle)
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
