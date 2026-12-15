//! Turns a repository's recent GitHub Actions runs into the state the desktop
//! deployment ring renders. Ported from `packages/core/src/github/deployment.ts`.
//! Kept free of any GitHub or UI types so the fill math can be tested alone.

use serde::{Deserialize, Serialize};

/// The minimal shape of a workflow run this module reasons about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentRun {
    /// Groups runs "of that type" for duration averaging.
    pub workflow_id: i64,
    /// "queued", "in_progress" or "completed" (other values are treated as done).
    pub status: String,
    /// "success", "failure" and so on; `None` while still running.
    pub conclusion: Option<String>,
    /// When the run actually began; falls back to `created_at` when absent.
    pub run_started_at: Option<String>,
    /// Last update: for a completed run, its finish time.
    pub updated_at: String,
    pub created_at: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeploymentState {
    /// No runs to show.
    Idle,
    /// Scheduled, not started.
    Queued,
    /// In progress.
    Running,
    /// Finished successfully.
    Success,
    /// Finished unsuccessfully (failed, cancelled, timed out and so on).
    Failure,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeploymentRing {
    /// 0 to 100. NaN when the running run's start time can't be read, as in
    /// the TypeScript.
    pub value: f64,
    pub state: DeploymentState,
    /// True once the latest run has finished (show a check).
    pub done: bool,
    /// Whether the finished run succeeded (drives the check's color).
    pub success: bool,
}

/// How long the ring assumes a run takes when there's no history to learn from.
pub const DEFAULT_DURATION_MS: f64 = 120_000.0;

/// Runs never quite reach a full ring until they actually finish.
const RUNNING_CAP: f64 = 97.0;

/// How many past runs "of that type" feed the duration average.
const SAMPLE_SIZE: usize = 3;

/// Average duration of the last [`SAMPLE_SIZE`] completed runs of
/// `workflow_id`, falling back to [`DEFAULT_DURATION_MS`] when there isn't
/// enough history (or the timestamps don't yield a positive duration).
pub fn estimate_duration_ms(runs: &[DeploymentRun], workflow_id: i64) -> f64 {
    let mut durations: Vec<f64> = Vec::with_capacity(SAMPLE_SIZE);
    for run in runs {
        if run.workflow_id != workflow_id || run.status != "completed" {
            continue;
        }
        let start = ms(run.run_started_at.as_deref().unwrap_or(&run.created_at));
        let end = ms(&run.updated_at);
        let duration = end - start;
        if duration.is_finite() && duration > 0.0 {
            durations.push(duration);
        }
        if durations.len() == SAMPLE_SIZE {
            break;
        }
    }
    if durations.is_empty() {
        return DEFAULT_DURATION_MS;
    }
    // Summed from 0 in order, as JavaScript's `reduce` does, so the float
    // result is identical.
    durations.iter().fold(0.0, |total, value| total + value) / durations.len() as f64
}

/// Ring state for the most recent run on the branch. `runs` must be newest
/// first (as GitHub returns them); `now` is the current epoch time in
/// milliseconds, passed in so the caller can tick the fill forward without
/// this module reading the clock.
pub fn compute_deployment_ring(runs: &[DeploymentRun], now: f64) -> DeploymentRing {
    let Some(latest) = runs.first() else {
        return DeploymentRing {
            value: 0.0,
            state: DeploymentState::Idle,
            done: false,
            success: false,
        };
    };

    if latest.status == "completed" {
        let success = latest.conclusion.as_deref() == Some("success");
        return DeploymentRing {
            value: 100.0,
            state: if success {
                DeploymentState::Success
            } else {
                DeploymentState::Failure
            },
            done: true,
            success,
        };
    }

    if latest.status == "queued" {
        return DeploymentRing {
            value: 0.0,
            state: DeploymentState::Queued,
            done: false,
            success: false,
        };
    }

    let estimate = estimate_duration_ms(runs, latest.workflow_id);
    let started = ms(latest
        .run_started_at
        .as_deref()
        .unwrap_or(&latest.created_at));
    let elapsed = js_max(0.0, now - started);
    let value = js_min(RUNNING_CAP, elapsed / estimate * 100.0);
    DeploymentRing {
        value,
        state: DeploymentState::Running,
        done: false,
        success: false,
    }
}

/// `Math.max` for two numbers: NaN wins, where `f64::max` would drop it.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// `Math.min` for two numbers: NaN wins, where `f64::min` would drop it.
fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// `new Date(iso).getTime()` for the ISO 8601 forms V8 accepts: `YYYY`,
/// `YYYY-MM` or `YYYY-MM-DD` (or a signed six-digit year), optionally
/// followed by `T` (or `t` or a space) and `HH:mm`, `HH:mm:ss` or
/// `HH:mm:ss.fff` with any number of fraction digits, then optionally `Z` or
/// an offset `±HH:mm` / `±HHmm`. Anything else is NaN.
///
/// One difference: V8 reads a date-time without an offset as local time,
/// which would make results depend on the machine. This reads it as UTC.
/// GitHub always sends `Z`, so it never comes up.
fn ms(iso: &str) -> f64 {
    parse_iso_ms(iso).unwrap_or(f64::NAN)
}

/// The largest time a JavaScript `Date` can hold, either side of 1970.
const MAX_TIME_MS: i64 = 8_640_000_000_000_000;

fn parse_iso_ms(iso: &str) -> Option<f64> {
    let mut cursor = Cursor {
        bytes: iso.as_bytes(),
        at: 0,
    };
    let year = match cursor.peek() {
        Some(sign @ (b'+' | b'-')) => {
            cursor.at += 1;
            let digits = cursor.digits(6)?;
            // `-000000` is not a year, as the spec says.
            if sign == b'-' && digits == 0 {
                return None;
            }
            if sign == b'-' {
                -digits
            } else {
                digits
            }
        }
        _ => cursor.digits(4)?,
    };
    let mut month = 1;
    let mut day = 1;
    if cursor.eat(b'-') {
        month = cursor.digits(2)?;
        if cursor.eat(b'-') {
            day = cursor.digits(2)?;
        }
    }
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    let (mut hour, mut minute, mut second, mut millisecond) = (0, 0, 0, 0);
    if matches!(cursor.peek(), Some(b'T' | b't' | b' ')) {
        cursor.at += 1;
        hour = cursor.digits(2)?;
        if !cursor.eat(b':') {
            return None;
        }
        minute = cursor.digits(2)?;
        if cursor.eat(b':') {
            second = cursor.digits(2)?;
            if cursor.eat(b'.') {
                millisecond = cursor.fraction_ms()?;
            }
        }
    }
    let midnight_next_day = hour == 24 && minute == 0 && second == 0 && millisecond == 0;
    if (hour > 23 && !midnight_next_day) || minute > 59 || second > 59 {
        return None;
    }

    let mut offset_minutes = 0;
    match cursor.peek() {
        Some(b'Z' | b'z') => cursor.at += 1,
        Some(sign @ (b'+' | b'-')) => {
            cursor.at += 1;
            let offset_hour = cursor.digits(2)?;
            cursor.eat(b':');
            let offset_minute = cursor.digits(2)?;
            if offset_hour > 23 || offset_minute > 59 {
                return None;
            }
            offset_minutes = offset_hour * 60 + offset_minute;
            if sign == b'-' {
                offset_minutes = -offset_minutes;
            }
        }
        _ => {}
    }
    if cursor.at != cursor.bytes.len() {
        return None;
    }

    // A day past the end of the month (February 30) rolls into the next
    // month, as V8 does.
    let days = days_from_civil(year, month) + (day - 1);
    let time =
        days * 86_400_000 + hour * 3_600_000 + minute * 60_000 + second * 1_000 + millisecond
            - offset_minutes * 60_000;
    if time.abs() > MAX_TIME_MS {
        return None;
    }
    Some(time as f64)
}

/// Days from 1970-01-01 to the first of `month` in `year` (proleptic
/// Gregorian), after Howard Hinnant's `days_from_civil`.
fn days_from_civil(year: i64, month: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        if found {
            self.at += 1;
        }
        found
    }

    /// Exactly `count` ASCII digits.
    fn digits(&mut self, count: usize) -> Option<i64> {
        let digits = self.bytes.get(self.at..self.at + count)?;
        let mut value = 0;
        for &digit in digits {
            if !digit.is_ascii_digit() {
                return None;
            }
            value = value * 10 + i64::from(digit - b'0');
        }
        self.at += count;
        Some(value)
    }

    /// One or more fraction digits, as whole milliseconds (V8 drops the rest).
    fn fraction_ms(&mut self) -> Option<i64> {
        let start = self.at;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.at += 1;
        }
        if self.at == start {
            return None;
        }
        let mut value = 0;
        for position in 0..3 {
            let digit = match self.bytes.get(start + position) {
                Some(digit) if start + position < self.at => i64::from(digit - b'0'),
                _ => 0,
            };
            value = value * 10 + digit;
        }
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW_ISO: &str = "2026-07-20T12:00:00Z";

    fn now() -> f64 {
        ms(NOW_ISO)
    }

    /// An ISO timestamp `ms_ago` before now, as `Date#toISOString` writes it.
    fn iso(ms_ago: f64) -> String {
        let time = (now() - ms_ago) as i64;
        let days = time.div_euclid(86_400_000);
        let in_day = time.rem_euclid(86_400_000);
        let (year, month, day) = civil_from_days(days);
        format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
            in_day / 3_600_000,
            in_day / 60_000 % 60,
            in_day / 1_000 % 60,
            in_day % 1_000
        )
    }

    fn civil_from_days(days: i64) -> (i64, i64, i64) {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let day_of_era = z - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let month_index = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * month_index + 2) / 5 + 1;
        let month = if month_index < 10 {
            month_index + 3
        } else {
            month_index - 9
        };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        (year, month, day)
    }

    fn completed(workflow_id: i64, started_ago: f64, duration_ms: f64) -> DeploymentRun {
        DeploymentRun {
            workflow_id,
            status: "completed".into(),
            conclusion: Some("success".into()),
            run_started_at: Some(iso(started_ago)),
            updated_at: iso(started_ago - duration_ms),
            created_at: iso(started_ago),
        }
    }

    fn in_progress(started_ago: f64, created_ago: f64) -> DeploymentRun {
        DeploymentRun {
            workflow_id: 42,
            status: "in_progress".into(),
            conclusion: None,
            run_started_at: Some(iso(started_ago)),
            updated_at: iso(0.0),
            created_at: iso(created_ago),
        }
    }

    #[test]
    fn averages_the_last_three_completed_runs_of_that_workflow_type() {
        let runs = [
            completed(42, 100_000.0, 60_000.0),
            completed(42, 200_000.0, 90_000.0),
            completed(42, 300_000.0, 120_000.0),
            // The fourth must not count.
            completed(42, 400_000.0, 999_000.0),
            // Another workflow must not count.
            completed(7, 150_000.0, 5_000.0),
        ];
        assert_eq!(estimate_duration_ms(&runs, 42), 90_000.0);
    }

    #[test]
    fn falls_back_to_the_default_duration_without_matching_history() {
        let runs = [completed(7, 100_000.0, 60_000.0)];
        assert_eq!(estimate_duration_ms(&runs, 42), DEFAULT_DURATION_MS);
    }

    #[test]
    fn an_in_progress_run_fills_proportionally_to_elapsed_time() {
        let runs = [
            // 45s in.
            in_progress(45_000.0, 47_000.0),
            completed(42, 200_000.0, 90_000.0),
            completed(42, 300_000.0, 90_000.0),
        ];
        let ring = compute_deployment_ring(&runs, now());
        assert_eq!(ring.state, DeploymentState::Running);
        assert!(!ring.done);
        // 45s of a 90s estimate is about 50%.
        assert_eq!(ring.value.round(), 50.0, "got {}", ring.value);
    }

    #[test]
    fn an_overrunning_run_never_shows_as_complete() {
        let runs = [in_progress(10_000_000.0, 10_000_000.0)];
        let ring = compute_deployment_ring(&runs, now());
        assert!(ring.value < 100.0 && !ring.done);
        assert_eq!(ring.value, RUNNING_CAP);
    }

    #[test]
    fn completed_runs_show_a_full_ring_with_the_right_success_flag() {
        let success = compute_deployment_ring(&[completed(42, 60_000.0, 60_000.0)], now());
        assert!(success.done && success.success);
        assert_eq!(success.value, 100.0);
        assert_eq!(success.state, DeploymentState::Success);

        let failed_run = DeploymentRun {
            conclusion: Some("failure".into()),
            ..completed(42, 60_000.0, 60_000.0)
        };
        let failed = compute_deployment_ring(&[failed_run], now());
        assert!(failed.done && !failed.success);
        assert_eq!(failed.state, DeploymentState::Failure);
    }

    #[test]
    fn no_runs_read_as_an_idle_empty_ring() {
        let ring = compute_deployment_ring(&[], now());
        assert_eq!(ring.state, DeploymentState::Idle);
        assert_eq!(ring.value, 0.0);
        assert!(!ring.done);
    }

    #[test]
    fn a_queued_run_reads_as_queued_and_empty() {
        let run = DeploymentRun {
            status: "queued".into(),
            ..in_progress(0.0, 0.0)
        };
        let ring = compute_deployment_ring(&[run], now());
        assert_eq!(ring.state, DeploymentState::Queued);
        assert_eq!(ring.value, 0.0);
    }

    #[test]
    fn an_unreadable_start_time_gives_nan_like_javascript() {
        let mut run = in_progress(0.0, 0.0);
        run.run_started_at = Some("not a date".into());
        let ring = compute_deployment_ring(&[run.clone()], now());
        assert!(ring.value.is_nan());

        // Unreadable history is skipped, not averaged.
        run.status = "completed".into();
        assert_eq!(estimate_duration_ms(&[run], 42), DEFAULT_DURATION_MS);
    }

    #[test]
    fn a_missing_start_time_falls_back_to_creation() {
        let mut run = in_progress(0.0, 60_000.0);
        run.run_started_at = None;
        let ring = compute_deployment_ring(&[run], now());
        // 60s of the 120s default.
        assert_eq!(ring.value, 50.0);
    }

    #[test]
    fn serializes_with_the_typescript_field_names() {
        let json = serde_json::to_value(completed(42, 0.0, 0.0)).unwrap_or_default();
        assert!(json.get("workflowId").is_some() && json.get("runStartedAt").is_some());
        let state = serde_json::to_value(DeploymentState::Running).unwrap_or_default();
        assert_eq!(state, "running");
    }

    #[test]
    fn parses_iso_dates_like_v8() {
        // Expected values recorded from `new Date(text).getTime()` in Node 24.
        let cases: [(&str, Option<f64>); 33] = [
            ("2026-07-20T12:00:00Z", Some(1784548800000.0)),
            ("2026-07-20T12:00:00.123Z", Some(1784548800123.0)),
            ("2026-07-20T12:00:00.1Z", Some(1784548800100.0)),
            ("2026-07-20T12:00:00.123456789Z", Some(1784548800123.0)),
            ("2026-07-20T12:00:00+02:00", Some(1784541600000.0)),
            ("2026-07-20T12:00:00-0530", Some(1784568600000.0)),
            ("2026-07-20T12:00:00.123+01:00", Some(1784545200123.0)),
            ("2026-07-20T12:00:00+23:59", Some(1784462460000.0)),
            ("2026-07-20T12:00Z", Some(1784548800000.0)),
            ("2026-07-20t12:00:00z", Some(1784548800000.0)),
            ("2026-07-20 12:00:00Z", Some(1784548800000.0)),
            ("2026-07-20", Some(1784505600000.0)),
            ("2026-07-20Z", Some(1784505600000.0)),
            ("2026-07", Some(1782864000000.0)),
            ("2026", Some(1767225600000.0)),
            ("2026-02-30T00:00:00Z", Some(1772409600000.0)),
            ("2026-07-20T24:00:00Z", Some(1784592000000.0)),
            ("+002026-07-20T12:00:00Z", Some(1784548800000.0)),
            ("-000001-01-01T00:00:00Z", Some(-62198755200000.0)),
            ("0000-01-01T00:00:00Z", Some(-62167219200000.0)),
            ("+275760-09-13T00:00:00Z", Some(8640000000000000.0)),
            ("+275760-09-13T00:00:00.001Z", None),
            ("-000000-01-01T00:00:00Z", None),
            ("2026-13-01T00:00:00Z", None),
            ("2026-02-32T00:00:00Z", None),
            ("2026-07-20T24:00:01Z", None),
            ("2026-07-20T12:60:00Z", None),
            ("2026-07-20T12:00:00+24:00", None),
            ("2026-07-20T12:00:00.Z", None),
            ("2026-07-20T12:00:00Z ", None),
            ("2026-7-20T12:00:00Z", None),
            ("", None),
            ("garbage", None),
        ];
        for (text, expected) in cases {
            assert_eq!(parse_iso_ms(text), expected, "{text}");
        }
    }

    #[test]
    fn test_timestamps_round_trip() {
        assert_eq!(iso(0.0), "2026-07-20T12:00:00.000Z");
        assert_eq!(ms(&iso(45_000.0)), now() - 45_000.0);
    }
}
