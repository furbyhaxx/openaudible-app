use hobel::Tx;

use super::State;
use super::storage::background;
use crate::updater::{
    ApplyOutcome, CHECK_INTERVAL_SECS, CURRENT_VERSION, INITIAL_CHECK_DELAY_SECS, UpdateStatus,
    apply_staged_update, check_latest_release,
};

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
        if cfg!(target_arch = "wasm32") || self.demo_scene || !self.updater.enabled {
            return;
        }
        let due = tx.clock() + INITIAL_CHECK_DELAY_SECS;
        self.updater.next_check_at = Some(due);
        tx.wake_at(due);
    }

    pub fn poll_updater(&mut self, now: f64, tx: &mut Tx) -> bool {
        if cfg!(target_arch = "wasm32") || self.demo_scene || !self.updater.enabled {
            return false;
        }
        if let Some(due) = self.updater.next_check_at {
            if now >= due {
                // Only run automatic checks while idle (not actively playing or scanning).
                if !self.player.is_playing()
                    && self.active_scan_banner().is_none()
                    && !self.updater.is_busy()
                {
                    let next = now + CHECK_INTERVAL_SECS;
                    self.updater.next_check_at = Some(next);
                    tx.wake_at(next);
                    self.check_for_updates(false, tx);
                    return true;
                } else {
                    let retry = now + 30.0;
                    self.updater.next_check_at = Some(retry);
                    tx.wake_at(retry);
                }
            } else {
                tx.wake_at(due);
            }
        }
        false
    }

    pub fn check_for_updates(&mut self, manual: bool, tx: &mut Tx) {
        if cfg!(target_arch = "wasm32") || self.updater.is_busy() {
            return;
        }
        if !self.network_status.online() {
            if manual {
                let msg = crate::t!("updater.offline").to_owned();
                self.updater.status = UpdateStatus::Error(msg.clone());
                self.toast(msg, tx);
            }
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.updater.status = UpdateStatus::Checking;
        background("update-check", async move {
            match check_latest_release(CURRENT_VERSION) {
                Ok(Some(release)) => {
                    let version = release.version.clone();
                    handle.update_if(move |state, _| {
                        state.updater.status = UpdateStatus::Downloading {
                            version: version.clone(),
                        };
                        true
                    });
                    #[cfg(not(target_arch = "wasm32"))]
                    match crate::updater::download_and_stage(&release) {
                        Ok(staged) => {
                            let staged_path = staged.to_string_lossy().into_owned();
                            let version = release.version.clone();
                            handle.update_if(move |state, tx| {
                                state.updater.status = UpdateStatus::Ready {
                                    release,
                                    staged_path,
                                };
                                // On Android, if the app is currently idle (not playing) and this
                                // version has not been prompted yet, open the system installer now.
                                #[cfg(target_os = "android")]
                                {
                                    let should_prompt = manual
                                        || (!state.player.is_playing()
                                            && state.updater.prompted_version.as_deref()
                                                != Some(version.as_str()));
                                    if should_prompt {
                                        state.updater.prompted_version = Some(version.clone());
                                        state.install_staged_update(tx);
                                        return true;
                                    }
                                }
                                if manual {
                                    state.toast(
                                        crate::tf!("updater.ready_toast", "version" => version),
                                        tx,
                                    );
                                }
                                true
                            });
                        }
                        Err(err) => {
                            handle.update_if(move |state, tx| {
                                state.updater.status = UpdateStatus::Error(err.clone());
                                if manual {
                                    state.toast(err, tx);
                                }
                                true
                            });
                        }
                    }
                }
                Ok(None) => {
                    handle.update_if(move |state, tx| {
                        state.updater.status = UpdateStatus::UpToDate;
                        if manual {
                            state.toast(crate::t!("updater.up_to_date"), tx);
                        }
                        true
                    });
                }
                Err(err) => {
                    handle.update_if(move |state, tx| {
                        state.updater.status = UpdateStatus::Error(err.clone());
                        if manual {
                            state.toast(err, tx);
                        }
                        true
                    });
                }
            }
        });
    }

    pub fn install_staged_update(&mut self, tx: &mut Tx) {
        let Some((release, staged_path)) = self
            .updater
            .ready_release()
            .map(|(r, p)| (r.clone(), p.to_owned()))
        else {
            return;
        };
        match apply_staged_update(&staged_path) {
            Ok(ApplyOutcome::LaunchedInstaller) => {
                self.updater.prompted_version = Some(release.version.clone());
                self.toast(
                    crate::tf!("updater.installer_opened", "version" => release.version),
                    tx,
                );
            }
            Ok(ApplyOutcome::ReplacedBinary) => {
                self.updater.applied_on_close = true;
                let version = release.version.clone();
                self.updater.status = UpdateStatus::Installed {
                    version: version.clone(),
                };
                self.toast(
                    crate::tf!("updater.installed_restart", "version" => version),
                    tx,
                );
            }
            Ok(ApplyOutcome::PermissionNeeded) => {
                self.updater.status = UpdateStatus::PermissionNeeded {
                    release,
                    staged_path,
                };
                self.toast(crate::t!("updater.permission_needed"), tx);
            }
            Err(err) => {
                self.updater.status = UpdateStatus::Error(err.clone());
                self.toast(err, tx);
            }
        }
    }

    pub fn apply_update_on_close(&mut self) {
        if cfg!(target_arch = "wasm32")
            || self.demo_scene
            || !self.updater.enabled
            || self.updater.applied_on_close
        {
            return;
        }
        let Some((release, staged_path)) = self
            .updater
            .ready_release()
            .map(|(r, p)| (r.clone(), p.to_owned()))
        else {
            return;
        };
        if let Ok(ApplyOutcome::ReplacedBinary) = apply_staged_update(&staged_path) {
            self.updater.applied_on_close = true;
            self.updater.status = UpdateStatus::Installed {
                version: release.version,
            };
        }
    }

    pub fn on_updater_visibility(&mut self, visible: bool) {
        if !visible {
            return;
        }
        // On Android, when the user returns from "Install unknown apps" settings,
        // automatically retry launching the package installer.
        #[cfg(target_os = "android")]
        if let UpdateStatus::PermissionNeeded {
            release,
            staged_path,
        } = self.updater.status.clone()
        {
            match apply_staged_update(&staged_path) {
                Ok(ApplyOutcome::LaunchedInstaller) => {
                    self.updater.status = UpdateStatus::Ready {
                        release,
                        staged_path,
                    };
                }
                Ok(ApplyOutcome::PermissionNeeded) => {}
                Ok(ApplyOutcome::ReplacedBinary) => {}
                Err(err) => {
                    self.updater.status = UpdateStatus::Error(err);
                }
            }
        }
    }
}
