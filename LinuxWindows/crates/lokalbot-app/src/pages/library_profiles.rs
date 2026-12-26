use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui_kit::{App, AppContext as _, Context, Entity, Subscription, Task};
use lokalbot_core::{
    Library, PeopleCuration, PersonProfile, ProjectCuration, ProjectProfile, evidence,
};

use crate::state::{AppData, Section};

const PRELOAD_DELAY: Duration = Duration::from_secs(3);

type Write = Box<dyn FnOnce(&Library) -> Result<(), String> + Send>;

#[derive(Default)]
struct Writes {
    waiting: Mutex<VecDeque<Write>>,
    running: Mutex<()>,
}

impl Writes {
    fn add(&self, write: Write) {
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(write);
    }

    fn run_oldest(&self, library: &Library) -> Result<(), String> {
        let _running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let oldest = self
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front();
        oldest.map_or(Ok(()), |write| write(library))
    }
}

#[derive(Default)]
pub struct Snapshot {
    pub revision: u64,
    pub people: Vec<PersonProfile>,
    pub projects: Vec<ProjectProfile>,
    pub people_curation: PeopleCuration,
    pub project_curation: ProjectCuration,
    pub self_names: Vec<String>,
}

impl Snapshot {
    fn build(library: &Library, revision: u64) -> anyhow::Result<Self> {
        let (people, projects) = lokalbot_core::projects::build_people_and_projects(library)?;
        Ok(Self {
            revision,
            people,
            projects,
            people_curation: library.people_curation().unwrap_or_default(),
            project_curation: library.project_curation().unwrap_or_default(),
            self_names: library.self_names(),
        })
    }
}

pub struct LibraryProfiles {
    data: Entity<AppData>,
    snapshot: Arc<Snapshot>,
    removals: u64,
    loaded: bool,
    loaded_revision: Option<u64>,
    load: Option<Task<()>>,
    preload: Option<Task<()>>,
    saves: usize,
    saved_since_load: bool,
    writes: Arc<Writes>,
    _subscription: Subscription,
}

impl LibraryProfiles {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let data = AppData::global(cx);
        let removals = evidence::removals(data.read(cx).library.paths().root());
        let subscription = cx.observe(&data, |this, _, cx| this.refresh(cx));
        let mut this = Self {
            data,
            snapshot: Arc::default(),
            removals,
            loaded: false,
            loaded_revision: None,
            load: None,
            preload: None,
            saves: 0,
            saved_since_load: false,
            writes: Arc::default(),
            _subscription: subscription,
        };
        this.refresh(cx);
        this
    }

    pub fn snapshot(&self) -> &Arc<Snapshot> {
        &self.snapshot
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn is_saving(&self) -> bool {
        self.saves > 0
    }

    pub fn is_refreshing(&self) -> bool {
        !self.loaded || self.load.is_some() || self.saves > 0
    }

    fn removals_now(&self, cx: &App) -> u64 {
        evidence::removals(self.data.read(cx).library.paths().root())
    }

    fn is_showing(&self, cx: &App) -> bool {
        matches!(
            self.data.read(cx).section,
            Section::People | Section::Projects
        )
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        self.snapshot = Arc::default();
        self.loaded = false;
        self.loaded_revision = None;
        self.load = None;
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let removals = self.removals_now(cx);
        if self.removals != removals {
            self.removals = removals;
            self.discard(cx);
        }
        let data = self.data.read(cx);
        if !data.meetings_loaded || self.load.is_some() || self.saves > 0 {
            return;
        }
        if self.is_showing(cx) {
            if self.loaded_revision != Some(data.revision) {
                self.start(cx);
            }
        } else if self.loaded_revision.is_none() && self.preload.is_none() {
            self.preload = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PRELOAD_DELAY).await;
                let _ = this.update(cx, |this, cx| {
                    if this.loaded_revision.is_none() && this.saves == 0 {
                        this.start(cx);
                    }
                });
            }));
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let data = self.data.read(cx);
        let library = data.library.clone();
        let revision = data.revision;
        self.loaded_revision = Some(revision);
        self.load = Some(cx.spawn(async move |this, cx| {
            let built = cx
                .background_spawn(async move { Snapshot::build(&library, revision) })
                .await;
            let _ = this.update(cx, |this, cx| this.finish(built, cx));
        }));
    }

    fn finish(&mut self, built: anyhow::Result<Snapshot>, cx: &mut Context<Self>) {
        self.load = None;
        if self.removals == self.removals_now(cx) {
            match built {
                Ok(snapshot) => {
                    self.snapshot = Arc::new(snapshot);
                    self.saved_since_load = false;
                }
                Err(err) => {
                    log::warn!("loading people and projects failed: {err:#}");
                    if self.saved_since_load {
                        self.snapshot = Arc::default();
                    }
                }
            }
            self.loaded = true;
        }
        self.refresh(cx);
        cx.notify();
    }

    pub fn save(
        &mut self,
        write: impl FnOnce(&Library) -> anyhow::Result<bool> + Send + 'static,
        failure: fn(String) -> String,
        cx: &mut Context<Self>,
    ) {
        self.load = None;
        self.loaded_revision = None;
        self.saves += 1;
        self.saved_since_load = true;
        self.writes.add(Box::new(move |library| {
            write(library)
                .map(drop)
                .map_err(|err| failure(format!("{err:#}")))
        }));
        let writes = self.writes.clone();
        let data = self.data.clone();
        let library = data.read(cx).library.clone();
        let section = data.read(cx).section;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { writes.run_oldest(&library) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.saves -= 1;
                if !this.is_showing(cx) || this.data.read(cx).section != section {
                    this.discard(cx);
                }
            });
            data.update(cx, |data, cx| {
                if let Err(message) = result {
                    data.show_error(message, cx);
                }
                data.mark_library_changed(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
impl LibraryProfiles {
    pub fn fail_after_a_deletion(&mut self, cx: &mut Context<Self>) {
        evidence::record_removal(self.data.read(cx).library.paths().root());
        self.refresh(cx);
        self.finish(Err(anyhow::anyhow!("unreadable")), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestLibrary;
    use gpui_kit::TestAppContext;

    fn snapshot(profiles: &Entity<LibraryProfiles>, cx: &mut TestAppContext) -> Arc<Snapshot> {
        profiles.read_with(cx, |profiles, _| profiles.snapshot().clone())
    }

    #[gpui_kit::test]
    fn hidden_pages_load_once_and_then_wait_until_they_show(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        test.reload(cx);
        assert!(!profiles.read_with(cx, |profiles, _| profiles.is_loaded()));

        cx.executor().advance_clock(PRELOAD_DELAY);
        cx.run_until_parked();
        let preloaded = snapshot(&profiles, cx);
        assert_eq!(preloaded.people[0].name, "Ana Example");

        test.record_activity("one", cx);
        test.record_activity("two", cx);
        cx.executor().advance_clock(PRELOAD_DELAY * 2);
        cx.run_until_parked();
        assert!(Arc::ptr_eq(&preloaded, &snapshot(&profiles, cx)));

        test.show(Section::People, cx);
        let shown = snapshot(&profiles, cx);
        assert_eq!(
            shown.revision,
            test.data.read_with(cx, |data, _| data.revision)
        );

        test.show(Section::Projects, cx);
        assert!(Arc::ptr_eq(&shown, &snapshot(&profiles, cx)));
    }

    #[gpui_kit::test]
    fn changes_during_a_load_share_one_later_load(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        test.reload(cx);
        test.data
            .update(cx, |data, cx| data.navigate(Section::People, cx));
        let first = profiles.read_with(cx, |profiles, _| profiles.loaded_revision);
        for _ in 0..3 {
            test.data
                .update(cx, |data, cx| data.mark_library_changed(cx));
        }
        profiles.read_with(cx, |profiles, _| {
            assert!(profiles.load.is_some());
            assert_eq!(profiles.loaded_revision, first);
        });
        cx.run_until_parked();
        profiles.read_with(cx, |profiles, _| assert!(!profiles.is_refreshing()));
        assert_eq!(
            snapshot(&profiles, cx).revision,
            test.data.read_with(cx, |data, _| data.revision)
        );
    }

    #[gpui_kit::test]
    fn a_save_replaces_the_load_it_interrupts(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        test.reload(cx);
        test.data
            .update(cx, |data, cx| data.navigate(Section::People, cx));
        profiles.update(cx, |profiles, cx| {
            profiles.save(
                |library| {
                    library.update_people_curation(|curation| {
                        curation
                            .names
                            .insert("name:ana example".into(), "Ana Renamed".into());
                        true
                    })
                },
                |err| err,
                cx,
            );
            assert!(profiles.load.is_none());
        });
        cx.run_until_parked();
        assert_eq!(
            snapshot(&profiles, cx).people_curation.names.len(),
            1,
            "the load that follows the save reads what was saved"
        );
    }

    #[gpui_kit::test(iterations = 10)]
    fn a_failed_save_reports_its_own_message(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        test.reload(cx);
        for people_fail in [true, false] {
            profiles.update(cx, |profiles, cx| {
                let write = |fails: bool| {
                    move |_: &Library| {
                        anyhow::ensure!(!fails, "disk full");
                        Ok(true)
                    }
                };
                profiles.save(write(people_fail), |err| format!("people: {err}"), cx);
                profiles.save(write(!people_fail), |err| format!("projects: {err}"), cx);
            });
            cx.run_until_parked();
            let message = test.data.update(cx, |data, _| data.toast.take());
            assert_eq!(
                message.map(|toast| toast.message.to_string()).as_deref(),
                Some(if people_fail {
                    "people: disk full"
                } else {
                    "projects: disk full"
                })
            );
        }
    }

    #[gpui_kit::test]
    fn a_failed_refresh_after_a_save_drops_the_old_contents(cx: &mut TestAppContext) {
        for section in [Section::Projects, Section::People] {
            let test = TestLibrary::with_a_meeting(cx);
            let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
            test.reload(cx);
            test.show(section, cx);
            let fail = |cx: &mut TestAppContext| {
                profiles.update(cx, |profiles, cx| {
                    profiles.finish(Err(anyhow::anyhow!("unreadable")), cx)
                })
            };
            fail(cx);
            assert!(!snapshot(&profiles, cx).people.is_empty());

            profiles.update(cx, |profiles, cx| {
                profiles.save(|_| Ok(true), |err| err, cx)
            });
            while profiles.read_with(cx, |profiles, _| profiles.saves > 0) {
                assert!(cx.executor().tick());
            }
            fail(cx);
            profiles.read_with(cx, |profiles, _| {
                assert!(profiles.is_loaded());
                assert!(!profiles.is_refreshing());
                assert!(profiles.snapshot().people.is_empty());
            });
        }
    }

    #[gpui_kit::test]
    fn leaving_for_the_other_page_before_a_save_ends_drops_the_old_contents(
        cx: &mut TestAppContext,
    ) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        test.reload(cx);
        test.show(Section::Projects, cx);
        let dropped = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = dropped.clone();
        let _subscription = cx.update(|cx| {
            cx.observe(&profiles, move |profiles, cx| {
                let profiles = profiles.read(cx);
                seen.set(seen.get() || profiles.snapshot().people.is_empty());
            })
        });
        profiles.update(cx, |profiles, cx| {
            profiles.save(|_| Ok(true), |err| err, cx)
        });
        cx.run_until_parked();
        assert!(!dropped.get());

        profiles.update(cx, |profiles, cx| {
            profiles.save(|_| Ok(true), |err| err, cx)
        });
        test.show(Section::People, cx);
        assert!(dropped.get());
        assert!(!snapshot(&profiles, cx).people.is_empty());
    }

    #[gpui_kit::test]
    fn a_deleted_meeting_leaves_the_hidden_page_at_once(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        test.reload(cx);
        test.show(Section::People, cx);
        test.show(Section::Today, cx);
        assert!(!snapshot(&profiles, cx).people.is_empty());

        let meeting = test.library.list_meetings().unwrap().remove(0);
        test.library.delete_meeting(&meeting).unwrap();
        test.reload(cx);
        profiles.read_with(cx, |profiles, _| {
            assert!(!profiles.is_loaded());
            assert!(profiles.snapshot().people.is_empty());
        });
        test.show(Section::People, cx);
        cx.run_until_parked();
        profiles.read_with(cx, |profiles, _| assert!(profiles.is_loaded()));
    }

    #[gpui_kit::test]
    fn deleting_a_screen_moment_drops_the_hidden_snapshot(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let moment = test.add_screen_moment();
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        test.reload(cx);
        test.show(Section::Projects, cx);
        test.show(Section::Today, cx);
        let old = Arc::downgrade(&snapshot(&profiles, cx));
        assert!(old.upgrade().is_some());

        test.data
            .update(cx, |data, cx| data.delete_screen_moment(moment, cx));
        cx.run_until_parked();
        assert!(old.upgrade().is_none());
        profiles.read_with(cx, |profiles, _| assert!(!profiles.is_loaded()));

        test.show(Section::Projects, cx);
        profiles.read_with(cx, |profiles, _| assert!(profiles.is_loaded()));
    }

    #[gpui_kit::test]
    fn a_build_from_before_a_deletion_is_not_used(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        test.reload(cx);
        test.show(Section::People, cx);
        test.show(Section::Today, cx);
        let library = test.library.clone();
        profiles.update(cx, |profiles, cx| {
            profiles.start(cx);
            let built = Snapshot::build(&library, 1).unwrap();
            assert!(!built.people.is_empty());
            evidence::record_removal(library.paths().root());
            profiles.finish(Ok(built), cx);
            assert!(profiles.snapshot().people.is_empty());
            assert!(!profiles.is_loaded());
        });
    }

    #[gpui_kit::test]
    fn a_failed_build_after_a_deletion_leaves_the_page_empty(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        let shown = profiles.clone();
        let page = test.open(cx, |window, cx| {
            crate::pages::people::PeoplePage::new(shown, window, cx)
        });
        test.reload(cx);
        test.show(Section::People, cx);
        assert_ne!(title(&page, cx), "People");

        profiles.update(cx, |profiles, cx| profiles.fail_after_a_deletion(cx));
        cx.run_until_parked();
        assert_eq!(title(&page, cx), "People");
        profiles.read_with(cx, |profiles, _| {
            assert!(profiles.is_loaded());
            assert!(!profiles.is_refreshing());
            assert!(profiles.snapshot().people.is_empty());
            assert!(profiles.snapshot().projects.is_empty());
        });
    }

    fn title(page: &Entity<crate::pages::people::PeoplePage>, cx: &mut TestAppContext) -> String {
        use crate::pages::Page as _;
        page.read_with(cx, |page, cx| page.title(cx).to_string())
    }
}
