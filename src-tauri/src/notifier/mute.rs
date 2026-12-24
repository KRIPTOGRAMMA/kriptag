use std::collections::BTreeMap;
use chrono::{DateTime, Utc};
use sqlx::SqlitePool;
use crate::commands::settings::{WorkMode, get_setting};

// The single gate for every notification: Focus mode OR an active quiet_until
// pause. A pure function — all the async work happens outside.
pub fn notifications_muted(
    mode: &WorkMode,
    quiet_until: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> bool {
    *mode == WorkMode::Focus || quiet_until.map(|t| now < t).unwrap_or(false)
}

pub async fn quiet_until(pool: &SqlitePool) -> Option<DateTime<Utc>> {
    let v = get_setting(pool, "quiet_until").await?;
    DateTime::parse_from_rfc3339(&v).ok().map(|t| t.with_timezone(&Utc))
}

// A combined helper for the sending sites: reads the pause from the DB and applies the gate.
pub async fn muted_now(pool: &SqlitePool, mode: &WorkMode) -> bool {
    notifications_muted(mode, quiet_until(pool).await, Utc::now())
}

// Automatic pauses: pomodoro work and a running time block. Each source names its own end
// and takes it back when it finishes early. What the user chose by hand is kept as `base`
// and never shortened.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct AutoPause {
    base: Option<DateTime<Utc>>,
    sources: BTreeMap<String, DateTime<Utc>>,
}

impl AutoPause {
    fn until(&self) -> Option<DateTime<Utc>> {
        self.sources.values().copied().chain(self.base).max()
    }
}

// The pomodoro loop and the scheduler both read, change and write the pause.
static PAUSE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn load_auto(pool: &SqlitePool) -> AutoPause {
    let current = quiet_until(pool).await;
    let saved: AutoPause = get_setting(pool, "quiet_auto")
        .await
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default();
    if !saved.sources.is_empty() && saved.until() == current {
        return saved;
    }
    // The user has changed the pause since: their choice replaces the automatic one.
    AutoPause { base: current, sources: BTreeMap::new() }
}

async fn save_auto(pool: &SqlitePool, mut auto: AutoPause) {
    let now = Utc::now();
    auto.base = auto.base.filter(|t| *t > now);
    auto.sources.retain(|_, t| *t > now);
    let until = auto.until().map(|t| t.to_rfc3339()).unwrap_or_default();
    let _ = crate::commands::settings::persist_quiet_until(pool, &until).await;
    if let Ok(json) = serde_json::to_string(&auto) {
        let _ = crate::commands::settings::set_setting(pool, "quiet_auto", &json).await;
    }
}

pub async fn pause_for(pool: &SqlitePool, source: &str, until: DateTime<Utc>) {
    let _guard = PAUSE.lock().await;
    let mut auto = load_auto(pool).await;
    auto.sources.insert(source.to_string(), until);
    save_auto(pool, auto).await;
}

pub async fn release(pool: &SqlitePool, source: &str) {
    let _guard = PAUSE.lock().await;
    let mut auto = load_auto(pool).await;
    if auto.sources.remove(source).is_some() {
        save_auto(pool, auto).await;
    }
}

/// The automatic pauses in effect right now.
pub async fn sources(pool: &SqlitePool) -> BTreeMap<String, DateTime<Utc>> {
    load_auto(pool).await.sources
}

#[cfg(test)]
mod extend_tests {
    use super::*;
    use chrono::Duration;

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./src/db/migrations").run(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn extends_when_no_existing_pause() {
        let pool = test_pool().await;
        let until = Utc::now() + Duration::minutes(25);
        pause_for(&pool, "pomodoro", until).await;
        assert_eq!(quiet_until(&pool).await, Some(until));
    }

    #[tokio::test]
    async fn does_not_shorten_a_longer_existing_pause() {
        let pool = test_pool().await;
        let far = Utc::now() + Duration::hours(2);
        crate::commands::settings::persist_quiet_until(&pool, &far.to_rfc3339()).await.unwrap();
        let near = Utc::now() + Duration::minutes(10);
        pause_for(&pool, "pomodoro", near).await;
        assert_eq!(quiet_until(&pool).await, Some(far));
    }

    #[tokio::test]
    async fn extends_a_shorter_existing_pause() {
        let pool = test_pool().await;
        let near = Utc::now() + Duration::minutes(5);
        crate::commands::settings::persist_quiet_until(&pool, &near.to_rfc3339()).await.unwrap();
        let far = Utc::now() + Duration::minutes(25);
        pause_for(&pool, "pomodoro", far).await;
        assert_eq!(quiet_until(&pool).await, Some(far));
    }

    #[tokio::test]
    async fn an_early_finish_gives_the_pause_back() {
        let pool = test_pool().await;
        let at = |mins| Utc::now() + Duration::minutes(mins);
        let (manual, pomodoro, block) = (at(10), at(25), at(120));
        crate::commands::settings::persist_quiet_until(&pool, &manual.to_rfc3339()).await.unwrap();
        pause_for(&pool, "pomodoro", pomodoro).await;
        pause_for(&pool, "block:1", block).await;
        assert_eq!(quiet_until(&pool).await, Some(block));
        release(&pool, "block:1").await;
        assert_eq!(quiet_until(&pool).await, Some(pomodoro));
        release(&pool, "pomodoro").await;
        assert_eq!(quiet_until(&pool).await, Some(manual), "ручная пауза пропала");
    }

    #[tokio::test]
    async fn a_pause_chosen_by_hand_is_not_released() {
        let pool = test_pool().await;
        pause_for(&pool, "pomodoro", Utc::now() + Duration::minutes(25)).await;
        let chosen = Utc::now() + Duration::minutes(60);
        crate::commands::settings::persist_quiet_until(&pool, &chosen.to_rfc3339()).await.unwrap();
        release(&pool, "pomodoro").await;
        assert_eq!(quiet_until(&pool).await, Some(chosen));
        // Switched off by hand, it is off.
        crate::commands::settings::persist_quiet_until(&pool, "").await.unwrap();
        assert!(sources(&pool).await.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn now() -> DateTime<Utc> {
        "2026-07-10T12:00:00+00:00".parse().unwrap()
    }

    #[test]
    fn focus_always_mutes() {
        assert!(notifications_muted(&WorkMode::Focus, None, now()));
        assert!(notifications_muted(&WorkMode::Focus, Some(now() - Duration::hours(1)), now()));
    }

    #[test]
    fn active_pause_mutes_in_any_mode() {
        let until = Some(now() + Duration::minutes(30));
        assert!(notifications_muted(&WorkMode::Light, until, now()));
        assert!(notifications_muted(&WorkMode::Study, until, now()));
    }

    #[test]
    fn expired_pause_does_not_mute() {
        let until = Some(now() - Duration::seconds(1));
        assert!(!notifications_muted(&WorkMode::Light, until, now()));
    }

    #[test]
    fn no_pause_light_not_muted() {
        assert!(!notifications_muted(&WorkMode::Light, None, now()));
    }

    #[test]
    fn forever_sentinel_mutes() {
        let until = DateTime::parse_from_rfc3339(crate::commands::settings::QUIET_FOREVER)
            .map(|t| t.with_timezone(&Utc))
            .ok();
        assert!(notifications_muted(&WorkMode::Light, until, now()));
    }
}
