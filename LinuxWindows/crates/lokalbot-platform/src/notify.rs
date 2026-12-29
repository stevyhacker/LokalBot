use std::time::Duration;

use anyhow::Context as _;

pub const MEETING_PROMPT_LIFETIME: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lifetime {
    Default,
    After(Duration),
    Never,
}

pub fn notifications_unavailable_message(title: &str) -> String {
    format!(
        "Notifications are unavailable. Choose Record now in the LokalBot menu to record {title}."
    )
}

pub struct NotificationHandle {
    #[cfg(target_os = "linux")]
    id: u32,
    #[cfg(windows)]
    app_id: String,
    #[cfg(windows)]
    tag: String,
    #[cfg(windows)]
    close_tx: Option<crossbeam_channel::Sender<()>>,
}

impl NotificationHandle {
    pub fn close(&self) {
        #[cfg(target_os = "linux")]
        close_by_id(self.id);
        #[cfg(windows)]
        self.close_windows();
    }

    #[cfg(windows)]
    fn close_windows(&self) {
        if let Some(tx) = &self.close_tx {
            let _ = tx.try_send(());
        }
        close_windows_toast(&self.app_id, &self.tag);
    }
}

pub fn notify(
    title: &str,
    body: &str,
    actions: &[(&str, &str)],
    on_action: Option<Box<dyn Fn(String) + Send>>,
) -> anyhow::Result<()> {
    show(title, body, actions, on_action, Lifetime::Default).map(|_| ())
}

pub fn notify_with_timeout(
    title: &str,
    body: &str,
    actions: &[(&str, &str)],
    on_action: Option<Box<dyn Fn(String) + Send>>,
    timeout: Option<Duration>,
) -> anyhow::Result<NotificationHandle> {
    show(
        title,
        body,
        actions,
        on_action,
        timeout.map_or(Lifetime::Default, Lifetime::After),
    )
}

pub fn notify_persistent(
    title: &str,
    body: &str,
    actions: &[(&str, &str)],
    on_action: Option<Box<dyn Fn(String) + Send>>,
) -> anyhow::Result<NotificationHandle> {
    show(title, body, actions, on_action, Lifetime::Never)
}

#[cfg(not(windows))]
fn notification_timeout(lifetime: Lifetime) -> notify_rust::Timeout {
    match lifetime {
        Lifetime::Default => notify_rust::Timeout::Default,
        Lifetime::After(timeout) => notify_rust::Timeout::Milliseconds(
            u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX),
        ),
        Lifetime::Never => notify_rust::Timeout::Never,
    }
}

#[cfg(not(windows))]
fn show(
    title: &str,
    body: &str,
    actions: &[(&str, &str)],
    on_action: Option<Box<dyn Fn(String) + Send>>,
    lifetime: Lifetime,
) -> anyhow::Result<NotificationHandle> {
    let mut notification = notify_rust::Notification::new();
    notification.summary(title).body(body).appname("LokalBot");
    #[cfg(target_os = "linux")]
    notification.icon(crate::APP_ID);
    for (id, label) in actions {
        notification.action(id, label);
    }
    #[cfg(target_os = "linux")]
    if on_action.is_some() {
        notification.action("default", "LokalBot");
    }
    if lifetime != Lifetime::Default {
        notification.timeout(notification_timeout(lifetime));
    }
    #[cfg(target_os = "linux")]
    anyhow::ensure!(
        server_available(),
        "no notification service is running on this desktop"
    );
    let (sent, received) = crossbeam_channel::bounded(1);
    std::thread::Builder::new()
        .name("lokalbot-notification-show".into())
        .spawn(move || {
            let _ = sent.send(notification.show());
        })?;
    let shown = received
        .recv_timeout(SHOW_TIMEOUT)
        .map_err(|_| anyhow::anyhow!("the notification service did not answer"))?
        .context("the notification could not be shown")?;
    #[cfg(target_os = "linux")]
    let id = shown.id();
    if let Some(on_action) = on_action {
        std::thread::Builder::new()
            .name("lokalbot-notification".into())
            .spawn(move || {
                shown.wait_for_action(|action| {
                    if action != "__closed" {
                        on_action(action.to_string());
                    }
                });
            })?;
        #[cfg(target_os = "linux")]
        if let Lifetime::After(timeout) = lifetime {
            let _ = std::thread::Builder::new()
                .name("lokalbot-notification-expiry".into())
                .spawn(move || {
                    std::thread::sleep(timeout);
                    close_by_id(id);
                });
        }
    }
    Ok(NotificationHandle {
        #[cfg(target_os = "linux")]
        id,
    })
}

#[cfg(windows)]
const WINDOWS_TOAST_GROUP: &str = "lokalbot";

#[cfg(windows)]
fn windows_toast_tag() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("lb-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

#[cfg(windows)]
fn build_windows_toast_xml(
    title: &str,
    body: &str,
    actions: &[(String, String)],
    lifetime: Lifetime,
) -> windows::core::Result<windows::Data::Xml::Dom::XmlDocument> {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::core::{HSTRING, h};

    let doc = XmlDocument::new()?;
    let toast = doc.CreateElement(h!("toast"))?;
    match lifetime {
        Lifetime::Default => {
            toast.SetAttribute(h!("duration"), h!("short"))?;
        }
        Lifetime::After(timeout) => {
            let duration = if timeout >= Duration::from_secs(25) {
                h!("long")
            } else {
                h!("short")
            };
            toast.SetAttribute(h!("duration"), duration)?;
        }
        Lifetime::Never => {
            if !actions.is_empty() {
                toast.SetAttribute(h!("scenario"), h!("reminder"))?;
            } else {
                toast.SetAttribute(h!("duration"), h!("long"))?;
            }
        }
    }

    let visual = doc.CreateElement(h!("visual"))?;
    let binding = doc.CreateElement(h!("binding"))?;
    binding.SetAttribute(h!("template"), h!("ToastGeneric"))?;

    let title_el = doc.CreateElement(h!("text"))?;
    title_el.SetAttribute(h!("id"), h!("1"))?;
    title_el.SetInnerText(&HSTRING::from(title))?;
    binding.AppendChild(&title_el)?;

    let body_el = doc.CreateElement(h!("text"))?;
    body_el.SetAttribute(h!("id"), h!("2"))?;
    body_el.SetInnerText(&HSTRING::from(body))?;
    binding.AppendChild(&body_el)?;

    visual.AppendChild(&binding)?;
    toast.AppendChild(&visual)?;

    let audio = doc.CreateElement(h!("audio"))?;
    audio.SetAttribute(h!("silent"), h!("true"))?;
    toast.AppendChild(&audio)?;

    if !actions.is_empty() {
        let actions_el = doc.CreateElement(h!("actions"))?;
        for (id, label) in actions {
            let action_el = doc.CreateElement(h!("action"))?;
            action_el.SetAttribute(h!("content"), &HSTRING::from(label.as_str()))?;
            action_el.SetAttribute(h!("arguments"), &HSTRING::from(id.as_str()))?;
            actions_el.AppendChild(&action_el)?;
        }
        toast.AppendChild(&actions_el)?;
    }

    doc.AppendChild(&toast)?;
    Ok(doc)
}

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
enum ToastOutcome {
    Action(String),
    Dismissed,
    Closed,
    Expired,
}

#[cfg(any(windows, test))]
fn wait_for_toast_outcome(
    event_rx: &crossbeam_channel::Receiver<Option<String>>,
    mut close_rx: crossbeam_channel::Receiver<()>,
    timeout: Option<Duration>,
) -> ToastOutcome {
    let expiry = match timeout {
        Some(timeout) => crossbeam_channel::after(timeout),
        None => crossbeam_channel::never(),
    };
    loop {
        crossbeam_channel::select! {
            recv(event_rx) -> msg => {
                return match msg {
                    Ok(Some(action)) => ToastOutcome::Action(action),
                    _ => ToastOutcome::Dismissed,
                };
            }
            recv(close_rx) -> msg => {
                if msg.is_ok() {
                    return ToastOutcome::Closed;
                }
                close_rx = crossbeam_channel::never();
            }
            recv(expiry) -> _ => {
                return ToastOutcome::Expired;
            }
        }
    }
}

#[cfg(windows)]
fn show(
    title: &str,
    body: &str,
    actions: &[(&str, &str)],
    on_action: Option<Box<dyn Fn(String) + Send>>,
    lifetime: Lifetime,
) -> anyhow::Result<NotificationHandle> {
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{
        ToastActivatedEventArgs, ToastDismissedEventArgs, ToastFailedEventArgs, ToastNotification,
        ToastNotificationManager,
    };
    use windows::core::{HSTRING, IInspectable, Interface as _};

    let title = title.to_string();
    let body = body.to_string();
    let actions: Vec<(String, String)> = actions
        .iter()
        .map(|(id, label)| ((*id).to_string(), (*label).to_string()))
        .collect();
    let app_id = windows_app_id();
    let tag = windows_toast_tag();
    let (close_tx, close_rx) = if on_action.is_some() {
        let (tx, rx) = crossbeam_channel::bounded::<()>(1);
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };
    let (sent, received) = crossbeam_channel::bounded::<anyhow::Result<()>>(1);
    let thread_app_id = app_id.clone();
    let thread_tag = tag.clone();

    std::thread::Builder::new()
        .name("lokalbot-notification".into())
        .spawn(move || {
            let setup = || -> windows::core::Result<_> {
                let doc = build_windows_toast_xml(&title, &body, &actions, lifetime)?;
                let toast = ToastNotification::CreateToastNotification(&doc)?;
                toast.SetTag(&HSTRING::from(&thread_tag))?;
                toast.SetGroup(&HSTRING::from(WINDOWS_TOAST_GROUP))?;
                let event_rx = if on_action.is_some() {
                    let (event_tx, event_rx) = crossbeam_channel::bounded::<Option<String>>(1);
                    let activated_tx = event_tx.clone();
                    let activated = TypedEventHandler::<ToastNotification, IInspectable>::new(
                        move |_, args| {
                            let action = args
                                .as_ref()
                                .and_then(|insp| insp.cast::<ToastActivatedEventArgs>().ok())
                                .and_then(|args| args.Arguments().ok())
                                .map(|s| s.to_string())
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| "default".to_string());
                            let _ = activated_tx.try_send(Some(action));
                            Ok(())
                        },
                    );
                    toast.Activated(&activated)?;

                    let dismissed_tx = event_tx.clone();
                    let dismissed =
                        TypedEventHandler::<ToastNotification, ToastDismissedEventArgs>::new(
                            move |_, _| {
                                let _ = dismissed_tx.try_send(None);
                                Ok(())
                            },
                        );
                    toast.Dismissed(&dismissed)?;

                    let failed = TypedEventHandler::<ToastNotification, ToastFailedEventArgs>::new(
                        move |_, _| {
                            let _ = event_tx.try_send(None);
                            Ok(())
                        },
                    );
                    toast.Failed(&failed)?;
                    Some(event_rx)
                } else {
                    None
                };
                let notifier = ToastNotificationManager::CreateToastNotifierWithId(
                    &HSTRING::from(&thread_app_id),
                )?;
                notifier.Show(&toast)?;
                Ok((notifier, toast, event_rx))
            };

            match setup() {
                Ok((notifier, toast, event_rx)) => {
                    if sent.send(Ok(())).is_err() {
                        let _ = notifier.Hide(&toast);
                        close_windows_toast(&thread_app_id, &thread_tag);
                        return;
                    }
                    if let (Some(on_action), Some(event_rx), Some(close_rx)) =
                        (on_action, event_rx, close_rx)
                    {
                        let timeout = match lifetime {
                            Lifetime::After(timeout) => Some(timeout),
                            Lifetime::Default | Lifetime::Never => None,
                        };
                        match wait_for_toast_outcome(&event_rx, close_rx, timeout) {
                            ToastOutcome::Action(action) => on_action(action),
                            ToastOutcome::Dismissed => {}
                            ToastOutcome::Closed => {
                                let _ = notifier.Hide(&toast);
                            }
                            ToastOutcome::Expired => {
                                let _ = notifier.Hide(&toast);
                                close_windows_toast(&thread_app_id, &thread_tag);
                            }
                        }
                    } else {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                Err(err) => {
                    let _ = sent.send(Err(anyhow::Error::from(err)));
                }
            }
        })?;

    received
        .recv_timeout(SHOW_TIMEOUT)
        .map_err(|_| anyhow::anyhow!("the notification service did not answer"))?
        .context("the notification could not be shown")?;

    Ok(NotificationHandle {
        app_id,
        tag,
        close_tx,
    })
}

#[cfg(windows)]
fn close_windows_toast(app_id: &str, tag: &str) {
    use windows::UI::Notifications::ToastNotificationManager;
    use windows::core::HSTRING;

    let result = ToastNotificationManager::History().and_then(|history| {
        history.RemoveGroupedTagWithId(
            &HSTRING::from(tag),
            &HSTRING::from(WINDOWS_TOAST_GROUP),
            &HSTRING::from(app_id),
        )
    });
    if let Err(err) = result {
        log::debug!("closing notification {tag}: {err}");
    }
}

const SHOW_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(target_os = "linux")]
fn server_available() -> bool {
    const NAME: &str = "org.freedesktop.Notifications";
    let check = || -> anyhow::Result<bool> {
        let bus = zbus::blocking::connection::Builder::session()?
            .method_timeout(Duration::from_secs(2))
            .build()?;
        let dbus = zbus::blocking::fdo::DBusProxy::new(&bus)?;
        if dbus.name_has_owner(NAME.try_into()?)? {
            return Ok(true);
        }
        Ok(dbus
            .list_activatable_names()?
            .iter()
            .any(|name| name.as_str() == NAME))
    };
    check().unwrap_or_else(|err| {
        log::debug!("notification service check: {err:#}");
        false
    })
}

#[cfg(target_os = "linux")]
fn close_by_id(id: u32) {
    let closed = zbus::blocking::Connection::session().and_then(|bus| {
        bus.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "CloseNotification",
            &(id,),
        )
        .map(|_| ())
    });
    if let Err(err) = closed {
        log::debug!("closing notification {id}: {err}");
    }
}

#[cfg(windows)]
fn windows_app_id() -> String {
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW,
    };
    use windows::core::HSTRING;

    let key = HSTRING::from(format!(
        r"Software\Classes\AppUserModelId\{}",
        crate::APP_ID
    ));
    let mut handle = HKEY::default();
    let registered = unsafe {
        let opened = RegOpenKeyExW(HKEY_CURRENT_USER, &key, None, KEY_READ, &mut handle);
        if opened.is_ok() {
            let _ = RegCloseKey(handle);
        }
        opened.is_ok()
    };
    if registered || start_menu_shortcut_exists() {
        crate::APP_ID.to_string()
    } else {
        "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe"
            .to_string()
    }
}

#[cfg(windows)]
fn start_menu_shortcut_exists() -> bool {
    std::env::var_os("APPDATA").is_some_and(|appdata| {
        std::path::Path::new(&appdata)
            .join(r"Microsoft\Windows\Start Menu\Programs\LokalBot.lnk")
            .exists()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_copy() {
        assert_eq!(
            notifications_unavailable_message("Zoom meeting"),
            "Notifications are unavailable. Choose Record now in the LokalBot menu to record Zoom meeting."
        );
    }

    #[test]
    fn dropped_handle_does_not_close_toast_before_action_or_expiry() {
        let (event_tx, event_rx) = crossbeam_channel::bounded(1);
        let (close_tx, close_rx) = crossbeam_channel::bounded(1);
        drop(close_tx);
        let worker = std::thread::spawn(move || wait_for_toast_outcome(&event_rx, close_rx, None));
        std::thread::sleep(Duration::from_millis(20));
        event_tx.send(Some("record".to_string())).unwrap();
        assert_eq!(
            worker.join().unwrap(),
            ToastOutcome::Action("record".to_string())
        );

        let (_event_tx, event_rx) = crossbeam_channel::bounded::<Option<String>>(1);
        let (close_tx, close_rx) = crossbeam_channel::bounded(1);
        drop(close_tx);
        assert_eq!(
            wait_for_toast_outcome(&event_rx, close_rx, Some(Duration::from_millis(20))),
            ToastOutcome::Expired
        );

        let (_event_tx, event_rx) = crossbeam_channel::bounded::<Option<String>>(1);
        let (close_tx, close_rx) = crossbeam_channel::bounded(1);
        close_tx.send(()).unwrap();
        assert_eq!(
            wait_for_toast_outcome(&event_rx, close_rx, None),
            ToastOutcome::Closed
        );

        let (event_tx, event_rx) = crossbeam_channel::bounded(1);
        let (_close_tx, close_rx) = crossbeam_channel::bounded(1);
        event_tx.send(None).unwrap();
        assert_eq!(
            wait_for_toast_outcome(&event_rx, close_rx, None),
            ToastOutcome::Dismissed
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn persistent_lifetime_uses_never_timeout() {
        assert_eq!(
            notification_timeout(Lifetime::Default),
            notify_rust::Timeout::Default
        );
        assert_eq!(
            notification_timeout(Lifetime::After(MEETING_PROMPT_LIFETIME)),
            notify_rust::Timeout::Milliseconds(120_000)
        );
        assert_eq!(
            notification_timeout(Lifetime::Never),
            notify_rust::Timeout::Never
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_toast_xml_marks_persistent_actionable_reminders() {
        let persistent = build_windows_toast_xml(
            "Recording in progress",
            "No speech detected",
            &[("stop".into(), "Stop recording".into())],
            Lifetime::Never,
        )
        .unwrap()
        .GetXml()
        .unwrap()
        .to_string();
        assert!(
            persistent.contains(r#"scenario="reminder""#),
            "{persistent}"
        );
        assert!(
            persistent.contains(r#"content="Stop recording""#)
                && persistent.contains(r#"arguments="stop""#),
            "{persistent}"
        );

        let timed = build_windows_toast_xml(
            "Meeting detected",
            "Record Teams?",
            &[("record".into(), "Record".into())],
            Lifetime::After(MEETING_PROMPT_LIFETIME),
        )
        .unwrap()
        .GetXml()
        .unwrap()
        .to_string();
        assert!(timed.contains(r#"duration="long""#), "{timed}");
        assert!(!timed.contains(r#"scenario="reminder""#), "{timed}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn posting_without_a_desktop_fails_cleanly() {
        let started = std::time::Instant::now();
        let result = notify("LokalBot test", "Ignore this", &[], None);
        eprintln!("notify without a desktop: {result:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
