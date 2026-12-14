use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use parking_lot::Mutex;

use crate::error::{Result, SyncError};
use crate::wire::Channel;

#[derive(Default)]
struct CancelState {
    cancelled: bool,
    channels: Vec<(u64, Arc<Channel>)>,
    streams: Vec<(u64, TcpStream)>,
}

#[derive(uniffi::Object)]
pub struct CancelToken {
    cancelled: AtomicBool,
    next_id: AtomicU64,
    state: Mutex<CancelState>,
}

#[uniffi::export]
impl CancelToken {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            cancelled: AtomicBool::new(false),
            next_id: AtomicU64::new(1),
            state: Mutex::new(CancelState::default()),
        })
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let (channels, streams) = {
            let mut state = self.state.lock();
            state.cancelled = true;
            (
                std::mem::take(&mut state.channels),
                std::mem::take(&mut state.streams),
            )
        };
        for (_, channel) in channels {
            channel.close();
        }
        for (_, stream) in streams {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

pub(crate) struct StreamGuard<'a> {
    token: &'a CancelToken,
    id: u64,
}

impl Drop for StreamGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.token.state.lock();
        state.streams.retain(|(id, _)| *id != self.id);
    }
}

pub(crate) struct ChannelGuard<'a> {
    token: &'a CancelToken,
    id: u64,
}

impl Drop for ChannelGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.token.state.lock();
        state.channels.retain(|(id, _)| *id != self.id);
    }
}

impl CancelToken {
    pub(crate) fn attach_stream(&self, stream: &TcpStream) -> Result<StreamGuard<'_>> {
        let cloned = stream.try_clone()?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut state = self.state.lock();
        if state.cancelled {
            drop(state);
            let _ = cloned.shutdown(Shutdown::Both);
            return Err(SyncError::cancelled());
        }
        state.streams.push((id, cloned));
        Ok(StreamGuard { token: self, id })
    }

    pub(crate) fn attach_channel(&self, channel: &Arc<Channel>) -> Result<ChannelGuard<'_>> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut state = self.state.lock();
        if state.cancelled {
            drop(state);
            channel.close();
            return Err(SyncError::cancelled());
        }
        state.channels.push((id, Arc::clone(channel)));
        Ok(ChannelGuard { token: self, id })
    }
}

pub(crate) fn cancelled(cancel: Option<&CancelToken>) -> bool {
    cancel.is_some_and(CancelToken::is_cancelled)
}

pub(crate) fn check(cancel: Option<&CancelToken>) -> Result<()> {
    if cancelled(cancel) {
        return Err(SyncError::cancelled());
    }
    Ok(())
}

pub(crate) fn guard_stream<'a>(
    cancel: Option<&'a CancelToken>,
    stream: &TcpStream,
) -> Result<Option<StreamGuard<'a>>> {
    cancel.map(|token| token.attach_stream(stream)).transpose()
}

pub(crate) fn guard_channel<'a>(
    cancel: Option<&'a CancelToken>,
    channel: &Arc<Channel>,
) -> Result<Option<ChannelGuard<'a>>> {
    cancel
        .map(|token| token.attach_channel(channel))
        .transpose()
}

pub(crate) fn settle<T>(cancel: Option<&CancelToken>, result: Result<T>) -> Result<T> {
    match result {
        Err(error) if cancelled(cancel) && !matches!(error, SyncError::Revoked(_)) => {
            Err(SyncError::cancelled())
        }
        other => other,
    }
}
