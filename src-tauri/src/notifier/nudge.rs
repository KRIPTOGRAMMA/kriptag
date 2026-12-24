use std::sync::{Arc, Mutex};
use std::time::Instant;
use sqlx::{SqlitePool, Row};
use tokio::time::{sleep, Duration};
use crate::commands::settings::{WorkMode, get_u64_setting};
use crate::notifier::scheduler::send_notification;

const CHECK_EVERY_SECS: u64 = 300; // once every 5 minutes
const LOOKBACK_HOURS: i64 = 4;     // how much history we scan for the "continuous tail"

/// A hole in the log this long is a break as well: the laptop slept, or the app was off.
const BREAK_SECS: i64 = 300;

// Pure logic: the continuous "active tail" in seconds. We walk from the end (the
// most recent rows) summing Active entries until another state or a hole breaks the run.
// rows are (state, duration, end as unix seconds), sorted by time ascending. `now` is in
// unix seconds too: a hole between the last row and now is a break like any other.
// `unwritten` is how old the last row may be just because the next one is not due yet.
pub fn trailing_active_secs(rows: &[(String, i64, i64)], now: i64, unwritten: i64) -> i64 {
    let mut total = 0;
    let mut next_start = Some(now - unwritten);
    for (state, dur, end) in rows.iter().rev() {
        if state != "Active" || next_start.is_some_and(|s: i64| s - end > BREAK_SECS) {
            break;
        }
        total += *dur;
        next_start = Some(end - dur);
    }
    total
}

// Gentle break reminders: if the user has been continuously active for longer
// than the threshold, suggest stretching. Only active in Light mode (Focus mutes
// everything and Study already has pomodoro). The `nudge_after_mins` threshold
// comes from the settings; 0 means off.
pub fn start_nudger(app: tauri::AppHandle, pool: SqlitePool, work_mode: Arc<Mutex<WorkMode>>) {
    tokio::spawn(async move {
        let mut last_nudge: Option<Instant> = None;
        loop {
            sleep(Duration::from_secs(CHECK_EVERY_SECS)).await;

            let mode = work_mode.lock().unwrap().clone();
            if mode != WorkMode::Light || crate::notifier::mute::muted_now(&pool, &mode).await {
                continue;
            }

            let after_mins = get_u64_setting(&pool, "nudge_after_mins", 90).await.min(1440);
            if after_mins == 0 {
                continue;
            }

            // Cooldown: at most once per half the threshold (but no more often
            // than every 20 minutes), otherwise we would nag every 5 minutes for
            // as long as the person keeps working.
            let cooldown = Duration::from_secs((after_mins * 60 / 2).max(20 * 60));
            if last_nudge.map(|t| t.elapsed() < cooldown).unwrap_or(false) {
                continue;
            }

            let cutoff = (chrono::Utc::now() - chrono::Duration::hours(LOOKBACK_HOURS)).to_rfc3339();
            let rows: Vec<(String, i64, i64)> = match sqlx::query(
                "SELECT state, duration_secs, COALESCE(CAST(strftime('%s', timestamp) AS INTEGER), 0) AS ended FROM activity_log
                 WHERE timestamp >= ? ORDER BY timestamp ASC"
            )
            .bind(&cutoff)
            .fetch_all(&pool)
            .await
            {
                Ok(rows) => rows.into_iter()
                    .map(|r| (r.get::<String, _>("state"), r.get::<i64, _>("duration_secs"), r.get::<i64, _>("ended")))
                    .collect(),
                Err(_) => continue,
            };

            let unwritten = get_u64_setting(&pool, "log_interval_secs", 60).await.min(600) as i64;
            let active_secs = trailing_active_secs(&rows, chrono::Utc::now().timestamp(), unwritten);
            if active_secs >= (after_mins * 60) as i64 {
                let lang = crate::i18n::current_lang(&pool).await;
                send_notification(
                    &app,
                    &pool,
                    "nudge",
                    &crate::i18n::tr("Пора сделать перерыв", lang),
                    &crate::i18n::tr_args("Ты работаешь без перерыва уже {n} мин. Встань, разомнись :)", lang,
                        &[("n", (active_secs / 60).to_string())]),
                ).await;
                last_nudge = Some(Instant::now());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // Rows one right after another.
    fn log(rows: &[(&str, i64)]) -> Vec<(String, i64, i64)> {
        let mut end = 0;
        rows.iter().map(|(s, d)| { end += d; (s.to_string(), *d, end) }).collect()
    }

    fn tail(rows: &[(String, i64, i64)]) -> i64 {
        trailing_active_secs(rows, rows.last().unwrap().2, 60)
    }

    #[test]
    fn just_back_from_a_break_is_not_nagged() {
        let rows = log(&[("Active", 6000)]);
        assert_eq!(trailing_active_secs(&rows, 6000 + 300, 60), 6000);
        assert_eq!(trailing_active_secs(&rows, 6000 + 3600, 60), 0);
        assert_eq!(trailing_active_secs(&rows, 6000 + 3600, 600), 0);
    }

    #[test]
    fn a_night_asleep_is_a_break() {
        let mut rows = log(&[("Active", 3600), ("Active", 60)]);
        assert_eq!(tail(&rows), 3660);
        rows[1].2 += 8 * 3600;
        assert_eq!(tail(&rows), 60);
    }

    #[test]
    fn empty_is_zero() {
        assert_eq!(trailing_active_secs(&[], 0, 60), 0);
    }

    #[test]
    fn sums_only_trailing_active() {
        let rows = log(&[("Active", 60), ("Idle", 60), ("Active", 60), ("Active", 60)]);
        // the tail: two Active entries of 60 each -> 120; the preceding Idle breaks it
        assert_eq!(tail(&rows), 120);
    }

    #[test]
    fn idle_at_end_breaks_immediately() {
        let rows = log(&[("Active", 60), ("Active", 60), ("Idle", 60)]);
        assert_eq!(tail(&rows), 0);
    }

    #[test]
    fn all_active_sums_all() {
        let rows = log(&[("Active", 90), ("Active", 90), ("Active", 90)]);
        assert_eq!(tail(&rows), 270);
    }
}
