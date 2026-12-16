use std::io::{self, BufRead};
use std::path::PathBuf;

use anyhow::{Result, ensure};
use lokalbot_core::{Library, LibraryPaths};
use lokalbot_platform::shadow::{
    Command, InputGuard, Issue, Mode, Outcome, Plan, Review, Session, Stop,
};
use lokalbot_speech::models;
use serde_json::{Value, json};

#[derive(Default)]
struct Bench {
    stop: Stop,
    session: Option<Session>,
    review: Option<Review>,
    input: Option<InputGuard>,
}

impl Bench {
    fn run(&mut self, line: &str) -> Result<Value, Issue> {
        let mode = match line {
            "guide" => Mode::Guide,
            "bind" | "excluded" => Mode::Control,
            "arm" => {
                self.input = Some(InputGuard::arm()?);
                return Ok(json!("Armed"));
            }
            "stop" => {
                self.stop.cancel();
                return Ok(json!("Stopped"));
            }
            _ => return self.submit(line),
        };
        self.stop.cancel();
        self.session = None;
        self.review = None;
        self.input = None;
        self.stop = Stop::default();
        let excluded = if line == "excluded" {
            vec!["LibreOffice".into(), "Mousepad".into(), "Evince".into()]
        } else {
            vec![]
        };
        self.session = Some(Session::bind(mode, &excluded, self.stop.clone())?);
        Ok(json!("Bound"))
    }

    fn submit(&mut self, line: &str) -> Result<Value, Issue> {
        let input = match self.input.take() {
            Some(armed) => armed,
            None => InputGuard::arm()?,
        };
        let prepared = if line == "approve" {
            self.review.take().ok_or(Issue::ReviewRequired)?.approve()
        } else {
            let session = self.session.take().ok_or(Issue::Unavailable)?;
            let command = Command::parse(line).ok_or(Issue::Unsupported)?;
            match session.plan(command)? {
                Plan::Ready(step) => step,
                Plan::Review(review) => {
                    self.review = Some(review);
                    return Ok(json!("Review"));
                }
            }
        };
        let result = match prepared.execute(input)? {
            Outcome::Toggled(control, set) => json!([control.name(), set]),
            Outcome::Zoomed(control) => json!(control.name()),
            Outcome::AlreadySet(_, _) => json!("AlreadySet"),
            Outcome::Located(_, _) => json!("Located"),
            Outcome::Selected => json!("Selected"),
            Outcome::Inserted => json!("Inserted"),
        };
        Ok(result)
    }
}

fn main() -> Result<()> {
    let root = PathBuf::from(std::env::var("LOKALBOT_SHADOW_BENCH")?).canonicalize()?;
    ensure!(root.starts_with(std::env::current_dir()?) && root.join("synthetic-only").is_file());
    ensure!(std::env::var("HOME")? == root.to_string_lossy());
    ensure!(std::env::var("DISPLAY")?.starts_with(':'));
    let paths = LibraryPaths::new(&root);
    if std::env::var_os("SHADOW_DRAFT").is_some() {
        let library = Library::open(paths.clone())?;
        if library.list_own_meetings()?.is_empty() {
            let yesterday = chrono::Local::now()
                .date_naive()
                .pred_opt()
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap()
                .and_local_timezone(chrono::Local)
                .single()
                .unwrap()
                .to_utc();
            let mut meeting = library.create_meeting("Northwind check-in", "Demo", yesterday)?;
            meeting.ended_at = Some(yesterday + chrono::Duration::minutes(30));
            library.save_meeting(&meeting)?;
            let notes = std::env::var("SHADOW_SAMPLE_NOTES").unwrap_or_else(|_| {
                "The team chose cobalt for the onboarding icons. Mira will share a prototype on Thursday.".into()
            });
            library.save_notes(&meeting, &notes)?;
        }
    }
    let model = models::find(models::LIGHTWEIGHT_TRANSCRIPTION_MODEL).unwrap();
    if models::model_dir(&paths, model).is_dir() {
        models::finish_install(&paths, model)?;
    }
    let mut bench = Bench::default();
    println!("{}", json!({"ready":true}));
    for line in io::stdin().lock().lines() {
        let line = line?;
        let result = bench
            .run(&line)
            .unwrap_or_else(|issue| json!(format!("{issue:?}")));
        println!("{}", json!({"result": result}));
    }
    Ok(())
}
