use std::io::{self, Read as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::super::{AcceptKeys, InterceptedKey};

pub(super) const SOCKET_NAME: &str = "kwin-input-method.sock";
pub(super) const VERSION: u32 = 3;
const MAX_LINE: usize = 64 * 1024;
const MAX_OUTBOX: usize = 1024 * 1024;

pub(super) fn authenticate(stream: &UnixStream) -> io::Result<()> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = std::mem::size_of_val(&cred) as libc::socklen_t;
    let got = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if got != 0 {
        return Err(io::Error::last_os_error());
    }
    if len as usize != std::mem::size_of_val(&cred)
        || cred.uid != unsafe { libc::geteuid() }
        || cred.pid <= 0
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    check_executable(cred.pid)
}

fn check_executable(pid: libc::pid_t) -> io::Result<()> {
    let ours = std::fs::metadata("/proc/self/exe")?;
    let peer = std::fs::metadata(format!("/proc/{pid}/exe"))?;
    if ours.dev() != peer.dev() || ours.ino() != peer.ino() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub(super) fn socket_path() -> io::Result<PathBuf> {
    Ok(crate::instance::private_runtime_dir()?.join(SOCKET_NAME))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Key {
    Tab,
    Escape,
    Right,
    Backtick,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
}

impl From<InterceptedKey> for Key {
    fn from(key: InterceptedKey) -> Self {
        match key {
            InterceptedKey::Tab => Self::Tab,
            InterceptedKey::Escape => Self::Escape,
            InterceptedKey::RightArrow => Self::Right,
            InterceptedKey::Backtick => Self::Backtick,
            InterceptedKey::Digit(1) => Self::Digit1,
            InterceptedKey::Digit(2) => Self::Digit2,
            InterceptedKey::Digit(3) => Self::Digit3,
            InterceptedKey::Digit(4) => Self::Digit4,
            InterceptedKey::Digit(_) => Self::Digit5,
        }
    }
}

impl From<Key> for InterceptedKey {
    fn from(key: Key) -> Self {
        match key {
            Key::Tab => Self::Tab,
            Key::Escape => Self::Escape,
            Key::Right => Self::RightArrow,
            Key::Backtick => Self::Backtick,
            Key::Digit1 => Self::Digit(1),
            Key::Digit2 => Self::Digit(2),
            Key::Digit3 => Self::Digit(3),
            Key::Digit4 => Self::Digit(4),
            Key::Digit5 => Self::Digit(5),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(super) enum Event {
    Hello {
        version: u32,
    },
    Field {
        generation: u64,
    },
    NoField,
    State {
        content: Option<(u32, u32)>,
        surrounding: Option<Surrounding>,
    },
    Key {
        key: Key,
    },
    Passed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Surrounding {
    pub text: String,
    pub cursor: u32,
    pub anchor: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub(super) enum Request {
    Hello {
        version: u32,
    },
    Reading {
        on: bool,
    },
    Keys {
        accept: Key,
        full: Option<Key>,
        #[serde(default)]
        picker_count: u8,
    },
    Field {
        generation: u64,
        #[serde(flatten)]
        action: FieldAction,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum FieldAction {
    Grab {
        on: bool,
    },
    Ghost {
        text: String,
        emphasis_chars: usize,
        dark: bool,
    },
    Nudge,
    Commit {
        delete_before: u32,
        delete_after: u32,
        text: String,
        next: String,
        next_emphasis_chars: usize,
        dark: bool,
    },
    PassThrough {
        key: Key,
    },
}

impl Request {
    pub(super) fn keys(keys: AcceptKeys) -> Self {
        Self::Keys {
            accept: keys.accept.into(),
            full: keys.full.map(Key::from),
            picker_count: keys.picker_count,
        }
    }
}

pub(super) fn accept_keys(accept: Key, full: Option<Key>, picker_count: u8) -> AcceptKeys {
    let accept = InterceptedKey::from(accept);
    AcceptKeys {
        accept,
        full: full.map(InterceptedKey::from).filter(|key| *key != accept),
        picker_count,
    }
}

#[derive(Default)]
pub(super) struct Inbox {
    buf: Vec<u8>,
}

impl Inbox {
    pub(super) fn fill(&mut self, stream: &mut UnixStream) -> io::Result<bool> {
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => return Ok(false),
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                    if self.buf.len() > MAX_LINE && !self.buf.contains(&b'\n') {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "a message was too long",
                        ));
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(true),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
    }

    pub(super) fn next<T: DeserializeOwned>(&mut self) -> Option<Result<T, serde_json::Error>> {
        let end = self.buf.iter().position(|b| *b == b'\n')?;
        let line: Vec<u8> = self.buf.drain(..=end).collect();
        Some(serde_json::from_slice(&line[..end]))
    }

    pub(super) fn clear(&mut self) {
        self.buf.clear();
    }
}

#[derive(Default)]
pub(super) struct Outbox {
    buf: Vec<u8>,
}

impl Outbox {
    pub(super) fn push<T: Serialize>(&mut self, message: &T) {
        if serde_json::to_writer(&mut self.buf, message).is_ok() {
            self.buf.push(b'\n');
        }
    }

    pub(super) fn flush(&mut self, stream: &mut UnixStream) -> io::Result<()> {
        while !self.buf.is_empty() {
            match stream.write(&self.buf) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => {
                    self.buf.drain(..n);
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
        if self.buf.len() > MAX_OUTBOX {
            return Err(io::Error::other("the other side stopped reading"));
        }
        Ok(())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_must_run_the_same_executable() {
        let (stream, _other) = UnixStream::pair().unwrap();
        authenticate(&stream).unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("20")
            .spawn()
            .unwrap();
        let result = check_executable(child.id() as libc::pid_t);
        let _ = child.kill();
        child.wait().unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert!(check_executable(-1).is_err());
    }

    fn pair() -> (UnixStream, UnixStream) {
        let (a, b) = UnixStream::pair().unwrap();
        a.set_nonblocking(true).unwrap();
        b.set_nonblocking(true).unwrap();
        (a, b)
    }

    #[test]
    fn messages_cross_whole_even_when_they_arrive_in_pieces() {
        let (mut app, mut helper) = pair();
        let mut outbox = Outbox::default();
        let sent = Event::State {
            content: Some((0x200, 0)),
            surrounding: Some(Surrounding {
                text: "Hvala, šaljem \"danas\"\nsutra".into(),
                cursor: 7,
                anchor: 7,
            }),
        };
        outbox.push(&sent);
        outbox.push(&Event::Key { key: Key::Tab });
        let bytes = outbox.buf.clone();
        let mut inbox = Inbox::default();
        helper.write_all(&bytes[..10]).unwrap();
        assert!(inbox.fill(&mut app).unwrap());
        assert!(inbox.next::<Event>().is_none());
        helper.write_all(&bytes[10..]).unwrap();
        assert!(inbox.fill(&mut app).unwrap());
        assert_eq!(inbox.next::<Event>().unwrap().unwrap(), sent);
        assert_eq!(
            inbox.next::<Event>().unwrap().unwrap(),
            Event::Key { key: Key::Tab }
        );
        assert!(inbox.next::<Event>().is_none());
        helper.shutdown(std::net::Shutdown::Write).unwrap();
        assert!(
            !inbox.fill(&mut app).unwrap(),
            "a closed side reads as gone"
        );
    }

    #[test]
    fn an_endless_line_is_refused_rather_than_held() {
        let (mut app, mut helper) = pair();
        let mut inbox = Inbox::default();
        let junk = vec![b'x'; MAX_LINE + 1];
        let mut sent = 0;
        let refused = loop {
            if sent < junk.len() {
                sent += helper.write(&junk[sent..]).unwrap_or(0);
            }
            match inbox.fill(&mut app) {
                Err(err) => break err,
                Ok(_) if sent >= junk.len() => panic!("an endless line was held"),
                Ok(_) => {}
            }
        };
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn requests_name_their_kind() {
        let mut outbox = Outbox::default();
        let sent = Request::Field {
            generation: 42,
            action: FieldAction::Commit {
                delete_before: 3,
                delete_after: 0,
                text: " up".into(),
                next: " on it".into(),
                next_emphasis_chars: 3,
                dark: true,
            },
        };
        outbox.push(&sent);
        let line = String::from_utf8(outbox.buf.clone()).unwrap();
        assert!(line.contains("\"request\":\"field\""), "{line}");
        assert!(line.contains("\"action\":\"commit\""), "{line}");
        assert!(line.ends_with('\n'));
        let mut inbox = Inbox {
            buf: outbox.buf.clone(),
        };
        assert_eq!(inbox.next::<Request>().unwrap().unwrap(), sent);
    }

    #[test]
    fn accept_keys_survive_the_trip_and_a_doubled_key_counts_once() {
        let keys = AcceptKeys::default();
        let Request::Keys {
            accept,
            full,
            picker_count,
        } = Request::keys(keys)
        else {
            unreachable!()
        };
        assert_eq!(accept_keys(accept, full, picker_count), keys);
        let same = accept_keys(Key::Right, Some(Key::Right), 0);
        assert_eq!(same.accept, InterceptedKey::RightArrow);
        assert_eq!(same.full, None);
    }
}
