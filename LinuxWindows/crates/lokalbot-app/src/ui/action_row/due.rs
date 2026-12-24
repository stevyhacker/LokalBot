use chrono::NaiveDate;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, ElementId, InteractiveElement as _, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, div,
};
use lokalbot_core::{ActionStatus, ActionThread};
use lokalbot_i18n::fill;

use crate::theme::{LbThemeExt as _, ty};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DueTone {
    Overdue,
    Soon,
    Calm,
}

impl DueTone {
    pub fn of(due: Option<NaiveDate>, open: bool, today: NaiveDate) -> DueTone {
        let Some(due) = due.filter(|_| open) else {
            return DueTone::Calm;
        };
        let soon = today
            .checked_add_days(chrono::Days::new(
                lokalbot_core::actions::DUE_SOON_WINDOW_DAYS,
            ))
            .unwrap_or(today);
        if due < today {
            DueTone::Overdue
        } else if due <= soon {
            DueTone::Soon
        } else {
            DueTone::Calm
        }
    }

    pub fn color(self, cx: &App) -> gpui_kit::Hsla {
        let lb = cx.lb();
        match self {
            DueTone::Overdue => lb.overdue_text,
            DueTone::Soon => lb.due_soon_text,
            DueTone::Calm => lb.text_secondary,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DueLabel {
    pub text: String,
    pub tone: DueTone,
    pub said: Option<String>,
}

impl DueLabel {
    pub fn new(
        phrase: Option<&str>,
        date: Option<NaiveDate>,
        status: ActionStatus,
        today: NaiveDate,
    ) -> Option<Self> {
        let phrase = phrase.map(str::trim).filter(|p| !p.is_empty())?;
        let said = (!is_explicit_date(phrase))
            .then(|| fill(lokalbot_i18n::tr("You said “%@”."), &[phrase]));
        let Some(date) = date else {
            return Some(Self {
                text: fill(lokalbot_i18n::tr("Due “%@”"), &[phrase]),
                tone: DueTone::Calm,
                said: None,
            });
        };
        let open = status == ActionStatus::Open;
        let days_ahead = (date - today).num_days();
        let text = match days_ahead {
            ..0 if open => fill(lokalbot_i18n::tr("Was due %@"), &[&weekday_date(date)]),
            0 => lokalbot_i18n::tr("Due today").to_string(),
            1 => lokalbot_i18n::tr("Due tomorrow").to_string(),
            _ => fill(lokalbot_i18n::tr("Due %@"), &[&weekday_date(date)]),
        };
        Some(Self {
            text,
            tone: DueTone::of(Some(date), open, today),
            said,
        })
    }

    pub fn of_thread(thread: &ActionThread, today: NaiveDate) -> Option<Self> {
        Self::new(
            thread.due.as_deref(),
            thread.resolved_due_date,
            thread.status(),
            today,
        )
    }
}

pub fn is_explicit_date(phrase: &str) -> bool {
    phrase.len() == 10 && NaiveDate::parse_from_str(phrase, "%Y-%m-%d").is_ok()
}

pub fn weekday_date(date: NaiveDate) -> String {
    date.format_localized(
        lokalbot_i18n::date_pattern("%a, %b %-d"),
        lokalbot_i18n::date_locale(),
    )
    .to_string()
}

pub fn due_text(id: impl Into<ElementId>, label: DueLabel, cx: &App) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .text_size(ty::SECONDARY)
        .text_color(label.tone.color(cx))
        .child(label.text)
        .when_some(label.said, |this, said| {
            let said = SharedString::from(said);
            this.tooltip(move |window, cx| Tooltip::new(said.clone()).build(window, cx))
        })
}
