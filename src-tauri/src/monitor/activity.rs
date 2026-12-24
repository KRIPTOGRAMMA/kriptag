use chrono::Utc;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::time::{interval, Duration};
use sqlx::SqlitePool;
use super::clock;
use super::recorder::{Focus, Recorder, Span};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub enum ActivityState {
    Active,
    Idle,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionStats {
    pub active_secs: u64,
    pub idle_secs: u64,
    pub session_start: String,
}

#[derive(Debug, Clone)]
pub struct ActivityTracker {
    pub state: Arc<Mutex<ActivityState>>,
    // Milliseconds of clock::now_ms.
    last_input: Arc<Mutex<i64>>,
    // The system idle source died, so last_input only reflects our own window again.
    source_lost: Arc<AtomicBool>,
    pub session_start: chrono::DateTime<Utc>,
    pub active_secs: Arc<Mutex<u64>>,
    pub idle_secs: Arc<Mutex<u64>>,
}

impl ActivityTracker {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(ActivityState::Active)),
            last_input: Arc::new(Mutex::new(clock::now_ms())),
            source_lost: Arc::new(AtomicBool::new(false)),
            session_start: Utc::now(),
            active_secs: Arc::new(Mutex::new(0)),
            idle_secs: Arc::new(Mutex::new(0)),
        }
    }

    // Called from the frontend on mousemove/keydown
    pub fn record_input(&self) {
        let mut last = self.last_input.lock().unwrap();
        *last = clock::now_ms();
        let mut state = self.state.lock().unwrap();
        *state = ActivityState::Active;
    }

    pub fn mark_source_lost(&self) {
        self.source_lost.store(true, Ordering::Relaxed);
    }

    pub fn source_lost(&self) -> bool {
        self.source_lost.load(Ordering::Relaxed)
    }

    pub fn get_stats(&self) -> SessionStats {
        SessionStats {
            active_secs: *self.active_secs.lock().unwrap(),
            idle_secs: *self.idle_secs.lock().unwrap(),
            session_start: self.session_start.to_rfc3339(),
        }
    }

    pub fn get_state(&self) -> ActivityState {
        self.state.lock().unwrap().clone()
    }
}

/// How often presence is looked at. Independent of the recording interval, which may be
/// ten minutes: an absence has to be noticed even when it fits between two records.
const SAMPLE_SECS: u64 = 15;

// How many unwritten rows are kept while the DB refuses them; about a day of work.
const MAX_UNSAVED: usize = 2000;

struct Row {
    // The END of the period this row describes: it covers
    // [timestamp - duration_secs, timestamp). Anything reconstructing an interval from a
    // row must subtract, not add.
    timestamp: String,
    state: &'static str,
    secs: i64,
    focus: Focus,
}

// Writes the rows in order and removes the written ones. The rest stays for the next
// time: the disk may have been full, or the DB locked.
async fn save_rows(pool: &SqlitePool, rows: &mut Vec<Row>) -> Result<(), sqlx::Error> {
    let mut written = 0;
    let mut result = Ok(());
    for row in rows.iter() {
        result = sqlx::query(
            "INSERT INTO activity_log (timestamp, state, app_focused, input_events, duration_secs, app, domain)
             VALUES (?, ?, 1, 0, ?, ?, ?)",
        )
        .bind(&row.timestamp)
        .bind(row.state)
        .bind(row.secs)
        .bind(&row.focus.app)
        .bind(&row.focus.domain)
        .execute(pool)
        .await
        .map(|_| ());
        if result.is_err() {
            break;
        }
        written += 1;
    }
    rows.drain(..written);
    result
}

// The focused window. The compositor is asked over a socket and may not answer, so this
// happens off the runtime's threads and is not repeated while the last question hangs.
async fn focused_window(
    provider: &Arc<dyn super::window::WindowProvider>,
    busy: &Arc<AtomicBool>,
) -> Option<super::window::WindowInfo> {
    if busy.swap(true, Ordering::AcqRel) {
        return None;
    }
    let (provider, busy) = (provider.clone(), busy.clone());
    let lookup = tokio::task::spawn_blocking(move || {
        let window = provider.current_window();
        busy.store(false, Ordering::Release);
        window
    });
    tokio::time::timeout(Duration::from_secs(2), lookup).await.ok()?.ok()?
}

pub fn start_activity_loop(
    app: tauri::AppHandle,
    tracker: Arc<ActivityTracker>,
    pool: SqlitePool,
    idle_threshold_secs: u64,
    log_interval_secs: u64,
    work_mode: Arc<Mutex<crate::commands::settings::WorkMode>>,
    window_provider: Option<Arc<dyn super::window::WindowProvider>>,
    // The same flag that ExtendedTracking carries: true only when a system idle
    // source keeps last_input fresh while the user works elsewhere.
    system_idle_known: bool,
) {
    // Settings are clamped when saved, but the table can be edited by hand, and a zero
    // period makes tokio panic.
    let log_interval_secs = log_interval_secs.clamp(10, 600);
    let idle_threshold_secs = idle_threshold_secs.max(60);
    tokio::spawn(async move {
        let mut tick = interval(Duration::from_secs(SAMPLE_SECS.min(log_interval_secs)));
        // Missed ticks are not replayed: they are not time spent at the computer.
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut recorder = Recorder::new(clock::now_ms(), idle_threshold_secs, log_interval_secs);
        let mut unsaved: Vec<Row> = Vec::new();
        let mut failing = false;
        let window_busy = Arc::new(AtomicBool::new(false));
        loop {
            tick.tick().await;

            let last_input = *tracker.last_input.lock().unwrap();
            let present = clock::now_ms() - last_input < idle_threshold_secs as i64 * 1000;
            let window = match &window_provider {
                Some(p) if present => focused_window(p, &window_busy).await,
                _ => None,
            };
            // The domain is extracted only when the setting is explicitly on and
            // only for browsers. The title lives inside this function and goes no
            // further: either a domain or NULL reaches the DB. The setting is read
            // every time rather than cached at startup so that turning it off takes
            // effect immediately, without restarting the app — for a privacy
            // checkbox that matters more than a few saved queries per minute.
            let domain = match &window {
                Some(w) if crate::monitor::domain::is_browser(&w.app)
                    && crate::commands::settings::get_bool_setting(&pool, "track_domains", false).await =>
                {
                    crate::monitor::domain::domain_from_title(&w.title)
                }
                _ => None,
            };

            let known = system_idle_known && !tracker.source_lost();
            // Both clocks are read together: the rows are measured by one and dated by
            // the other.
            let (now, wall) = (clock::now_ms(), Utc::now());
            let sample = recorder.sample(now, last_input, known, Focus { app: window.map(|w| w.app), domain });
            *tracker.state.lock().unwrap() = sample.state;

            // A return: notify about it (except in Focus mode or while paused)
            if let Some(away_mins) = sample.away_mins {
                // Copy the mode into a local variable: a lock must not be held across .await
                let mode = work_mode.lock().unwrap().clone();
                if !crate::notifier::mute::muted_now(&pool, &mode).await {
                    notify_return(&app, &pool, away_mins).await;
                }
            }

            unsaved.extend(sample.spans.into_iter().filter(|s| s.secs() > 0).map(|s: Span| {
                match s.state {
                    "Active" => *tracker.active_secs.lock().unwrap() += s.secs() as u64,
                    "Idle" => *tracker.idle_secs.lock().unwrap() += s.secs() as u64,
                    _ => {}
                }
                Row {
                    timestamp: (wall - chrono::Duration::milliseconds(now - s.end)).to_rfc3339(),
                    state: s.state,
                    secs: s.secs(),
                    focus: s.focus,
                }
            }));
            match save_rows(&pool, &mut unsaved).await {
                Ok(()) => failing = false,
                Err(e) => {
                    // Once per outage, not every 15 seconds.
                    if !failing {
                        eprintln!("[monitor] активность не записывается, повторю: {e}");
                    }
                    failing = true;
                    let extra = unsaved.len().saturating_sub(MAX_UNSAVED);
                    unsaved.drain(..extra);
                }
            }
        }
    });
}

// How long after one "welcome back" the next one stays silent.
pub const RETURN_COOLDOWN_MINS: i64 = 90;

// How much of a task title a notification body carries.
pub const TASK_TITLE_MAX: usize = 40;

// Cuts by characters, not bytes: a title is free text and cutting mid-codepoint
// would panic on the first Cyrillic one.
pub fn ellipsize(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

// Whether the same reminder is still fresh. Pure logic, split out from the query
// so the boundary can be tested without a DB.
pub fn is_within_cooldown(
    last_sent: Option<chrono::DateTime<Utc>>,
    now: chrono::DateTime<Utc>,
    cooldown_mins: i64,
) -> bool {
    match last_sent {
        // A clock that jumped backwards would otherwise mute the reminder for as
        // long as the jump lasted, so only a forward distance counts.
        Some(t) => (now - t).num_minutes() < cooldown_mins && now >= t,
        None => false,
    }
}

// The last activity_return entry is read from notification_log — the sending
// history is already there, so this needs neither a new table nor a setting.
//
// Entries from the future (written before the clock was corrected) are passed over, or
// they would hide the real last one.
async fn returned_recently(pool: &SqlitePool, now: chrono::DateTime<Utc>) -> bool {
    let last: Option<String> = sqlx::query_scalar(
        "SELECT created_at FROM notification_log
         WHERE kind = 'activity_return' AND created_at <= ?
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(now.to_rfc3339())
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();

    let parsed = last
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
        .map(|t| t.with_timezone(&Utc));

    is_within_cooldown(parsed, now, RETURN_COOLDOWN_MINS)
}

// The notification shown on returning from idleness: the top task is the one
// with the nearest deadline, then the highest priority. Nothing is sent if the
// user was away only briefly.
async fn notify_return(app: &tauri::AppHandle, pool: &SqlitePool, away_mins: i64) {
    let min_mins = crate::commands::settings::get_u64_setting(pool, "idle_notify_min_mins", 10).await;
    if away_mins < min_mins as i64 {
        return;
    }
    // Every trip away from the desk crosses the threshold, so without a cooldown
    // a normal working day produces one of these every quarter of an hour, each
    // repeating the same task title. The reminder is only useful the first time.
    if returned_recently(pool, Utc::now()).await {
        return;
    }

    let context_on = crate::commands::settings::get_setting(pool, "context_notifications")
        .await
        .as_deref()
        != Some("false");

    // A contextual trigger: the user was away for a long time and there is a task
    // in progress — any InProgress one, not necessarily the top by deadline.
    let in_progress = if context_on && away_mins >= CONTEXT_RETURN_MINS {
        nearest_task(pool, Some("InProgress")).await
    } else {
        None
    };

    let lang = crate::i18n::current_lang(pool).await;
    let mins = away_mins.to_string();
    // Task titles are free text and routinely run to a sentence or more. Pasted
    // whole into a notification body they push the actual message off screen and
    // read as a leak of something internal rather than as a reminder.
    let in_progress = in_progress.as_deref().map(|t| ellipsize(t, TASK_TITLE_MAX));
    let body = match in_progress {
        Some(title) => crate::i18n::tr_args(
            "Вы отсутствовали {n} мин. Продолжим задачу «{task}» или сделаем перерыв?",
            lang, &[("n", mins), ("task", title)]),
        None => match nearest_task(pool, None).await {
            Some(title) => crate::i18n::tr_args(
                "Вы отсутствовали {n} мин. Ближайшая задача: {task}",
                lang, &[("n", mins), ("task", ellipsize(&title, TASK_TITLE_MAX))]),
            None => crate::i18n::tr_args(
                "Вы отсутствовали {n} мин. С возвращением!", lang, &[("n", mins)]),
        },
    };

    crate::notifier::scheduler::send_notification(app, pool, "activity_return", "Kriptag", &body).await;
}

// The nearest open task (by deadline, then by priority), in one status or in any. Open
// means not Done and not Archived: the user can add statuses of their own.
pub async fn nearest_task(pool: &SqlitePool, status: Option<&str>) -> Option<String> {
    sqlx::query_scalar(
        "SELECT title FROM tasks
         WHERE (?1 IS NULL OR status = ?1) AND status NOT IN ('Done', 'Archived')
           AND hidden = 0 AND deleted_at IS NULL
         ORDER BY deadline IS NULL, deadline ASC,
                  CASE priority
                      WHEN 'Critical' THEN 0
                      WHEN 'High' THEN 1
                      WHEN 'Medium' THEN 2
                      ELSE 3
                  END
         LIMIT 1",
    )
    .bind(status)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
}

// The threshold for a "long" absence before the contextual InProgress message.
const CONTEXT_RETURN_MINS: i64 = 40;

#[derive(serde::Serialize)]
pub struct ActivityDay {
    pub date: String,
    pub minutes: i64,
}

#[derive(serde::Serialize)]
pub struct TaskCompletion {
    pub date: String,
    pub completed: i64,
}

#[derive(serde::Serialize)]
pub struct CategoryCount {
    pub category: String,
    pub count: i64,
}

#[derive(serde::Serialize)]
pub struct ActiveIdleRatio {
    pub today_active: i64,
    pub today_idle: i64,
    pub week_active: i64,
    pub week_idle: i64,
}

// Idle time inside a planned time block. A block is a plan, while monitoring
// knows how much time was really worked: matching the two gives an honest
// plan-versus-actual instead of a schedule mistaken for a fact.
#[derive(Debug, serde::Serialize, PartialEq)]
pub struct BlockIdle {
    pub task_id: String,
    pub task_title: String,
    pub planned_mins: i64,
    pub idle_mins: i64,
    pub active_mins: i64,
}

// The intersection of two half-open intervals [a_start, a_end) and
// [b_start, b_end), in seconds. Extracted as a pure function because it is the
// only arithmetic in the whole feature and precisely where boundary mistakes are
// easy (a monitoring tick partly falls inside a block, starts before it, or ends
// after it).
pub fn overlap_secs(a_start: i64, a_end: i64, b_start: i64, b_end: i64) -> i64 {
    let start = a_start.max(b_start);
    let end = a_end.min(b_end);
    (end - start).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The boundaries are the one place where this feature can quietly lie: count
    // idleness that never happened, or lose idleness that did.
    #[test]
    fn overlap_handles_all_boundary_cases() {
        // The tick lies entirely inside the block
        assert_eq!(overlap_secs(100, 160, 0, 600), 60);
        // The block lies entirely inside the tick (a long idle tick swallows a short block)
        assert_eq!(overlap_secs(0, 600, 100, 160), 60);
        // Partial overlap on the left and on the right
        assert_eq!(overlap_secs(0, 120, 60, 600), 60);
        assert_eq!(overlap_secs(540, 660, 0, 600), 60);
        // Exactly coinciding boundaries
        assert_eq!(overlap_secs(0, 600, 0, 600), 600);

        // No overlap yields zero, NOT a negative number: otherwise summing over
        // ticks would subtract unrelated time.
        assert_eq!(overlap_secs(0, 60, 600, 660), 0);
        assert_eq!(overlap_secs(600, 660, 0, 60), 0);
        // Touching at a point: the intervals are half-open, so zero, not 1 second
        assert_eq!(overlap_secs(0, 600, 600, 660), 0);
        assert_eq!(overlap_secs(600, 660, 0, 600), 0);
        // An empty interval
        assert_eq!(overlap_secs(300, 300, 0, 600), 0);
    }

    async fn test_pool() -> sqlx::SqlitePool {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./src/db/migrations").run(&pool).await.unwrap();
        pool
    }

    async fn insert_task(pool: &sqlx::SqlitePool, title: &str, status: &str, deadline: Option<&str>) {
        sqlx::query(
            "INSERT INTO tasks (id, title, status, priority, category, deadline, recurrence, tags, hidden, created_at, updated_at)
             VALUES (?, ?, ?, 'Medium', 'Work', ?, 'None', '[]', 0, '2026-01-01T00:00:00+00:00', '2026-01-01T00:00:00+00:00')")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(title).bind(status).bind(deadline)
            .execute(pool).await.unwrap();
    }

    // Regression: the contextual trigger must find a task in progress even when
    // the top task by deadline is Todo (only the top task's status used to be checked).
    #[tokio::test]
    async fn nearest_task_finds_in_progress_behind_todo_with_nearer_deadline() {
        let pool = test_pool().await;
        insert_task(&pool, "срочная todo", "Todo", Some("2026-07-15T00:00:00+00:00")).await;
        insert_task(&pool, "в работе без дедлайна", "InProgress", None).await;

        // the top task overall is a Todo with the nearest deadline
        assert_eq!(
            nearest_task(&pool, None).await.as_deref(),
            Some("срочная todo")
        );
        // but the InProgress task is found by a separate query
        assert_eq!(
            nearest_task(&pool, Some("InProgress")).await.as_deref(),
            Some("в работе без дедлайна")
        );
    }

    #[tokio::test]
    async fn nearest_task_sees_statuses_the_user_created() {
        let pool = test_pool().await;
        insert_task(&pool, "в архиве", "Archived", Some("2026-07-01T00:00:00+00:00")).await;
        insert_task(&pool, "на проверке", "review", Some("2026-07-15T00:00:00+00:00")).await;
        insert_task(&pool, "потом", "Todo", Some("2026-07-20T00:00:00+00:00")).await;
        assert_eq!(nearest_task(&pool, None).await.as_deref(), Some("на проверке"));
    }

    #[tokio::test]
    async fn a_return_dated_in_the_future_does_not_lift_the_cooldown() {
        let pool = test_pool().await;
        let now = Utc::now();
        for mins in [-300, 10] {
            sqlx::query("INSERT INTO notification_log (id, kind, title, body, created_at) VALUES (?, 'activity_return', '', '', ?)")
                .bind(mins.to_string()).bind((now - chrono::Duration::minutes(mins)).to_rfc3339())
                .execute(&pool).await.unwrap();
        }
        assert!(returned_recently(&pool, now).await);
    }

    #[tokio::test]
    async fn rows_wait_for_the_database_to_come_back() {
        let pool = test_pool().await;
        let row = |state| Row { timestamp: Utc::now().to_rfc3339(), state, secs: 60, focus: Focus::default() };
        let mut rows = vec![row("Active"), row("Idle")];
        sqlx::query("ALTER TABLE activity_log RENAME TO gone").execute(&pool).await.unwrap();
        assert!(save_rows(&pool, &mut rows).await.is_err());
        assert_eq!(rows.len(), 2, "несохранённое потеряно");
        sqlx::query("ALTER TABLE gone RENAME TO activity_log").execute(&pool).await.unwrap();
        save_rows(&pool, &mut rows).await.unwrap();
        assert!(rows.is_empty());
        let states: Vec<String> = sqlx::query_scalar("SELECT state FROM activity_log ORDER BY id").fetch_all(&pool).await.unwrap();
        assert_eq!(states, ["Active", "Idle"]);
    }

    // A compositor that takes the question and never answers.
    #[tokio::test]
    async fn a_silent_compositor_does_not_stop_the_loop() {
        struct Silent;
        impl crate::monitor::window::WindowProvider for Silent {
            fn name(&self) -> &'static str { "silent" }
            fn current_window(&self) -> Option<crate::monitor::window::WindowInfo> {
                std::thread::sleep(std::time::Duration::from_secs(3));
                None
            }
        }
        let provider: Arc<dyn crate::monitor::window::WindowProvider> = Arc::new(Silent);
        let busy = Arc::new(AtomicBool::new(false));
        let started = std::time::Instant::now();
        assert!(focused_window(&provider, &busy).await.is_none());
        assert!(started.elapsed().as_millis() < 2800);
        // While the first question hangs, no second thread is given to it.
        let started = std::time::Instant::now();
        assert!(focused_window(&provider, &busy).await.is_none());
        assert!(started.elapsed().as_millis() < 100);
    }

    #[tokio::test]
    async fn nearest_task_none_when_no_matching_status() {
        let pool = test_pool().await;
        insert_task(&pool, "выполнена", "Done", None).await;
        assert_eq!(nearest_task(&pool, Some("InProgress")).await, None);
    }

    // Every trip away from the desk past the threshold produced a notification:
    // four of them in 45 minutes, all repeating the same task title.
    #[test]
    fn a_second_welcome_back_stays_silent_within_the_cooldown() {
        let now = Utc::now();
        let sent = |mins| Some(now - chrono::Duration::minutes(mins));

        assert!(is_within_cooldown(sent(15), now, RETURN_COOLDOWN_MINS),
            "через 15 минут после прошлого — молчим");
        assert!(is_within_cooldown(sent(RETURN_COOLDOWN_MINS - 1), now, RETURN_COOLDOWN_MINS),
            "за минуту до конца окна — ещё молчим");
        assert!(!is_within_cooldown(sent(RETURN_COOLDOWN_MINS), now, RETURN_COOLDOWN_MINS),
            "ровно на границе окно закончилось");
        assert!(!is_within_cooldown(sent(240), now, RETURN_COOLDOWN_MINS),
            "через четыре часа — снова уведомляем");
        assert!(!is_within_cooldown(None, now, RETURN_COOLDOWN_MINS),
            "первое уведомление за всё время");
    }

    #[test]
    fn a_clock_jumped_backwards_does_not_mute_the_reminder() {
        // A timestamp from the future (a clock change, a hand-edited row) would
        // otherwise mute the reminder for the whole length of the jump.
        let now = Utc::now();
        let future = Some(now + chrono::Duration::hours(5));
        assert!(!is_within_cooldown(future, now, RETURN_COOLDOWN_MINS));
    }

    #[test]
    fn a_long_task_title_is_cut_and_multibyte_safe() {
        // A real title from the user's DB: pasted whole it pushed the message
        // itself out of the notification.
        let title = "SMART-формат задачи: чёткая цель, измеримый результат, срок. \
                     Только результат, без пояснений";
        let cut = ellipsize(title, TASK_TITLE_MAX);
        assert_eq!(cut.chars().count(), TASK_TITLE_MAX + 1, "40 символов плюс многоточие");
        assert!(cut.ends_with('…'));

        // A short title is left alone, with no ellipsis appended.
        assert_eq!(ellipsize("Купить билеты", TASK_TITLE_MAX), "Купить билеты");
        // Exactly at the boundary — still no ellipsis.
        let exact: String = "я".repeat(TASK_TITLE_MAX);
        assert_eq!(ellipsize(&exact, TASK_TITLE_MAX), exact);
    }
}