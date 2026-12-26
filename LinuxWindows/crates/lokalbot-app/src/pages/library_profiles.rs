use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{AppContext as _, Context, Entity, Subscription, Task};
use lokalbot_core::{Library, PeopleCuration, PersonProfile, ProjectCuration, ProjectProfile};
use uuid::Uuid;

use crate::state::{AppData, Section};

const PRELOAD_DELAY: Duration = Duration::from_secs(3);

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
    meetings: HashSet<Uuid>,
    loaded: bool,
    loaded_revision: Option<u64>,
    load: Option<Task<()>>,
    preload: Option<Task<()>>,
    saves: usize,
    _subscription: Subscription,
}

impl LibraryProfiles {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let data = AppData::global(cx);
        let subscription = cx.observe(&data, |this, _, cx| this.refresh(cx));
        let mut this = Self {
            data,
            snapshot: Arc::default(),
            meetings: HashSet::new(),
            loaded: false,
            loaded_revision: None,
            load: None,
            preload: None,
            saves: 0,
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

    pub fn curation_may_be_outdated(&self) -> bool {
        self.saves == 0 && self.is_refreshing()
    }

    pub fn is_refreshing(&self) -> bool {
        !self.loaded || self.load.is_some() || self.saves > 0
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let data = self.data.read(cx);
        if !data.meetings_loaded || self.load.is_some() || self.saves > 0 {
            return;
        }
        if matches!(data.section, Section::People | Section::Projects) {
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
        let meetings: HashSet<Uuid> = data.meetings.iter().map(|m| m.id).collect();
        if !self.meetings.is_subset(&meetings) {
            self.snapshot = Arc::default();
            self.loaded = false;
            cx.notify();
        }
        self.meetings = meetings;
        self.loaded_revision = Some(revision);
        self.load = Some(cx.spawn(async move |this, cx| {
            let built = cx
                .background_spawn(async move { Snapshot::build(&library, revision) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match built {
                    Ok(snapshot) => this.snapshot = Arc::new(snapshot),
                    Err(err) => log::warn!("loading people and projects failed: {err:#}"),
                }
                this.loaded = true;
                this.load = None;
                this.refresh(cx);
                cx.notify();
            });
        }));
    }

    pub fn save(
        &mut self,
        write: impl FnOnce(&Library) -> anyhow::Result<()> + Send + 'static,
        failure: fn(String) -> String,
        cx: &mut Context<Self>,
    ) {
        self.load = None;
        self.loaded_revision = None;
        self.saves += 1;
        let data = self.data.clone();
        let library = data.read(cx).library.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { write(&library) }).await;
            let _ = this.update(cx, |this, _| this.saves -= 1);
            data.update(cx, |data, cx| {
                if let Err(err) = result {
                    data.show_error(failure(format!("{err:#}")), cx);
                }
                data.mark_library_changed(cx);
            });
        })
        .detach();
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
        let mut curation = PeopleCuration::default();
        curation
            .names
            .insert("name:ana example".into(), "Ana Renamed".into());
        profiles.update(cx, |profiles, cx| {
            profiles.save(
                move |library| library.save_people_curation(&curation),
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

    #[gpui_kit::test]
    fn a_deleted_meeting_is_not_shown_while_the_page_reloads(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        test.reload(cx);
        test.show(Section::People, cx);
        test.show(Section::Today, cx);
        assert!(!snapshot(&profiles, cx).people.is_empty());

        let meeting = test.library.list_meetings().unwrap().remove(0);
        test.library.delete_meeting(&meeting).unwrap();
        test.reload(cx);
        test.data
            .update(cx, |data, cx| data.navigate(Section::People, cx));
        profiles.read_with(cx, |profiles, _| {
            assert!(!profiles.is_loaded());
            assert!(profiles.snapshot().people.is_empty());
        });
        cx.run_until_parked();
        profiles.read_with(cx, |profiles, _| assert!(profiles.is_loaded()));
    }
}
