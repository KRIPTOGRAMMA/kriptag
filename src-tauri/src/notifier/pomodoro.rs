use std::sync::{Arc, Mutex};
use sqlx::SqlitePool;
use tokio::time::{sleep, Duration};
use crate::commands::settings::{WorkMode, get_u64_setting, get_bool_setting, set_setting};
use crate::monitor::clock;
use crate::notifier::scheduler::{send_pomodoro_notification, PomodoroMoment};

// A user command controlling the cycle (pause/resume/skip phase/manual
// start-stop outside Study).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PomodoroCmd {
    TogglePause,
    Skip,
    Start,
    Stop,
    /// Adds minutes to the current break ("five more minutes" on the notification
    /// that says the break is over). Only meaningful during a break: extending a
    /// work phase has no purpose, so the loop ignores it while working.
    ExtendBreak(u64),
}

// A row is written to pomodoro_log every time a work phase finishes (the
// work->break transition). task_id is the active task-tracking session, if one is
// running at that moment.
async fn log_completed_work(pool: &SqlitePool) {
    let task_id: Option<String> = sqlx::query_scalar(
        "SELECT task_id FROM task_sessions WHERE ended_at IS NULL LIMIT 1"
    )
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();

    let _ = sqlx::query(
        "INSERT INTO pomodoro_log (id, finished_at, task_id) VALUES (?, ?, ?)"
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(task_id)
    .execute(pool)
    .await;
}

// The command channel from the Tauri commands (the UI) into the loop. The
// managed state is a wrapper type so app.manage() does not clash with other
// Sender<T> instances.
pub struct PomodoroCmdTx(pub tokio::sync::mpsc::UnboundedSender<PomodoroCmd>);

// A persistent snapshot of the cycle, read by the frontend (polling) and by
// `kriptag --status`. phase is "work" | "break" | "paused" | "off"; until is the
// RFC3339 end of the current phase (unused by the frontend for "paused"/"off",
// but we still write the last meaningful value just in case).
async fn persist_state(pool: &SqlitePool, phase: &str, until: chrono::DateTime<chrono::Utc>) {
    let _ = set_setting(pool, "pomodoro_phase", phase).await;
    let _ = set_setting(pool, "pomodoro_until", &until.to_rfc3339()).await;
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Off,
    Work,
    Break,
}

#[derive(Debug, PartialEq)]
enum Tick {
    /// Nothing for the outside world.
    Quiet,
    /// The machine slept through a part of the work phase: the end has moved.
    Moved,
    WorkDone,
    BreakDone,
}

/// A longer silence between two ticks means the machine slept.
const GAP_MS: i64 = 60_000;

// The cycle itself, without the DB and notifications. Times are milliseconds of
// monitor::clock, which goes on during a suspend.
struct Cycle {
    phase: Phase,
    paused: bool,
    left: i64,
    work: i64,
    rest: i64,
    prev: i64,
    // Started by hand: goes on when Study is left.
    manual: bool,
    in_study: bool,
    // Stopped by the user in Study: not started again until Study is left.
    dismissed: bool,
}

impl Cycle {
    fn new(now: i64) -> Self {
        Self { phase: Phase::Off, paused: false, left: 0, work: 0, rest: 0, prev: now, manual: false, in_study: false, dismissed: false }
    }

    fn enter(&mut self, phase: Phase, left: i64, now: i64) {
        self.phase = phase;
        self.left = left;
        self.paused = false;
        self.prev = now;
    }

    fn start(&mut self, now: i64, work_mins: u64, rest_mins: u64) {
        self.work = work_mins.clamp(1, 120) as i64 * 60_000;
        self.rest = rest_mins.clamp(1, 60) as i64 * 60_000;
        self.enter(Phase::Work, self.work, now);
    }

    fn stop(&mut self, now: i64) {
        self.enter(Phase::Off, 0, now);
        self.manual = false;
        self.dismissed = true;
    }

    fn toggle_pause(&mut self, now: i64) {
        self.paused = !self.paused;
        self.prev = now;
    }

    fn skip(&mut self, now: i64) {
        match self.phase {
            Phase::Work => self.enter(Phase::Break, self.rest, now),
            _ => self.enter(Phase::Work, self.work, now),
        }
    }

    // The "break is over" notification arrives when the cycle has already switched to
    // work, so "five more minutes" goes back into a break. Pressed during a break, it
    // adds to what is left.
    fn extend_break(&mut self, now: i64, mins: u64) {
        let more = mins as i64 * 60_000;
        let left = if self.phase == Phase::Break { self.left + more } else { more };
        self.enter(Phase::Break, left, now);
    }

    /// Follows the work mode. True means Study has just begun and a cycle is wanted.
    fn follow_mode(&mut self, study: bool, now: i64) -> bool {
        if !study {
            self.dismissed = false;
            if std::mem::take(&mut self.in_study) && !self.manual {
                self.enter(Phase::Off, 0, now);
            }
            return false;
        }
        if self.in_study || self.dismissed {
            return false;
        }
        self.in_study = true;
        // A cycle started by hand goes on without a restart.
        self.phase == Phase::Off
    }

    fn tick(&mut self, now: i64) -> Tick {
        let passed = (now - self.prev).max(0);
        self.prev = now;
        if self.phase == Phase::Off || self.paused {
            return Tick::Quiet;
        }
        if self.phase == Phase::Work && passed > GAP_MS {
            // Nobody worked while the machine slept. A break, though, was had.
            return Tick::Moved;
        }
        self.left -= passed;
        if self.left > 0 {
            return Tick::Quiet;
        }
        if self.phase == Phase::Work {
            self.enter(Phase::Break, self.rest, now);
            Tick::WorkDone
        } else {
            self.enter(Phase::Work, self.work, now);
            Tick::BreakDone
        }
    }
}

const SOURCE: &str = "pomodoro";

// Shows the state to the outside: the widget and the status line, and the notification
// pause, which lasts exactly as long as the work does.
async fn publish(pool: &SqlitePool, cycle: &Cycle) {
    let until = chrono::Utc::now() + chrono::Duration::milliseconds(cycle.left);
    let phase = match cycle.phase {
        Phase::Off => "off",
        _ if cycle.paused => "paused",
        Phase::Work => "work",
        Phase::Break => "break",
    };
    persist_state(pool, phase, until).await;
    if phase == "work" && get_bool_setting(pool, "focus_mode_auto", true).await {
        crate::notifier::mute::pause_for(pool, SOURCE, until).await;
    } else {
        crate::notifier::mute::release(pool, SOURCE).await;
    }
}

pub fn start_pomodoro(
    app: tauri::AppHandle,
    work_mode: Arc<Mutex<WorkMode>>,
    pool: SqlitePool,
) -> tokio::sync::mpsc::UnboundedSender<PomodoroCmd> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<PomodoroCmd>();

    tokio::spawn(async move {
        let mut cycle = Cycle::new(clock::now_ms());
        // The app may have been closed in the middle of a phase, which is over now.
        publish(&pool, &cycle).await;

        loop {
            let cmd = tokio::select! {
                _ = sleep(Duration::from_secs(1)) => None,
                Some(cmd) = rx.recv() => Some(cmd),
            };
            let now = clock::now_ms();
            if let Some(cmd) = cmd {
                let running = cycle.phase != Phase::Off;
                match cmd {
                    PomodoroCmd::Start if running => continue,
                    PomodoroCmd::Start => {
                        let (work, rest) = lengths(&pool).await;
                        cycle.start(now, work, rest);
                        cycle.manual = true;
                    }
                    PomodoroCmd::Stop => cycle.stop(now),
                    _ if !running => continue,
                    PomodoroCmd::TogglePause => cycle.toggle_pause(now),
                    PomodoroCmd::ExtendBreak(mins) => cycle.extend_break(now, mins),
                    PomodoroCmd::Skip => {
                        if cycle.phase == Phase::Work {
                            log_completed_work(&pool).await;
                        }
                        cycle.skip(now);
                    }
                }
                publish(&pool, &cycle).await;
                continue;
            }

            let mode = work_mode.lock().unwrap().clone();
            let before = cycle.phase;
            if cycle.follow_mode(mode == WorkMode::Study, now) {
                let (work, rest) = lengths(&pool).await;
                cycle.start(now, work, rest);
                announce(&app, &pool, &mode, &cycle, "Помодоро запущено: {n} минут работы").await;
                continue;
            }
            if cycle.phase != before {
                publish(&pool, &cycle).await;
            }
            match cycle.tick(now) {
                Tick::Quiet => {}
                Tick::Moved => publish(&pool, &cycle).await,
                Tick::WorkDone => {
                    log_completed_work(&pool).await;
                    announce(&app, &pool, &mode, &cycle, "Перерыв {n} минут — отдохни").await;
                }
                Tick::BreakDone => {
                    announce(&app, &pool, &mode, &cycle, "Перерыв окончен: {n} минут работы").await;
                }
            }
        }
    });

    tx
}

async fn lengths(pool: &SqlitePool) -> (u64, u64) {
    (
        get_u64_setting(pool, "pomodoro_work_mins", 25).await,
        get_u64_setting(pool, "pomodoro_break_mins", 5).await,
    )
}

// A new phase: publishes it and says so. Whether notifications are muted is asked in
// between: the pause of the previous phase is over, the one of the new phase must not
// silence its own announcement.
async fn announce(app: &tauri::AppHandle, pool: &SqlitePool, mode: &WorkMode, cycle: &Cycle, key: &str) {
    crate::notifier::mute::release(pool, SOURCE).await;
    let muted = crate::notifier::mute::muted_now(pool, mode).await;
    publish(pool, cycle).await;
    if muted {
        return;
    }
    let lang = crate::i18n::current_lang(pool).await;
    let body = crate::i18n::tr_args(key, lang, &[("n", (cycle.left / 60_000).to_string())]);
    let moment = if cycle.phase == Phase::Work { PomodoroMoment::WorkStarted } else { PomodoroMoment::BreakStarted };
    send_pomodoro_notification(app, pool, "Study", &body, moment).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    fn running() -> Cycle {
        let mut c = Cycle::new(0);
        c.start(0, 25, 5);
        c
    }

    fn run(c: &mut Cycle, mins: i64) -> Vec<Tick> {
        let from = c.prev;
        (1..=mins * 60).map(|s| c.tick(from + s * 1000)).filter(|t| *t != Tick::Quiet).collect()
    }

    #[test]
    fn work_and_break_take_turns() {
        let mut c = running();
        assert_eq!(run(&mut c, 30), [Tick::WorkDone, Tick::BreakDone]);
        assert_eq!((c.phase, c.left), (Phase::Work, 25 * MIN));
    }

    #[test]
    fn stop_in_study_lasts_until_study_is_left() {
        let mut c = Cycle::new(0);
        assert!(c.follow_mode(true, 0));
        c.start(0, 25, 5);
        c.stop(0);
        assert!(!c.follow_mode(true, 0), "цикл начался заново сам");
        assert_eq!(c.phase, Phase::Off);
        c.follow_mode(false, 0);
        assert!(c.follow_mode(true, 0));
    }

    #[test]
    fn leaving_study_ends_only_its_own_cycle() {
        let mut c = running();
        c.manual = true;
        assert!(!c.follow_mode(true, 0));
        c.follow_mode(false, 0);
        assert_eq!(c.phase, Phase::Work);
        let mut c = Cycle::new(0);
        c.follow_mode(true, 0);
        c.start(0, 25, 5);
        c.follow_mode(false, 0);
        assert_eq!(c.phase, Phase::Off);
    }

    #[test]
    fn skipping_while_paused_resumes() {
        for act in [|c: &mut Cycle| c.skip(0), |c: &mut Cycle| c.extend_break(0, 5)] {
            let mut c = running();
            c.toggle_pause(0);
            assert!(run(&mut c, 30).is_empty());
            act(&mut c);
            c.prev = 0;
            assert_eq!(run(&mut c, 5), [Tick::BreakDone]);
        }
    }

    #[test]
    fn sleep_is_not_work_but_is_a_break() {
        let mut c = running();
        run(&mut c, 10);
        assert_eq!(c.tick(70 * MIN), Tick::Moved);
        assert_eq!(c.left, 15 * MIN);
        run(&mut c, 15);
        assert_eq!(c.phase, Phase::Break);
        assert_eq!(c.tick(c.prev + 60 * MIN), Tick::BreakDone);
    }

    #[tokio::test]
    async fn the_pause_lasts_as_long_as_the_work() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./src/db/migrations").run(&pool).await.unwrap();
        let muted = || crate::notifier::mute::muted_now(&pool, &WorkMode::Light);
        let mut c = running();
        publish(&pool, &c).await;
        assert!(muted().await);
        c.toggle_pause(0);
        publish(&pool, &c).await;
        assert!(!muted().await, "на паузе уведомления молчат");
        c.toggle_pause(0);
        publish(&pool, &c).await;
        assert!(muted().await);
        c.stop(0);
        publish(&pool, &c).await;
        assert!(!muted().await, "после остановки уведомления молчат");
        let state = crate::commands::pomodoro::get_pomodoro_state_impl(&pool).await.unwrap();
        assert_eq!(state.phase, "off");
    }
}
