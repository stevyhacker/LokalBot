use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

pub(crate) fn spawn_tied(command: Command) -> io::Result<Child> {
    #[cfg(target_os = "linux")]
    {
        linux::spawn(command)
    }
    #[cfg(windows)]
    {
        let mut command = command;
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
        let child = command.spawn()?;
        windows::assign_to_job(&child);
        Ok(child)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let mut command = command;
        command.spawn()
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io;
    use std::os::unix::process::CommandExt as _;
    use std::process::{Child, Command};
    use std::sync::mpsc;

    use parking_lot::Mutex;

    pub(super) struct Job {
        command: Command,
        reply: mpsc::Sender<io::Result<Child>>,
    }

    pub(super) struct Spawner {
        sender: Mutex<Option<mpsc::Sender<Job>>>,
    }

    impl Spawner {
        pub(super) const fn new() -> Self {
            Self {
                sender: Mutex::new(None),
            }
        }

        pub(super) fn dispatch<F>(&self, command: Command, mut start: F) -> io::Result<Child>
        where
            F: FnMut(mpsc::Receiver<Job>) -> io::Result<()>,
        {
            let (reply, result) = mpsc::channel();
            let job = Job { command, reply };
            let mut slot = self.sender.lock();
            let unsent = if let Some(tx) = slot.as_ref() {
                match tx.send(job) {
                    Ok(()) => None,
                    Err(mpsc::SendError(job)) => {
                        *slot = None;
                        Some(job)
                    }
                }
            } else {
                Some(job)
            };
            if let Some(job) = unsent {
                let (tx, rx) = mpsc::channel::<Job>();
                if let Err(err) = start(rx) {
                    log::error!("could not start the helper spawner thread: {err}");
                    return Err(err);
                }
                tx.send(job)
                    .map_err(|_| io::Error::other("the helper spawner thread is gone"))?;
                *slot = Some(tx);
            }
            drop(slot);
            result
                .recv()
                .map_err(|_| io::Error::other("the helper spawner thread is gone"))?
        }
    }

    pub(super) fn start_worker(rx: mpsc::Receiver<Job>) -> io::Result<()> {
        std::thread::Builder::new()
            .name("lokalbot-helper-spawner".into())
            .spawn(move || {
                for mut job in rx {
                    let _ = job.reply.send(job.command.spawn());
                }
            })?;
        Ok(())
    }

    static SPAWNER: Spawner = Spawner::new();

    pub fn spawn(mut command: Command) -> io::Result<Child> {
        let parent = std::process::id() as libc::pid_t;
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(
                    libc::PR_SET_PDEATHSIG,
                    libc::SIGTERM as libc::c_ulong,
                    0,
                    0,
                    0,
                ) != 0
                {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
        SPAWNER.dispatch(command, start_worker)
    }
}

#[cfg(windows)]
mod windows {
    use std::os::windows::io::AsRawHandle as _;
    use std::process::Child;
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };

    pub(super) struct ScopedJob(HANDLE);

    impl ScopedJob {
        pub(super) fn new() -> Option<Self> {
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return None;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const core::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    CloseHandle(handle);
                    return None;
                }
                Some(Self(handle))
            }
        }

        pub(super) fn assign(&self, child: &Child) {
            unsafe {
                AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE);
            }
        }

        pub(super) fn terminate(&self) {
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for ScopedJob {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    struct Job(HANDLE);
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    static JOB: OnceLock<Option<Job>> = OnceLock::new();

    fn job() -> Option<HANDLE> {
        JOB.get_or_init(|| unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                log::warn!("could not create a job object for helper processes");
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                log::warn!("could not configure the helper job object");
            }
            Some(Job(handle))
        })
        .as_ref()
        .map(|job| job.0)
    }

    pub fn assign_to_job(child: &Child) {
        if let Some(job) = job() {
            let ok = unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) };
            if ok == 0 {
                log::warn!(
                    "could not tie llama-server pid={} to LokalBot's lifetime",
                    child.id()
                );
            }
        }
    }
}

pub(crate) fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        rc == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        const STILL_ACTIVE: u32 = 259;
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == STILL_ACTIVE
        }
    }
}

pub(crate) fn exe_path(pid: u32) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt as _;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        };
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut buffer = vec![0u16; 32_768];
            let mut size = buffer.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size);
            CloseHandle(handle);
            (ok != 0)
                .then(|| PathBuf::from(std::ffi::OsString::from_wide(&buffer[..size as usize])))
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = pid;
        None
    }
}

pub(crate) fn terminate(pid: u32, grace: Duration) -> bool {
    if !pid_alive(pid) {
        return true;
    }
    #[cfg(unix)]
    {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
        let deadline = Instant::now() + grace;
        while Instant::now() < deadline {
            if !pid_alive(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_TERMINATE, TerminateProcess,
        };
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !handle.is_null() {
                TerminateProcess(handle, 1);
                CloseHandle(handle);
            }
        }
        let _ = grace;
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline {
        if !pid_alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    !pid_alive(pid)
}

pub(crate) fn stop_child(child: &mut Child, grace: Duration) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    #[cfg(unix)]
    {
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
        let deadline = Instant::now() + grace;
        while Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    #[cfg(not(unix))]
    let _ = grace;
    let _ = child.kill();
    let _ = child.wait();
}

pub(crate) struct Captured {
    pub status: Option<ExitStatus>,
    pub stdout: String,
    pub stderr: String,
}

const MAX_CAPTURE_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) fn run_capture(mut command: Command, timeout: Duration) -> io::Result<Captured> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn()?;
    #[cfg(windows)]
    let job = windows::ScopedJob::new();
    #[cfg(windows)]
    if let Some(job) = job.as_ref() {
        job.assign(&child);
    }
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(pipe) = pipe {
                let _ = pipe.take(MAX_CAPTURE_BYTES).read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).into_owned()
        })
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if Instant::now() >= deadline {
            #[cfg(unix)]
            unsafe {
                libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
            }
            #[cfg(windows)]
            if let Some(job) = job.as_ref() {
                job.terminate();
            }
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    #[cfg(windows)]
    drop(job);
    Ok(Captured {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_alive_and_a_bogus_pid_is_not() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(0));
        assert!(!pid_alive(4_000_000_000));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn exe_path_names_this_test_binary() {
        let exe = exe_path(std::process::id()).unwrap();
        assert_eq!(
            exe,
            std::env::current_exe().unwrap().canonicalize().unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn tied_children_can_be_stopped() {
        let mut command = Command::new("sleep");
        command.arg("30");
        let mut child = spawn_tied(command).unwrap();
        let pid = child.id();
        assert!(pid_alive(pid));
        stop_child(&mut child, Duration::from_secs(2));
        assert!(matches!(child.try_wait(), Ok(Some(_))));
    }

    #[cfg(unix)]
    #[test]
    fn capture_reads_both_pipes_and_times_out() {
        let mut command = Command::new("sh");
        command.args(["-c", "echo out; echo err 1>&2"]);
        let captured = run_capture(command, Duration::from_secs(5)).unwrap();
        assert_eq!(captured.stdout.trim(), "out");
        assert_eq!(captured.stderr.trim(), "err");
        let mut slow = Command::new("sleep");
        slow.arg("5");
        assert!(
            run_capture(slow, Duration::from_millis(200))
                .unwrap()
                .status
                .is_none()
        );
    }

    #[cfg(unix)]
    #[test]
    fn capture_kills_grandchild_holding_pipes_on_timeout() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30 & wait"]);
        let started = Instant::now();
        let captured = run_capture(command, Duration::from_millis(200)).unwrap();
        assert!(captured.status.is_none());
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "elapsed={:?}",
            started.elapsed()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn spawner_recovers_after_initial_thread_spawn_failure() {
        let spawner = linux::Spawner::new();
        let mut attempts = 0usize;
        let first = spawner.dispatch(Command::new("true"), |_| {
            attempts += 1;
            Err(io::Error::new(io::ErrorKind::WouldBlock, "temporary"))
        });
        assert!(first.is_err());
        assert_eq!(attempts, 1);

        let mut child = spawner
            .dispatch(Command::new("true"), |rx| {
                attempts += 1;
                linux::start_worker(rx)
            })
            .unwrap();
        assert_eq!(attempts, 2);
        assert!(child.wait().unwrap().success());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn spawner_recovers_after_worker_exits() {
        let spawner = linux::Spawner::new();
        let first = spawner.dispatch(Command::new("true"), |rx| {
            std::thread::spawn(move || {
                drop(rx);
            });
            Ok(())
        });
        assert!(first.is_err());

        let mut child = spawner
            .dispatch(Command::new("true"), linux::start_worker)
            .unwrap();
        assert!(child.wait().unwrap().success());
    }
}
