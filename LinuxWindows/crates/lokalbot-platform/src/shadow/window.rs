use super::{FrontApp, Issue, Result, front, permitted};
use crate::screen::{
    self, AccessibleWindow, CapturedImage, FocusedWindow, TextRead, TextReader, WindowCapture,
    WindowRect,
    privacy::{Observation, permits_content},
};
use std::time::Duration;

fn document(title: &str) -> &str {
    title.strip_prefix('*').unwrap_or(title)
}

#[derive(Clone)]
pub struct LiveWindow {
    origin: FrontApp,
    pub(super) excluded: Vec<String>,
    domains: Vec<String>,
}

impl LiveWindow {
    pub fn bind(excluded: &[String], domains: &[String]) -> Result<Self> {
        let origin = front()?;
        if screen::session_locked() || !permitted(&origin, excluded) {
            return Err(Issue::Private);
        }
        #[cfg(target_os = "linux")]
        {
            if crate::session::is_wayland() {
                return Err(Issue::Unsupported);
            }
            super::native::verify_client(&origin)?;
        }
        Ok(Self {
            origin,
            excluded: excluded.to_vec(),
            domains: domains.to_vec(),
        })
    }

    pub fn destination(&self) -> &str {
        &self.origin.title
    }

    pub(super) fn matches(&self, app: &FrontApp) -> bool {
        let original = &self.origin;
        app.pid == original.pid
            && app.window == original.window
            && app.app_id == original.app_id
            && app.app_name == original.app_name
            && document(&app.title) == document(&original.title)
            && permitted(app, &self.excluded)
    }

    pub fn check(&self) -> Result<()> {
        if !self.matches(&front()?) || screen::session_locked() {
            return Err(Issue::Changed);
        }
        Ok(())
    }

    fn permits(&self, window: &FocusedWindow, metadata: AccessibleWindow) -> bool {
        if metadata.window_title.as_deref() != Some(window.title.as_str())
            || metadata.contains_secure_field
            || metadata.has_unattributed_web_content
        {
            return false;
        }
        let observation = Observation {
            app_name: self.origin.app_name.clone(),
            app_id: self.origin.app_id.clone(),
            window_title: metadata.window_title,
            source_url: metadata.source_url,
            focused_secure_field: metadata.focused_secure_field,
            has_web_content: metadata.has_web_content,
            contains_secure_field: metadata.contains_secure_field,
            framed_urls: metadata.framed_urls,
            has_unattributed_web_content: metadata.has_unattributed_web_content,
        };
        permits_content(
            &observation,
            &self.excluded,
            &self.domains,
            !observation.has_web_content,
        )
    }
}

pub struct WindowFeed {
    window: LiveWindow,
    capture: Box<dyn WindowCapture>,
    reader: Box<dyn TextReader>,
}

impl WindowFeed {
    pub fn new(window: LiveWindow) -> Self {
        Self {
            window,
            #[cfg(target_os = "linux")]
            capture: screen::live_window_capture(),
            #[cfg(not(target_os = "linux"))]
            capture: screen::window_capture(),
            reader: screen::text_reader(),
        }
    }

    fn inspect(&mut self) -> Result<FocusedWindow> {
        self.window.check()?;
        let current = self
            .capture
            .focused()
            .map_err(|_| Issue::Unavailable)?
            .ok_or(Issue::Changed)?;
        if Some(current.id) != self.window.origin.window
            || current.pid != self.window.origin.pid
            || document(&current.title) != document(self.window.destination())
            || current.rect.is_none_or(|r| {
                r.is_empty() || u64::from(r.width) * u64::from(r.height) > 33_554_432
            })
        {
            return Err(Issue::Changed);
        }
        let TextRead::Read(metadata) =
            self.reader
                .read(&current, false, Duration::from_millis(220))
        else {
            return Err(Issue::Unavailable);
        };
        if let Some(title) = metadata.window_title.as_deref()
            && title != current.title
            && document(title) == document(&current.title)
        {
            return Err(Issue::Unavailable);
        }
        if !self.window.permits(&current, metadata) {
            return Err(Issue::Private);
        }
        Ok(current)
    }

    pub fn next_frame(&mut self) -> Result<(CapturedImage, WindowRect)> {
        let before = self.inspect()?;
        #[cfg(windows)]
        let (image, rect) = screen::capture_window_only(&before).map_err(|_| Issue::Unavailable)?;
        #[cfg(not(windows))]
        let (image, rect) = {
            let image = self
                .capture
                .capture(&before)
                .map_err(|_| Issue::Unavailable)?;
            let bounds = before.rect.ok_or(Issue::Changed)?;
            let rect = WindowRect {
                x: bounds.x.max(0),
                y: bounds.y.max(0),
                width: image.width,
                height: image.height,
            };
            (image, rect)
        };
        let after = self.inspect()?;
        if before != after {
            if before.id == after.id
                && before.pid == after.pid
                && before.rect == after.rect
                && document(&before.title) == document(&after.title)
            {
                return Err(Issue::Unavailable);
            }
            return Err(Issue::Changed);
        }
        self.window.check()?;
        Ok((image, rect))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> LiveWindow {
        LiveWindow {
            origin: FrontApp {
                pid: Some(7),
                window: Some(42),
                app_name: "Mousepad".into(),
                app_id: "org.xfce.mousepad".into(),
                title: "Notes".into(),
            },
            excluded: vec![],
            domains: vec!["internal.test".into()],
        }
    }

    #[test]
    fn only_a_modified_marker_can_change_between_turns() {
        let target = window();
        let mut next = target.origin.clone();
        next.title = "*Notes".into();
        assert!(target.matches(&next));
        next.title = "**Notes".into();
        assert!(!target.matches(&next));
        next.title = "Notes".into();
        next.window = Some(43);
        assert!(!target.matches(&next));
        next.window = Some(42);
        next.title = "Other".into();
        assert!(!target.matches(&next));
        next.title = "Notes".into();
        next.pid = Some(8);
        assert!(!target.matches(&next));
    }

    #[test]
    fn secure_and_excluded_frames_fail_closed() {
        let target = window();
        let selected = FocusedWindow {
            title: "Notes".into(),
            ..Default::default()
        };
        let mut metadata = AccessibleWindow {
            window_title: Some("Notes".into()),
            focused_secure_field: Some(false),
            ..Default::default()
        };
        assert!(target.permits(&selected, metadata.clone()));
        metadata.contains_secure_field = true;
        assert!(!target.permits(&selected, metadata.clone()));
        metadata.contains_secure_field = false;
        metadata.focused_secure_field = Some(true);
        assert!(!target.permits(&selected, metadata.clone()));
        metadata.focused_secure_field = Some(false);
        metadata
            .framed_urls
            .push("https://internal.test/report".into());
        assert!(!target.permits(&selected, metadata));
    }
}
