use std::collections::HashMap;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};

use super::super::atspi::focused;
use super::super::policy::{self, ReadPolicy, reasons};
use super::{Command, Handle, Refusal, Surface};
use crate::activity::{AppResolver, FrontWindow, FrontWindows};
use crate::session::Desktop;

const SCAN_EVERY: Duration = Duration::from_secs(5);
const CALL_TIMEOUT: Duration = Duration::from_millis(500);

const OTHER_INPUT_METHODS: [(&str, &str); 3] = [
    ("org.fcitx.Fcitx5", "Fcitx 5"),
    ("org.fcitx.Fcitx", "Fcitx"),
    ("org.freedesktop.portal.IBus", "IBus"),
];

pub(super) enum Request {
    Read { activation: u64, policy: ReadPolicy },
    Forget,
    Stop,
}

pub(super) fn run(requests: Receiver<Request>, back: Handle, scan: bool) {
    let mut reader = Reader::new();
    let far_future = Duration::from_secs(60 * 60 * 24);
    let mut next_scan = if scan {
        Instant::now()
    } else {
        Instant::now() + far_future
    };
    let bus = zbus::blocking::connection::Builder::session()
        .and_then(|builder| builder.method_timeout(CALL_TIMEOUT).build())
        .ok();
    loop {
        match requests.recv_deadline(next_scan) {
            Ok(Request::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                back.send(Command::Scanned(bus.as_ref().and_then(other_input_method)));
                next_scan = Instant::now() + if scan { SCAN_EVERY } else { far_future };
            }
            Ok(mut request) => {
                while let Ok(newer) = requests.try_recv() {
                    request = newer;
                }
                match request {
                    Request::Read { activation, policy } => {
                        back.send(Command::Surface(reader.read(activation, &policy)));
                    }
                    Request::Forget => reader.visible.clear(),
                    Request::Stop => break,
                }
            }
        }
    }
}

fn other_input_method(bus: &zbus::blocking::Connection) -> Option<String> {
    OTHER_INPUT_METHODS.iter().find_map(|(bus_name, name)| {
        let reply = bus
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "NameHasOwner",
                &(*bus_name,),
            )
            .ok()?;
        reply
            .body()
            .deserialize::<bool>()
            .ok()?
            .then(|| (*name).to_string())
    })
}

struct Reader {
    front: Option<FrontWindows>,
    apps: AppResolver,
    own_pid: u32,
    visible: HashMap<(u64, Option<String>, String), Option<String>>,
}

impl Reader {
    fn new() -> Self {
        Self {
            front: None,
            apps: AppResolver::new(),
            own_pid: std::process::id(),
            visible: HashMap::new(),
        }
    }

    fn front_window(&mut self) -> Option<FrontWindow> {
        if self.front.is_none() {
            self.front = FrontWindows::connect();
        }
        let window = self.front.as_mut().and_then(FrontWindows::read);
        if window.is_some() {
            return window;
        }
        self.front = None;
        if crate::session::desktop() != Desktop::Gnome {
            return None;
        }
        let pid = super::super::focused::active_pid()?;
        let (name, id) = self.apps.resolve(pid, None, None);
        Some(FrontWindow {
            title: String::new(),
            pid: Some(pid),
            name,
            id,
        })
    }

    fn read(&mut self, activation: u64, policy: &ReadPolicy) -> Surface {
        let window = self.front_window();
        let judged = judge(
            activation,
            policy,
            self.own_pid,
            window.as_ref(),
            focused::surroundings,
        );
        let mut surface = judged.inner;
        self.visible.retain(|(seen, _, _), _| *seen == activation);
        if judged.refusal.is_none()
            && let Some(key) = judged.accessible_key
        {
            let cache = (
                activation,
                surface.url.clone(),
                surface.window_title.clone(),
            );
            surface.visible_text = self
                .visible
                .entry(cache)
                .or_insert_with(|| {
                    focused::visible_text(
                        surface.pid,
                        &key,
                        &surface.app_name,
                        &surface.app_id,
                        policy,
                    )
                })
                .clone();
        }
        surface
    }
}

struct Judged {
    inner: Surface,
    accessible_key: Option<String>,
    refusal: Option<Refusal>,
}

fn judge(
    activation: u64,
    policy: &ReadPolicy,
    own_pid: u32,
    window: Option<&FrontWindow>,
    surroundings: impl FnOnce(u32) -> Option<focused::Surroundings>,
) -> Judged {
    let refused = |inner: Surface, refusal: Refusal| Judged {
        inner: Surface {
            refusal: Some(refusal),
            ..inner
        },
        accessible_key: None,
        refusal: Some(refusal),
    };
    let unknown = Surface {
        activation,
        ..Surface::default()
    };
    let Some(window) = window else {
        return refused(unknown, Refusal::Unsupported(reasons::UNKNOWN_APP));
    };
    let Some(pid) = window.pid else {
        return refused(unknown, Refusal::Unsupported(reasons::UNKNOWN_APP));
    };
    let mut inner = Surface {
        activation,
        pid,
        app_name: window.name.clone(),
        app_id: window.id.clone(),
        window_title: window.title.clone(),
        ..Surface::default()
    };
    if pid == own_pid {
        inner.app_name = "LokalBot".into();
        inner.app_id = crate::privacy::SELF_APP_ID.into();
        return refused(inner, Refusal::Unsupported("Off in LokalBot."));
    }
    if !policy.allows_app(&inner.app_name, &inner.app_id) {
        let reason = if policy::is_terminal_app(&inner.app_name, &inner.app_id) {
            reasons::TERMINAL
        } else {
            reasons::EXCLUDED_APP
        };
        return refused(inner, Refusal::Unsupported(reason));
    }
    if crate::privacy::is_private_window(&inner.window_title) {
        return refused(inner, Refusal::Unsupported(reasons::EXCLUDED_SITE));
    }
    let Some(found) = surroundings(pid) else {
        if let Some(reason) = site_refusal(policy, &inner) {
            return refused(inner, Refusal::Unsupported(reason));
        }
        return Judged {
            inner,
            accessible_key: None,
            refusal: None,
        };
    };
    if found.secure {
        return refused(inner, Refusal::Blocked(reasons::SECURE));
    }
    if found.terminal {
        return refused(inner, Refusal::Unsupported(reasons::TERMINAL));
    }
    if found.search {
        return refused(inner, Refusal::Unsupported(reasons::SEARCH));
    }
    if found.file_dialog {
        return refused(inner, Refusal::Unsupported(reasons::FILE_DIALOG));
    }
    inner.single_line = Some(found.single_line);
    inner.is_integrated_terminal = found.integrated_terminal;
    inner.url = found.url;
    if !found.title.is_empty() {
        inner.window_title = found.title;
    }
    if let Some(reason) = site_refusal(policy, &inner) {
        return refused(inner, Refusal::Unsupported(reason));
    }
    Judged {
        inner,
        accessible_key: Some(found.key),
        refusal: None,
    }
}

fn site_refusal(policy: &ReadPolicy, surface: &Surface) -> Option<&'static str> {
    if crate::privacy::is_private_window(&surface.window_title) {
        return Some(reasons::EXCLUDED_SITE);
    }
    let host = surface.url.as_deref().and_then(policy::host_from_url);
    if policy::is_host_disabled(host.as_deref(), &policy.excluded_domains)
        || crate::privacy::is_excluded_url(surface.url.as_deref(), &policy.capture_excluded_domains)
    {
        return Some(reasons::EXCLUDED_SITE);
    }
    let browser = crate::privacy::is_browser(&surface.app_name, &surface.app_id);
    if browser && surface.window_title.trim().is_empty() {
        return Some(reasons::UNVERIFIABLE_SITE);
    }
    let has_site_rules = policy.excluded_domains.iter().any(|d| !d.trim().is_empty())
        || policy
            .capture_excluded_domains
            .iter()
            .any(|d| !d.trim().is_empty());
    if has_site_rules && browser && host.is_none() {
        return Some(reasons::UNVERIFIABLE_SITE);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> ReadPolicy {
        ReadPolicy {
            enabled: true,
            excluded_apps: vec!["bitwarden".into(), "secret".into()],
            ..ReadPolicy::default()
        }
    }

    fn window(name: &str, id: &str) -> FrontWindow {
        FrontWindow {
            title: "Doc".into(),
            pid: Some(7),
            name: name.into(),
            id: id.into(),
        }
    }

    fn field() -> focused::Surroundings {
        focused::Surroundings {
            key: ":1.5/field".into(),
            single_line: true,
            ..focused::Surroundings::default()
        }
    }

    #[test]
    fn an_app_that_cannot_be_named_fails_closed() {
        let judged = judge(1, &policy(), 99, None, |_| Some(field()));
        assert_eq!(
            judged.refusal,
            Some(Refusal::Unsupported(reasons::UNKNOWN_APP))
        );
        let no_pid = FrontWindow {
            pid: None,
            ..window("Editor", "editor")
        };
        let judged = judge(1, &policy(), 99, Some(&no_pid), |_| Some(field()));
        assert!(judged.refusal.is_some());
    }

    #[test]
    fn the_owner_is_judged_before_accessibility_is_asked() {
        let cases = [
            ("Foot", "foot", reasons::TERMINAL),
            ("Secret Notes", "notes", reasons::EXCLUDED_APP),
        ];
        for (name, id, reason) in cases {
            let judged = judge(1, &policy(), 99, Some(&window(name, id)), |_| {
                panic!("accessibility must not be asked about {name}")
            });
            assert_eq!(judged.refusal, Some(Refusal::Unsupported(reason)));
        }
        let judged = judge(1, &policy(), 7, Some(&window("LokalBot", "x")), |_| {
            panic!("accessibility must not be asked about LokalBot")
        });
        assert_eq!(
            judged.refusal,
            Some(Refusal::Unsupported("Off in LokalBot."))
        );
    }

    #[test]
    fn accessibility_can_refuse_a_field_the_hints_allowed() {
        let editor = window("Editor", "editor");
        for (change, expected) in [
            (
                focused::Surroundings {
                    secure: true,
                    ..field()
                },
                Refusal::Blocked(reasons::SECURE),
            ),
            (
                focused::Surroundings {
                    terminal: true,
                    ..field()
                },
                Refusal::Unsupported(reasons::TERMINAL),
            ),
            (
                focused::Surroundings {
                    search: true,
                    ..field()
                },
                Refusal::Unsupported(reasons::SEARCH),
            ),
            (
                focused::Surroundings {
                    file_dialog: true,
                    ..field()
                },
                Refusal::Unsupported(reasons::FILE_DIALOG),
            ),
        ] {
            let judged = judge(1, &policy(), 99, Some(&editor), |_| Some(change));
            assert_eq!(judged.refusal, Some(expected));
            assert_eq!(judged.inner.refusal, Some(expected));
            assert_eq!(judged.accessible_key, None);
        }
    }

    #[test]
    fn an_app_without_accessibility_still_works_on_the_hints_alone() {
        let judged = judge(1, &policy(), 99, Some(&window("Editor", "editor")), |_| {
            None
        });
        assert_eq!(judged.refusal, None);
        assert_eq!(judged.inner.single_line, None);
        assert_eq!(judged.accessible_key, None);
        assert_eq!(judged.inner.window_title, "Doc");
    }

    #[test]
    fn accessibility_fills_in_the_rest() {
        let found = focused::Surroundings {
            title: "Doc - Browser".into(),
            url: Some("https://example.com/a".into()),
            ..field()
        };
        let judged = judge(1, &policy(), 99, Some(&window("Editor", "editor")), |_| {
            Some(found)
        });
        assert_eq!(judged.refusal, None);
        assert_eq!(judged.accessible_key.as_deref(), Some(":1.5/field"));
        assert_eq!(judged.inner.single_line, Some(true));
        assert_eq!(judged.inner.window_title, "Doc - Browser");
        assert_eq!(judged.inner.url.as_deref(), Some("https://example.com/a"));
    }

    #[test]
    fn private_windows_excluded_sites_and_untitled_browsers_are_refused() {
        let mut policy = policy();
        policy.capture_excluded_domains = vec!["bank.example".into()];
        let mut firefox = window("Firefox", "firefox");
        firefox.title = "Bank — Private Browsing".into();
        let judged = judge(1, &policy, 99, Some(&firefox), |_| None);
        assert_eq!(
            judged.refusal,
            Some(Refusal::Unsupported(reasons::EXCLUDED_SITE))
        );

        firefox.title = String::new();
        let judged = judge(1, &policy, 99, Some(&firefox), |_| None);
        assert_eq!(
            judged.refusal,
            Some(Refusal::Unsupported(reasons::UNVERIFIABLE_SITE))
        );

        firefox.title = "Banking".into();
        let bank = focused::Surroundings {
            title: "Banking".into(),
            url: Some("https://app.bank.example/transfer".into()),
            ..field()
        };
        let judged = judge(1, &policy, 99, Some(&firefox), |_| Some(bank));
        assert_eq!(
            judged.refusal,
            Some(Refusal::Unsupported(reasons::EXCLUDED_SITE))
        );
    }
}
