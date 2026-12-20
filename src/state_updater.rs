use hobel::{AppHandle, Tx};

use super::State;
use super::storage::background;
#[cfg(not(target_arch = "wasm32"))]
use crate::updater::StagedUpdate;
use crate::updater::{
    ApplyOutcome, CHECK_INTERVAL_SECS, CURRENT_VERSION, INITIAL_CHECK_DELAY_SECS, ReleaseCheck,
    ReleaseInfo, UpdateStatus, apply_staged_update, check_latest_release, close_install_supported,
    discard_staged,
};

/// How long an automatic check waits before trying again while the app is busy.
const BUSY_RETRY_SECS: f64 = 30.0;

impl State {
    pub fn set_auto_update_enabled(&mut self, enabled: bool, tx: &mut Tx) {
        self.updater.enabled = enabled;
        self.save_preferences();
        if enabled {
            let due = tx.clock() + INITIAL_CHECK_DELAY_SECS;
            self.updater.next_check_at = Some(due);
            tx.wake_at(due);
        } else {
            self.updater.next_check_at = None;
        }
    }

    pub fn schedule_initial_update_check(&mut self, tx: &mut Tx) {
        if cfg!(target_arch = "wasm32") || self.demo_scene {
            return;
        }
        self.restore_staged_update();
        if !self.updater.enabled {
            return;
        }
        let due = tx.clock() + INITIAL_CHECK_DELAY_SECS;
        self.updater.next_check_at = Some(due);
        tx.wake_at(due);
    }

    /// Offers an update downloaded by an earlier run again, without a network check.
    #[cfg(not(target_arch = "wasm32"))]
    fn restore_staged_update(&mut self) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        background("update-restore", async move {
            let Some((release, path)) = crate::updater::load_staged_update() else {
                return;
            };
            handle.update_if(move |state, _| {
                let skipped = state.updater.skipped_version.as_deref() == Some(&release.version);
                if skipped || state.updater.staged.is_some() {
                    return false;
                }
                state.updater.staged = Some(StagedUpdate {
                    release,
                    path,
                    permission_needed: false,
                });
                true
            });
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn restore_staged_update(&mut self) {}

    pub fn poll_updater(&mut self, now: f64, tx: &mut Tx) -> bool {
        if cfg!(target_arch = "wasm32") || self.demo_scene || !self.updater.enabled {
            return false;
        }
        let Some(due) = self.updater.next_check_at else {
            return false;
        };
        if now < due {
            tx.wake_at(due);
            return false;
        }
        // Automatic checks wait until setup is finished and nothing is playing or scanning.
        if !self.is_library_ready()
            || self.player.is_playing()
            || self.active_scan_banner().is_some()
            || self.updater.is_busy()
        {
            let retry = now + BUSY_RETRY_SECS;
            self.updater.next_check_at = Some(retry);
            tx.wake_at(retry);
            return false;
        }
        let next = now + CHECK_INTERVAL_SECS;
        self.updater.next_check_at = Some(next);
        tx.wake_at(next);
        self.check_for_updates(false, tx);
        true
    }

    /// Checks GitHub Releases and downloads a newer build. Never opens the installer: the user
    /// decides from the update banner or Settings. Automatic checks ignore a skipped version.
    /// A failed check leaves an already downloaded update available.
    pub fn check_for_updates(&mut self, manual: bool, tx: &mut Tx) {
        if cfg!(target_arch = "wasm32") || self.updater.is_busy() {
            return;
        }
        if !self.network_status.online() {
            if manual {
                self.check_failed(crate::t!("updater.offline").to_owned(), true, tx);
            }
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let skipped = if manual {
            None
        } else {
            self.updater.skipped_version.clone()
        };
        self.updater.status = UpdateStatus::Checking;
        background("update-check", async move {
            match check_latest_release(CURRENT_VERSION) {
                Ok(ReleaseCheck::Available(release))
                    if skipped.as_deref() != Some(release.version.as_str()) =>
                {
                    stage_release(&handle, release, manual);
                }
                Ok(ReleaseCheck::Available(_) | ReleaseCheck::UpToDate) => {
                    handle.update_if(move |state, tx| {
                        state.check_up_to_date(manual, tx);
                        true
                    });
                }
                Ok(ReleaseCheck::NoCompatibleBuild { version }) => {
                    handle.update_if(move |state, tx| {
                        state.check_no_compatible_build(version, manual, tx);
                        true
                    });
                }
                Err(err) => {
                    handle.update_if(move |state, tx| {
                        state.check_failed(err, manual, tx);
                        true
                    });
                }
            }
        });
    }

    fn check_up_to_date(&mut self, manual: bool, tx: &mut Tx) {
        self.updater.status = UpdateStatus::UpToDate;
        if manual {
            self.toast(crate::t!("updater.up_to_date"), tx);
        }
    }

    fn check_no_compatible_build(&mut self, version: String, manual: bool, tx: &mut Tx) {
        let msg = crate::tf!("updater.no_build", "version" => version);
        self.updater.status = UpdateStatus::NoCompatibleBuild { version };
        if manual {
            self.toast(msg, tx);
        }
    }

    /// Records a failed check or download. The staged update stays as long as its file does.
    fn check_failed(&mut self, err: String, manual: bool, tx: &mut Tx) {
        self.updater.status = UpdateStatus::Error(err.clone());
        self.drop_staged_if_file_missing();
        if manual {
            self.toast(err, tx);
        }
    }

    fn drop_staged_if_file_missing(&mut self) {
        let missing = self
            .updater
            .staged
            .as_ref()
            .is_some_and(|staged| !std::path::Path::new(&staged.path).is_file());
        if missing {
            self.updater.staged = None;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn update_download_started(&mut self, version: String) {
        self.updater.status = UpdateStatus::Downloading { version };
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn update_staged(&mut self, release: ReleaseInfo, path: String, manual: bool, tx: &mut Tx) {
        let version = release.version.clone();
        let same = self
            .updater
            .staged
            .as_ref()
            .is_some_and(|staged| staged.release.version == version && staged.path == path);
        if !same {
            self.updater.staged = Some(StagedUpdate {
                release,
                path,
                permission_needed: false,
            });
        }
        self.updater.status = UpdateStatus::Idle;
        if manual {
            self.toast(crate::tf!("updater.ready_toast", "version" => version), tx);
        }
    }

    pub fn install_staged_update(&mut self, tx: &mut Tx) {
        self.install_staged_update_with(tx, apply_staged_update);
    }

    /// Applies the staged update through `apply`. This is the only path that may launch the
    /// Android installer: it runs from an explicit Update tap and nowhere else.
    fn install_staged_update_with(
        &mut self,
        tx: &mut Tx,
        apply: impl FnOnce(&str) -> Result<ApplyOutcome, String>,
    ) {
        let Some((release, staged_path)) = self
            .updater
            .ready_release()
            .map(|(r, p)| (r.clone(), p.to_owned()))
        else {
            return;
        };
        match apply(&staged_path) {
            Ok(ApplyOutcome::LaunchedInstaller) => {
                if let Some(staged) = self.updater.staged.as_mut() {
                    staged.permission_needed = false;
                }
                self.toast(
                    crate::tf!("updater.installer_opened", "version" => release.version),
                    tx,
                );
            }
            Ok(ApplyOutcome::ReplacedBinary) => {
                self.updater.applied_on_close = true;
                discard_staged(&staged_path);
                self.updater.staged = None;
                let version = release.version;
                self.updater.status = UpdateStatus::Installed {
                    version: version.clone(),
                };
                self.toast(
                    crate::tf!("updater.installed_restart", "version" => version),
                    tx,
                );
            }
            Ok(ApplyOutcome::PermissionNeeded) => {
                if let Some(staged) = self.updater.staged.as_mut() {
                    staged.permission_needed = true;
                }
                self.toast(crate::t!("updater.permission_needed"), tx);
            }
            Err(err) => {
                self.updater.status = UpdateStatus::Error(err.clone());
                self.drop_staged_if_file_missing();
                self.toast(err, tx);
            }
        }
    }

    /// Hides the downloaded update and ignores that version in automatic checks until a newer
    /// release appears. "Check for Updates" still offers it.
    pub fn skip_staged_update(&mut self, tx: &mut Tx) {
        let Some((release, staged_path)) = self
            .updater
            .ready_release()
            .map(|(r, p)| (r.clone(), p.to_owned()))
        else {
            return;
        };
        discard_staged(&staged_path);
        self.updater.skipped_version = Some(release.version.clone());
        self.updater.staged = None;
        self.updater.status = UpdateStatus::Idle;
        self.save_preferences();
        self.toast(
            crate::tf!("updater.skipped_toast", "version" => release.version),
            tx,
        );
    }

    /// Swaps in a staged update when the app closes. Only automatic mode on a desktop build does
    /// this; Android installs solely from an explicit Update tap.
    pub fn apply_update_on_close(&mut self) {
        self.apply_update_on_close_with(close_install_supported(), apply_staged_update);
    }

    fn apply_update_on_close_with(
        &mut self,
        supported: bool,
        apply: impl FnOnce(&str) -> Result<ApplyOutcome, String>,
    ) {
        if !supported || self.demo_scene || !self.updater.enabled || self.updater.applied_on_close {
            return;
        }
        let Some((release, staged_path)) = self
            .updater
            .ready_release()
            .map(|(r, p)| (r.clone(), p.to_owned()))
        else {
            return;
        };
        if let Ok(ApplyOutcome::ReplacedBinary) = apply(&staged_path) {
            discard_staged(&staged_path);
            self.updater.applied_on_close = true;
            self.updater.staged = None;
            self.updater.status = UpdateStatus::Installed {
                version: release.version,
            };
        }
    }
}

/// Downloads and verifies `release` on the worker thread, then reports back to the state.
#[cfg(not(target_arch = "wasm32"))]
fn stage_release(handle: &AppHandle<State>, release: ReleaseInfo, manual: bool) {
    let version = release.version.clone();
    handle.update_if(move |state, _| {
        state.update_download_started(version);
        true
    });
    match crate::updater::download_and_stage(&release) {
        Ok(staged) => {
            let path = staged.to_string_lossy().into_owned();
            handle.update_if(move |state, tx| {
                state.update_staged(release, path, manual, tx);
                true
            });
        }
        Err(err) => {
            handle.update_if(move |state, tx| {
                state.check_failed(err, manual, tx);
                true
            });
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn stage_release(_handle: &AppHandle<State>, _release: ReleaseInfo, _manual: bool) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn release(version: &str) -> ReleaseInfo {
        ReleaseInfo {
            version: version.into(),
            tag: format!("v{version}"),
            notes: String::new(),
            html_url: String::new(),
            asset_name: "oa-universal.apk".into(),
            download_url: "http://127.0.0.1:1/oa.apk".into(),
            asset_size: 4,
            sha256: None,
        }
    }

    /// A state holding a staged update backed by a real file.
    fn staged_state(auto: bool) -> (State, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "oa-state-updater-{}-{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("t")
                .replace("::", "-")
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("9.9.9-oa.apk");
        std::fs::write(&path, b"PK\x03\x04").unwrap();
        let mut state = State::default();
        state.updater.enabled = auto;
        state.updater.staged = Some(StagedUpdate {
            release: release("9.9.9"),
            path: path.to_string_lossy().into_owned(),
            permission_needed: false,
        });
        (state, dir)
    }

    #[test]
    fn failed_or_offline_check_keeps_the_staged_update_usable() {
        let (mut state, dir) = staged_state(true);
        let tx = &mut Tx::default();
        state.check_failed("offline".into(), true, tx);
        assert_eq!(state.updater.status, UpdateStatus::Error("offline".into()));
        assert!(state.updater.ready_release().is_some());

        let installs = Cell::new(0);
        state.install_staged_update_with(tx, |_| {
            installs.set(installs.get() + 1);
            Ok(ApplyOutcome::LaunchedInstaller)
        });
        assert_eq!(installs.get(), 1);
        assert!(state.updater.ready_release().is_some());

        state.skip_staged_update(tx);
        assert!(state.updater.ready_release().is_none());
        assert_eq!(state.updater.skipped_version.as_deref(), Some("9.9.9"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failure_drops_the_staged_update_only_when_its_file_is_gone() {
        let (mut state, dir) = staged_state(true);
        let path = state.updater.ready_release().unwrap().1.to_owned();
        std::fs::remove_file(&path).unwrap();
        state.check_failed("boom".into(), false, &mut Tx::default());
        assert!(state.updater.ready_release().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn denied_permission_is_remembered_and_a_retry_can_succeed() {
        let (mut state, dir) = staged_state(true);
        let tx = &mut Tx::default();
        state.install_staged_update_with(tx, |_| Ok(ApplyOutcome::PermissionNeeded));
        assert!(state.updater.staged.as_ref().unwrap().permission_needed);
        state.install_staged_update_with(tx, |_| Ok(ApplyOutcome::LaunchedInstaller));
        assert!(!state.updater.staged.as_ref().unwrap().permission_needed);
        assert!(state.updater.ready_release().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn close_installs_only_in_automatic_mode_on_a_supporting_platform() {
        let cases = [
            // (automatic, close install supported, expected installer calls)
            (true, true, 1),
            (false, true, 0),
            (true, false, 0),
            (false, false, 0),
        ];
        for (auto, supported, expected) in cases {
            let (mut state, dir) = staged_state(auto);
            let calls = Cell::new(0);
            state.apply_update_on_close_with(supported, |_| {
                calls.set(calls.get() + 1);
                Ok(ApplyOutcome::ReplacedBinary)
            });
            assert_eq!(calls.get(), expected, "auto={auto} supported={supported}");
            assert_eq!(state.updater.ready_release().is_none(), expected == 1);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn android_style_close_never_launches_the_installer_after_staging_backgrounding_and_skip() {
        let (mut state, dir) = staged_state(true);
        let calls = Cell::new(0);
        state.on_visibility(false);
        state.apply_update_on_close_with(false, |_| {
            calls.set(calls.get() + 1);
            Ok(ApplyOutcome::LaunchedInstaller)
        });
        assert_eq!(calls.get(), 0);
        assert!(state.updater.ready_release().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
