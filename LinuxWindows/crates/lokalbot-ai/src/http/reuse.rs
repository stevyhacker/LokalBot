use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use parking_lot::Mutex;
use ureq::middleware::MiddlewareNext;

const MAXIMUM_IDLE_TIME: Duration = Duration::from_secs(1);
const MAXIMUM_IDLE_CONNECTIONS: usize = 4;

static SHARED: Pool = Pool::new(MAXIMUM_IDLE_TIME);

struct Pool {
    maximum_idle_time: Duration,
    idle: Mutex<Idle>,
}

struct Idle {
    links: Vec<IdleLink>,
    closing: bool,
}

struct IdleLink {
    link: Link,
    since: Instant,
    since_wall: SystemTime,
}

impl IdleLink {
    fn is_fresh(&self, limit: Duration, now: Instant, wall: SystemTime) -> bool {
        now.duration_since(self.since) < limit
            && wall
                .duration_since(self.since_wall)
                .is_ok_and(|idle| idle < limit)
    }
}

struct Link {
    origin: String,
    timeout: Duration,
    agent: ureq::Agent,
    server_keeps_open: Arc<AtomicBool>,
}

pub(crate) struct Lease {
    link: Option<Link>,
    pool: &'static Pool,
}

impl Deref for Lease {
    type Target = ureq::Agent;

    fn deref(&self) -> &ureq::Agent {
        &self.link.as_ref().expect("held until dropped").agent
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(link) = self.link.take()
            && link.server_keeps_open.load(Ordering::Relaxed)
        {
            self.pool.park(link);
        }
    }
}

pub(crate) fn agent(base_url: &str, timeout: Duration) -> Lease {
    SHARED.agent(base_url, timeout)
}

impl Pool {
    const fn new(maximum_idle_time: Duration) -> Self {
        Self {
            maximum_idle_time,
            idle: Mutex::new(Idle {
                links: Vec::new(),
                closing: false,
            }),
        }
    }

    fn agent(&'static self, base_url: &str, timeout: Duration) -> Lease {
        let origin = lokalbot_core::access::origin_of(base_url)
            .filter(|_| !lokalbot_core::access::is_loopback_url(base_url));
        let link = match origin {
            Some(origin) => self
                .take(&origin, timeout)
                .unwrap_or_else(|| self.open(base_url, origin, timeout)),
            None => Link {
                origin: String::new(),
                timeout,
                agent: super::agent(base_url, timeout),
                server_keeps_open: Arc::default(),
            },
        };
        Lease {
            link: Some(link),
            pool: self,
        }
    }

    fn open(&self, base_url: &str, origin: String, timeout: Duration) -> Link {
        let server_keeps_open = Arc::new(AtomicBool::new(false));
        let observed = server_keeps_open.clone();
        let config = super::config(base_url, timeout)
            .max_idle_connections(1)
            .max_idle_age(self.maximum_idle_time)
            .middleware(
                move |request: ureq::http::Request<ureq::SendBody>, next: MiddlewareNext| {
                    observed.store(false, Ordering::Relaxed);
                    let response = next.handle(request)?;
                    observed.store(promises_to_stay_open(&response), Ordering::Relaxed);
                    Ok(response)
                },
            )
            .build();
        Link {
            origin,
            timeout,
            agent: ureq::Agent::new_with_config(config),
            server_keeps_open,
        }
    }

    fn take(&self, origin: &str, timeout: Duration) -> Option<Link> {
        let mut idle = self.idle.lock();
        let (now, wall) = (Instant::now(), SystemTime::now());
        idle.links
            .retain(|idle| idle.is_fresh(self.maximum_idle_time, now, wall));
        let at = idle
            .links
            .iter()
            .rposition(|idle| idle.link.origin == origin && idle.link.timeout == timeout)?;
        let link = idle.links.remove(at).link;
        drop(idle);
        link.server_keeps_open.store(false, Ordering::Relaxed);
        let same_proxy = link.agent.config().proxy() == ureq::Proxy::try_from_env().as_ref();
        same_proxy.then_some(link)
    }

    fn park(&'static self, link: Link) {
        let mut idle = self.idle.lock();
        if idle.links.len() >= MAXIMUM_IDLE_CONNECTIONS {
            idle.links.remove(0);
        }
        idle.links.push(IdleLink {
            link,
            since: Instant::now(),
            since_wall: SystemTime::now(),
        });
        if !idle.closing {
            idle.closing = std::thread::Builder::new()
                .name("idle-connections".into())
                .spawn(|| self.close_when_idle())
                .is_ok();
            if !idle.closing {
                idle.links.clear();
            }
        }
    }

    fn close_when_idle(&self) {
        loop {
            let wait = {
                let mut idle = self.idle.lock();
                let (now, wall) = (Instant::now(), SystemTime::now());
                idle.links
                    .retain(|idle| idle.is_fresh(self.maximum_idle_time, now, wall));
                let Some(oldest) = idle.links.first() else {
                    idle.closing = false;
                    return;
                };
                self.maximum_idle_time
                    .saturating_sub(now.duration_since(oldest.since))
            };
            std::thread::sleep(wait);
        }
    }
}

fn promises_to_stay_open(response: &ureq::http::Response<ureq::Body>) -> bool {
    response
        .headers()
        .get_all("connection")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|token| token.trim().eq_ignore_ascii_case("keep-alive"))
}

#[cfg(test)]
pub(crate) mod tests;
