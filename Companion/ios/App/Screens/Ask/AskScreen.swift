import LokalBotCompanionKit
import SwiftUI

struct AskSplit: View {
    @Environment(CompanionSession.self) private var session
    @Environment(AppNavigator.self) private var navigator
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.horizontalSizeClass) private var sizeClass
    @State private var model = AskModel()
    @State private var compactColumn = NavigationSplitViewColumn.detail
    @State private var handledRequest = 0
    @FocusState private var composerFocused: Bool

    var body: some View {
        NavigationSplitView(preferredCompactColumn: $compactColumn) {
            ConversationList(model: model) { compactColumn = .detail }
                .environment(\.isListColumn, sizeClass == .regular)
        } detail: {
            NavigationStack {
                AskConversationView(model: model, composerFocused: $composerFocused)
                    .companionDestinations()
            }
        }
        .task(id: session.askRevision) { await model.load(session) }
        .task(id: session.revision) { await model.loadSubjects(session) }
        .task(id: model.scope) { await model.nameScope(session) }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { Task { await model.resumeWaiting(session) } }
        }
        .onAppear(perform: consumeRequests)
        .onChange(of: navigator.newQuestionRequest) { consumeRequests() }
    }

    private func consumeRequests() {
        if navigator.newQuestionRequest != handledRequest {
            handledRequest = navigator.newQuestionRequest
            model.newConversation(scope: navigator.askScope)
            model.draft = navigator.askDraft ?? ""
            navigator.askScope = nil
            navigator.askDraft = nil
            compactColumn = .detail
            composerFocused = true
        }
        if let question = navigator.demoQuestion {
            navigator.demoQuestion = nil
            model.newConversation()
            model.draft = question
            Task { await model.submit(session) }
        }
    }
}

struct ConversationList: View {
    @Environment(CompanionSession.self) private var session
    let model: AskModel
    let onOpen: () -> Void

    var body: some View {
        @Bindable var model = model
        List(selection: $model.currentID) {
            ForEach(model.conversations.filter { !$0.turns.isEmpty }) { conversation in
                VStack(alignment: .leading, spacing: 3) {
                    Text(conversation.title)
                        .font(LBTokens.Typography.body.weight(.medium))
                        .lineLimit(2)
                    HStack(spacing: 6) {
                        Text(LBFormat.current.ago(conversation.updatedAt, now: Date()))
                        if conversation.turns.count > 1 {
                            Text(verbatim: "· \(String(localized: "\(conversation.turns.count) questions"))")
                        }
                        if conversation.turns.contains(where: { $0.state == .queued }) {
                            Label("Waiting for your computer", systemImage: "clock")
                                .labelStyle(.titleAndIcon)
                                .foregroundStyle(LBTokens.Palette.attentionText)
                        } else if conversation.turns.contains(where: { $0.state == .waiting }) {
                            Label("Your computer is answering", systemImage: "arrow.triangle.2.circlepath")
                                .labelStyle(.titleAndIcon)
                                .foregroundStyle(LBTokens.Palette.accentText)
                        }
                    }
                    .font(LBTokens.Typography.caption)
                    .foregroundStyle(LBTokens.Palette.supporting)
                    .lineLimit(1)
                }
                .padding(.vertical, 3)
                .tag(conversation.id)
                .listColumnRow(isSelected: model.currentID == conversation.id)
            }
        }
        .listStyle(.plain)
        .listColumnSurface()
        .tint(Brand.tealFill)
        .overlay {
            if model.loaded && !model.conversations.contains(where: { !$0.turns.isEmpty }) {
                ContentUnavailableView("No questions yet", systemImage: "sparkle.magnifyingglass",
                                       description: Text("Questions you ask and their answers stay on this device."))
            }
        }
        .navigationTitle("Conversations")
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button {
                    model.newConversation()
                    onOpen()
                } label: {
                    Label("New question", systemImage: "square.and.pencil")
                }
            }
        }
        .onChange(of: model.currentID) { _, id in if id != nil { onOpen() } }
    }
}

struct AskConversationView: View {
    @Environment(CompanionSession.self) private var session
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let model: AskModel
    var composerFocused: FocusState<Bool>.Binding
    @State private var citationTarget: MeetingRoute?
    @State private var followsAnswer = true

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 22) {
                    if let turns = model.current?.turns, !turns.isEmpty {
                        ForEach(Array(turns.enumerated()), id: \.element.id) { index, turn in
                            AskTurnView(turn: turn, isFirst: index == 0, model: model, citationTarget: $citationTarget)
                                .id(turn.id)
                        }
                    } else {
                        AskEmptyState(model: model, composerFocused: composerFocused)
                    }
                    Color.clear.frame(height: 1).id("end")
                }
                .padding(.horizontal, 20)
                .padding(.top, 16)
                .padding(.bottom, 24)
                .frame(maxWidth: LBTokens.Spacing.readingMaxWidth, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
            .onScrollPhaseChange { _, phase in
                if phase == .tracking || phase == .interacting { followsAnswer = false }
            }
            .onChange(of: model.current?.turns.last?.answer) {
                guard followsAnswer else { return }
                withAnimation(WorkspaceMotion.animation(.autoScroll, reduceMotion: reduceMotion)) {
                    proxy.scrollTo("end", anchor: .bottom)
                }
            }
            .onChange(of: model.current?.turns.count) {
                followsAnswer = true
                proxy.scrollTo("end", anchor: .bottom)
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            AskComposer(model: model, focused: composerFocused)
        }
        .navigationTitle("Ask")
        .navigationBarTitleDisplayMode(.inline)
        .navigationDestination(item: $citationTarget) { route in
            MeetingDetailScreen(meetingID: route.id, focus: route.offset)
        }
    }
}

struct AskEmptyState: View {
    @Environment(CompanionSession.self) private var session
    let model: AskModel
    var composerFocused: FocusState<Bool>.Binding

    var body: some View {
        VStack(spacing: 14) {
            IconTile(systemImage: "sparkle.magnifyingglass", size: 52)
            Text("Ask your work memory")
                .font(LBTokens.Typography.pageTitle)
                .multilineTextAlignment(.center)
            Text(session.mode == .sample
                 ? "In the sample library, answers come from its sample meetings."
                 : "\(session.macName.prefix(1).uppercased() + session.macName.dropFirst()) answers from your meetings, digests and Timeline, and sends the answer here with its sources.")
                .font(LBTokens.Typography.body)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 420)
            if session.manifest?.askEnabled == false {
                Text("Your computer isn't answering questions from devices. Turn it on in LokalBot Settings → Phones & tablets on your computer.")
                    .workspaceTextRole(.warning)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 420)
            }
            VStack(spacing: 8) {
                ForEach(AskModel.suggestions(for: session.mode, subjects: model.subjects, scope: model.scope), id: \.self) { suggestion in
                    Button {
                        model.draft = suggestion
                        Task { await model.submit(session) }
                    } label: {
                        HStack {
                            Text(suggestion).foregroundStyle(Color.primary).multilineTextAlignment(.leading)
                            Spacer(minLength: 8)
                            Image(systemName: "arrow.up.circle.fill").foregroundStyle(Brand.teal)
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 11)
                        .frame(maxWidth: 420)
                        .background(LBTokens.Palette.chipFill, in: RoundedRectangle(cornerRadius: LBTokens.Radius.control, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .lbHoverEffect()
                }
            }
            .padding(.top, 6)
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 40)
    }
}

struct AskComposer: View {
    @Environment(CompanionSession.self) private var session
    let model: AskModel
    var focused: FocusState<Bool>.Binding

    var body: some View {
        @Bindable var model = model
        VStack(alignment: .leading, spacing: 8) {
            if let scope = model.scopeTitle {
                HStack(spacing: 6) {
                    Text("Asking about \(scope)")
                        .font(LBTokens.Typography.secondary)
                        .workspaceSupportingForeground()
                        .lineLimit(1)
                    Button {
                        model.clearScope()
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                    }
                    .buttonStyle(.workspaceLink)
                    .accessibilityLabel("Ask about everything")
                }
                .padding(.horizontal, 6)
            }
            HStack(alignment: .bottom, spacing: 4) {
                TextField("Question", text: $model.draft,
                          prompt: Text("Ask about your work…").foregroundStyle(LBTokens.Palette.supporting), axis: .vertical)
                    .font(LBTokens.Typography.body)
                    .lineLimit(1...5)
                    .padding(.vertical, 6)
                    .frame(minHeight: 44)
                    .focused(focused)
                    .submitLabel(.send)
                    .onSubmit(send)
                    .accessibilityLabel("Question")
                DictationButton(initial: model.draft) { model.draft = $0 }
                    .labelStyle(.iconOnly)
                    .frame(width: 44, height: 44)
                Button {
                    if model.isAnswering { model.stop() } else { send() }
                } label: {
                    Image(systemName: model.isAnswering ? "stop.circle.fill" : "arrow.up.circle.fill")
                        .font(.system(size: 30))
                        .foregroundStyle(model.isAnswering || model.canSubmit ? Brand.tealFill : LBTokens.Palette.supporting.opacity(0.4))
                        .contentTransition(.symbolEffect(.replace))
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(!model.isAnswering && !model.canSubmit)
                .keyboardShortcut(model.isAnswering ? KeyboardShortcut(".", modifiers: .command) : KeyboardShortcut(.return, modifiers: .command))
                .accessibilityLabel(model.isAnswering ? "Stop" : "Ask")
            }
            .padding(.leading, 16)
            .padding(.trailing, 4)
            .padding(.vertical, 2)
            .composerChrome(focused: focused.wrappedValue)
            statusLine
                .padding(.horizontal, 6)
        }
        .padding(.horizontal, 16)
        .padding(.top, 6)
        .padding(.bottom, 8)
        .frame(maxWidth: LBTokens.Spacing.readingMaxWidth)
        .frame(maxWidth: .infinity)
        .background {
            LinearGradient(stops: [.init(color: Color(uiColor: .systemBackground).opacity(0), location: 0),
                                   .init(color: Color(uiColor: .systemBackground).opacity(0.92), location: 0.45)],
                           startPoint: .top, endPoint: .bottom)
                .ignoresSafeArea(edges: .bottom)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }

    private var statusLine: some View {
        let unreachable = session.presentation.isAttention
        return HStack(spacing: 5) {
            Image(systemName: session.mode == .sample ? "shippingbox" : "desktopcomputer")
                .foregroundStyle(unreachable ? LBTokens.Palette.attentionText : Brand.teal)
            Text(statusText)
                .foregroundStyle(unreachable ? LBTokens.Palette.attentionText : LBTokens.Palette.supporting)
                .lineLimit(1)
        }
        .font(LBTokens.Typography.caption)
        .accessibilityElement(children: .combine)
    }

    private var statusText: String {
        switch session.presentation {
        case .sample: return String(localized: "Answers come from the sample library")
        case .unreachable: return String(localized: "Computer not reachable · questions can wait for it")
        case .synced(_, let route): return [String(localized: "Your computer answers"), route?.label].compactMap { $0 }.joined(separator: " · ")
        default: return String(localized: "Your computer answers")
        }
    }

    private func send() {
        guard model.canSubmit else { return }
        Task { await model.submit(session) }
    }
}
