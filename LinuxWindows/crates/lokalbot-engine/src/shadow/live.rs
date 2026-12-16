use super::{
    Command, Control, Display, Input, InputGuard, Issue, MicCapture, Options, Outcome, Plan,
    Receiver, Result, SAMPLE_RATE, Session, Source, Stop, Voice,
    dialog::{Intent, interpret, pages},
    endpoint::{Endpoint, Speech},
    scene::{Feed, Scene},
    work::Worker,
};
use lokalbot_platform::shadow::{LiveWindow, Prepared, Review};
use std::sync::Arc;
use std::time::{Duration, Instant};

const IDLE: Duration = Duration::from_secs(90);
const LIMIT: Duration = Duration::from_secs(15 * 60);
const PREVIEW_LEAD: Duration = Duration::from_millis(240);

#[derive(Clone, Copy)]
pub enum LiveStage {
    Starting,
    Listening,
    Speaking,
    Transcribing,
    Reading,
    Drafting,
    Revising,
    Review,
    ReviewAgain,
    Answer,
    Action(Outcome),
    Point(lokalbot_platform::screen::WindowRect),
    Retry(Issue),
}

pub struct LiveDisplay {
    pub stage: LiveStage,
    pub destination: String,
    pub text: String,
    pub source: Option<String>,
    pub page: usize,
    pub count: usize,
    pub visible: Option<u64>,
}

#[derive(Default)]
struct Book {
    pages: Vec<String>,
    index: usize,
    seen: usize,
    ticket: Option<u64>,
    painted: Option<Instant>,
}

impl Book {
    fn new(content: &str) -> Self {
        Self {
            pages: pages(content),
            ..Self::default()
        }
    }

    fn present(&mut self, ticket: u64) {
        self.ticket = Some(ticket);
        self.painted = None;
    }

    fn rendered(&mut self, ticket: u64, now: Instant) {
        if self.ticket == Some(ticket) {
            self.ticket = None;
            self.painted = Some(now);
            self.seen = self.seen.max(self.index + 1);
        }
    }

    fn navigate(&mut self, forward: bool) {
        if forward && self.seen > self.index && self.index + 1 < self.pages.len() {
            self.index += 1;
        } else if !forward {
            self.index = self.index.saturating_sub(1);
        }
    }

    fn confirmable(&self, earliest: Instant) -> bool {
        self.seen == self.pages.len()
            && self.index + 1 == self.pages.len()
            && self
                .painted
                .is_some_and(|visible| earliest >= visible + PREVIEW_LEAD)
    }
}

struct Draft {
    review: Review,
    source: Option<Source>,
}

struct Exchange {
    question: String,
    answer: String,
    scene: Scene,
}

enum Response {
    Answer(Exchange),
    Revision(String),
    Draft(String, Source),
}

struct Live<'a> {
    options: Options,
    window: LiveWindow,
    stop: Stop,
    input: InputGuard,
    show: &'a dyn Fn(Display),
    speech: Worker<String>,
    model: Worker<Response>,
    target: Option<Session>,
    lookup: Option<u64>,
    draft: Option<Draft>,
    book: Book,
    sequence: u64,
    may_confirm: bool,
    last: Option<Control>,
    exchange: Option<Exchange>,
}

impl Options {
    pub(super) fn live_run(
        self,
        events: Receiver<Input>,
        started: Instant,
        stop: Stop,
        show: &dyn Fn(Display),
    ) -> Result<Outcome> {
        let input = InputGuard::arm()?;
        let window = LiveWindow::bind(&self.excluded, &self.domains)?;
        Voice::installed(&self.runtime, &self.speech)?;
        let mut live = Live {
            options: self,
            window,
            stop,
            input,
            show,
            speech: Worker::new("shadow-speech")?,
            model: Worker::new("shadow-answer")?,
            target: None,
            lookup: None,
            draft: None,
            book: Book::default(),
            sequence: 0,
            may_confirm: false,
            last: None,
            exchange: None,
        };
        live.run(events, started)?;
        Err(Issue::Cancelled)
    }
}

impl Live<'_> {
    fn display(&mut self, stage: LiveStage) {
        self.sequence += 1;
        let reading = matches!(
            stage,
            LiveStage::Review | LiveStage::ReviewAgain | LiveStage::Answer
        );
        let visible = (reading || matches!(stage, LiveStage::Starting)).then_some(self.sequence);
        if reading {
            self.book.present(self.sequence);
        }
        let content = reading
            .then(|| self.book.pages.get(self.book.index))
            .flatten();
        (self.show)(Display::Live(LiveDisplay {
            stage,
            destination: self.window.destination().to_owned(),
            text: content.cloned().unwrap_or_default(),
            source: self
                .draft
                .as_ref()
                .and_then(|draft| draft.source.as_ref())
                .map(|s| s.label.clone()),
            page: if reading { self.book.index + 1 } else { 0 },
            count: if reading { self.book.pages.len() } else { 0 },
            visible,
        }));
    }

    fn check(&self) -> Result<()> {
        if self.stop.cancelled() {
            return Err(Issue::Cancelled);
        }
        self.input.check()?;
        self.window.check()
    }

    fn run(&mut self, events: Receiver<Input>, started: Instant) -> Result<()> {
        self.display(LiveStage::Starting);
        loop {
            self.check()?;
            if started.elapsed() > Duration::from_secs(5) {
                return Err(Issue::Unavailable);
            }
            match events.recv_timeout(Duration::from_millis(35)) {
                Ok(Input::Visible(token)) if token == self.sequence => break,
                Ok(Input::Released) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                _ => return Err(Issue::Cancelled),
            }
        }
        let feed = Feed::start(&self.options, self.window.clone())?;
        let mut warm = Worker::new("shadow-warm")?;
        let options = self.options.clone();
        warm.start(move |_| Voice::load(&options.runtime, &options.speech))?;
        while feed.scene()?.is_none() {
            self.check()?;
            if started.elapsed() > Duration::from_secs(5) {
                return Err(Issue::Unavailable);
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        self.check()?;
        let mut voice = None;
        let mut candidate = None;
        let mic = MicCapture::start(self.options.microphone.as_deref())
            .map_err(|_| Issue::Unavailable)?;
        self.check()?;
        let mut endpoint = Endpoint::default();
        let mut complete = false;
        let listening = Instant::now();
        let mut activity = listening;
        let mut checked = listening;
        self.display(LiveStage::Listening);
        while !self.stop.cancelled() && activity.elapsed() < IDLE && started.elapsed() < LIMIT {
            if checked.elapsed() >= Duration::from_millis(70) {
                self.check()?;
                checked = Instant::now();
            }
            if mic.error().is_some()
                || mic.dropped_buffers() != 0
                || mic.silent_for().unwrap_or_else(|| listening.elapsed()) > Duration::from_secs(2)
            {
                return Err(Issue::Unavailable);
            }
            if let Some(result) = warm.poll() {
                voice = Some(Arc::new(result?));
            }
            if voice.is_none() && started.elapsed() > Duration::from_secs(35) {
                return Err(Issue::Unavailable);
            }
            let scene = feed.scene()?;
            let now = Instant::now();
            let samples = mic.take_pending();
            let backlog = Duration::from_secs_f64(samples.len() as f64 / SAMPLE_RATE as f64);
            if backlog > Duration::from_secs(2) {
                return Err(Issue::Unavailable);
            }
            for event in endpoint.feed(samples) {
                activity = now;
                match event {
                    Speech::Began => {
                        complete = false;
                        candidate = None;
                        self.begin(now - backlog - Duration::from_millis(60));
                    }
                    Speech::Resumed => {
                        candidate = None;
                        self.speech.interrupt();
                    }
                    Speech::Rejected => {
                        candidate = None;
                        self.speech.interrupt();
                        self.retry(Issue::Unsupported);
                    }
                    Speech::Candidate(samples) => candidate = Some(samples),
                    Speech::Utterance => {
                        complete = true;
                        self.display(LiveStage::Transcribing);
                    }
                }
            }
            if let Some(voice) = voice.as_ref()
                && let Some(samples) = candidate.take()
            {
                let voice = voice.clone();
                let draft = self
                    .draft
                    .as_ref()
                    .filter(|item| item.source.is_some())
                    .map(|item| item.review.text().to_owned());
                self.speech.start(move |cancel| {
                    let text = voice.recognize(&samples, &cancel, None)?;
                    let Some(draft) = draft else { return Ok(text) };
                    if interpret(&text, true, None) != Intent::Edit
                        || super::sentence_edit(&draft, &text).is_some()
                    {
                        return Ok(text);
                    }
                    let names = super::revision_vocabulary(&draft);
                    if !names.is_empty()
                        && let Ok(candidate) = voice.recognize(&samples, &cancel, Some(&names))
                        && super::dialog::name_correction(&text, &candidate, &names)
                    {
                        return Ok(candidate);
                    }
                    if cancel.cancelled() {
                        return Err(Issue::Cancelled);
                    }
                    Ok(text)
                })?;
            }
            for input in events.try_iter() {
                match input {
                    Input::Released => {}
                    Input::Visible(token) => self.book.rendered(token, Instant::now()),
                    Input::LiveSource(token, result) if self.lookup == Some(token) => {
                        self.lookup = None;
                        match result {
                            Ok(meeting) => {
                                let options = self.options.clone();
                                self.model.start(move |cancel| {
                                    let (text, source) = options.draft(&meeting, &cancel)?;
                                    Ok(Response::Draft(text, source))
                                })?;
                            }
                            Err(err) => self.retry(err),
                        }
                    }
                    Input::LiveSource(..) => {}
                    _ => return Err(Issue::Cancelled),
                }
            }
            if complete && let Some(result) = self.speech.poll() {
                complete = false;
                self.check()?;
                let Ok(text) = result else {
                    self.retry(Issue::Unavailable);
                    continue;
                };
                let intent = interpret(&text, self.draft.is_some(), self.last);
                if matches!(intent, Intent::End) {
                    return Ok(());
                }
                if let Some(scene) = scene.as_ref() {
                    self.handle(intent, &text, scene)?;
                } else {
                    self.retry(Issue::Unavailable);
                }
            }
            if let Some(result) = self.model.poll() {
                self.check()?;
                if scene.is_none() {
                    return Err(Issue::Unavailable);
                }
                self.finish(result)?;
            }
            std::thread::sleep(Duration::from_millis(12));
        }
        Ok(())
    }

    fn begin(&mut self, earliest: Instant) {
        self.lookup = None;
        self.speech.interrupt();
        self.model.interrupt();
        self.may_confirm = self.draft.is_some() && self.book.confirmable(earliest);
        self.book.painted = None;
        self.book.ticket = None;
        self.target = if self.draft.is_none() {
            Session::bind_live(self.options.mode, &self.window, &self.stop).ok()
        } else {
            None
        };
        self.display(LiveStage::Speaking);
    }

    fn retry(&mut self, issue: Issue) {
        self.target = None;
        self.last = None;
        self.exchange = None;
        if self.draft.is_some() {
            self.display(LiveStage::ReviewAgain);
        } else {
            self.book = Book::default();
            self.display(LiveStage::Retry(issue));
        }
    }

    fn handle(&mut self, intent: Intent, text: &str, scene: &Scene) -> Result<()> {
        self.last = None;
        if !matches!(
            intent,
            Intent::Ask | Intent::InsertAnswer | Intent::Back | Intent::Next
        ) {
            self.exchange = None;
        }
        match intent {
            Intent::End => return Err(Issue::Cancelled),
            Intent::Discard => {
                self.draft = None;
                self.book = Book::default();
                self.display(LiveStage::Listening);
            }
            Intent::Confirm if self.may_confirm => {
                let mut draft = self.draft.take().ok_or(Issue::ReviewRequired)?;
                draft.review.session().validate()?;
                self.book = Book::default();
                self.execute(draft.review.approve())?;
            }
            Intent::Source
                if self.options.allow_meetings
                    && self.draft.as_ref().is_some_and(|d| d.source.is_some()) =>
            {
                let source = self
                    .draft
                    .take()
                    .and_then(|d| d.source)
                    .ok_or(Issue::Private)?;
                (self.show)(Display::OpenSource(source));
                return Err(Issue::Cancelled);
            }
            Intent::Next | Intent::Back if !self.book.pages.is_empty() => {
                self.book.navigate(matches!(intent, Intent::Next));
                self.display(if self.draft.is_some() {
                    LiveStage::Review
                } else {
                    LiveStage::Answer
                });
            }
            Intent::Edit => {
                let draft = self.draft.as_mut().ok_or(Issue::ReviewRequired)?;
                draft.review.session().validate()?;
                let original = draft.review.text().to_owned();
                let instruction = text.to_owned();
                let options = self.options.clone();
                self.display(LiveStage::Revising);
                self.model.start(move |cancel| {
                    options
                        .edit_text(&original, &instruction, &cancel, || {})
                        .map(Response::Revision)
                })?;
            }
            Intent::Select(selection) if self.target.is_some() => {
                self.book = Book::default();
                let target = self.target.take().ok_or(Issue::Changed)?;
                match target.select(selection) {
                    Ok(step) => self.execute(step)?,
                    Err(issue) => self.retry(issue),
                }
            }
            Intent::Point(label) => {
                self.target = None;
                self.book = Book::default();
                match scene.locate(&label) {
                    Ok(rect) => self.display(LiveStage::Point(rect)),
                    Err(issue) => self.retry(issue),
                }
            }
            Intent::InsertAnswer if self.target.is_some() && self.exchange.is_some() => {
                let answer = self.exchange.take().ok_or(Issue::Unsupported)?.answer;
                self.book = Book::default();
                self.plan(Command::Insert(answer), None)?;
            }
            Intent::Ask => {
                let options = self.options.clone();
                let last = self.exchange.take();
                let question = text.to_owned();
                let prior = last
                    .as_ref()
                    .map(|item| format!("{}\n{}", item.question, item.answer));
                let scene = scene.since(last.map(|item| item.scene));
                self.target = None;
                self.book = Book::default();
                self.display(LiveStage::Reading);
                self.model.start(move |cancel| {
                    scene
                        .answer(&question, prior.as_deref(), &options, &cancel)
                        .map(|answer| {
                            Response::Answer(Exchange {
                                question,
                                answer,
                                scene: scene.checkpoint(),
                            })
                        })
                })?;
            }
            Intent::Do(command) if self.target.is_some() => {
                self.book = Book::default();
                self.plan(command, None)?;
            }
            _ => self.retry(Issue::Unsupported),
        }
        Ok(())
    }

    fn plan(&mut self, command: Command, source: Option<Source>) -> Result<()> {
        let mut target = self.target.take().ok_or(Issue::Changed)?;
        target.validate()?;
        self.check()?;
        if let Command::Meeting { title, yesterday } = command {
            if !self.options.allow_meetings || !target.can_insert() {
                self.retry(Issue::Private);
            } else {
                let query = title.trim_end_matches('.').trim();
                if query.is_empty() {
                    self.retry(Issue::Unsupported);
                    return Ok(());
                }
                self.target = Some(target);
                self.display(LiveStage::Drafting);
                self.lookup = Some(self.sequence);
                (self.show)(Display::FindMeeting {
                    token: self.sequence,
                    title: query.into(),
                    yesterday,
                });
            }
            return Ok(());
        }
        match target.plan(command) {
            Ok(Plan::Ready(step)) => self.execute(step)?,
            Ok(Plan::Review(review)) => {
                self.book = Book::new(review.text());
                self.draft = Some(Draft { review, source });
                self.display(LiveStage::Review);
            }
            Err(Issue::Unsupported) => self.retry(Issue::Unsupported),
            Err(err) => return Err(err),
        }
        Ok(())
    }

    fn execute(&mut self, step: Prepared) -> Result<()> {
        let input = InputGuard::arm()?;
        self.check()?;
        match step.execute(input) {
            Ok(outcome) => {
                self.last = match outcome {
                    Outcome::Located(control, _)
                    | Outcome::AlreadySet(control, _)
                    | Outcome::Toggled(control, _)
                    | Outcome::Zoomed(control) => Some(control),
                    Outcome::Inserted | Outcome::Selected => None,
                };
                self.display(LiveStage::Action(outcome));
            }
            Err(err @ (Issue::Unsupported | Issue::Ambiguous)) => self.retry(err),
            Err(err) => return Err(err),
        }
        Ok(())
    }

    fn finish(&mut self, response: Result<Response>) -> Result<()> {
        match response {
            Err(err) => self.retry(err),
            Ok(Response::Answer(exchange)) => {
                self.book = Book::new(&exchange.answer);
                self.exchange = Some(exchange);
                self.display(LiveStage::Answer);
            }
            Ok(Response::Draft(text, source)) => self.plan(Command::Insert(text), Some(source))?,
            Ok(Response::Revision(text)) => {
                let mut draft = self.draft.take().ok_or(Issue::ReviewRequired)?;
                draft.review.session().validate()?;
                draft.review = draft.review.edit(text)?;
                self.book = Book::new(draft.review.text());
                self.draft = Some(draft);
                self.display(LiveStage::Review);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_a_fresh_voice_after_each_exact_preview() {
        let mut book = Book::new("A short draft");
        let now = Instant::now();
        book.present(1);
        book.rendered(2, now);
        assert!(!book.confirmable(now + IDLE));
        book.rendered(1, now);
        assert!(!book.confirmable(now));
        assert!(book.confirmable(now + PREVIEW_LEAD));
        book.present(2);
        book.rendered(1, now);
        assert!(!book.confirmable(now + IDLE));
    }

    #[test]
    fn next_cannot_skip_unseen_pages_and_revision_resets_readiness() {
        let mut book = Book::new(&"x".repeat(500));
        let now = Instant::now();
        for i in 0..3 {
            book.present(i);
            book.navigate(true);
            assert_eq!(book.index, i as usize);
            book.rendered(i, now);
            assert_eq!(book.confirmable(now + IDLE), i == 2);
            book.navigate(true);
        }
        book = Book::new("New revision");
        assert!(!book.confirmable(now + IDLE));
    }
}
