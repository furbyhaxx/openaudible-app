//! Local listening time, calendar-day streaks, and session tracking.
//!
//! All totals, daily buckets, and recent session records reflect playback measured on this
//! device. Monotonic playback clocks govern elapsed duration (handling playback speeds and
//! preventing seek jumps or backward wall-clock adjustments from inflating time), while local
//! calendar boundaries split intervals cleanly across midnight and daylight-saving changes.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Minimum pause gap (10 minutes) on the same book before resuming starts a new session.
pub const SESSION_GAP_MS: i64 = 10 * 60 * 1000;

/// Maximum backward wall-clock step (60 seconds) tolerated without splitting a paused session.
const BACKWARD_CLOCK_TOLERANCE_MS: i64 = 60 * 1000;

/// Maximum number of recent listening sessions retained in persisted settings.
pub const MAX_RECENT_SESSIONS: usize = 200;

/// Safety cap when splitting a single interval across calendar days.
const MAX_DAY_SPLIT_STEPS: usize = 366;

const MS_PER_DAY: i64 = 86_400_000;

/// Proleptic Gregorian calendar date (`YYYY-MM-DD`) in the listener's local time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalendarDate {
    pub year: i32,
    /// Month of year (`1..=12`).
    pub month: u8,
    /// Day of month (`1..=31`).
    pub day: u8,
}

impl CalendarDate {
    /// Builds a validated calendar date, returning `None` if month or day is out of range.
    pub const fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if month < 1 || month > 12 || day < 1 || day > days_in_month(year, month) {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// Extracts the local calendar date from a [`hobel::LocalTime`].
    pub const fn from_local_time(lt: hobel::LocalTime) -> Self {
        Self {
            year: lt.year,
            month: lt.month as u8,
            day: lt.day as u8,
        }
    }

    /// Converts whole days since `1970-01-01` into a [`CalendarDate`].
    ///
    /// Uses Howard Hinnant's `civil_from_days` algorithm.
    pub const fn from_days_since_epoch(days: i64) -> Self {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = (era * 400 + yoe + if month <= 2 { 1 } else { 0 }) as i32;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
        Self {
            year,
            month: month as u8,
            day,
        }
    }

    /// Whole days since `1970-01-01` (signed).
    ///
    /// Uses Howard Hinnant's `days_from_civil` algorithm.
    pub const fn days_since_epoch(self) -> i64 {
        let y = self.year as i64 - if self.month <= 2 { 1 } else { 0 };
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let m = self.month as i64;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + self.day as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// Returns the preceding calendar day.
    pub const fn pred(self) -> Self {
        self.add_days(-1)
    }

    /// Returns the following calendar day.
    pub const fn succ(self) -> Self {
        self.add_days(1)
    }

    /// Shifts this date by `delta` days.
    pub const fn add_days(self, delta: i64) -> Self {
        Self::from_days_since_epoch(self.days_since_epoch().saturating_add(delta))
    }

    /// Parses an ISO `"YYYY-MM-DD"` date string.
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let (year_str, rest) = if let Some(stripped) = s.strip_prefix('-') {
            let idx = stripped.find('-')?;
            (&s[..=idx], &stripped[idx + 1..])
        } else {
            s.split_once('-')?
        };
        let (month_str, day_str) = rest.split_once('-')?;
        if month_str.len() != 2 || day_str.len() != 2 {
            return None;
        }
        let year: i32 = year_str.parse().ok()?;
        let month: u8 = month_str.parse().ok()?;
        let day: u8 = day_str.parse().ok()?;
        Self::new(year, month, day)
    }
}

impl fmt::Display for CalendarDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl Serialize for CalendarDate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for CalendarDate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid calendar date: {raw}")))
    }
}

const fn is_leap_year(year: i32) -> bool {
    (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0
}

const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Time zone resolution for converting Unix epoch milliseconds to local wall time.
#[derive(Clone)]
pub enum TimeZoneRule {
    /// Use the host OS / browser time zone via [`hobel::LocalTime::at`].
    System,
    /// Fixed offset east of UTC in seconds.
    FixedOffset(i32),
    /// Deterministic offset resolver for testing DST transitions across instants.
    Custom(Arc<dyn Fn(i64) -> i32 + Send + Sync>),
}

impl fmt::Debug for TimeZoneRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::System => f.write_str("System"),
            Self::FixedOffset(offset) => f.debug_tuple("FixedOffset").field(offset).finish(),
            Self::Custom(_) => f.write_str("Custom(..)"),
        }
    }
}

/// Wall-clock source used for calendar attribution and session gap measurement.
///
/// Defaults to the real system wall clock and local time zone; tests can replace it with an
/// anchored or manually stepped clock to exercise midnight crossings, missed days, DST jumps,
/// and backward clock adjustments deterministically.
#[derive(Clone, Debug, Default)]
pub struct StatsClock {
    mode: ClockMode,
}

#[derive(Clone, Debug, Default)]
enum ClockMode {
    #[default]
    System,
    Controlled {
        anchor_wall_ms: i64,
        anchor_mono: Option<f64>,
        tz: TimeZoneRule,
    },
    Unavailable,
}

impl StatsClock {
    /// Production clock reading the system wall clock and OS/browser time zone.
    pub fn system() -> Self {
        Self {
            mode: ClockMode::System,
        }
    }

    /// Controlled clock anchored to a monotonic runtime reading `anchor_mono`: advancing
    /// `mono_now` advances the wall clock at 1× real time.
    pub fn anchored(anchor_wall_ms: i64, anchor_mono: f64, tz: TimeZoneRule) -> Self {
        Self {
            mode: ClockMode::Controlled {
                anchor_wall_ms,
                anchor_mono: Some(anchor_mono),
                tz,
            },
        }
    }

    /// Controlled clock fixed at `wall_ms` regardless of monotonic runtime ticks.
    pub fn fixed(wall_ms: i64, tz: TimeZoneRule) -> Self {
        Self {
            mode: ClockMode::Controlled {
                anchor_wall_ms: wall_ms,
                anchor_mono: None,
                tz,
            },
        }
    }

    /// Simulates an unavailable or pre-epoch system clock.
    pub fn unavailable() -> Self {
        Self {
            mode: ClockMode::Unavailable,
        }
    }

    /// Current Unix epoch milliseconds for monotonic clock `mono_now`.
    pub fn wall_ms(&self, mono_now: f64) -> Option<i64> {
        match &self.mode {
            ClockMode::System => system_epoch_ms(),
            ClockMode::Controlled {
                anchor_wall_ms,
                anchor_mono,
                ..
            } => {
                let delta_ms = match anchor_mono {
                    Some(anchor) if mono_now.is_finite() && anchor.is_finite() => {
                        let elapsed = (mono_now - *anchor).max(0.0);
                        (elapsed * 1000.0).round() as i64
                    }
                    _ => 0,
                };
                Some(anchor_wall_ms.saturating_add(delta_ms))
            }
            ClockMode::Unavailable => None,
        }
    }

    /// Wall clock when no monotonic runtime clock is available (e.g. `on_close`).
    ///
    /// Returns `None` for anchored test clocks so teardown hooks never invent a delta without a
    /// runtime clock.
    pub fn wall_ms_without_mono(&self) -> Option<i64> {
        match &self.mode {
            ClockMode::System => system_epoch_ms(),
            ClockMode::Controlled {
                anchor_wall_ms,
                anchor_mono: None,
                ..
            } => Some(*anchor_wall_ms),
            ClockMode::Controlled {
                anchor_mono: Some(_),
                ..
            }
            | ClockMode::Unavailable => None,
        }
    }

    /// Local civil time for Unix epoch milliseconds `epoch_ms`.
    pub fn local_time(&self, epoch_ms: i64) -> hobel::LocalTime {
        match &self.mode {
            ClockMode::System | ClockMode::Unavailable => hobel::LocalTime::at(epoch_ms),
            ClockMode::Controlled { tz, .. } => match tz {
                TimeZoneRule::System => hobel::LocalTime::at(epoch_ms),
                TimeZoneRule::FixedOffset(offset) => hobel::LocalTime::at_offset(epoch_ms, *offset),
                TimeZoneRule::Custom(rule) => hobel::LocalTime::at_offset(epoch_ms, rule(epoch_ms)),
            },
        }
    }

    /// Local calendar date for Unix epoch milliseconds `epoch_ms`.
    pub fn date_at(&self, epoch_ms: i64) -> CalendarDate {
        CalendarDate::from_local_time(self.local_time(epoch_ms))
    }

    /// Current local calendar date at monotonic runtime clock `mono_now`.
    pub fn today(&self, mono_now: f64) -> Option<CalendarDate> {
        self.wall_ms(mono_now).map(|ms| self.date_at(ms))
    }
}

fn system_epoch_ms() -> Option<i64> {
    let dur = hobel::time::system_now()
        .duration_since(hobel::time::UNIX_EPOCH)
        .ok()?;
    i64::try_from(dur.as_millis()).ok()
}

/// Listening totals recorded on a single local calendar date.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct DayStats {
    /// Milliseconds listened on this local calendar date.
    pub millis: u64,
    /// Distinct listening sessions started on this local calendar date.
    pub sessions: u32,
}

impl DayStats {
    fn is_active(self) -> bool {
        self.millis > 0 || self.sessions > 0
    }
}

/// Record of a single local listening session.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct ListeningSession {
    pub id: u64,
    pub book_id: String,
    pub book_title: String,
    /// Unix epoch milliseconds when this session started (if wall clock was valid).
    pub started_at_ms: Option<i64>,
    /// Unix epoch milliseconds when this session last recorded activity.
    pub ended_at_ms: Option<i64>,
    /// Local calendar date when the session started.
    pub started_date: Option<CalendarDate>,
    /// Actual wall-clock milliseconds listened during this session.
    pub listened_ms: u64,
}

/// Persisted continuity cursor for deciding whether resuming continues the previous session.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct SessionCursor {
    pub session_id: u64,
    pub book_id: String,
    pub last_active_ms: Option<i64>,
}

/// Device-local listening statistics, calendar-day history, and session continuity state.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct ListeningStats {
    /// Whole minutes listened on this device (`total_millis / 60_000`).
    pub total_minutes: u64,
    /// Current streak of consecutive active local calendar days.
    pub streak_days: u32,
    /// Distinct listening sessions started on this device.
    pub sessions: u32,
    /// Authoritative total listening time on this device in milliseconds.
    pub total_millis: u64,
    /// Longest streak of consecutive active local calendar days recorded on this device.
    pub longest_streak_days: u32,
    /// Per-day totals keyed by local calendar date (`YYYY-MM-DD`).
    pub daily: BTreeMap<CalendarDate, DayStats>,
    /// Bounded history of recent listening sessions on this device (oldest first).
    pub recent_sessions: Vec<ListeningSession>,
    /// Most recent session cursor used to merge brief pauses on the same book across restarts.
    pub last_session: Option<SessionCursor>,
    /// Monotonic local session identifier sequence.
    next_session_id: u64,
}

impl ListeningStats {
    /// Builds isolated demo statistics anchored to `today` so demo mode exhibits realistic
    /// dated streaks without touching real preferences.
    pub fn demo(today: Option<CalendarDate>, now_ms: Option<i64>) -> Self {
        let today = today.unwrap_or_else(|| CalendarDate::from_days_since_epoch(20_800));
        let mut daily = BTreeMap::new();
        for offset in (0..14).rev() {
            let date = today.add_days(-i64::from(offset));
            let (mins, day_sessions) = if offset == 0 {
                (62_u64, 3_u32)
            } else {
                (60, 2)
            };
            daily.insert(
                date,
                DayStats {
                    millis: mins * 60_000,
                    sessions: day_sessions,
                },
            );
        }
        let total_millis = 842 * 60_000;
        let recent_sessions = now_ms
            .map(|end_ms| {
                vec![ListeningSession {
                    id: 29,
                    book_id: "lantern".into(),
                    book_title: "The Lighthouse Keeper's Ledger".into(),
                    started_at_ms: Some(end_ms.saturating_sub(62 * 60_000)),
                    ended_at_ms: Some(end_ms),
                    started_date: Some(today),
                    listened_ms: 62 * 60_000,
                }]
            })
            .unwrap_or_default();
        Self {
            total_minutes: 842,
            streak_days: 14,
            sessions: 29,
            total_millis,
            longest_streak_days: 14,
            daily,
            recent_sessions,
            last_session: None,
            next_session_id: 29,
        }
    }

    /// Whole seconds listened on this device.
    pub fn total_seconds(&self) -> u64 {
        self.total_millis / 1000
    }

    /// Milliseconds listened on `date`.
    pub fn day_millis(&self, date: CalendarDate) -> u64 {
        self.daily.get(&date).map_or(0, |d| d.millis)
    }

    /// Whole seconds listened on `date`.
    pub fn day_seconds(&self, date: CalendarDate) -> u64 {
        self.day_millis(date) / 1000
    }

    /// Whole minutes listened on `date`.
    pub fn day_minutes(&self, date: CalendarDate) -> u64 {
        self.day_millis(date) / 60_000
    }

    /// Migrates legacy 0.1.15 fields (`total_minutes` without `total_millis`) and refreshes the
    /// streak for `today`.
    pub fn reconcile_after_load(&mut self, today: Option<CalendarDate>) {
        if self.total_millis == 0 && self.total_minutes > 0 {
            self.total_millis = self.total_minutes.saturating_mul(60_000);
        }
        self.total_minutes = self.total_millis / 60_000;
        let max_recent_id = self.recent_sessions.iter().map(|s| s.id).max().unwrap_or(0);
        let cursor_id = self.last_session.as_ref().map_or(0, |c| c.session_id);
        self.next_session_id = self
            .next_session_id
            .max(u64::from(self.sessions))
            .max(max_recent_id)
            .max(cursor_id);
        if let Some(today) = today {
            self.refresh_streaks(today);
        }
    }

    /// Computes the active streak length as of `today`.
    ///
    /// A streak stays alive on `today` if `today` or `yesterday` had activity; missing at least
    /// one full calendar day resets the current streak to `0`. Future-dated entries (from a
    /// clock that previously jumped ahead) are ignored when finding the latest day `<= today`.
    pub fn streak_on(&self, today: CalendarDate) -> u32 {
        let Some((&latest, _)) = self
            .daily
            .range(..=today)
            .rev()
            .find(|(_, stats)| stats.is_active())
        else {
            return 0;
        };
        if latest < today.pred() {
            return 0;
        }
        let mut count = 0_u32;
        let mut cursor = latest;
        while self.daily.get(&cursor).is_some_and(|s| s.is_active()) {
            count = count.saturating_add(1);
            cursor = cursor.pred();
        }
        count
    }

    /// Longest consecutive active-day run across all recorded history.
    pub fn longest_streak(&self) -> u32 {
        let mut best = 0_u32;
        let mut run = 0_u32;
        let mut prev_day: Option<i64> = None;
        for (&date, &stats) in &self.daily {
            if !stats.is_active() {
                continue;
            }
            let day_idx = date.days_since_epoch();
            if prev_day.is_some_and(|prev| day_idx == prev + 1) {
                run = run.saturating_add(1);
            } else {
                run = 1;
            }
            best = best.max(run);
            prev_day = Some(day_idx);
        }
        self.longest_streak_days.max(best)
    }

    /// Refreshes cached `streak_days` and `longest_streak_days` for `today`. Returns whether
    /// `streak_days` changed.
    pub fn refresh_streaks(&mut self, today: CalendarDate) -> bool {
        let current = self.streak_on(today);
        let longest = self.longest_streak().max(current);
        let changed = self.streak_days != current || self.longest_streak_days != longest;
        self.streak_days = current;
        self.longest_streak_days = longest;
        changed
    }

    /// Starts or continues a listening session for `book_id`.
    ///
    /// When `continuous` is `true` (playback was already running for this same book without a
    /// pause), clock or timezone shifts never split the running session. Otherwise, a session
    /// continues only if it is the same book and within [`SESSION_GAP_MS`] of the previous
    /// activity. Returns `true` if a new session was started.
    fn ensure_session(
        &mut self,
        book_id: &str,
        book_title: &str,
        wall_ms: Option<i64>,
        clock: &StatsClock,
        continuous: bool,
    ) -> bool {
        let same_session = match (&self.last_session, wall_ms) {
            (Some(cur), _) if cur.book_id == book_id && continuous => true,
            (Some(cur), Some(now)) if cur.book_id == book_id => match cur.last_active_ms {
                Some(prev) => {
                    now >= prev.saturating_sub(BACKWARD_CLOCK_TOLERANCE_MS)
                        && now.saturating_sub(prev) < SESSION_GAP_MS
                }
                None => true,
            },
            (Some(cur), None) if cur.book_id == book_id => true,
            _ => false,
        };

        if same_session {
            let sid = self.last_session.as_ref().map_or(0, |c| c.session_id);
            if let Some(cur) = &mut self.last_session
                && let Some(now) = wall_ms
            {
                cur.last_active_ms = Some(now);
            }
            if let Some(last) = self.recent_sessions.last_mut()
                && last.id == sid
                && last.book_id == book_id
            {
                if last.book_title.is_empty() && !book_title.is_empty() {
                    last.book_title = book_title.to_owned();
                }
                if let Some(now) = wall_ms {
                    last.ended_at_ms = Some(last.ended_at_ms.map_or(now, |prev| prev.max(now)));
                }
            }
            return false;
        }

        self.next_session_id = self.next_session_id.saturating_add(1);
        let id = self.next_session_id;
        self.sessions = self.sessions.saturating_add(1);
        let started_date = wall_ms.map(|ms| clock.date_at(ms));
        if let Some(date) = started_date {
            let day = self.daily.entry(date).or_default();
            day.sessions = day.sessions.saturating_add(1);
        }
        self.recent_sessions.push(ListeningSession {
            id,
            book_id: book_id.to_owned(),
            book_title: book_title.to_owned(),
            started_at_ms: wall_ms,
            ended_at_ms: wall_ms,
            started_date,
            listened_ms: 0,
        });
        if self.recent_sessions.len() > MAX_RECENT_SESSIONS {
            let excess = self.recent_sessions.len() - MAX_RECENT_SESSIONS;
            self.recent_sessions.drain(..excess);
        }
        self.last_session = Some(SessionCursor {
            session_id: id,
            book_id: book_id.to_owned(),
            last_active_ms: wall_ms,
        });
        true
    }

    /// Credits `listened_ms` ending at `end_wall_ms`, splitting across local calendar days.
    fn record_listening(
        &mut self,
        listened_ms: u64,
        end_wall_ms: Option<i64>,
        book_id: &str,
        book_title: &str,
        clock: &StatsClock,
    ) {
        if listened_ms == 0 {
            return;
        }
        self.total_millis = self.total_millis.saturating_add(listened_ms);
        self.total_minutes = self.total_millis / 60_000;

        if let Some(end_ms) = end_wall_ms {
            let span = i64::try_from(listened_ms).unwrap_or(i64::MAX);
            let start_ms = end_ms.saturating_sub(span);
            for (date, chunk_ms) in split_interval_by_local_day(start_ms, end_ms, clock) {
                let day = self.daily.entry(date).or_default();
                day.millis = day.millis.saturating_add(chunk_ms);
            }
        }

        if let Some(cur) = &mut self.last_session
            && cur.book_id == book_id
            && let Some(end_ms) = end_wall_ms
        {
            cur.last_active_ms = Some(end_ms);
        }
        let active_id = self.last_session.as_ref().map(|c| c.session_id);
        if let Some(last) = self.recent_sessions.last_mut()
            && Some(last.id) == active_id
            && last.book_id == book_id
        {
            last.listened_ms = last.listened_ms.saturating_add(listened_ms);
            if last.book_title.is_empty() && !book_title.is_empty() {
                last.book_title = book_title.to_owned();
            }
            if let Some(end_ms) = end_wall_ms {
                last.ended_at_ms = Some(last.ended_at_ms.map_or(end_ms, |prev| prev.max(end_ms)));
            }
        }
    }
}

/// Splits `[start_ms, end_ms)` into `(CalendarDate, chunk_ms)` segments whose sum equals
/// `end_ms - start_ms`.
pub fn split_interval_by_local_day(
    start_ms: i64,
    end_ms: i64,
    clock: &StatsClock,
) -> Vec<(CalendarDate, u64)> {
    if start_ms >= end_ms {
        return Vec::new();
    }
    let span = end_ms - start_ms;
    let start_lt = clock.local_time(start_ms);
    let end_lt = clock.local_time(end_ms - 1);
    let start_date = CalendarDate::from_local_time(start_lt);
    let end_date = CalendarDate::from_local_time(end_lt);
    if start_date == end_date && span < 20 * 3600 * 1000 {
        return vec![(start_date, span as u64)];
    }

    let mut out: Vec<(CalendarDate, u64)> = Vec::new();
    let mut cur = start_ms;
    let mut steps = 0usize;
    while cur < end_ms && steps < MAX_DAY_SPLIT_STEPS {
        steps += 1;
        let cur_lt = clock.local_time(cur);
        let cur_date = CalendarDate::from_local_time(cur_lt);
        let sod_secs = i64::from(cur_lt.hour) * 3600
            + i64::from(cur_lt.minute) * 60
            + i64::from(cur_lt.second);
        let sod_ms = sod_secs * 1000 + cur.rem_euclid(1000);
        let remaining_in_day = (MS_PER_DAY - sod_ms).max(1);
        let mut boundary = cur.saturating_add(remaining_in_day);

        if boundary >= end_ms {
            let tail_date = clock.date_at(end_ms - 1);
            if tail_date == cur_date {
                push_day_chunk(&mut out, cur_date, (end_ms - cur) as u64);
                cur = end_ms;
                break;
            }
            let tail_lt = clock.local_time(end_ms - 1);
            let offset_jump_ms = i64::from(cur_lt.offset - tail_lt.offset) * 1000;
            boundary = cur
                .saturating_add(remaining_in_day)
                .saturating_add(offset_jump_ms)
                .clamp(cur + 1, end_ms);
        } else {
            let b_lt = clock.local_time(boundary - 1);
            if b_lt.offset != cur_lt.offset {
                let offset_jump_ms = i64::from(cur_lt.offset - b_lt.offset) * 1000;
                boundary = boundary
                    .saturating_add(offset_jump_ms)
                    .clamp(cur + 1, end_ms);
            }
        }

        // Exact local midnight boundary via binary search when DST shifted near midnight.
        if clock.date_at(boundary - 1) != cur_date
            || (boundary < end_ms && clock.date_at(boundary) == cur_date)
        {
            let mut lo = cur + 1;
            let mut hi = end_ms;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if clock.date_at(mid) == cur_date {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            boundary = lo;
        }

        let chunk = (boundary - cur).max(0) as u64;
        if chunk > 0 {
            push_day_chunk(&mut out, cur_date, chunk);
        }
        cur = boundary;
    }
    if cur < end_ms {
        let d = clock.date_at(end_ms - 1);
        push_day_chunk(&mut out, d, (end_ms - cur) as u64);
    }
    out
}

fn push_day_chunk(out: &mut Vec<(CalendarDate, u64)>, date: CalendarDate, chunk_ms: u64) {
    if let Some((last_date, total)) = out.last_mut()
        && *last_date == date
    {
        *total = total.saturating_add(chunk_ms);
    } else {
        out.push((date, chunk_ms));
    }
}

/// Active in-memory playback sample for monotonic listening-time accounting.
#[derive(Clone, Debug, Default)]
pub struct ListenTracker {
    sample: Option<ListenSample>,
    carry_secs: f64,
    unsaved_secs: f64,
}

#[derive(Clone, Debug)]
struct ListenSample {
    book_id: String,
    book_title: String,
    mono_clock: f64,
    position: f64,
    rate: f32,
    wall_ms: Option<i64>,
}

/// Summary of what a single accounting update changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AccountOutcome {
    /// Visible summary (`total_minutes`, `streak_days`, or `sessions`) changed.
    pub summary_changed: bool,
    /// A new listening session began.
    pub session_started: bool,
    /// Preferences should be persisted soon (new session, pause after listening, or >= 60s).
    pub should_save: bool,
}

impl ListenTracker {
    /// Clears runtime sampling state (for example when leaving demo mode).
    pub fn reset(&mut self) {
        self.sample = None;
        self.carry_secs = 0.0;
        self.unsaved_secs = 0.0;
    }

    /// Drops the active sample without resetting sub-millisecond carry.
    pub fn clear_sample(&mut self) {
        self.sample = None;
    }

    /// Updates listening accounting from the current player state at monotonic `mono_now`.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        stats: &mut ListeningStats,
        clock: &StatsClock,
        mono_now: f64,
        active_book: Option<(&str, &str)>,
        is_playing: bool,
        audio_started: bool,
        position: f64,
        rate: f32,
    ) -> AccountOutcome {
        let before_summary = (stats.total_minutes, stats.streak_days, stats.sessions);
        let wall_now = clock.wall_ms(mono_now);
        let mut session_started = false;
        let mut stopped_with_unsaved = false;
        let prev_book_id = self.sample.as_ref().map(|s| s.book_id.clone());

        if let Some(prev) = self.sample.take() {
            let same_book = active_book.is_some_and(|(id, _)| id == prev.book_id);
            if same_book {
                let elapsed = mono_now - prev.mono_clock;
                let advance = position - prev.position;
                let secs = crate::player::listened_secs(elapsed, advance, prev.rate);
                let ms = self.extract_millis(secs);
                if ms > 0 {
                    let (_, title) = active_book.unwrap_or((&prev.book_id, &prev.book_title));
                    stats.record_listening(ms, wall_now, &prev.book_id, title, clock);
                    self.unsaved_secs += ms as f64 / 1000.0;
                }
            }
            if (!is_playing || !same_book) && self.unsaved_secs > 0.0 {
                stopped_with_unsaved = true;
            }
        }

        if is_playing
            && audio_started
            && let Some((book_id, book_title)) = active_book
        {
            let continuous = prev_book_id.as_deref() == Some(book_id);
            session_started =
                stats.ensure_session(book_id, book_title, wall_now, clock, continuous);
            self.sample = Some(ListenSample {
                book_id: book_id.to_owned(),
                book_title: book_title.to_owned(),
                mono_clock: mono_now,
                position,
                rate,
                wall_ms: wall_now,
            });
        }

        if let Some(wall) = wall_now {
            stats.refresh_streaks(clock.date_at(wall));
        }

        let after_summary = (stats.total_minutes, stats.streak_days, stats.sessions);
        let summary_changed = before_summary != after_summary;
        let should_save = session_started
            || stopped_with_unsaved
            || self.unsaved_secs >= 60.0
            || before_summary.0 != after_summary.0;
        if should_save {
            self.unsaved_secs = 0.0;
        }
        AccountOutcome {
            summary_changed,
            session_started,
            should_save,
        }
    }

    /// Best-effort accounting before app background or close when no `Tx` clock is available.
    pub fn flush_without_mono(
        &mut self,
        stats: &mut ListeningStats,
        clock: &StatsClock,
        book_id: &str,
        book_title: &str,
        position: f64,
    ) {
        let Some(wall_now) = clock.wall_ms_without_mono() else {
            return;
        };
        let Some(prev) = self.sample.as_mut() else {
            return;
        };
        if prev.book_id != book_id {
            return;
        }
        let Some(prev_wall) = prev.wall_ms else {
            return;
        };
        let wall_elapsed = (wall_now - prev_wall) as f64 / 1000.0;
        if wall_elapsed <= 0.0 {
            return;
        }
        let secs = crate::player::listened_secs(wall_elapsed, position - prev.position, prev.rate);
        if secs <= 0.0 {
            return;
        }
        prev.position = position;
        prev.wall_ms = Some(wall_now);
        prev.mono_clock += secs;

        let ms = self.extract_millis(secs);
        if ms > 0 {
            stats.record_listening(ms, Some(wall_now), book_id, book_title, clock);
            stats.refresh_streaks(clock.date_at(wall_now));
            self.unsaved_secs = 0.0;
        }
    }

    fn extract_millis(&mut self, secs: f64) -> u64 {
        if !secs.is_finite() || secs <= 0.0 {
            return 0;
        }
        if !self.carry_secs.is_finite() || self.carry_secs < 0.0 {
            self.carry_secs = 0.0;
        }
        self.carry_secs += secs;
        let ms = (self.carry_secs * 1000.0 + 1e-6).floor() as u64;
        self.carry_secs = (self.carry_secs - ms as f64 / 1000.0).max(0.0);
        ms
    }
}

#[cfg(test)]
#[path = "stats_tests.rs"]
mod tests;
