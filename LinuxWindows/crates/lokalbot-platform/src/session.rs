#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Desktop {
    Windows,
    X11,
    Hyprland,
    Sway,
    Kde,
    Gnome,
    OtherWayland(String),
    Headless,
}

impl Desktop {
    pub fn label(&self) -> String {
        match self {
            Self::Windows => "Windows".into(),
            Self::X11 => "X11".into(),
            Self::Hyprland => "Hyprland".into(),
            Self::Sway => "Sway".into(),
            Self::Kde => "KDE Plasma (Wayland)".into(),
            Self::Gnome => "GNOME (Wayland)".into(),
            Self::OtherWayland(name) if name.is_empty() => "Wayland".into(),
            Self::OtherWayland(name) => format!("{name} (Wayland)"),
            Self::Headless => "no desktop session".into(),
        }
    }

    pub fn tiles_windows(&self) -> bool {
        matches!(self, Self::Hyprland | Self::Sway)
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

pub fn is_wayland() -> bool {
    if cfg!(windows) {
        return false;
    }
    env("WAYLAND_DISPLAY").is_some()
        || env("XDG_SESSION_TYPE").is_some_and(|kind| kind.eq_ignore_ascii_case("wayland"))
}

#[cfg(target_os = "linux")]
pub fn has_x11_display() -> bool {
    env("DISPLAY").is_some() && x11rb::connect(None).is_ok()
}

pub fn desktop() -> Desktop {
    if cfg!(windows) {
        return Desktop::Windows;
    }
    if is_wayland() {
        let current = env("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let lower = current.to_lowercase();
        if env("HYPRLAND_INSTANCE_SIGNATURE").is_some() || lower.contains("hyprland") {
            return Desktop::Hyprland;
        }
        if env("SWAYSOCK").is_some() || lower.split(':').any(|part| part == "sway") {
            return Desktop::Sway;
        }
        if lower.split(':').any(|part| part == "kde") || env("KDE_FULL_SESSION").is_some() {
            return Desktop::Kde;
        }
        if lower.split(':').any(|part| part == "gnome") {
            return Desktop::Gnome;
        }
        return Desktop::OtherWayland(current);
    }
    if env("DISPLAY").is_some() {
        return Desktop::X11;
    }
    Desktop::Headless
}

#[cfg(target_os = "linux")]
pub fn on_termination(then: impl FnOnce() + Send + 'static) {
    termination::register(then);
}

#[cfg(target_os = "linux")]
mod termination {
    use std::io;
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    use std::sync::atomic::{AtomicI32, Ordering};

    static WRITE_FD: AtomicI32 = AtomicI32::new(-1);

    pub(super) fn create_self_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
        let mut fds = [-1; 2];
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let read_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        let write_fd = unsafe { OwnedFd::from_raw_fd(fds[1]) };
        let flags = unsafe { libc::fcntl(write_fd.as_raw_fd(), libc::F_GETFL) };
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        if unsafe {
            libc::fcntl(
                write_fd.as_raw_fd(),
                libc::F_SETFL,
                flags | libc::O_NONBLOCK,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok((read_fd, write_fd))
    }

    pub(super) fn write_signal_byte(fd: i32, signal: libc::c_int) {
        if fd < 0 {
            return;
        }
        let saved_errno = unsafe { *libc::__errno_location() };
        let byte = signal as u8;
        let _ = unsafe { libc::write(fd, (&byte as *const u8).cast(), 1) };
        unsafe { *libc::__errno_location() = saved_errno };
    }

    extern "C" fn handle_termination(signal: libc::c_int) {
        write_signal_byte(WRITE_FD.load(Ordering::Acquire), signal);
    }

    pub(super) fn install_handler(
        signal: libc::c_int,
        handler: extern "C" fn(libc::c_int),
    ) -> io::Result<libc::sigaction> {
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = handler as extern "C" fn(libc::c_int) as libc::sighandler_t;
        action.sa_flags = libc::SA_RESETHAND | libc::SA_RESTART;
        unsafe { libc::sigemptyset(&mut action.sa_mask) };
        let mut previous: libc::sigaction = unsafe { std::mem::zeroed() };
        if unsafe { libc::sigaction(signal, &action, &mut previous) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(previous)
    }

    pub(super) fn wait_for_signal(read_fd: OwnedFd) -> io::Result<u8> {
        let mut byte = 0u8;
        loop {
            let n = unsafe { libc::read(read_fd.as_raw_fd(), (&mut byte as *mut u8).cast(), 1) };
            if n > 0 {
                return Ok(byte);
            }
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "signal pipe closed",
                ));
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(err);
        }
    }

    pub(super) fn register(then: impl FnOnce() + Send + 'static) {
        let (read_fd, write_fd) = match create_self_pipe() {
            Ok(pipe) => pipe,
            Err(err) => {
                log::warn!("no handling of termination signals: {err}");
                return;
            }
        };
        let raw_write = write_fd.as_raw_fd();
        if WRITE_FD
            .compare_exchange(-1, raw_write, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            log::warn!("termination signal handling is already registered");
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("lokalbot-termination".into())
            .spawn(move || {
                if wait_for_signal(read_fd).is_ok() {
                    then();
                }
            });
        if let Err(err) = spawned {
            WRITE_FD.store(-1, Ordering::Release);
            log::warn!("no handling of termination signals: {err}");
            return;
        }
        let mut installed = false;
        for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
            match install_handler(signal, handle_termination) {
                Ok(_) => installed = true,
                Err(err) => log::warn!("could not install handler for signal {signal}: {err}"),
            }
        }
        if installed {
            std::mem::forget(write_fd);
        } else {
            WRITE_FD.store(-1, Ordering::Release);
        }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::atomic::{AtomicI32, Ordering};
        use std::time::Duration;

        use super::*;

        static TEST_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

        extern "C" fn handle_test_signal(signal: libc::c_int) {
            write_signal_byte(TEST_WRITE_FD.load(Ordering::Acquire), signal);
        }

        #[test]
        fn self_pipe_sets_cloexec_and_nonblocking_write_end() {
            let (read_fd, write_fd) = create_self_pipe().unwrap();
            let read_fd_flags = unsafe { libc::fcntl(read_fd.as_raw_fd(), libc::F_GETFD) };
            let write_fd_flags = unsafe { libc::fcntl(write_fd.as_raw_fd(), libc::F_GETFD) };
            let read_status = unsafe { libc::fcntl(read_fd.as_raw_fd(), libc::F_GETFL) };
            let write_status = unsafe { libc::fcntl(write_fd.as_raw_fd(), libc::F_GETFL) };

            assert_ne!(read_fd_flags & libc::FD_CLOEXEC, 0);
            assert_ne!(write_fd_flags & libc::FD_CLOEXEC, 0);
            assert_eq!(read_status & libc::O_NONBLOCK, 0);
            assert_ne!(write_status & libc::O_NONBLOCK, 0);
        }

        #[test]
        fn sigaction_delivers_signal_through_self_pipe() {
            let (read_fd, write_fd) = create_self_pipe().unwrap();
            TEST_WRITE_FD.store(write_fd.as_raw_fd(), Ordering::Release);
            let previous = install_handler(libc::SIGUSR1, handle_test_signal).unwrap();

            let (tx, rx) = crossbeam_channel::bounded(1);
            let waiter = std::thread::spawn(move || {
                let signal = wait_for_signal(read_fd).unwrap();
                let _ = tx.send(signal);
            });

            assert_eq!(unsafe { libc::raise(libc::SIGUSR1) }, 0);
            let delivered = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(delivered, libc::SIGUSR1 as u8);

            unsafe { libc::sigaction(libc::SIGUSR1, &previous, std::ptr::null_mut()) };
            TEST_WRITE_FD.store(-1, Ordering::Release);
            drop(write_fd);
            waiter.join().unwrap();
        }
    }
}
