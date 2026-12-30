use std::ffi::OsString;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use gpui_kit::{App, AppContext as _, Context, Entity, Global, SharedString};
use lokalbot_update::install::{self, Installation, Placement};
use lokalbot_update::package::{self, Package};
use lokalbot_update::{Check, Release, UpdateError, Updater, Version};

use crate::state::{AppData, RecordingState};

const FIRST_CHECK_DELAY: Duration = Duration::from_secs(20);
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY_INTERVAL: Duration = Duration::from_secs(60 * 60);
const TICK: Duration = Duration::from_secs(60);
const REFUSED_RELAUNCH: &str = "The update is installed, but a recording could not be saved. Resolve the storage error, then quit and open LokalBot again.";
const RECORDING_BLOCKS_INSTALL: &str = "Stop the recording before installing the update.";

fn recording_blocks_install(
    recording: &RecordingState,
    engine: Option<&lokalbot_engine::Engine>,
) -> bool {
    matches!(recording, RecordingState::Recording { .. })
        || engine.is_some_and(lokalbot_engine::Engine::is_recording)
}

enum InstallAttempt {
    Installed(install::Installed),
    DeferredForRecording,
    Failed(String),
}

enum PreparedInstall {
    Proceed(Option<Arc<lokalbot_engine::Engine>>),
    DeferredForRecording,
}

async fn finish_staged_update<F>(
    this: &gpui_kit::WeakEntity<Updates>,
    release: &Release,
    cleanup: impl FnOnce(&gpui_kit::AsyncApp) -> F,
    cx: &mut gpui_kit::AsyncApp,
) -> Option<Option<Arc<lokalbot_engine::Engine>>>
where
    F: std::future::Future<Output = ()>,
{
    let prepared = this
        .update(cx, |this, cx| {
            let engine = cx
                .try_global::<crate::bridge::EngineHandle>()
                .map(|e| e.0.clone());
            if recording_blocks_install(&this.data.read(cx).recording, engine.as_deref()) {
                return PreparedInstall::DeferredForRecording;
            }
            this.status = Status::Installing(release.clone());
            cx.notify();
            PreparedInstall::Proceed(engine)
        })
        .ok();
    match prepared {
        Some(PreparedInstall::Proceed(engine)) => Some(engine),
        Some(PreparedInstall::DeferredForRecording) => {
            cleanup(cx).await;
            let _ = this.update(cx, |this, cx| {
                this.defer_install_for_recording(release.clone(), cx);
            });
            None
        }
        None => {
            cleanup(cx).await;
            None
        }
    }
}

pub struct UpdatesHandle(pub Entity<Updates>);

impl Global for UpdatesHandle {}

pub fn global(cx: &App) -> Option<Entity<Updates>> {
    cx.try_global::<UpdatesHandle>().map(|h| h.0.clone())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Unavailable,
    Idle,
    Checking,
    UpToDate,
    Unpublished,
    Available(Release),
    Downloading {
        release: Release,
        progress: f32,
    },
    Installing(Release),
    CheckFailed(SharedString),
    InstallFailed {
        release: Release,
        message: SharedString,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Install,
    Download,
    PackageManager,
}

impl Status {
    pub fn release(&self) -> Option<&Release> {
        match self {
            Status::Available(release)
            | Status::Downloading { release, .. }
            | Status::Installing(release)
            | Status::InstallFailed { release, .. } => Some(release),
            _ => None,
        }
    }

    pub fn busy(&self) -> bool {
        matches!(
            self,
            Status::Checking | Status::Downloading { .. } | Status::Installing(_)
        )
    }
}

pub struct Updates {
    data: Entity<AppData>,
    updater: Option<Arc<Updater>>,
    installation: Option<Installation>,
    package: Option<Option<Package>>,
    pub status: Status,
    next_check: Instant,
    announced: Option<Version>,
    install_when_found: bool,
}

pub fn start(data: &Entity<AppData>, cx: &mut App) {
    let work_dir = data.read(cx).library.paths().root().join("updates");
    let updater = Updater::for_this_build(work_dir).map(Arc::new);
    let installation = match Installation::current() {
        Ok(installation) => Some(installation),
        Err(err) => {
            log::warn!("updates: could not find this installation: {err}");
            None
        }
    };
    match (&updater, &installation) {
        (Some(updater), Some(installation)) => log::info!(
            "updates: {} at {} ({:?}), feed {}",
            updater.current(),
            installation.dir.display(),
            installation.placement,
            updater.feed_url()
        ),
        _ => log::info!("updates: off in this build"),
    }
    if let Some(updater) = &updater {
        updater.clear_work_dir();
    }
    if let Some(installation) = &installation {
        let targets = installation.targets();
        cx.background_spawn(async move {
            record_installed_version(&targets.dir, &Version::current());
            for delay in [0, 10, 60] {
                smol::Timer::after(Duration::from_secs(delay)).await;
                install::remove_leftovers(&targets);
            }
        })
        .detach();
    }
    let entity = cx.new(|_: &mut Context<Updates>| Updates {
        data: data.clone(),
        status: if updater.is_some() {
            Status::Idle
        } else {
            Status::Unavailable
        },
        updater,
        installation,
        package: None,
        next_check: Instant::now() + FIRST_CHECK_DELAY,
        announced: None,
        install_when_found: false,
    });
    cx.set_global(UpdatesHandle(entity.clone()));
    let scheduled = entity.downgrade();
    cx.spawn(async move |cx| {
        loop {
            smol::Timer::after(TICK.min(FIRST_CHECK_DELAY)).await;
            let alive = scheduled.update(cx, |updates, cx| updates.scheduled_check(cx));
            if alive.is_err() {
                break;
            }
        }
    })
    .detach();
}

impl Updates {
    pub fn enabled(&self) -> bool {
        self.updater.is_some()
    }

    pub fn can_install(&self, release: &Release) -> bool {
        release.installable
            && self
                .installation
                .as_ref()
                .is_some_and(Installation::can_replace)
    }

    pub fn route(&self, release: &Release) -> Route {
        route(self.can_install(release), self.package())
    }

    pub fn package(&self) -> Option<&Package> {
        self.package.as_ref().and_then(Option::as_ref)
    }

    pub fn install_dir(&self) -> Option<String> {
        self.installation
            .as_ref()
            .map(|i| i.dir.display().to_string())
    }

    fn scheduled_check(&mut self, cx: &mut Context<Self>) {
        let settings = &self.data.read(cx).settings;
        if !settings.onboarding_completed
            || !settings.check_for_updates
            || self.updater.is_none()
            || self.status.busy()
        {
            return;
        }
        if Instant::now() >= self.next_check {
            self.check(false, cx);
        }
    }

    pub fn check(&mut self, manual: bool, cx: &mut Context<Self>) {
        let Some(updater) = self.updater.clone() else {
            return;
        };
        if self.status.busy() {
            return;
        }
        let previous = self.status.clone();
        self.status = Status::Checking;
        cx.notify();
        let executable = match (&self.package, &self.installation) {
            (None, Some(installation)) if installation.placement == Placement::Managed => {
                Some(installation.dir.join(install::APP_BINARY))
            }
            _ => None,
        };
        cx.spawn(async move |this, cx| {
            let (result, package) = cx
                .background_spawn(async move {
                    let package = executable.map(|exe| package::owner(&exe));
                    (updater.check(), package)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(package) = package {
                    log::info!("updates: installed by package {package:?}");
                    this.package = Some(package);
                }
                this.checked(result, previous, manual, cx)
            });
        })
        .detach();
    }

    fn checked(
        &mut self,
        result: Result<Check, UpdateError>,
        previous: Status,
        manual: bool,
        cx: &mut Context<Self>,
    ) {
        self.next_check = Instant::now()
            + if result.is_ok() {
                CHECK_INTERVAL
            } else {
                RETRY_INTERVAL
            };
        self.status = match result {
            Ok(Check::UpToDate) => {
                if let Some(updater) = &self.updater {
                    log::info!("updates: up to date at {}", updater.current());
                }
                Status::UpToDate
            }
            Ok(Check::Unpublished) => {
                log::info!("updates: the latest release has no feed for this platform");
                Status::Unpublished
            }
            Ok(Check::Newer(release)) => {
                log::info!(
                    "updates: LokalBot {} is available ({:?} here)",
                    release.version,
                    self.route(&release)
                );
                Status::Available(*release)
            }
            Err(err) => {
                log::warn!("updates: check failed: {err}");
                match previous {
                    Status::Available(release) if !manual => Status::Available(release),
                    _ => Status::CheckFailed(check_error(&err)),
                }
            }
        };
        cx.notify();
        let Status::Available(release) = &self.status else {
            if self.install_when_found {
                self.install_when_found = false;
                log::warn!("updates: install-update found nothing to install");
            }
            return;
        };
        let release = release.clone();
        if self.install_when_found {
            self.install_when_found = false;
            self.install(cx);
            return;
        }
        if !manual && self.announced.is_none_or(|v| v < release.version) {
            self.announced = Some(release.version);
            let body = match self.route(&release) {
                Route::Install => {
                    lokalbot_i18n::tr("Choose Install and relaunch in Settings or the tray menu.")
                        .into()
                }
                _ => offer_text(self, &release),
            };
            crate::desktop::notify_update_available(release.version.to_string(), body, cx);
        }
    }

    pub fn install_from_command(&mut self, cx: &mut Context<Self>) {
        if self.updater.is_none() {
            log::warn!("updates: install-update ignored; updates are off in this build");
            return;
        }
        match &self.status {
            Status::Available(_) | Status::InstallFailed { .. } => self.install(cx),
            status if status.busy() => {}
            _ => {
                self.install_when_found = true;
                self.check(true, cx);
            }
        }
    }

    pub fn install(&mut self, cx: &mut Context<Self>) {
        let (Some(updater), Some(release)) = (self.updater.clone(), self.status.release().cloned())
        else {
            return;
        };
        if self.status.busy() {
            return;
        }
        match self.route(&release) {
            Route::Install => {}
            Route::Download => {
                self.open_release_page(cx);
                return;
            }
            Route::PackageManager => {
                let text = offer_text(self, &release);
                self.data.update(cx, |data, cx| data.show_message(text, cx));
                return;
            }
        }
        let engine = cx
            .try_global::<crate::bridge::EngineHandle>()
            .map(|e| e.0.clone());
        if recording_blocks_install(&self.data.read(cx).recording, engine.as_deref()) {
            self.data.update(cx, |data, cx| {
                data.show_error(lokalbot_i18n::tr(RECORDING_BLOCKS_INSTALL), cx)
            });
            return;
        }
        let Some(targets) = self.installation.as_ref().map(Installation::targets) else {
            return;
        };
        self.status = Status::Downloading {
            release: release.clone(),
            progress: 0.0,
        };
        cx.notify();
        let (progress_tx, progress_rx) = smol::channel::unbounded::<f32>();
        let (staged_tx, staged_rx) =
            smol::channel::bounded::<Result<std::path::PathBuf, String>>(1);
        let job_release = release.clone();
        let prepare_updater = updater.clone();
        cx.background_spawn(async move {
            let cancel = AtomicBool::new(false);
            let result = prepare_updater
                .prepare(&job_release, &cancel, &mut |done, total| {
                    if total > 0 {
                        let _ = progress_tx.try_send(done as f32 / total as f32);
                    }
                })
                .map_err(|err| {
                    log::warn!("updates: {err}");
                    prepare_updater.clear_work_dir();
                    install_error(&err)
                });
            let _ = staged_tx.send(result).await;
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Ok(progress) = progress_rx.recv().await {
                let alive = this.update(cx, |this, cx| {
                    if let Status::Downloading { release, .. } = &this.status {
                        this.status = Status::Downloading {
                            release: release.clone(),
                            progress,
                        };
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
            let Ok(staged_result) = staged_rx.recv().await else {
                return;
            };
            let staged = match staged_result {
                Ok(staged) => staged,
                Err(message) => {
                    let _ = this.update(cx, |this, cx| {
                        this.status = Status::InstallFailed {
                            release,
                            message: message.into(),
                        };
                        cx.notify();
                    });
                    return;
                }
            };
            let cleanup_updater = updater.clone();
            let Some(install_engine) = finish_staged_update(
                &this,
                &release,
                move |cx| cx.background_spawn(async move { cleanup_updater.clear_work_dir() }),
                cx,
            )
            .await
            else {
                return;
            };
            let install_version = release.version;
            let install_updater = updater.clone();
            let outcome = cx
                .background_spawn(async move {
                    if install_engine.as_ref().is_some_and(|e| e.is_recording()) {
                        install_updater.clear_work_dir();
                        return InstallAttempt::DeferredForRecording;
                    }
                    let installed = install::install(&staged, &targets, install::SwapStyle::NATIVE)
                        .map_err(|err| {
                            log::error!("updates: install failed: {err}");
                            err.to_string()
                        });
                    if installed.is_ok() {
                        record_installed_version(&targets.dir, &install_version);
                    }
                    install_updater.clear_work_dir();
                    match installed {
                        Ok(installed) => InstallAttempt::Installed(installed),
                        Err(message) => InstallAttempt::Failed(message),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| match outcome {
                InstallAttempt::Installed(installed) => this.relaunch(installed, release, cx),
                InstallAttempt::DeferredForRecording => {
                    this.defer_install_for_recording(release, cx);
                }
                InstallAttempt::Failed(message) => {
                    this.status = Status::InstallFailed {
                        release,
                        message: message.into(),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn defer_install_for_recording(&mut self, release: Release, cx: &mut Context<Self>) {
        log::info!(
            "updates: deferred installing LokalBot {} because a recording started mid-download",
            release.version
        );
        self.status = Status::Available(release);
        self.data.update(cx, |data, cx| {
            data.show_error(lokalbot_i18n::tr(RECORDING_BLOCKS_INSTALL), cx)
        });
        cx.notify();
    }

    fn relaunch(
        &mut self,
        installed: install::Installed,
        release: Release,
        cx: &mut Context<Self>,
    ) {
        log::info!(
            "updates: installed LokalBot {} ({} files) in {}; relaunching",
            release.version,
            installed.replaced.len(),
            installed
                .executable
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        );
        let release_for_refusal = release.clone();
        self.status = Status::Installing(release);
        cx.notify();
        let engine = cx
            .try_global::<crate::bridge::EngineHandle>()
            .map(|e| e.0.clone());
        let refused_release = release_for_refusal;
        cx.spawn(async move |this, cx| {
            if !prepare_to_quit(engine, cx).await {
                let _ = this.update(cx, |this, cx| {
                    this.status = Status::InstallFailed {
                        release: refused_release,
                        message: lokalbot_i18n::tr(REFUSED_RELAUNCH).into(),
                    };
                    cx.notify();
                });
                cx.update(crate::desktop::show_main_window);
                return;
            }
            let args = relaunch_args();
            match install::relaunch(
                &installed.executable,
                &args,
                &[lokalbot_update::CURRENT_VERSION_ENV],
            ) {
                Ok(()) => cx.update(|cx| cx.quit()),
                Err(err) => {
                    log::error!("updates: could not start the new copy: {err}");
                    cx.update(|cx| {
                        AppData::global(cx).update(cx, |data, cx| {
                            data.show_error(
                                lokalbot_i18n::format(
                                    "LokalBot was updated but could not restart. Quit and open it again. ({err})",
                                    &[("err", err.to_string())],
                                ),
                                cx,
                            )
                        })
                    });
                }
            }
        })
        .detach();
    }

    pub fn open_release_page(&self, cx: &mut App) {
        if let Some(release) = self.status.release() {
            cx.open_url(&release.feed.release_notes_url);
        }
    }
}

pub fn open_release_page(cx: &mut App) {
    let url = global(cx).and_then(|updates| {
        updates
            .read(cx)
            .status
            .release()
            .map(|release| release.feed.release_notes_url.clone())
    });
    if let Some(url) = url {
        cx.open_url(&url);
    }
}

fn record_installed_version(dir: &std::path::Path, version: &Version) {
    match lokalbot_update::installed_apps::record_version(dir, version) {
        Ok(true) => log::info!("updates: Installed apps now shows LokalBot {version}"),
        Ok(false) => {}
        Err(err) => log::warn!("updates: could not update the Installed apps entry: {err}"),
    }
}

async fn prepare_to_quit(
    engine: Option<std::sync::Arc<lokalbot_engine::Engine>>,
    cx: &gpui_kit::AsyncApp,
) -> bool {
    let Some(engine) = engine else {
        return true;
    };
    cx.background_spawn(async move {
        let saved = engine.prepare_for_quit();
        if saved {
            engine.runtime().shutdown();
        }
        saved
    })
    .await
}

pub fn restart(cx: &mut App) {
    let engine = cx
        .try_global::<crate::bridge::EngineHandle>()
        .map(|e| e.0.clone());
    cx.spawn(async move |cx| {
        if !prepare_to_quit(engine, cx).await {
            cx.update(crate::desktop::show_main_window);
            return;
        }
        let started =
            std::env::current_exe().and_then(|exe| install::relaunch(&exe, &relaunch_args(), &[]));
        match started {
            Ok(()) => cx.update(|cx| cx.quit()),
            Err(err) => log::error!("could not restart LokalBot: {err}"),
        }
    })
    .detach();
}

fn relaunch_args() -> Vec<OsString> {
    let args: Vec<String> = std::env::args().collect();
    match lokalbot_core::LibraryPaths::root_from_args(&args) {
        Some(root) => vec![
            lokalbot_core::paths::STORAGE_ROOT_FLAG.into(),
            root.into_os_string(),
        ],
        None => Vec::new(),
    }
}

fn check_error(err: &UpdateError) -> SharedString {
    lokalbot_i18n::format(
        "Couldn't check for updates: {err}",
        &[("err", err.to_string())],
    )
    .into()
}

fn install_error(err: &UpdateError) -> String {
    match err {
        UpdateError::Integrity(_) => {
            lokalbot_i18n::tr("The download failed its integrity check and was discarded.").into()
        }
        other => other.to_string(),
    }
}

pub fn status_text(updates: &Updates) -> SharedString {
    match &updates.status {
        Status::Unavailable => {
            lokalbot_i18n::tr("Updates are turned off in development builds.").into()
        }
        Status::Idle | Status::Available(_) | Status::Downloading { .. } | Status::Installing(_) | Status::InstallFailed { .. } => lokalbot_i18n::tr(
            "Updates are signed and downloaded from GitHub. Only the update feed and the chosen download are fetched.",
        )
        .into(),
        Status::Checking => lokalbot_i18n::tr("Checking…").into(),
        Status::UpToDate => lokalbot_i18n::tr("LokalBot is up to date.").into(),
        Status::Unpublished => {
            lokalbot_i18n::tr("No update has been published for this platform yet.").into()
        }
        Status::CheckFailed(message) => message.clone(),
    }
}

pub fn offer_text(updates: &Updates, release: &Release) -> SharedString {
    let dir = updates.install_dir().unwrap_or_default();
    match &updates.status {
        Status::Downloading { progress, .. } => lokalbot_i18n::format(
            "Downloading LokalBot {version}… {percent}%",
            &[
                ("version", release.version.to_string()),
                ("percent", format!("{}", (progress * 100.0).round() as u32)),
            ],
        )
        .into(),
        Status::Installing(_) => lokalbot_i18n::format(
            "Installing LokalBot {version}…",
            &[("version", release.version.to_string())],
        )
        .into(),
        Status::InstallFailed { message, .. } => lokalbot_i18n::format(
            "The update could not be installed: {err}",
            &[("err", message.to_string())],
        )
        .into(),
        _ => advice(updates.route(release), updates.package(), release, dir).into(),
    }
}

fn route(can_install: bool, package: Option<&Package>) -> Route {
    if can_install {
        Route::Install
    } else if package.is_some_and(|p| !p.from_release()) {
        Route::PackageManager
    } else {
        Route::Download
    }
}

fn advice(route: Route, package: Option<&Package>, release: &Release, dir: String) -> String {
    match (route, package) {
        (Route::Install, _) => lokalbot_i18n::format(
            "Installing replaces LokalBot in {dir} and relaunches it.",
            &[("dir", dir)],
        ),
        (Route::PackageManager, Some(package)) => lokalbot_i18n::format(
            "Update LokalBot with your package manager, for example {command}.",
            &[("command", package.update_command().to_string())],
        ),
        (_, Some(package)) => lokalbot_i18n::format(
            "Download the new package and install it with {command}.",
            &[("command", package.install_command(release.version))],
        ),
        _ if !release.installable => lokalbot_i18n::tr(
            "This version is too old to update itself. Download the new version from GitHub.",
        )
        .to_string(),
        _ => lokalbot_i18n::format(
            "LokalBot can't replace itself in {dir}. Download the new version from GitHub instead.",
            &[("dir", dir)],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lokalbot_update::package::Manager;

    fn release(installable: bool) -> Release {
        Release {
            feed: lokalbot_update::Feed {
                platform: "linux-x86_64".into(),
                version: "0.11.1".into(),
                minimum_version: "0.11.0".into(),
                url: "https://github.com/stevyhacker/lokalbot/releases/download/v0.11.1/LokalBot-0.11.1-linux-x86_64.tar.gz".into(),
                size: 1,
                sha256: "0".repeat(64),
                signature: String::new(),
                release_notes_url: "https://github.com/stevyhacker/lokalbot/releases/tag/v0.11.1"
                    .into(),
            },
            version: Version::new(0, 11, 1),
            installable,
        }
    }

    fn package(manager: Manager, name: &str) -> Package {
        Package {
            manager,
            name: name.into(),
            repository: false,
        }
    }

    fn offered(package: Option<&Package>, installable: bool) -> (Route, String) {
        let release = release(installable);
        let route = route(false, package);
        (route, advice(route, package, &release, "/usr/bin".into()))
    }

    #[test]
    fn package_manager_copies_are_told_to_update_through_it() {
        let aur = package(Manager::Pacman, "lokalbot-bin");
        assert_eq!(
            offered(Some(&aur), true),
            (
                Route::PackageManager,
                "Update LokalBot with your package manager, for example yay -Syu.".into()
            )
        );
        assert_eq!(offered(Some(&aur), false).0, Route::PackageManager);
        let debian = package(Manager::Dpkg, "lokalbot-desktop");
        assert_eq!(
            offered(Some(&debian), true).1,
            "Update LokalBot with your package manager, for example sudo apt upgrade."
        );
    }

    #[test]
    fn release_packages_with_the_repository_are_told_to_upgrade() {
        let with_repository = |manager| Package {
            repository: true,
            ..package(manager, "lokalbot")
        };
        assert_eq!(
            offered(Some(&with_repository(Manager::Dpkg)), true),
            (
                Route::PackageManager,
                "Update LokalBot with your package manager, for example sudo apt upgrade.".into()
            )
        );
        assert_eq!(
            offered(Some(&with_repository(Manager::Rpm)), false),
            (
                Route::PackageManager,
                "Update LokalBot with your package manager, for example sudo dnf upgrade.".into()
            )
        );
    }

    #[test]
    fn release_packages_are_told_to_install_the_new_package() {
        let deb = package(Manager::Dpkg, "lokalbot");
        assert_eq!(
            offered(Some(&deb), true),
            (
                Route::Download,
                "Download the new package and install it with \
                 sudo apt install ./LokalBot-0.11.1-linux-amd64.deb."
                    .into()
            )
        );
        let arch = package(Manager::Pacman, "lokalbot");
        assert_eq!(
            offered(Some(&arch), false).1,
            "Download the new package and install it with \
             sudo pacman -U ./LokalBot-0.11.1-linux-x86_64.pkg.tar.zst."
        );
    }

    #[test]
    fn other_copies_keep_the_download_and_installable_ones_install() {
        assert_eq!(
            offered(None, true),
            (
                Route::Download,
                "LokalBot can't replace itself in /usr/bin. Download the new version from GitHub instead."
                    .into()
            )
        );
        assert_eq!(route(true, None), Route::Install);
        assert_eq!(
            route(true, Some(&package(Manager::Pacman, "lokalbot-bin"))),
            Route::Install
        );
    }

    #[test]
    fn active_recording_blocks_update_install() {
        assert!(!recording_blocks_install(&RecordingState::Idle, None));
        let meeting = lokalbot_core::Meeting::new("Standup", "Zoom", chrono::Utc::now(), "m");
        assert!(recording_blocks_install(
            &RecordingState::Recording {
                meeting,
                started: Instant::now(),
                has_system_audio: false,
            },
            None
        ));
    }

    #[gpui_kit::test]
    fn recording_deferral_waits_for_cleanup_before_restoring_available(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let test = crate::test_support::TestLibrary::with_a_meeting(cx);
        let meeting = lokalbot_core::Meeting::new("Standup", "Zoom", chrono::Utc::now(), "m");
        test.data.update(cx, |data, _| {
            data.recording = RecordingState::Recording {
                meeting,
                started: Instant::now(),
                has_system_audio: false,
            };
        });
        let release = release(true);
        let staged_release = release.clone();
        let data = test.data.clone();
        let updates = cx.update(|cx| {
            cx.new(|_: &mut Context<Updates>| Updates {
                data,
                updater: None,
                installation: None,
                package: None,
                status: Status::Downloading {
                    release: staged_release,
                    progress: 1.0,
                },
                next_check: Instant::now(),
                announced: None,
                install_when_found: false,
            })
        });

        let work_dir = tempfile::tempdir().unwrap();
        let staged_dir = work_dir.path().join("staged");
        std::fs::create_dir_all(&staged_dir).unwrap();
        std::fs::write(staged_dir.join("payload.bin"), b"staged").unwrap();

        let (cleanup_started_tx, cleanup_started_rx) = smol::channel::bounded::<()>(1);
        let (release_cleanup_tx, release_cleanup_rx) = smol::channel::bounded::<()>(1);
        let weak = updates.downgrade();
        let run_release = release.clone();
        let cleanup_path = staged_dir.clone();
        cx.update(|cx| {
            cx.spawn(async move |cx| {
                let outcome = finish_staged_update(
                    &weak,
                    &run_release,
                    move |cx| {
                        cx.background_spawn(async move {
                            let _ = cleanup_started_tx.send(()).await;
                            let _ = release_cleanup_rx.recv().await;
                            let _ = std::fs::remove_dir_all(&cleanup_path);
                        })
                    },
                    cx,
                )
                .await;
                assert!(outcome.is_none());
            })
            .detach();
        });
        cx.run_until_parked();

        assert!(cleanup_started_rx.try_recv().is_ok());
        assert!(staged_dir.exists());
        updates.read_with(cx, |updates, _| {
            assert!(updates.status.busy());
            assert!(matches!(updates.status, Status::Downloading { .. }));
        });

        release_cleanup_tx.try_send(()).unwrap();
        cx.run_until_parked();

        assert!(!staged_dir.exists());
        updates.read_with(cx, |updates, _| {
            assert_eq!(updates.status, Status::Available(release.clone()));
            assert!(!updates.status.busy());
        });
    }

    #[gpui_kit::test]
    fn dropped_updates_entity_still_cleans_up_staged_work_dir(cx: &mut gpui_kit::TestAppContext) {
        let test = crate::test_support::TestLibrary::with_a_meeting(cx);
        let release = release(true);
        let staged_release = release.clone();
        let data = test.data.clone();
        let updates = cx.update(|cx| {
            cx.new(|_: &mut Context<Updates>| Updates {
                data,
                updater: None,
                installation: None,
                package: None,
                status: Status::Downloading {
                    release: staged_release,
                    progress: 1.0,
                },
                next_check: Instant::now(),
                announced: None,
                install_when_found: false,
            })
        });
        let weak = updates.downgrade();
        drop(updates);
        cx.update(|_| {});

        let work_dir = tempfile::tempdir().unwrap();
        let staged_dir = work_dir.path().join("staged");
        std::fs::create_dir_all(&staged_dir).unwrap();
        std::fs::write(staged_dir.join("payload.bin"), b"staged").unwrap();

        let cleanup_path = staged_dir.clone();
        let run_release = release.clone();
        cx.update(|cx| {
            cx.spawn(async move |cx| {
                let outcome = finish_staged_update(
                    &weak,
                    &run_release,
                    move |cx| {
                        cx.background_spawn(async move {
                            let _ = std::fs::remove_dir_all(&cleanup_path);
                        })
                    },
                    cx,
                )
                .await;
                assert!(outcome.is_none());
            })
            .detach();
        });
        cx.run_until_parked();

        assert!(!staged_dir.exists());
    }
}
