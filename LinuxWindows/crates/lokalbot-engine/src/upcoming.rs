use std::collections::HashMap;
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::Mutex;

use lokalbot_ai::upcoming::{self, UpcomingEvidence};
use lokalbot_core::calendar::CalendarEvent;

use crate::models::Models;
use crate::{EngineEvent, MeetingPreparation, Shared};

const MAXIMUM_BRIEFS: usize = 24;

enum Job {
    One {
        event: CalendarEvent,
        generate: bool,
    },
    Schedule {
        events: Vec<CalendarEvent>,
        primary_id: Option<String>,
    },
}

pub(crate) struct Preparation {
    jobs: Sender<Job>,
}

#[derive(Default)]
struct Briefs {
    written: HashMap<String, String>,
    failed: std::collections::HashSet<String>,
}

impl Preparation {
    pub fn start(shared: Arc<Shared>, models: Models) -> Self {
        let (jobs, received) = unbounded();
        if let Err(err) = std::thread::Builder::new()
            .name("lokalbot-meeting-preparation".into())
            .spawn(move || run(shared, models, received))
        {
            log::error!("could not start the meeting preparation thread: {err}");
        }
        Self { jobs }
    }

    pub fn prepare(&self, event: CalendarEvent, generate: bool) {
        let _ = self.jobs.send(Job::One { event, generate });
    }

    pub fn prepare_schedule(&self, events: Vec<CalendarEvent>, primary_id: Option<String>) {
        let _ = self.jobs.send(Job::Schedule { events, primary_id });
    }
}

fn run(shared: Arc<Shared>, models: Models, jobs: Receiver<Job>) {
    let briefs = Mutex::new(Briefs::default());
    while let Ok(first) = jobs.recv() {
        let mut schedule: Option<(Vec<CalendarEvent>, Option<String>)> = None;
        let mut singles: Vec<(CalendarEvent, bool)> = Vec::new();
        absorb(first, &mut schedule, &mut singles);
        while let Ok(next) = jobs.try_recv() {
            absorb(next, &mut schedule, &mut singles);
        }
        if shared.is_shutting_down() {
            break;
        }
        if let Some((events, primary_id)) = schedule {
            for event in events {
                if shared.is_shutting_down() {
                    return;
                }
                let allow_auto = primary_id.as_deref() == Some(event.external_id.as_str());
                process_event(&shared, &models, &briefs, &event, false, allow_auto);
            }
        }
        for (event, generate) in singles {
            if shared.is_shutting_down() {
                return;
            }
            process_event(&shared, &models, &briefs, &event, generate, true);
        }
    }
}

fn absorb(
    job: Job,
    schedule: &mut Option<(Vec<CalendarEvent>, Option<String>)>,
    singles: &mut Vec<(CalendarEvent, bool)>,
) {
    match job {
        Job::Schedule { events, primary_id } => {
            *schedule = Some((events, primary_id));
        }
        Job::One { event, generate } => {
            if let Some(existing) = singles
                .iter_mut()
                .find(|(queued, _)| queued.external_id == event.external_id)
            {
                existing.0 = event;
                existing.1 = existing.1 || generate;
            } else {
                singles.push((event, generate));
            }
        }
    }
}

fn process_event(
    shared: &Arc<Shared>,
    models: &Models,
    briefs: &Mutex<Briefs>,
    event: &CalendarEvent,
    force_generate: bool,
    allow_automatic: bool,
) {
    let settings = shared.settings();
    let self_names: Vec<String> =
        lokalbot_core::people::user_full_name(Some(&settings.cotyping_user_name))
            .into_iter()
            .collect();
    let self_addresses = crate::calendar::my_addresses(&settings);
    let evidence = upcoming::compile_for_user(
        event,
        &shared.library,
        chrono::Utc::now(),
        settings.use_calendar_agenda,
        &self_names,
        &self_addresses,
    );
    let signature = evidence.signature();
    let cached = briefs.lock().written.get(&signature).cloned();
    let automatic = allow_automatic
        && cached.is_none()
        && evidence.has_preparation_context()
        && !briefs.lock().failed.contains(&signature)
        && models.missing(&models.think_requirements()).is_empty()
        && shared.think(&settings).is_ok_and(|think| think.is_local());
    let generate = evidence.has_preparation_context() && (force_generate || automatic);
    emit(shared, &evidence, cached.clone(), generate, None);
    if !generate {
        return;
    }
    let result = (|| -> anyhow::Result<String> {
        if force_generate {
            models.ensure(&models.think_requirements(), true)?;
        }
        let think = shared.think(&settings)?;
        upcoming::generate_brief(
            &think,
            &evidence,
            &lokalbot_ai::language::DailySummaryLanguage::from_settings(&settings),
        )
    })();
    match result {
        Ok(brief) => {
            let mut briefs = briefs.lock();
            if briefs.written.len() >= MAXIMUM_BRIEFS
                && let Some(oldest) = briefs.written.keys().next().cloned()
            {
                briefs.written.remove(&oldest);
            }
            briefs.written.insert(signature.clone(), brief.clone());
            briefs.failed.remove(&signature);
            drop(briefs);
            emit(shared, &evidence, Some(brief), false, None);
        }
        Err(err) => {
            log::warn!("pre-meeting brief fallback: {err:#}");
            briefs.lock().failed.insert(signature);
            let message = if force_generate && !shared.think(&settings).is_ok_and(|t| t.is_local())
            {
                "Choose an on-device Think model to generate this brief."
            } else {
                "AI brief unavailable; showing saved context."
            };
            emit(shared, &evidence, cached, false, Some(message.to_string()));
        }
    }
}

fn emit(
    shared: &Shared,
    evidence: &UpcomingEvidence,
    brief: Option<String>,
    generating: bool,
    error: Option<String>,
) {
    shared.emit(EngineEvent::MeetingPreparation(MeetingPreparation {
        event_id: evidence.event.external_id.clone(),
        evidence: evidence.clone(),
        brief,
        generating,
        error,
    }));
}
