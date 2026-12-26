use chrono::{NaiveDate, TimeZone as _, Utc};
use lokalbot_core::{ActionItem, ActionReference, ActionStatus, ActionThread};
use uuid::Uuid;

pub struct TestLibrary {
    pub library: lokalbot_core::Library,
    pub data: gpui_kit::Entity<crate::state::AppData>,
    _root: tempfile::TempDir,
}

impl TestLibrary {
    pub fn with_a_meeting(cx: &mut gpui_kit::TestAppContext) -> Self {
        use gpui_kit::AppContext as _;

        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("meetings/2026/10/02-atlas");
        std::fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, value: serde_json::Value| {
            std::fs::write(folder.join(name), value.to_string()).unwrap();
        };
        write(
            "meta.json",
            serde_json::json!({
                "id": Uuid::from_u128(1).to_string().to_uppercase(),
                "title": "Atlas planning",
                "appName": "Zoom",
                "startedAt": "2026-10-02T09:00:00Z",
                "endedAt": "2026-10-02T09:30:00Z",
                "relativePath": "meetings/2026/10/02-atlas",
                "hasSystemTrack": true,
                "participantNameHints": ["Ana Example"],
            }),
        );
        write(
            "transcript.json",
            serde_json::json!({
                "segments": [{
                    "start": 0.0, "end": 5.0, "speaker": "them",
                    "text": "Atlas ships on Friday.", "confidence": 0.9,
                }],
                "engine": "test",
                "speakerAliases": {"them": "Ana Example"},
            }),
        );
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(root.path())).unwrap();
        let opened = library.clone();
        let data = cx.update(|cx| {
            gpui_kit::init(cx);
            let data = cx.new(|cx| crate::state::AppData::new(opened, Default::default(), cx));
            cx.set_global(crate::state::AppHandle(data.clone()));
            data
        });
        Self {
            library,
            data,
            _root: root,
        }
    }

    pub fn open<P: gpui_kit::Render>(
        &self,
        cx: &mut gpui_kit::TestAppContext,
        page: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::Context<P>) -> P + 'static,
    ) -> gpui_kit::Entity<P> {
        use gpui_kit::AppContext as _;

        cx.update(|cx| {
            gpui_kit::open_window(Default::default(), cx, |window, cx| {
                crate::theme::apply(true, 1.0, Some(window), cx);
                cx.new(|cx| page(window, cx))
            })
            .unwrap()
            .1
        })
    }

    pub fn add_screen_moment(&self) -> i64 {
        self.library
            .with_db(|db| {
                db.execute(
                    "INSERT INTO screenshots (ts, path, app, window_title) \
                     VALUES (?1, '', 'Firefox', 'Atlas board')",
                    [Utc::now().timestamp() as f64],
                )?;
                Ok(db.last_insert_rowid())
            })
            .unwrap()
    }

    pub fn reload(&self, cx: &mut gpui_kit::TestAppContext) {
        self.data.update(cx, |data, cx| data.reload(cx));
        cx.run_until_parked();
    }

    pub fn record_activity(&self, title: &str, cx: &mut gpui_kit::TestAppContext) {
        let now = Utc::now();
        self.library
            .append_activity("Firefox", title, now - chrono::Duration::seconds(10), now)
            .unwrap();
        self.reload(cx);
    }

    pub fn show(&self, section: crate::state::Section, cx: &mut gpui_kit::TestAppContext) {
        self.data.update(cx, |data, cx| data.navigate(section, cx));
        cx.run_until_parked();
    }
}

pub fn reference(
    id: &str,
    status: ActionStatus,
    for_user: bool,
    due: Option<NaiveDate>,
    started: u32,
) -> ActionReference {
    let action: ActionItem =
        serde_json::from_value(serde_json::json!({ "id": id, "text": id, "importance": 0 }))
            .unwrap();
    let at = Utc.with_ymd_and_hms(2026, 10, started, 9, 0, 0).unwrap();
    ActionReference {
        id: format!("{}:{id}", Uuid::from_u128(u128::from(started))),
        meeting_id: Uuid::from_u128(u128::from(started)),
        meeting_title: format!("Meeting {started}"),
        meeting_started_at: at,
        action_id: id.to_string(),
        text: format!("Do {id}"),
        original_text: format!("Do {id}"),
        owner: Some(if for_user { "Me" } else { "Ana" }.to_string()),
        due: due.map(|d| d.to_string()),
        resolved_due_date: due,
        is_for_user: for_user,
        status,
        importance: 0,
        citations: Vec::new(),
        action,
        state_updated_at: at,
        text_was_corrected: false,
        owner_was_corrected: false,
        due_was_corrected: false,
        text_corrected_at: None,
        owner_corrected_at: None,
        due_corrected_at: None,
        is_thread_excluded: false,
    }
}

pub fn thread(references: Vec<ActionReference>) -> ActionThread {
    let latest = references[0].clone();
    ActionThread {
        id: format!("thread-{}", latest.id),
        canonical_text: String::new(),
        text: latest.text.clone(),
        owner: latest.owner.clone(),
        due: latest.due.clone(),
        due_source_meeting_date: latest.due.as_ref().map(|_| latest.meeting_started_at),
        due_reference_date: latest.due.as_ref().map(|_| latest.meeting_started_at),
        resolved_due_date: latest.resolved_due_date,
        references,
    }
}
