use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicUsize;
use std::sync::{Barrier, mpsc};

use serde_json::json;

use super::*;
use crate::http::{get, post_json, post_stream};

const LONG: Duration = Duration::from_secs(3_600);
const TIMEOUT: Duration = Duration::from_secs(30);
const REMOTE: &str = "https://models.example/v1";

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Server {
    KeepsOpen,
    ClosesSilently,
    AnnouncesClose,
    ClosesAfterPromising,
    CutsSecondReply,
    DropsSecondRequest,
}

pub(crate) struct Stub {
    pub(crate) url: String,
    accepted: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<Vec<String>>>>,
    closed: mpsc::Receiver<()>,
}

impl Stub {
    pub(crate) fn start(server: Server) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let accepted = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (closing, closed) = mpsc::channel();
        let (count, log) = (accepted.clone(), requests.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                count.fetch_add(1, Ordering::SeqCst);
                let (log, closing) = (log.clone(), closing.clone());
                std::thread::spawn(move || {
                    serve(stream, server, &log);
                    let _ = closing.send(());
                });
            }
        });
        Self {
            url,
            accepted,
            requests,
            closed,
        }
    }

    pub(crate) fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }
}

fn read_request(reader: &mut BufReader<TcpStream>) -> Option<Vec<String>> {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end().to_string();
        if line.is_empty() {
            break;
        }
        lines.push(line);
    }
    let length = lines
        .iter()
        .find_map(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .and_then(|value| value.trim().parse().ok())
        })
        .unwrap_or(0);
    reader.read_exact(&mut vec![0; length]).ok()?;
    Some(lines)
}

fn serve(mut out: TcpStream, server: Server, log: &Mutex<Vec<Vec<String>>>) {
    let mut reader = BufReader::new(out.try_clone().unwrap());
    let mut served = 0;
    while let Some(request) = read_request(&mut reader) {
        log.lock().push(request);
        served += 1;
        if served == 2 && server == Server::DropsSecondRequest {
            return;
        }
        let body = br#"{"choices":[{"message":{"content":"ok"},"finish_reason":"stop"}],"message":{"content":"ok"},"content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn"}"#;
        let connection = match server {
            Server::ClosesSilently => "",
            Server::AnnouncesClose => "Connection: close\r\n",
            _ => "Connection: Keep-Alive\r\n",
        };
        let head = format!(
            "HTTP/1.1 200 OK\r\n{connection}Content-Length: {}\r\n\r\n",
            body.len()
        );
        let cut = served == 2 && server == Server::CutsSecondReply;
        let sent = if cut { &body[..10] } else { &body[..] };
        if out.write_all(&[head.as_bytes(), sent].concat()).is_err()
            || cut
            || matches!(
                server,
                Server::ClosesSilently | Server::AnnouncesClose | Server::ClosesAfterPromising
            )
        {
            return;
        }
    }
}

fn pool(maximum_idle_time: Duration) -> &'static Pool {
    Box::leak(Box::new(Pool::new(maximum_idle_time)))
}

fn ask(pool: &'static Pool, origin: &str, stub: &Stub, key: &str) -> anyhow::Result<()> {
    let agent = pool.agent(origin, TIMEOUT);
    post_json(&agent, &stub.url, Some(key), &json!({"q": 1})).map(|reply| assert!(reply.ok()))
}

#[test]
fn consecutive_requests_share_one_connection_and_send_their_own_key() {
    let stub = Stub::start(Server::KeepsOpen);
    let pool = pool(LONG);
    for key in ["first", "second", "third"] {
        ask(pool, REMOTE, &stub, key).unwrap();
    }
    let agent = pool.agent(REMOTE, TIMEOUT);
    get(&agent, &stub.url, None).unwrap();
    assert_eq!(stub.accepted(), 1);
    let keys: Vec<Option<String>> = stub
        .requests
        .lock()
        .iter()
        .map(|lines| {
            lines
                .iter()
                .find(|line| line.to_ascii_lowercase().starts_with("authorization:"))
                .map(|line| line.rsplit(' ').next().unwrap().to_string())
        })
        .collect();
    let sent = |key: &str| Some(key.to_string());
    assert_eq!(keys, [sent("first"), sent("second"), sent("third"), None]);
}

#[test]
fn origins_timeouts_and_this_computer_do_not_share() {
    let stub = Stub::start(Server::KeepsOpen);
    let pool = pool(LONG);
    ask(pool, REMOTE, &stub, "k").unwrap();
    ask(pool, "https://other.example/v1", &stub, "k").unwrap();
    assert_eq!(stub.accepted(), 2);
    let agent = pool.agent(REMOTE, TIMEOUT * 2);
    get(&agent, &stub.url, None).unwrap();
    assert_eq!(stub.accepted(), 3);
    ask(pool, &stub.url, &stub, "k").unwrap();
    ask(pool, &stub.url, &stub, "k").unwrap();
    assert_eq!(stub.accepted(), 5);
}

#[test]
fn a_changed_proxy_is_not_answered_by_the_old_connection() {
    let pool = pool(LONG);
    let mut link = pool.open(REMOTE, "https://models.example".into(), TIMEOUT);
    link.agent = ureq::Agent::config_builder()
        .proxy(Some(ureq::Proxy::new("http://old.example:3128").unwrap()))
        .build()
        .into();
    pool.park(link);
    assert!(pool.take("https://models.example", TIMEOUT).is_none());
}

#[test]
fn a_server_that_closes_after_each_reply_is_never_sent_a_second_request() {
    for server in [Server::ClosesSilently, Server::AnnouncesClose] {
        let stub = Stub::start(server);
        let pool = pool(LONG);
        for _ in 0..20 {
            ask(pool, REMOTE, &stub, "k").unwrap();
        }
        assert_eq!(stub.accepted(), 20);
    }
}

#[test]
fn a_connection_the_server_closed_while_idle_is_replaced() {
    let stub = Stub::start(Server::ClosesAfterPromising);
    let pool = pool(LONG);
    ask(pool, REMOTE, &stub, "k").unwrap();
    stub.closed.recv_timeout(TIMEOUT).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    ask(pool, REMOTE, &stub, "k").unwrap();
    assert_eq!(stub.accepted(), 2);
}

#[test]
fn a_dropped_request_or_reply_fails_without_being_sent_again() {
    for server in [Server::DropsSecondRequest, Server::CutsSecondReply] {
        let stub = Stub::start(server);
        let pool = pool(LONG);
        ask(pool, REMOTE, &stub, "k").unwrap();
        assert!(ask(pool, REMOTE, &stub, "k").is_err());
        assert_eq!(stub.requests.lock().len(), 2);
        ask(pool, REMOTE, &stub, "k").unwrap();
        assert_eq!(stub.accepted(), 2);
    }
}

#[test]
fn a_reply_abandoned_halfway_closes_its_connection() {
    let stub = Stub::start(Server::KeepsOpen);
    let pool = pool(LONG);
    {
        let agent = pool.agent(REMOTE, TIMEOUT);
        let stream = post_stream(&agent, &stub.url, None, &json!({})).unwrap();
        drop(stream);
    }
    stub.closed.recv_timeout(TIMEOUT).unwrap();
    ask(pool, REMOTE, &stub, "k").unwrap();
    assert_eq!(stub.accepted(), 2);
}

#[test]
fn concurrent_requests_get_their_own_connections_and_few_stay_open() {
    let stub = Stub::start(Server::KeepsOpen);
    let pool = pool(LONG);
    let together = Barrier::new(10);
    std::thread::scope(|scope| {
        for _ in 0..10 {
            scope.spawn(|| {
                let agent = pool.agent(REMOTE, TIMEOUT);
                assert!(get(&agent, &stub.url, None).unwrap().ok());
                together.wait();
            });
        }
    });
    assert_eq!(stub.accepted(), 10);
    assert_eq!(pool.idle.lock().links.len(), MAXIMUM_IDLE_CONNECTIONS);
}

#[test]
fn an_idle_connection_is_closed_without_another_request() {
    let stub = Stub::start(Server::KeepsOpen);
    let pool = pool(Duration::from_millis(50));
    ask(pool, REMOTE, &stub, "k").unwrap();
    stub.closed.recv_timeout(TIMEOUT).unwrap();
    assert!(pool.idle.lock().links.is_empty());
}

#[test]
fn a_connection_from_before_sleep_or_a_clock_change_is_not_fresh() {
    let pool = pool(LONG);
    let idle = IdleLink {
        link: pool.open(REMOTE, "https://models.example".into(), TIMEOUT),
        since: Instant::now(),
        since_wall: SystemTime::now(),
    };
    let limit = MAXIMUM_IDLE_TIME;
    let soon = Duration::from_millis(10);
    let (now, wall) = (idle.since + soon, idle.since_wall + soon);
    assert!(idle.is_fresh(limit, now, wall));
    assert!(!idle.is_fresh(limit, idle.since + limit, wall));
    assert!(!idle.is_fresh(limit, now, wall + LONG));
    assert!(!idle.is_fresh(limit, now, wall - LONG));
}
