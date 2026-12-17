mod command;
mod selection;
pub use selection::Selection;
mod window;

pub use window::{LiveWindow, WindowFeed};

pub use command::{Command, Control, valid_draft};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::screen::{self, WindowRect, shadow_native as native};
use crate::{FrontApp, Frontmost, focus, privacy};

const TURN_LIMIT: Duration = Duration::from_secs(90);
const FOCUS_LIMIT: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Guide,
    Control,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    Cancelled,
    Private,
    Unsupported,
    Unavailable,
    Changed,
    Ambiguous,
    ReviewRequired,
    Unverified,
}

pub type Result<T> = std::result::Result<T, Issue>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Located(Control, WindowRect),
    AlreadySet(Control, bool),
    Toggled(Control, bool),
    Zoomed(Control),
    Inserted,
    Selected,
}

#[derive(Clone, Default)]
pub struct Stop(Arc<AtomicBool>, Arc<AtomicBool>);

impl Stop {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    fn single_action(&self) -> Self {
        Self(self.0.clone(), Arc::default())
    }

    fn admit(&self, mode: Mode, expires: Instant) -> Result<()> {
        if mode != Mode::Control {
            return Err(Issue::Private);
        }
        if Instant::now() >= expires
            || self.1.swap(true, Ordering::AcqRel)
            || self.0.load(Ordering::Acquire)
        {
            return Err(Issue::Cancelled);
        }
        Ok(())
    }

    pub fn flag(&self) -> &AtomicBool {
        &self.0
    }

    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire) || self.1.load(Ordering::Acquire)
    }
}

pub struct InputGuard(native::Watch);

impl InputGuard {
    pub fn arm() -> Result<Self> {
        native::Watch::arm().map(Self)
    }

    pub fn check(&self) -> Result<()> {
        if !self.0.unchanged() {
            return Err(Issue::Cancelled);
        }
        Ok(())
    }
}

pub(crate) enum Effect {
    Show(Control),
    Change(Control, Option<bool>),
    Insert(String),
    Select(Selection),
}

pub struct Session {
    front: FrontApp,
    target: native::Target,
    stop: Stop,
    expires: Instant,
    mode: Mode,
}

pub enum Plan {
    Ready(Prepared),
    Review(Review),
}

pub struct Prepared {
    session: Session,
    effect: Effect,
}

pub struct Review {
    session: Session,
    text: String,
}

impl Review {
    pub fn session(&mut self) -> &mut Session {
        &mut self.session
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn edit(mut self, text: String) -> Result<Self> {
        if !valid_draft(&text) {
            return Err(Issue::Unsupported);
        }
        self.text = text;
        Ok(self)
    }

    pub fn approve(self) -> Prepared {
        Prepared {
            session: self.session,
            effect: Effect::Insert(self.text),
        }
    }
}

fn front() -> Result<FrontApp> {
    match focus::frontmost(FOCUS_LIMIT) {
        Some(Frontmost::App(app)) if app.pid.is_some() && app.window.is_some() => Ok(app),
        _ => Err(Issue::Unavailable),
    }
}

fn permitted(app: &FrontApp, excluded: &[String]) -> bool {
    !app.is_self()
        && !app.title.trim().is_empty()
        && !privacy::is_excluded_app(&app.app_name, &app.app_id, excluded)
        && !privacy::is_excluded_app(&app.app_id, &app.app_id, excluded)
        && !privacy::is_browser(&app.app_name, &app.app_id)
        && !privacy::is_private_window(&app.title)
        && !screen::privacy::names_a_secret(&app.title)
        && privacy::redact(&app.title).1 == 0
}

impl Session {
    pub fn bind(mode: Mode, excluded: &[String], stop: Stop) -> Result<Self> {
        let expires = Instant::now() + TURN_LIMIT;
        let app = front()?;
        if stop.cancelled() || screen::session_locked() || !permitted(&app, excluded) {
            return Err(Issue::Private);
        }
        let target = native::Target::bind(&app, excluded)?;
        if stop.cancelled() || front()? != app {
            return Err(Issue::Changed);
        }
        Ok(Self {
            front: app,
            target,
            stop,
            expires,
            mode,
        })
    }

    pub fn bind_live(mode: Mode, window: &LiveWindow, stop: &Stop) -> Result<Self> {
        window.check()?;
        let session = Self::bind(mode, &window.excluded, stop.single_action())?;
        if !window.matches(&session.front) {
            return Err(Issue::Changed);
        }
        session.check_front()?;
        Ok(session)
    }

    pub fn check_front(&self) -> Result<()> {
        if !self.active() {
            return Err(Issue::Cancelled);
        }
        if screen::session_locked() || front()? != self.front {
            return Err(Issue::Changed);
        }
        Ok(())
    }

    pub fn validate(&mut self) -> Result<()> {
        self.check_front()?;
        self.target.validate(&self.front)?;
        self.check_front()
    }

    pub fn wait_after_panel(&self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_millis(450);
        while Instant::now() < deadline && self.active() {
            match focus::frontmost(FOCUS_LIMIT) {
                Some(Frontmost::App(app)) if app == self.front => return self.check_front(),
                Some(Frontmost::App(app)) if !app.is_self() => return Err(Issue::Changed),
                _ => std::thread::sleep(Duration::from_millis(4)),
            }
        }
        Err(Issue::Changed)
    }

    pub fn destination(&self) -> &str {
        &self.front.title
    }

    pub fn supports(&self, control: Control) -> bool {
        self.target.supports(control)
    }

    pub fn can_insert(&self) -> bool {
        self.mode == Mode::Control && self.target.can_insert()
    }

    pub fn active(&self) -> bool {
        !self.stop.cancelled() && Instant::now() < self.expires
    }

    pub fn select(self, selection: Selection) -> Result<Prepared> {
        if self.mode != Mode::Control || !self.active() {
            return Err(Issue::Unsupported);
        }
        Ok(Prepared {
            session: self,
            effect: Effect::Select(selection),
        })
    }

    pub fn plan(self, command: Command) -> Result<Plan> {
        if !self.active() {
            return Err(Issue::Cancelled);
        }
        let effect = match command {
            Command::Stop => {
                self.stop.cancel();
                return Err(Issue::Cancelled);
            }
            Command::Show(control) => Effect::Show(control),
            Command::Change(control, _) if self.mode == Mode::Guide => Effect::Show(control),
            Command::Change(control, desired) => Effect::Change(control, desired),
            Command::Insert(text) if self.can_insert() && valid_draft(&text) => {
                return Ok(Plan::Review(Review {
                    session: self,
                    text,
                }));
            }
            Command::Insert(_) | Command::Meeting { .. } => return Err(Issue::Unsupported),
        };
        Ok(Plan::Ready(Prepared {
            session: self,
            effect,
        }))
    }
}

pub(crate) struct Commit<'a> {
    pub(crate) front: &'a FrontApp,
    mode: Mode,
    expires: Instant,
    stop: &'a Stop,
    input: InputGuard,
}

impl Commit<'_> {
    pub(crate) fn check(&self) -> Result<()> {
        if self.stop.cancelled() || Instant::now() >= self.expires {
            return Err(Issue::Cancelled);
        }
        if front()? != *self.front || !self.input.0.unchanged() {
            return Err(Issue::Changed);
        }
        Ok(())
    }

    pub(crate) fn authorize(self) -> Result<()> {
        if self.mode != Mode::Control || screen::session_locked() {
            return Err(Issue::Private);
        }
        self.check()?;
        self.stop.admit(self.mode, self.expires)
    }
}

impl Prepared {
    pub fn after_panel(self, input: InputGuard) -> Result<Outcome> {
        self.session.wait_after_panel()?;
        self.execute(input)
    }

    pub fn execute(self, input: InputGuard) -> Result<Outcome> {
        let session = self.session;
        let commit = Commit {
            front: &session.front,
            expires: session.expires,
            stop: &session.stop,
            mode: session.mode,
            input,
        };
        commit.check()?;
        session.target.perform(self.effect, commit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_commit_rechecks_stop_expiry_and_mode() {
        let future = Instant::now() + TURN_LIMIT;
        let stop = Stop::default();
        let queued = stop.clone();
        stop.cancel();
        assert_eq!(queued.admit(Mode::Control, future), Err(Issue::Cancelled));
        let fresh = Stop::default();
        assert_eq!(fresh.admit(Mode::Guide, future), Err(Issue::Private));
        assert_eq!(
            fresh.admit(Mode::Control, Instant::now()),
            Err(Issue::Cancelled)
        );
        assert_eq!(fresh.admit(Mode::Control, future), Ok(()));
        assert_eq!(fresh.admit(Mode::Control, future), Err(Issue::Cancelled));
    }

    #[test]
    fn each_live_turn_is_single_use_and_all_share_revocation() {
        let session = Stop::default();
        let first = session.single_action();
        let second = session.single_action();
        let future = Instant::now() + TURN_LIMIT;
        assert_eq!(first.admit(Mode::Control, future), Ok(()));
        assert!(first.cancelled());
        assert_eq!(
            first.clone().admit(Mode::Control, future),
            Err(Issue::Cancelled)
        );
        assert!(!second.cancelled());
        session.cancel();
        assert_eq!(second.admit(Mode::Control, future), Err(Issue::Cancelled));
        assert!(session.single_action().cancelled());
    }

    #[test]
    fn title_app_id_and_display_name_are_independent_privacy_checks() {
        let mut app = FrontApp {
            app_name: "Document Viewer".into(),
            app_id: "org.gnome.Evince".into(),
            pid: Some(1),
            window: Some(4),
            title: "Project brief".into(),
        };
        assert!(permitted(&app, &[]));
        for denied in ["Document Viewer", "org.gnome.Evince", "Evince"] {
            assert!(!permitted(&app, &[denied.into()]));
        }
        app.title = "Password reset".into();
        assert!(!permitted(&app, &[]));
        app.title = String::new();
        assert!(!permitted(&app, &[]));
    }

    #[test]
    fn default_and_older_settings_do_not_grant_control() {
        for settings in [
            lokalbot_core::Settings::default(),
            serde_json::from_str(r#"{"selectionActionsEnabled":true}"#).unwrap(),
        ] {
            assert!(
                !(settings.shadow_local_enabled
                    || settings.shadow_live_enabled
                    || settings.shadow_control_enabled
                    || settings.shadow_meetings_enabled)
            );
        }
    }
}
