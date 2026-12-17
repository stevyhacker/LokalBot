use super::{Issue, Result, Stop};
use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded};

type Task<T> = Box<dyn FnOnce(Stop) -> Result<T> + Send>;
struct Request<T> {
    task: Task<T>,
    stop: Stop,
    reply: Sender<Result<T>>,
}

pub(super) struct Worker<T> {
    requests: Sender<Request<T>>,
    waiting: Receiver<Request<T>>,
    running: Option<(Stop, Receiver<Result<T>>)>,
}

impl<T> Worker<T> {
    pub(super) fn interrupt(&mut self) {
        if let Some((stop, _)) = self.running.take() {
            stop.cancel();
        }
        let _ = self.waiting.try_recv();
    }
}

impl<T> Drop for Worker<T> {
    fn drop(&mut self) {
        self.interrupt();
    }
}

impl<T: Send + 'static> Worker<T> {
    pub(super) fn new(name: &str) -> Result<Self> {
        let (tx, rx) = bounded::<Request<T>>(1);
        let waiting = rx.clone();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                for request in rx {
                    if !request.stop.cancelled() {
                        let result = (request.task)(request.stop);
                        let _ = request.reply.try_send(result);
                    }
                }
            })
            .map_err(|_| Issue::Unavailable)?;
        Ok(Self {
            requests: tx,
            waiting,
            running: None,
        })
    }

    pub(super) fn start(
        &mut self,
        task: impl FnOnce(Stop) -> Result<T> + Send + 'static,
    ) -> Result<()> {
        self.interrupt();
        let (tx, rx) = bounded(1);
        let stop = Stop::default();
        self.requests
            .try_send(Request {
                task: Box::new(task),
                stop: stop.clone(),
                reply: tx,
            })
            .map_err(|_| Issue::Unavailable)?;
        self.running = Some((stop, rx));
        Ok(())
    }

    pub(super) fn poll(&mut self) -> Option<Result<T>> {
        let (_, rx) = self.running.as_ref()?;
        let value = match rx.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(Issue::Unavailable),
            Ok(value) => value,
        };
        self.running = None;
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn interruptions_drop_in_flight_and_queued_results() {
        let mut worker = Worker::new("interrupt").unwrap();
        let (tx, rx) = bounded(1);
        let (go, wait) = bounded(1);
        worker
            .start(move |stop| {
                tx.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(2)).unwrap();
                assert!(stop.cancelled());
                Ok(1)
            })
            .unwrap();
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.start(|_| Ok(2)).unwrap();
        worker.start(|_| Ok(3)).unwrap();
        go.send(()).unwrap();
        let result = worker
            .running
            .as_ref()
            .unwrap()
            .1
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert_eq!(result, Ok(3));
    }
}
