use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::Value;

use super::session::Event;
use crate::messages::Message;
use crate::wire::Channel;

const MAX_FINISHED: usize = 100;
const MAX_IN_FLIGHT_PER_DEVICE: usize = 4;
const MAX_IN_FLIGHT_TOTAL: usize = 16;
const STOPPED_MESSAGE: &str = "Your computer stopped answering this question.";

#[derive(Default)]
pub(crate) struct Answers {
    entries: Mutex<HashMap<(String, String), Arc<Answer>>>,
}

impl Answers {
    pub fn begin(
        &self,
        device_id: &str,
        request_id: &str,
        retention: Duration,
    ) -> Option<(Arc<Answer>, bool)> {
        let mut entries = self.entries.lock();
        entries.retain(|_, answer| !answer.expired(retention));
        let mut finished: Vec<(Instant, (String, String))> = entries
            .iter()
            .filter_map(|(key, answer)| answer.finished_at().map(|at| (at, key.clone())))
            .collect();
        if finished.len() > MAX_FINISHED {
            finished.sort();
            for (_, key) in finished.iter().take(finished.len() - MAX_FINISHED) {
                entries.remove(key);
            }
        }
        let key = (device_id.to_owned(), request_id.to_owned());
        if let Some(answer) = entries.get(&key) {
            return Some((Arc::clone(answer), false));
        }
        let mut in_flight_total = 0usize;
        let mut in_flight_device = 0usize;
        for ((entry_device, _), answer) in entries.iter() {
            if answer.finished_at().is_none() {
                in_flight_total += 1;
                if entry_device == device_id {
                    in_flight_device += 1;
                }
            }
        }
        if in_flight_device >= MAX_IN_FLIGHT_PER_DEVICE || in_flight_total >= MAX_IN_FLIGHT_TOTAL {
            return None;
        }
        let answer = Arc::new(Answer {
            request_id: request_id.to_owned(),
            invalidated: AtomicBool::new(false),
            delivery: Mutex::new(()),
            state: Mutex::new(State::default()),
        });
        entries.insert(key, Arc::clone(&answer));
        Some((answer, true))
    }

    fn forget(&self, answer: &Arc<Answer>) {
        self.entries
            .lock()
            .retain(|_, kept| !Arc::ptr_eq(kept, answer));
    }

    pub fn forget_device(&self, device_id: &str) {
        self.entries
            .lock()
            .retain(|(device, _), _| device != device_id);
    }

    pub fn clear_all(&self) {
        let pending: Vec<Arc<Answer>> = {
            let mut entries = self.entries.lock();
            entries.drain().map(|(_, answer)| answer).collect()
        };
        let mut notifications: Vec<(Listener, String)> = Vec::new();
        for answer in pending {
            for listener in answer.invalidate() {
                notifications.push((listener, answer.request_id.clone()));
            }
        }
        if !notifications.is_empty() {
            let _ = std::thread::Builder::new()
                .name("lokalbot-sync-cancel-answers".into())
                .spawn(move || {
                    for (listener, request_id) in notifications {
                        let _ = listener.channel.send(&Message::AskFailed {
                            request_id,
                            message: STOPPED_MESSAGE.into(),
                        });
                        let _ = listener.events.send(Event::AskFinished);
                    }
                });
        }
    }
}

pub(crate) struct Answer {
    request_id: String,
    invalidated: AtomicBool,
    delivery: Mutex<()>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    text: String,
    outcome: Option<Outcome>,
    finished_at: Option<Instant>,
    listeners: Vec<Listener>,
    invalidated: bool,
}

struct Listener {
    channel: Arc<Channel>,
    events: Sender<Event>,
}

enum Outcome {
    Done(Value),
    Failed(String),
}

impl Answer {
    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    fn invalidate(&self) -> Vec<Listener> {
        self.invalidated.store(true, Ordering::SeqCst);
        let mut state = self.state.lock();
        state.invalidated = true;
        state.text.clear();
        if state.outcome.is_none() {
            state.outcome = Some(Outcome::Failed(STOPPED_MESSAGE.into()));
            state.finished_at = Some(Instant::now());
        }
        std::mem::take(&mut state.listeners)
    }

    pub fn attach(&self, channel: &Arc<Channel>, events: &Sender<Event>) -> bool {
        let _delivery = self.delivery.lock();
        let (replay_text, immediate_end, invalidated) = {
            let mut state = self.state.lock();
            if state.invalidated || self.invalidated.load(Ordering::SeqCst) {
                (None, None, true)
            } else {
                let replay = (!state.text.is_empty()).then(|| state.text.clone());
                if let Some(outcome) = &state.outcome {
                    (replay, Some(self.end_message(outcome)), false)
                } else {
                    state.listeners.push(Listener {
                        channel: Arc::clone(channel),
                        events: events.clone(),
                    });
                    (replay, None, false)
                }
            }
        };
        if invalidated {
            let _ = channel.send(&Message::AskFailed {
                request_id: self.request_id.clone(),
                message: STOPPED_MESSAGE.into(),
            });
            let _ = events.send(Event::AskFinished);
            return false;
        }
        if self.invalidated.load(Ordering::SeqCst) {
            if immediate_end.is_some() {
                let _ = channel.send(&Message::AskFailed {
                    request_id: self.request_id.clone(),
                    message: STOPPED_MESSAGE.into(),
                });
                let _ = events.send(Event::AskFinished);
            }
            return false;
        }
        if let Some(text) = replay_text {
            let _ = channel.send(&Message::AskDelta {
                request_id: self.request_id.clone(),
                text,
            });
        }
        if let Some(message) = immediate_end {
            if self.invalidated.load(Ordering::SeqCst) {
                let _ = channel.send(&Message::AskFailed {
                    request_id: self.request_id.clone(),
                    message: STOPPED_MESSAGE.into(),
                });
                let _ = events.send(Event::AskFinished);
                return false;
            }
            let _ = channel.send(&message);
            let _ = events.send(Event::AskFinished);
        }
        true
    }

    pub fn delta(&self, text: String) {
        let _delivery = self.delivery.lock();
        let channels: Vec<Arc<Channel>> = {
            let mut state = self.state.lock();
            if state.invalidated || state.outcome.is_some() {
                return;
            }
            state.text.push_str(&text);
            state
                .listeners
                .iter()
                .map(|listener| Arc::clone(&listener.channel))
                .collect()
        };
        if channels.is_empty() || self.invalidated.load(Ordering::SeqCst) {
            return;
        }
        let message = Message::AskDelta {
            request_id: self.request_id.clone(),
            text,
        };
        let mut dead: Vec<Arc<Channel>> = Vec::new();
        for channel in channels {
            if self.invalidated.load(Ordering::SeqCst) {
                return;
            }
            if channel.send(&message).is_err() {
                dead.push(channel);
            }
        }
        if !dead.is_empty() {
            let mut state = self.state.lock();
            state
                .listeners
                .retain(|listener| !dead.iter().any(|ch| Arc::ptr_eq(&listener.channel, ch)));
        }
    }

    pub fn done(&self, result: Value) {
        self.end(Outcome::Done(result));
    }

    pub fn failed(self: &Arc<Self>, answers: &Answers, message: String) {
        if self.end(Outcome::Failed(message)) {
            answers.forget(self);
        }
    }

    fn end(&self, outcome: Outcome) -> bool {
        let _delivery = self.delivery.lock();
        let (listeners, message) = {
            let mut state = self.state.lock();
            if state.invalidated || state.outcome.is_some() {
                return false;
            }
            let message = self.end_message(&outcome);
            state.outcome = Some(outcome);
            state.finished_at = Some(Instant::now());
            (std::mem::take(&mut state.listeners), message)
        };
        for listener in listeners {
            let wire_message = if self.invalidated.load(Ordering::SeqCst) {
                Message::AskFailed {
                    request_id: self.request_id.clone(),
                    message: STOPPED_MESSAGE.into(),
                }
            } else {
                match &message {
                    Message::AskDone { request_id, result } => Message::AskDone {
                        request_id: request_id.clone(),
                        result: result.clone(),
                    },
                    Message::AskFailed {
                        request_id,
                        message,
                    } => Message::AskFailed {
                        request_id: request_id.clone(),
                        message: message.clone(),
                    },
                    _ => continue,
                }
            };
            let _ = listener.channel.send(&wire_message);
            let _ = listener.events.send(Event::AskFinished);
        }
        true
    }

    fn end_message(&self, outcome: &Outcome) -> Message {
        match outcome {
            Outcome::Done(result) => Message::AskDone {
                request_id: self.request_id.clone(),
                result: result.clone(),
            },
            Outcome::Failed(message) => Message::AskFailed {
                request_id: self.request_id.clone(),
                message: message.clone(),
            },
        }
    }

    fn finished_at(&self) -> Option<Instant> {
        self.state.lock().finished_at
    }

    fn expired(&self, retention: Duration) -> bool {
        self.finished_at()
            .is_some_and(|at| at.elapsed() >= retention)
    }
}

#[cfg(test)]
mod tests {
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc;

    use serde_json::json;

    use super::*;
    use crate::keys::key_array;
    use crate::wire::{Inbox, RawConn, Tuning, session_handshake};

    fn channel_pair() -> (Arc<Channel>, Arc<Channel>, Inbox) {
        let tuning = Tuning {
            idle_timeout: Duration::from_secs(5),
            ..Tuning::default()
        };
        let mac_key = crate::generate_static_key();
        let phone_key = crate::generate_static_key();
        let mac_priv = key_array(&mac_key.private_key, "mac").unwrap();
        let mac_pub = key_array(&mac_key.public_key, "mac pub").unwrap();
        let phone_priv = key_array(&phone_key.private_key, "phone").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let client_stream = TcpStream::connect(addr).unwrap();
        let (server_stream, _) = listener.accept().unwrap();

        let mut server_raw = RawConn::new(server_stream, &tuning).unwrap();
        let mut client_raw = RawConn::new(client_stream, &tuning).unwrap();
        let mut server_hs = session_handshake(&mac_priv, None).unwrap();
        let mut client_hs = session_handshake(&phone_priv, Some(&mac_pub)).unwrap();

        client_raw.write_handshake(&mut client_hs).unwrap();
        server_raw.read_handshake(&mut server_hs).unwrap();
        server_raw.write_handshake(&mut server_hs).unwrap();
        client_raw.read_handshake(&mut client_hs).unwrap();

        let (server_ch, _) = server_raw
            .into_channel(server_hs.into_transport_mode().unwrap())
            .unwrap();
        let (client_ch, client_rx) = client_raw
            .into_channel(client_hs.into_transport_mode().unwrap())
            .unwrap();
        (server_ch, client_ch, client_rx)
    }

    #[test]
    fn attaching_prefetched_answer_after_clear_all_replays_nothing_and_fails() {
        let answers = Answers::default();
        let (answer, is_new) = answers
            .begin("dev-1", "req-1", Duration::from_secs(60))
            .unwrap();
        assert!(is_new);
        answer.delta("Secret cached text".into());
        answer.done(json!({"requestId": "req-1", "answer": "Secret cached text"}));

        let (prefetched, is_new_second) = answers
            .begin("dev-1", "req-1", Duration::from_secs(60))
            .unwrap();
        assert!(!is_new_second);

        answers.clear_all();

        let (server_ch, client_ch, mut client_rx) = channel_pair();
        let (events_tx, events_rx) = mpsc::channel();
        assert!(!prefetched.attach(&server_ch, &events_tx));

        let tuning = Tuning::default();
        let msg = client_rx
            .recv(
                &client_ch,
                &tuning,
                Some(Instant::now() + Duration::from_secs(2)),
            )
            .unwrap();
        assert!(
            matches!(msg, Message::AskFailed { ref request_id, .. } if request_id == "req-1"),
            "{msg:?}"
        );
        assert!(matches!(
            events_rx.recv_timeout(Duration::from_secs(1)),
            Ok(Event::AskFinished)
        ));
    }

    #[test]
    fn clear_all_returns_immediately_without_blocking_on_stalled_listener_io() {
        let answers = Answers::default();
        let (answer, _) = answers
            .begin("dev-1", "req-2", Duration::from_secs(60))
            .unwrap();
        let (server_ch, client_ch, _client_rx) = channel_pair();
        let (events_tx, _events_rx) = mpsc::channel();
        assert!(answer.attach(&server_ch, &events_tx));

        let writing_answer = Arc::clone(&answer);
        let writer = std::thread::spawn(move || {
            let chunk = "x".repeat(512 * 1024);
            for _ in 0..32 {
                if writing_answer.invalidated.load(Ordering::SeqCst) {
                    break;
                }
                writing_answer.delta(chunk.clone());
            }
        });
        std::thread::sleep(Duration::from_millis(30));

        let started = Instant::now();
        answers.clear_all();
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(answer.invalidated.load(Ordering::SeqCst));

        server_ch.close();
        client_ch.close();
        let _ = writer.join();
    }

    #[test]
    fn caps_concurrent_in_flight_asks_per_device_and_globally() {
        let answers = Answers::default();
        let retention = Duration::from_secs(60);
        let mut first_device = Vec::new();
        for i in 0..MAX_IN_FLIGHT_PER_DEVICE {
            let (answer, is_new) = answers
                .begin("dev-1", &format!("req-{i}"), retention)
                .unwrap();
            assert!(is_new);
            first_device.push(answer);
        }
        assert!(answers.begin("dev-1", "req-overflow", retention).is_none());
        assert!(matches!(
            answers.begin("dev-1", "req-0", retention),
            Some((_, false))
        ));

        first_device[0].done(json!({"requestId": "req-0", "answer": "done"}));
        let (_replacement, is_new) = answers.begin("dev-1", "req-after-done", retention).unwrap();
        assert!(is_new);

        let mut remaining = MAX_IN_FLIGHT_TOTAL - MAX_IN_FLIGHT_PER_DEVICE;
        let mut device_index = 2usize;
        while remaining > 0 {
            let device = format!("dev-{device_index}");
            device_index += 1;
            let count = remaining.min(MAX_IN_FLIGHT_PER_DEVICE);
            for i in 0..count {
                assert!(
                    answers
                        .begin(&device, &format!("r-{i}"), retention)
                        .is_some()
                );
            }
            remaining -= count;
        }
        assert!(answers.begin("dev-extra", "r-0", retention).is_none());
    }
}
