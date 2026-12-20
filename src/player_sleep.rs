#[cfg(target_arch = "wasm32")]
use std::cell::RefCell;
#[cfg(target_arch = "wasm32")]
use std::collections::VecDeque;
#[cfg(target_arch = "wasm32")]
use std::rc::Rc;

use hobel::Waker;
use serde::{Deserialize, Serialize};

/// Seconds before timer expiry during which optional fade-out ramps volume down to zero.
pub const SLEEP_FADE_SECS: f64 = 15.0;
/// Seconds before timer expiry at which the inline quick-extend controls appear.
pub const SLEEP_NEAR_EXPIRY_SECS: f64 = 60.0;
/// Quick extension steps in minutes shown in sleep and near-expiry controls.
pub const SLEEP_EXTEND_OPTIONS: [u32; 2] = [5, 15];

const SHAKE_GRAVITY: f64 = 9.81;
const SHAKE_THRESHOLD: f64 = 11.0;
const SHAKE_WINDOW_SECS: f64 = 0.8;
const SHAKE_DEBOUNCE_SECS: f64 = 0.12;
const SHAKE_COOLDOWN_SECS: f64 = 2.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct SleepSettings {
    /// Gently fade playback volume over the final [`SLEEP_FADE_SECS`] before timer expiry.
    pub fade_out: bool,
    /// Allow shaking a supported device to reset a running sleep timer.
    pub shake_to_reset: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionCapability {
    /// No motion sensor API is exposed by the current platform build.
    Unsupported,
    /// A motion sensor API is available and ready to listen when enabled.
    Available,
    /// Browser requires an explicit user-gesture permission grant before delivering motion events.
    PermissionRequired,
    /// Motion sensor access was denied or revoked.
    Denied,
}

#[derive(Debug, Default)]
pub(super) struct ShakeDetector {
    first_peak_at: Option<f64>,
    last_reset_at: Option<f64>,
}

impl ShakeDetector {
    pub(super) fn clear_peaks(&mut self) {
        self.first_peak_at = None;
    }

    pub(super) fn feed(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        includes_gravity: bool,
        now: f64,
    ) -> bool {
        if !x.is_finite() || !y.is_finite() || !z.is_finite() || !now.is_finite() {
            return false;
        }
        let mag = (x * x + y * y + z * z).sqrt();
        let dynamic = if includes_gravity {
            (mag - SHAKE_GRAVITY).abs()
        } else {
            mag
        };
        if dynamic < SHAKE_THRESHOLD {
            return false;
        }
        if self
            .last_reset_at
            .is_some_and(|last| now - last < SHAKE_COOLDOWN_SECS)
        {
            return false;
        }
        match self.first_peak_at {
            Some(first) if now - first < SHAKE_DEBOUNCE_SECS => false,
            Some(first) if now - first <= SHAKE_WINDOW_SECS => {
                self.first_peak_at = None;
                self.last_reset_at = Some(now);
                true
            }
            _ => {
                self.first_peak_at = Some(now);
                false
            }
        }
    }
}

pub(super) struct MotionController {
    capability: MotionCapability,
    access_enabled: bool,
    detector: ShakeDetector,
    #[cfg(target_arch = "wasm32")]
    web: web::WebMotion,
}

impl Default for MotionController {
    fn default() -> Self {
        let capability = platform_capability();
        Self {
            capability,
            access_enabled: capability == MotionCapability::Available,
            detector: ShakeDetector::default(),
            #[cfg(target_arch = "wasm32")]
            web: web::WebMotion::default(),
        }
    }
}

impl MotionController {
    pub(super) fn capability(&self) -> MotionCapability {
        self.capability
    }

    pub(super) fn set_capability(&mut self, capability: MotionCapability) {
        self.capability = capability;
        match capability {
            MotionCapability::Available => {}
            MotionCapability::Unsupported
            | MotionCapability::PermissionRequired
            | MotionCapability::Denied => {
                self.access_enabled = false;
                self.detector.clear_peaks();
                #[cfg(target_arch = "wasm32")]
                self.web.detach();
            }
        }
    }

    pub(super) fn access_enabled(&self) -> bool {
        self.capability == MotionCapability::Available && self.access_enabled
    }

    pub(super) fn set_access_enabled(&mut self, enabled: bool) {
        if enabled && self.capability == MotionCapability::Available {
            self.access_enabled = true;
        } else {
            self.access_enabled = false;
            self.detector.clear_peaks();
            #[cfg(target_arch = "wasm32")]
            self.web.detach();
        }
    }

    pub(super) fn feed_sample(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        includes_gravity: bool,
        now: f64,
    ) -> bool {
        if !self.access_enabled() {
            return false;
        }
        self.detector.feed(x, y, z, includes_gravity, now)
    }

    pub(super) fn sync_listener(&mut self, should_listen: bool, wake: Option<&Waker>) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (should_listen, wake);
        }
        #[cfg(target_arch = "wasm32")]
        {
            if should_listen && self.access_enabled() {
                self.web.attach(wake.cloned());
            } else {
                self.web.detach();
            }
        }
    }

    pub(super) fn request_permission(&mut self, wake: Option<Waker>) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = wake;
        }
        #[cfg(target_arch = "wasm32")]
        {
            if self.capability == MotionCapability::PermissionRequired {
                self.web.request_permission(wake);
            }
        }
    }

    pub(super) fn poll_platform(&mut self, now: f64) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = now;
            false
        }
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(cap) = self.web.take_permission_result() {
                self.set_capability(cap);
                if cap == MotionCapability::Available {
                    self.access_enabled = true;
                }
            }
            if !self.access_enabled() {
                self.web.clear_samples();
                return false;
            }
            let samples = self.web.drain_samples();
            let Some(latest_epoch) = samples.back().map(|s| s.epoch_secs) else {
                return false;
            };
            let mut shaken = false;
            for sample in samples {
                let sample_now = now - (latest_epoch - sample.epoch_secs).max(0.0);
                if self.detector.feed(
                    sample.x,
                    sample.y,
                    sample.z,
                    sample.includes_gravity,
                    sample_now,
                ) {
                    shaken = true;
                }
            }
            shaken
        }
    }
}

impl super::PlaybackController {
    pub fn sleep_settings(&self) -> SleepSettings {
        self.sleep_settings
    }

    pub fn set_sleep_settings(&mut self, settings: SleepSettings) {
        self.sleep_settings = settings;
        self.apply_volume();
        self.sync_motion_listener();
        self.sync_watchdog();
    }

    pub fn set_sleep_fade_out(&mut self, enabled: bool) {
        self.sleep_settings.fade_out = enabled;
        self.apply_volume();
        self.sync_watchdog();
    }

    pub fn set_sleep_shake_reset(&mut self, enabled: bool) {
        self.sleep_settings.shake_to_reset = enabled;
        self.sync_motion_listener();
    }

    pub fn motion_capability(&self) -> MotionCapability {
        self.motion.capability()
    }

    pub fn set_motion_capability(&mut self, capability: MotionCapability) {
        self.motion.set_capability(capability);
        self.sync_motion_listener();
    }

    pub fn motion_access_enabled(&self) -> bool {
        self.motion.access_enabled()
    }

    pub fn set_motion_access(&mut self, enabled: bool) {
        self.motion.set_access_enabled(enabled);
        self.sync_motion_listener();
    }

    pub fn request_motion_permission(&mut self) {
        self.motion.request_permission(self.wake.clone());
    }

    pub fn current_volume(&self) -> f32 {
        self.volume
    }

    pub fn is_fading(&self) -> bool {
        self.sleep_settings.fade_out
            && self.is_playing()
            && self
                .sleep_timer_remaining()
                .is_some_and(|rem| rem > 0.0 && rem < SLEEP_FADE_SECS)
    }

    pub fn near_sleep_expiry(&self) -> bool {
        self.is_playing()
            && self
                .sleep_timer_remaining()
                .is_some_and(|rem| rem <= SLEEP_NEAR_EXPIRY_SECS)
    }

    pub fn can_extend_sleep_chapter(&self) -> bool {
        let Some(active) = &self.active else {
            return false;
        };
        let super::Timer::Chapters { end, .. } = active.timer else {
            return false;
        };
        active.book.chapters.iter().any(|ch| ch.end > end + 1e-6)
    }

    /// Extends the active sleep timer by `extra_minutes`, cancelling any active fade and restoring
    /// playback volume. Does nothing when no sleep timer is running.
    pub fn extend_sleep_timer(&mut self, extra_minutes: u32, now: f64) -> bool {
        let extra_minutes = extra_minutes.clamp(1, 24 * 60);
        self.clock = now;
        self.sync_clock();
        let Some(remaining) = self.sleep_timer_remaining() else {
            return false;
        };
        let Some(active) = &mut self.active else {
            return false;
        };
        let extra_secs = f64::from(extra_minutes) * 60.0;
        match active.timer {
            super::Timer::Off => return false,
            super::Timer::Minutes { .. }
            | super::Timer::Chapters { .. }
            | super::Timer::Book { .. } => {
                let total_secs = remaining + extra_secs;
                let minutes = ((total_secs / 60.0).ceil().max(1.0) as u32).min(24 * 60);
                active.timer = super::Timer::Minutes {
                    minutes,
                    due: now + total_secs,
                };
            }
        }
        self.apply_volume();
        self.sync_motion_listener();
        self.sync_watchdog();
        true
    }

    /// Advances a chapter-based sleep timer by one additional chapter.
    pub fn extend_sleep_chapter(&mut self, now: f64) -> bool {
        self.clock = now;
        self.sync_clock();
        let Some(active) = &mut self.active else {
            return false;
        };
        let super::Timer::Chapters { count, end } = active.timer else {
            return false;
        };
        let Some(ch) = active.book.chapters.iter().find(|ch| ch.end > end + 1e-6) else {
            return false;
        };
        active.timer = super::Timer::Chapters {
            count: count.saturating_add(1),
            end: ch.end,
        };
        self.apply_volume();
        self.sync_motion_listener();
        self.sync_watchdog();
        true
    }

    /// Feeds a 3-axis accelerometer reading (m/s²). Resets the running timer when shake-to-reset
    /// and motion access are enabled and playback is currently active.
    pub fn feed_motion_sample(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        includes_gravity: bool,
        now: f64,
    ) -> bool {
        if !self.sleep_settings.shake_to_reset
            || !self.is_playing()
            || self
                .active
                .as_ref()
                .is_none_or(|a| matches!(a.timer, super::Timer::Off))
        {
            return false;
        }
        if !self.motion.feed_sample(x, y, z, includes_gravity, now) {
            return false;
        }
        self.reset_sleep_timer_by_shake(now)
    }

    /// Resets a running sleep timer when a shake gesture triggers during active playback.
    pub fn reset_sleep_timer_by_shake(&mut self, now: f64) -> bool {
        if !self.sleep_settings.shake_to_reset
            || !self.motion.access_enabled()
            || !self.is_playing()
        {
            return false;
        }
        self.clock = now;
        self.sync_clock();
        let Some(active) = &mut self.active else {
            return false;
        };
        match active.timer {
            super::Timer::Off => return false,
            super::Timer::Minutes { minutes, .. } => {
                let minutes = minutes.clamp(1, 24 * 60);
                active.timer = super::Timer::Minutes {
                    minutes,
                    due: now + f64::from(minutes) * 60.0,
                };
            }
            super::Timer::Chapters { .. } => {
                if !self.extend_sleep_chapter(now) {
                    return self.extend_sleep_timer(5, now);
                }
                return true;
            }
            super::Timer::Book { .. } => {
                return self.extend_sleep_timer(5, now);
            }
        }
        self.apply_volume();
        self.sync_motion_listener();
        self.sync_watchdog();
        true
    }

    pub(super) fn set_ducked(&mut self, ducked: bool) {
        if ducked {
            if matches!(
                self.focus,
                super::media::FocusPhase::Idle
                    | super::media::FocusPhase::Granted
                    | super::media::FocusPhase::Ducked
            ) {
                self.focus = super::media::FocusPhase::Ducked;
            }
        } else if self.focus == super::media::FocusPhase::Ducked {
            self.focus = if self.is_playing() {
                super::media::FocusPhase::Granted
            } else {
                super::media::FocusPhase::Idle
            };
        }
        self.apply_volume();
    }

    fn fade_gain(&self) -> f32 {
        if !self.sleep_settings.fade_out || !self.is_playing() {
            return 1.0;
        }
        match self.sleep_timer_remaining() {
            Some(rem) if rem < SLEEP_FADE_SECS => (rem / SLEEP_FADE_SECS).clamp(0.0, 1.0) as f32,
            _ => 1.0,
        }
    }

    pub(super) fn apply_volume(&mut self) {
        let base = if self.is_ducked() { 0.2 } else { 1.0 };
        let target = base * self.fade_gain();
        if (self.volume - target).abs() > 0.001 {
            self.volume = target;
            if let Some(player) = self.active.as_ref().and_then(|a| a.source.player()) {
                player.set_volume(target);
            }
        }
    }

    pub(super) fn sync_motion_listener(&mut self) {
        let should_listen = self.sleep_settings.shake_to_reset
            && self.is_playing()
            && self
                .active
                .as_ref()
                .is_some_and(|active| !matches!(active.timer, super::Timer::Off));
        self.motion.sync_listener(should_listen, self.wake.as_ref());
    }
}

fn platform_capability() -> MotionCapability {
    #[cfg(target_arch = "wasm32")]
    {
        web::detect_capability()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        MotionCapability::Unsupported
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::Cell;

    use js_sys::{Function, Promise, Reflect};
    use wasm_bindgen::JsCast;
    use wasm_bindgen::JsValue;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen_futures::JsFuture;

    use super::{MotionCapability, SHAKE_GRAVITY, SHAKE_THRESHOLD, Waker};
    use super::{Rc, RefCell, VecDeque};

    const MAX_BUFFERED_SAMPLES: usize = 64;

    #[derive(Clone, Copy)]
    pub(super) struct MotionSample {
        pub(super) x: f64,
        pub(super) y: f64,
        pub(super) z: f64,
        pub(super) includes_gravity: bool,
        pub(super) epoch_secs: f64,
    }

    #[derive(Default)]
    pub(super) struct WebMotion {
        samples: Rc<RefCell<VecDeque<MotionSample>>>,
        listener: Option<Closure<dyn FnMut(JsValue)>>,
        permission_result: Rc<Cell<Option<MotionCapability>>>,
        permission_pending: bool,
    }

    impl Drop for WebMotion {
        fn drop(&mut self) {
            self.detach();
        }
    }

    pub(super) fn detect_capability() -> MotionCapability {
        let Some(window) = web_sys::window() else {
            return MotionCapability::Unsupported;
        };
        let secure = Reflect::get(&window, &"isSecureContext".into())
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !secure {
            return MotionCapability::Unsupported;
        }
        let Ok(dme) = Reflect::get(&window, &"DeviceMotionEvent".into()) else {
            return MotionCapability::Unsupported;
        };
        if dme.is_undefined() || dme.is_null() {
            return MotionCapability::Unsupported;
        }
        if Reflect::get(&dme, &"requestPermission".into())
            .ok()
            .is_some_and(|v| v.is_function())
        {
            MotionCapability::PermissionRequired
        } else {
            MotionCapability::Available
        }
    }

    impl WebMotion {
        pub(super) fn attach(&mut self, wake: Option<Waker>) {
            if self.listener.is_some() {
                return;
            }
            let Some(window) = web_sys::window() else {
                return;
            };
            let Ok(add) = Reflect::get(&window, &"addEventListener".into()) else {
                return;
            };
            let Ok(add_fn) = add.dyn_into::<Function>() else {
                return;
            };
            let samples = self.samples.clone();
            let closure = Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
                let Some(sample) = extract_sample(&event) else {
                    return;
                };
                let mag = (sample.x * sample.x + sample.y * sample.y + sample.z * sample.z).sqrt();
                let dyn_mag = if sample.includes_gravity {
                    (mag - SHAKE_GRAVITY).abs()
                } else {
                    mag
                };
                {
                    let mut queue = samples.borrow_mut();
                    if queue.len() >= MAX_BUFFERED_SAMPLES {
                        queue.pop_front();
                    }
                    queue.push_back(sample);
                }
                if dyn_mag >= SHAKE_THRESHOLD
                    && let Some(wake) = &wake
                {
                    wake();
                }
            });
            if add_fn
                .call2(
                    &window,
                    &JsValue::from_str("devicemotion"),
                    closure.as_ref().unchecked_ref(),
                )
                .is_ok()
            {
                self.listener = Some(closure);
            }
        }

        pub(super) fn detach(&mut self) {
            let Some(closure) = self.listener.take() else {
                return;
            };
            if let Some(window) = web_sys::window()
                && let Ok(remove) = Reflect::get(&window, &"removeEventListener".into())
                && let Ok(remove_fn) = remove.dyn_into::<Function>()
            {
                let _ = remove_fn.call2(
                    &window,
                    &JsValue::from_str("devicemotion"),
                    closure.as_ref().unchecked_ref(),
                );
            }
            self.clear_samples();
        }

        pub(super) fn clear_samples(&self) {
            self.samples.borrow_mut().clear();
        }

        pub(super) fn drain_samples(&self) -> VecDeque<MotionSample> {
            std::mem::take(&mut *self.samples.borrow_mut())
        }

        pub(super) fn take_permission_result(&mut self) -> Option<MotionCapability> {
            let res = self.permission_result.take();
            if res.is_some() {
                self.permission_pending = false;
            }
            res
        }

        pub(super) fn request_permission(&mut self, wake: Option<Waker>) {
            if self.permission_pending {
                return;
            }
            let Some(window) = web_sys::window() else {
                return;
            };
            let Ok(dme) = Reflect::get(&window, &"DeviceMotionEvent".into()) else {
                self.permission_result
                    .set(Some(MotionCapability::Unsupported));
                return;
            };
            let Ok(req) = Reflect::get(&dme, &"requestPermission".into()) else {
                self.permission_result
                    .set(Some(MotionCapability::Available));
                return;
            };
            let Ok(req_fn) = req.dyn_into::<Function>() else {
                self.permission_result
                    .set(Some(MotionCapability::Available));
                return;
            };
            let Ok(promise_val) = req_fn.call0(&dme) else {
                self.permission_result.set(Some(MotionCapability::Denied));
                return;
            };
            let Ok(promise) = promise_val.dyn_into::<Promise>() else {
                self.permission_result.set(Some(MotionCapability::Denied));
                return;
            };
            self.permission_pending = true;
            let result = self.permission_result.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let cap = match JsFuture::from(promise).await {
                    Ok(val) if val.as_string().as_deref() == Some("granted") => {
                        MotionCapability::Available
                    }
                    _ => MotionCapability::Denied,
                };
                result.set(Some(cap));
                if let Some(wake) = wake {
                    wake();
                }
            });
        }
    }

    fn extract_sample(event: &JsValue) -> Option<MotionSample> {
        let epoch_secs = js_sys::Date::now() / 1000.0;
        if let Some((x, y, z)) = read_xyz(event, "acceleration") {
            return Some(MotionSample {
                x,
                y,
                z,
                includes_gravity: false,
                epoch_secs,
            });
        }
        let (x, y, z) = read_xyz(event, "accelerationIncludingGravity")?;
        Some(MotionSample {
            x,
            y,
            z,
            includes_gravity: true,
            epoch_secs,
        })
    }

    fn read_xyz(event: &JsValue, field: &str) -> Option<(f64, f64, f64)> {
        let accel = Reflect::get(event, &JsValue::from_str(field)).ok()?;
        if accel.is_null() || accel.is_undefined() {
            return None;
        }
        let x = Reflect::get(&accel, &"x".into()).ok()?.as_f64()?;
        let y = Reflect::get(&accel, &"y".into()).ok()?.as_f64()?;
        let z = Reflect::get(&accel, &"z".into()).ok()?.as_f64()?;
        (x.is_finite() && y.is_finite() && z.is_finite()).then_some((x, y, z))
    }
}
