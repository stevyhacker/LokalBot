use std::fs::{File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Read as _, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

#[cfg(unix)]
use interprocess::ConnectWaitMode;
#[cfg(unix)]
use interprocess::local_socket::ConnectOptions;
use interprocess::local_socket::prelude::*;
use interprocess::local_socket::{
    GenericFilePath, ListenerOptions, Name, Stream, traits::Stream as StreamTrait,
};
use lokalbot_core::LibraryPaths;
use lokalbot_core::control::socket as core_socket;

#[cfg(unix)]
type ClientStream = Stream;
#[cfg(windows)]
type ClientStream = File;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IpcCommand {
    Show,
    QuickRecall,
    SelectionActions,
    ToggleRecording,
    StartDictation,
    StopDictation,
    ToggleDictation,
    OpenMeeting(String),
    InstallUpdate,
}

impl IpcCommand {
    fn encode(&self) -> String {
        match self {
            Self::Show => "show".into(),
            Self::QuickRecall => "quick-recall".into(),
            Self::SelectionActions => "selection-actions".into(),
            Self::ToggleRecording => "toggle-recording".into(),
            Self::StartDictation => "dictation-start".into(),
            Self::StopDictation => "dictation-stop".into(),
            Self::ToggleDictation => "dictation-toggle".into(),
            Self::OpenMeeting(id) => format!("open-meeting {id}"),
            Self::InstallUpdate => "install-update".into(),
        }
    }

    fn decode(text: &str) -> Option<Self> {
        let (verb, argument) = match text.split_once(' ') {
            Some((verb, argument)) => (verb, Some(argument.trim())),
            None => (text, None),
        };
        Some(match (verb, argument) {
            ("show", None) => Self::Show,
            ("quick-recall", None) => Self::QuickRecall,
            ("selection-actions", None) => Self::SelectionActions,
            ("toggle-recording", None) => Self::ToggleRecording,
            ("dictation-start", None) => Self::StartDictation,
            ("dictation-stop", None) => Self::StopDictation,
            ("dictation-toggle", None) => Self::ToggleDictation,
            ("open-meeting", Some(id)) if !id.is_empty() => Self::OpenMeeting(id.to_string()),
            ("install-update", None) => Self::InstallUpdate,
            _ => return None,
        })
    }
}

const PROTOCOL: &str = "LOKALBOT/1";
const MAX_LINE: usize = 4096;
const IO_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    #[error("LokalBot is already running for this library")]
    AlreadyRunning,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error("LokalBot is not running")]
    NotRunning,
    #[error("LokalBot refused the request: {0}")]
    Refused(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Debug)]
pub struct InstanceGuard {
    _file: File,
    path: PathBuf,
}

impl InstanceGuard {
    pub fn lock_path(&self) -> &Path {
        &self.path
    }
}

pub fn acquire_instance(root: &Path) -> Result<InstanceGuard, InstanceError> {
    std::fs::create_dir_all(root)?;
    let path = LibraryPaths::new(root).instance_lock();
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)?;
    match file.try_lock() {
        Ok(()) => {
            let mut file = file;
            let _ = file.set_len(0);
            let _ = writeln!(file, "{}", std::process::id());
            Ok(InstanceGuard { _file: file, path })
        }
        Err(TryLockError::WouldBlock) => Err(InstanceError::AlreadyRunning),
        Err(TryLockError::Error(err)) => Err(InstanceError::Io(err)),
    }
}

pub struct IpcServer {
    stop: Arc<AtomicBool>,
    endpoint: PathBuf,
    thread: Option<JoinHandle<()>>,
}

impl IpcServer {
    pub fn endpoint(&self) -> &Path {
        &self.endpoint
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let waker = connect(&self.endpoint);
        if let Some(thread) = self.thread.take()
            && waker.is_ok()
        {
            let _ = thread.join();
        }
    }
}

pub fn listen(
    root: &Path,
    on_command: impl Fn(IpcCommand) + Send + 'static,
) -> std::io::Result<IpcServer> {
    let endpoint = endpoint_path(root)?;
    let name = socket_name(&endpoint)?;
    let listener = private_options(name)?.create_sync()?;
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let thread = std::thread::Builder::new()
        .name("lokalbot-ipc".into())
        .spawn(move || serve(listener, thread_stop, on_command))?;
    Ok(IpcServer {
        stop,
        endpoint,
        thread: Some(thread),
    })
}

#[cfg(any(windows, test))]
fn owner_sddl(sid: &str) -> String {
    format!("D:P(A;;GA;;;{sid})")
}

#[cfg(unix)]
fn private_options(name: Name<'static>) -> std::io::Result<ListenerOptions<'static>> {
    use interprocess::os::unix::local_socket::ListenerOptionsExt as _;
    Ok(ListenerOptions::new()
        .name(name)
        .try_overwrite(true)
        .mode(0o600))
}

#[cfg(windows)]
fn private_options(name: Name<'static>) -> std::io::Result<ListenerOptions<'static>> {
    use interprocess::os::windows::local_socket::ListenerOptionsExt as _;
    use interprocess::os::windows::security_descriptor::SecurityDescriptor;
    let Some(sid) = core_socket::current_user_sid() else {
        return Err(std::io::Error::other("could not find this user's identity"));
    };
    let sddl = widestring::U16CString::from_str(owner_sddl(&sid)).map_err(std::io::Error::other)?;
    let descriptor = SecurityDescriptor::deserialize(&sddl)?;
    Ok(ListenerOptions::new()
        .name(name)
        .security_descriptor(descriptor))
}

fn serve(
    listener: interprocess::local_socket::Listener,
    stop: Arc<AtomicBool>,
    on_command: impl Fn(IpcCommand) + Send + 'static,
) {
    let on_command = Arc::new(parking_lot::Mutex::new(on_command));
    loop {
        let accepted = listener.accept();
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match accepted {
            Ok(stream) => {
                let on_command = on_command.clone();
                let spawned = std::thread::Builder::new()
                    .name("lokalbot-ipc-request".into())
                    .spawn(move || {
                        let deliver = |command| (on_command.lock())(command);
                        if let Err(err) = handle(stream, &deliver) {
                            log::debug!("ipc: dropped a request: {err}");
                        }
                    });
                if let Err(err) = spawned {
                    log::warn!("ipc: could not handle a request: {err}");
                }
            }
            Err(err) => {
                log::warn!("ipc: accept failed: {err}");
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

fn set_timeouts(stream: &Stream) -> std::io::Result<()> {
    for result in [
        stream.set_recv_timeout(Some(IO_TIMEOUT)),
        stream.set_send_timeout(Some(IO_TIMEOUT)),
    ] {
        match result {
            Err(err) if err.kind() != std::io::ErrorKind::Unsupported => return Err(err),
            _ => {}
        }
    }
    Ok(())
}

fn handle(stream: Stream, on_command: &dyn Fn(IpcCommand)) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let uid = core_socket::current_uid();
        if uid != u32::MAX {
            let peer = stream.peer_creds().ok().and_then(|creds| creds.euid());
            if peer != Some(uid) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "refused an ipc connection from another user",
                ));
            }
        }
    }
    set_timeouts(&stream)?;
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    (&mut reader).take(MAX_LINE as u64).read_line(&mut line)?;
    let request = line.trim_end_matches(['\r', '\n']);
    let reply = match request
        .strip_prefix(PROTOCOL)
        .and_then(|rest| rest.strip_prefix(' '))
        .map(IpcCommand::decode)
    {
        Some(Some(command)) => {
            on_command(command);
            "ok".to_string()
        }
        Some(None) => "error unknown command".to_string(),
        None => "error unsupported protocol".to_string(),
    };
    (&stream).write_all(format!("{reply}\n").as_bytes())?;
    (&stream).flush()
}

pub fn send(root: &Path, command: IpcCommand) -> Result<(), IpcError> {
    let endpoint = endpoint_path(root)?;
    let stream = connect(&endpoint).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
            IpcError::NotRunning
        }
        _ => IpcError::Io(err),
    })?;
    let (tx, rx) = crossbeam_channel::bounded(1);
    std::thread::Builder::new()
        .name("lokalbot-ipc-send".into())
        .spawn(move || {
            let _ = tx.send(exchange(&stream, &command));
        })?;
    match rx.recv_timeout(IO_TIMEOUT * 2) {
        Ok(result) => result,
        Err(_) => Err(IpcError::Io(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "LokalBot did not answer",
        ))),
    }
}

fn set_client_timeouts(stream: &ClientStream) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        set_timeouts(stream)
    }
    #[cfg(windows)]
    {
        let _ = stream;
        Ok(())
    }
}

fn exchange(stream: &ClientStream, command: &IpcCommand) -> Result<(), IpcError> {
    set_client_timeouts(stream)?;
    let mut writer = stream;
    writer.write_all(format!("{PROTOCOL} {}\n", command.encode()).as_bytes())?;
    writer.flush()?;
    let mut reply = String::new();
    BufReader::new(stream)
        .take(MAX_LINE as u64)
        .read_line(&mut reply)?;
    match reply.trim_end() {
        "ok" => Ok(()),
        "" => Err(IpcError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "LokalBot closed the connection",
        ))),
        other => Err(IpcError::Refused(
            other.strip_prefix("error ").unwrap_or(other).to_string(),
        )),
    }
}

#[cfg(unix)]
fn connect(endpoint: &Path) -> std::io::Result<ClientStream> {
    use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
    let meta = std::fs::symlink_metadata(endpoint)?;
    let uid = core_socket::current_uid();
    if !meta.file_type().is_socket() || (uid != u32::MAX && meta.uid() != uid) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the instance socket does not belong to this user",
        ));
    }
    let name = socket_name(endpoint)?;
    ConnectOptions::new()
        .name(name)
        .wait_mode(ConnectWaitMode::Timeout(IO_TIMEOUT))
        .connect_sync()
}

#[cfg(windows)]
fn connect(endpoint: &Path) -> std::io::Result<ClientStream> {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use std::time::Instant;

    const SECURITY_SQOS_PRESENT: u32 = 0x0010_0000;
    const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
    const ERROR_PIPE_BUSY: i32 = 231;

    let deadline = Instant::now() + IO_TIMEOUT;
    let wide_name = widestring::U16CString::from_os_str(endpoint.as_os_str())
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err))?;
    let file = loop {
        match OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
            .open(endpoint)
        {
            Ok(file) => break file,
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "LokalBot did not accept the connection in time",
                    ));
                }
                let wait_ms = remaining.as_millis().clamp(1, u32::MAX as u128) as u32;
                windows_owner::wait_named_pipe(wide_name.as_ptr(), wait_ms);
            }
            Err(err) => return Err(err),
        }
    };
    if !windows_owner::server_is_this_user(file.as_raw_handle()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the instance pipe does not belong to this user",
        ));
    }
    Ok(file)
}

#[cfg(windows)]
mod windows_owner {
    use std::ffi::c_void;
    use std::mem::{MaybeUninit, size_of};

    type Handle = *mut c_void;

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_USER_CLASS: i32 = 1;

    #[derive(Clone, Copy)]
    #[repr(C)]
    struct SidAndAttributes {
        sid: *mut c_void,
        attributes: u32,
    }

    #[derive(Clone, Copy)]
    #[repr(C)]
    struct TokenUser {
        user: SidAndAttributes,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> Handle;
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> Handle;
        fn CloseHandle(handle: Handle) -> i32;
        fn GetNamedPipeServerProcessId(pipe: Handle, server_process_id: *mut u32) -> i32;
        fn WaitNamedPipeW(named_pipe_name: *const u16, timeout: u32) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(
            process_handle: Handle,
            desired_access: u32,
            token_handle: *mut Handle,
        ) -> i32;
        fn GetTokenInformation(
            token_handle: Handle,
            token_information_class: i32,
            token_information: *mut c_void,
            token_information_length: u32,
            return_length: *mut u32,
        ) -> i32;
        fn EqualSid(sid1: *mut c_void, sid2: *mut c_void) -> i32;
    }

    struct TokenUserBuffer {
        storage: Vec<MaybeUninit<TokenUser>>,
    }

    impl TokenUserBuffer {
        fn sid(&self) -> *mut c_void {
            unsafe { self.storage[0].assume_init_ref().user.sid }
        }
    }

    unsafe fn token_user(process: Handle) -> Option<TokenUserBuffer> {
        unsafe {
            let mut token: Handle = std::ptr::null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let mut length = 0u32;
            GetTokenInformation(
                token,
                TOKEN_USER_CLASS,
                std::ptr::null_mut(),
                0,
                &mut length,
            );
            let elem_size = size_of::<TokenUser>();
            let required = length as usize;
            if elem_size == 0 || required < elem_size {
                CloseHandle(token);
                return None;
            }
            let slots = required.div_ceil(elem_size);
            let Some(capacity_bytes) = slots.checked_mul(elem_size) else {
                CloseHandle(token);
                return None;
            };
            let mut storage = vec![MaybeUninit::<TokenUser>::zeroed(); slots];
            let mut written = 0u32;
            let ok = GetTokenInformation(
                token,
                TOKEN_USER_CLASS,
                storage.as_mut_ptr().cast::<c_void>(),
                length,
                &mut written,
            );
            CloseHandle(token);
            let written = written as usize;
            if ok == 0 || written < elem_size || written > capacity_bytes {
                return None;
            }
            let buffer = TokenUserBuffer { storage };
            if buffer.sid().is_null() {
                return None;
            }
            Some(buffer)
        }
    }

    pub(super) fn wait_named_pipe(name: *const u16, timeout_ms: u32) {
        unsafe {
            let _ = WaitNamedPipeW(name, timeout_ms);
        }
    }

    pub(super) fn server_is_this_user(pipe: *mut c_void) -> bool {
        unsafe {
            let mut server = 0u32;
            if GetNamedPipeServerProcessId(pipe, &mut server) == 0 {
                return false;
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, server);
            if process.is_null() {
                return false;
            }
            let theirs = token_user(process);
            CloseHandle(process);
            let ours = token_user(GetCurrentProcess());
            match (theirs, ours) {
                (Some(theirs), Some(ours)) => EqualSid(theirs.sid(), ours.sid()) != 0,
                _ => false,
            }
        }
    }
}

fn socket_name(endpoint: &Path) -> std::io::Result<Name<'static>> {
    Ok(endpoint
        .to_path_buf()
        .to_fs_name::<GenericFilePath>()?
        .into_owned())
}

pub(crate) use lokalbot_core::control::socket::endpoint_key;

pub fn endpoint_path(root: &Path) -> std::io::Result<PathBuf> {
    let key = endpoint_key(root);
    #[cfg(windows)]
    {
        Ok(PathBuf::from(format!(r"\\.\pipe\lokalbot-{key}")))
    }
    #[cfg(unix)]
    {
        Ok(private_runtime_dir()?.join(format!("{key}.sock")))
    }
}

#[cfg(unix)]
pub(crate) use lokalbot_core::control::socket::private_runtime_dir;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_round_trip() {
        let all = [
            IpcCommand::Show,
            IpcCommand::QuickRecall,
            IpcCommand::SelectionActions,
            IpcCommand::ToggleRecording,
            IpcCommand::StartDictation,
            IpcCommand::StopDictation,
            IpcCommand::ToggleDictation,
            IpcCommand::OpenMeeting("4F1A-22".into()),
            IpcCommand::InstallUpdate,
        ];
        for command in all {
            assert_eq!(IpcCommand::decode(&command.encode()), Some(command));
        }
        assert_eq!(IpcCommand::decode("open-meeting"), None);
        assert_eq!(IpcCommand::decode("show extra"), None);
        assert_eq!(IpcCommand::decode("format-disk"), None);
    }

    #[test]
    fn keys_differ_per_library() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        assert_ne!(endpoint_key(a.path()), endpoint_key(b.path()));
        assert_eq!(endpoint_key(a.path()), endpoint_key(a.path()));
        assert_eq!(endpoint_key(a.path()).len(), 24);
    }

    #[test]
    fn second_instance_is_refused_until_the_first_exits() {
        let dir = tempfile::tempdir().unwrap();
        let first = acquire_instance(dir.path()).unwrap();
        assert!(matches!(
            acquire_instance(dir.path()),
            Err(InstanceError::AlreadyRunning)
        ));
        drop(first);
        acquire_instance(dir.path()).unwrap();
    }

    #[test]
    fn stopping_right_after_listening_returns() {
        let dir = tempfile::tempdir().unwrap();
        let _guard = acquire_instance(dir.path()).unwrap();
        for _ in 0..20 {
            drop(listen(dir.path(), |_| {}).unwrap());
        }
    }

    #[test]
    fn commands_reach_the_running_instance() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            send(dir.path(), IpcCommand::Show),
            Err(IpcError::NotRunning)
        ));
        let _guard = acquire_instance(dir.path()).unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let server = listen(dir.path(), move |command| {
            let _ = tx.send(command);
        })
        .unwrap();
        send(dir.path(), IpcCommand::QuickRecall).unwrap();
        send(dir.path(), IpcCommand::OpenMeeting("abc".into())).unwrap();
        assert_eq!(
            rx.recv_timeout(IO_TIMEOUT).unwrap(),
            IpcCommand::QuickRecall
        );
        assert_eq!(
            rx.recv_timeout(IO_TIMEOUT).unwrap(),
            IpcCommand::OpenMeeting("abc".into())
        );
        let endpoint = server.endpoint().to_path_buf();
        drop(server);
        assert!(matches!(
            send(dir.path(), IpcCommand::Show),
            Err(IpcError::NotRunning)
        ));
        #[cfg(unix)]
        assert!(!endpoint.exists());
        let _ = endpoint;
    }

    #[cfg(unix)]
    #[test]
    fn a_stale_socket_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = endpoint_path(dir.path()).unwrap();
        drop(std::os::unix::net::UnixListener::bind(&endpoint).unwrap());
        assert!(endpoint.exists());
        assert!(matches!(
            send(dir.path(), IpcCommand::Show),
            Err(IpcError::NotRunning)
        ));
        let (tx, rx) = crossbeam_channel::unbounded();
        let _server = listen(dir.path(), move |command| {
            let _ = tx.send(command);
        })
        .unwrap();
        send(dir.path(), IpcCommand::Show).unwrap();
        assert_eq!(rx.recv_timeout(IO_TIMEOUT).unwrap(), IpcCommand::Show);
    }

    #[test]
    fn foreign_protocols_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let _server = listen(dir.path(), |_| panic!("must not run")).unwrap();
        let stream = connect(&endpoint_path(dir.path()).unwrap()).unwrap();
        (&stream).write_all(b"HELLO show\n").unwrap();
        let mut reply = String::new();
        BufReader::new(&stream).read_line(&mut reply).unwrap();
        assert_eq!(reply, "error unsupported protocol\n");
    }

    #[test]
    fn owner_sddl_grants_access_only_to_current_user() {
        assert_eq!(
            owner_sddl("S-1-5-21-100-200-300-1001"),
            "D:P(A;;GA;;;S-1-5-21-100-200-300-1001)"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_instance_socket_is_private_to_this_user() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let server = listen(dir.path(), |_| {}).unwrap();
        let mode = std::fs::metadata(server.endpoint())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
}
