use serde::{Deserialize, Serialize};
use chrono::{DateTime, Datelike, Utc};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Priority {
  Low,
  Medium,
  High,
  Critical,
}

// A task's status is the id of a row in the statuses table (the same trick
// category uses), not an enum. Todo/InProgress/Done/Archived remain reserved ids
// (see RESERVED_STATUSES in commands::statuses) because business logic is tied to
// them (Done -> hidden+completed_at, InProgress -> time tracking), but their name
// and colour can be customized and the user can add intermediate statuses of
// their own for the kanban board. Validation happens on write
// (commands::statuses::valid_or_fallback); reads take the value as is.
pub type TaskStatus = String;

// A task's category is the id of a row in the categories table (user-defined
// categories), not an enum. Validation happens on write
// (commands::categories::valid_or_fallback); reads take the value as is.

// Note: Task is NOT read from the DB directly via FromRow — the representations
// of its enums and Vecs differ, and query_as::<_, Task> is never called. Reading
// always goes through TaskRow -> into_task(). Do not add derive(sqlx::FromRow)
// back here, it is misleading.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Task {
  pub id: String,
  pub title: String,
  pub description: Option<String>,
  pub status: TaskStatus,
  pub priority: Priority,
  pub category: String,
  pub deadline: Option<DateTime<Utc>>,
  pub tags: Vec<String>,
  pub created_at: DateTime<Utc>,
  pub updated_at: DateTime<Utc>,
  pub completed_at: Option<DateTime<Utc>>,
  pub recurrence: Recurrence,
  pub hidden: bool,
  // Soft deletion: the task is hidden from the active list and history but stays
  // in the table until it is restored or purged from the Trash.
  #[serde(default)]
  pub deleted_at: Option<DateTime<Utc>>,
  #[serde(default)]
  pub project_id: Option<String>,
  // Time block: the planned working time (not a deadline)
  #[serde(default)]
  pub scheduled_at: Option<DateTime<Utc>>,
  #[serde(default)]
  pub scheduled_mins: Option<i64>,
  // Manual ordering in the list (drag); assigned on creation and in reorder_tasks
  #[serde(default)]
  pub sort_order: i64,
  #[serde(default)]
  pub subtasks: Vec<Subtask>,
  // Dependencies: the tasks that must be closed before this one. Only OPEN
  // blockers appear here, i.e. the reason the task is blocked right now. An empty
  // list means the task is free. A blocker in the Trash does not block, but the
  // link is kept and returns with it on restore (see commands/dependencies.rs).
  #[serde(default)]
  pub blocked_by: Vec<Blocker>,
}

/// An open blocker in the `Task::blocked_by` list. The title is needed so
/// "Blocked by X" can be shown without a second request from the frontend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, sqlx::FromRow)]
pub struct Blocker {
  pub id: String,
  pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, sqlx::FromRow)]
pub struct Subtask {
  pub id: String,
  pub task_id: String,
  pub title: String,
  pub done: bool,
  pub position: i64,
}

#[derive(Debug, sqlx::FromRow)]
pub struct TaskRow {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub status: String,
    pub priority: String,
    pub category: String,
    pub deadline: Option<String>,
    pub tags: String,
    pub created_at: String,
    pub updated_at: String,
    pub completed_at: Option<String>,
    pub recurrence: String,
    pub hidden: bool,
    pub deleted_at: Option<String>,
    pub project_id: Option<String>,
    pub scheduled_at: Option<String>,
    pub scheduled_mins: Option<i64>,
    pub sort_order: i64,
}

#[derive(Debug, Deserialize)]
pub struct CreateTask {
  pub title: String,
  pub description: Option<String>,
  pub status: TaskStatus,
  pub priority: Priority,
  pub category: String,
  pub deadline: Option<DateTime<Utc>>,
  pub tags: Vec<String>,
  pub recurrence: Option<Recurrence>,
  #[serde(default)]
  pub project_id: Option<String>,
  // Saved together with the task: a checklist that failed on its own left the task
  // behind, and pressing "Create" again made a second one.
  #[serde(default)]
  pub subtasks: Vec<crate::commands::subtasks::ChecklistLine>,
}

#[derive(Deserialize, Default)]
pub struct UpdateTask {
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<TaskStatus>,
    pub priority: Option<Priority>,
    pub category: Option<String>,
    pub deadline: Option<String>,
    pub tags: Option<Vec<String>>,
    pub recurrence: Option<Recurrence>,
    // Like deadline: an empty string detaches from the project, absence leaves it alone
    pub project_id: Option<String>,
    // Time block: an empty scheduled_at clears the block (and its duration)
    pub scheduled_at: Option<String>,
    pub scheduled_mins: Option<i64>,
}
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub enum RecurrenceUnit {
    Minutes,
    Hours,
    Days,
    Weeks,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub enum Recurrence {
    None,
    Hourly,
    Daily,
    Weekly,
    Custom(u32, RecurrenceUnit),
    // A weekday bitmask: bit 0 = Monday ... bit 6 = Sunday (the same pattern as
    // days_mask on routines). Unsuitable for to_duration — the next
    // date is not a fixed interval, see next_occurrence.
    Weekdays(u8),
}

impl Recurrence {
    // Parse from the DB string
    pub fn from_db(s: &str) -> Self {
        match s {
            "Hourly" => Recurrence::Hourly,
            "Daily"  => Recurrence::Daily,
            "Weekly" => Recurrence::Weekly,
            _ if s.starts_with("Custom") => {
                // Format: "Custom(4,Hours)"
                let inner = s
                    .trim_start_matches("Custom(")
                    .trim_end_matches(')');
                let parts: Vec<&str> = inner.split(',').collect();
                if parts.len() == 2 {
                    let n = parts[0].trim().parse::<u32>().unwrap_or(1);
                    let unit = match parts[1].trim() {
                        "Minutes" => RecurrenceUnit::Minutes,
                        "Hours"   => RecurrenceUnit::Hours,
                        "Weeks"   => RecurrenceUnit::Weeks,
                        _         => RecurrenceUnit::Days,
                    };
                    Recurrence::Custom(n, unit)
                } else {
                    Recurrence::None
                }
            }
            _ if s.starts_with("Weekdays") => {
                // Format: "Weekdays(37)"
                let inner = s.trim_start_matches("Weekdays(").trim_end_matches(')');
                match inner.trim().parse::<u8>() {
                    Ok(mask) if mask != 0 => Recurrence::Weekdays(mask),
                    _ => Recurrence::None,
                }
            }
            _ => Recurrence::None,
        }
    }

    // Serialize to a string for the DB
    pub fn to_db(&self) -> String {
        match self {
            Recurrence::None           => "None".into(),
            Recurrence::Hourly         => "Hourly".into(),
            Recurrence::Daily          => "Daily".into(),
            Recurrence::Weekly         => "Weekly".into(),
            Recurrence::Custom(n, u)   => format!("Custom({},{:?})", n, u),
            Recurrence::Weekdays(mask) => format!("Weekdays({})", mask),
        }
    }

    // Returns a Duration for recomputing the deadline
    pub fn to_duration(&self) -> Option<chrono::Duration> {
        match self {
            Recurrence::None              => None,
            Recurrence::Hourly            => Some(chrono::Duration::hours(1)),
            Recurrence::Daily             => Some(chrono::Duration::days(1)),
            Recurrence::Weekly            => Some(chrono::Duration::weeks(1)),
            Recurrence::Custom(n, unit)   => {
                let n = *n as i64;
                Some(match unit {
                    RecurrenceUnit::Minutes => chrono::Duration::minutes(n),
                    RecurrenceUnit::Hours   => chrono::Duration::hours(n),
                    RecurrenceUnit::Days    => chrono::Duration::days(n),
                    RecurrenceUnit::Weeks   => chrono::Duration::weeks(n),
                })
            }
            Recurrence::Weekdays(_)       => None, // not a fixed interval, see next_occurrence
        }
    }

    // The next due date for a recurring task, a single place covering every
    // variant (including Weekdays, for which to_duration does not apply).
    // None means not recurring (the same condition as to_duration == None).
    pub fn next_occurrence(&self, from: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.next_occurrence_in(&chrono::Local, from)
    }

    // Weekdays are the user's: for them Monday 02:00 may still be Sunday in UTC.
    fn next_occurrence_in<Tz: chrono::TimeZone>(&self, tz: &Tz, from: DateTime<Utc>) -> Option<DateTime<Utc>> {
        if let Recurrence::Weekdays(mask) = self {
            if *mask == 0 { return None; }
            let local = from.with_timezone(tz).naive_local();
            // Find the nearest future weekday in the mask, from +1 day (never
            // "today again", or completing a task on its own weekday would not move
            // the deadline forward) to +7 days (the mask is non-empty, so one exists).
            for delta in 1..=7 {
                let candidate = local + chrono::Duration::days(delta);
                let weekday_bit = 1u8 << candidate.weekday().num_days_from_monday();
                if mask & weekday_bit != 0 {
                    // The clock shows the same time; an hour skipped by a DST change
                    // has no such time, and then plain days are close enough.
                    let same_time = tz.from_local_datetime(&candidate).earliest();
                    return Some(same_time.map_or(from + chrono::Duration::days(delta), |d| d.with_timezone(&Utc)));
                }
            }
            return None; // unreachable while mask != 0, but we avoid panicking just in case
        }
        self.to_duration().map(|d| from + d)
    }

    // The deadline after this run. Counted from the previous deadline, so that a task
    // due at 09:00 stays due at 09:00 no matter when it was ticked, and past missed
    // runs, so that it does not come back already overdue.
    pub fn next_due(&self, deadline: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let Some(deadline) = deadline else { return self.next_occurrence(now) };
        if let Some(step) = self.to_duration() {
            let step_ms = step.num_milliseconds();
            if step_ms <= 0 {
                return self.next_occurrence(now);
            }
            // Computed rather than looped: "every minute" may be a year behind.
            let missed = (now - deadline).num_milliseconds().max(0) / step_ms;
            return Some(deadline + chrono::Duration::milliseconds(step_ms * (missed + 1)));
        }
        let mut next = self.next_occurrence(deadline)?;
        while next <= now {
            next = self.next_occurrence(next)?;
        }
        Some(next)
    }
}

impl CreateTask {
    pub fn into_task(self) -> Task {
        Task {
            id: Uuid::new_v4().to_string(),
            title: self.title,
            description: self.description,
            status: self.status,
            priority: self.priority,
            category: self.category,
            deadline: self.deadline,
            tags: self.tags,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            completed_at: None,
            recurrence: self.recurrence.unwrap_or(Recurrence::None),
            hidden: false,
            deleted_at: None,
            project_id: self.project_id.filter(|p| !p.is_empty()),
            scheduled_at: None,
            scheduled_mins: None,
            sort_order: 0, // create_task_impl assigns max+1 before insertion
            subtasks: Vec::new(),
            blocked_by: Vec::new(),
        }
    }
}

impl TaskRow {
    pub fn into_task(self) -> Task {
        Task {
            id: self.id,
            title: self.title,
            description: self.description,
            status: self.status,
            priority: match self.priority.as_str() {
                "Low"      => Priority::Low,
                "High"     => Priority::High,
                "Critical" => Priority::Critical,
                _          => Priority::Medium,
            },
            category: self.category,
            deadline: self.deadline
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|d| d.with_timezone(&Utc)),
            tags: serde_json::from_str(&self.tags).unwrap_or_default(),
            created_at: self.created_at.parse().unwrap_or_else(|_| Utc::now()),
            updated_at: self.updated_at.parse().unwrap_or_else(|_| Utc::now()),
            completed_at: self.completed_at
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|d| d.with_timezone(&Utc)),
            recurrence: Recurrence::from_db(&self.recurrence),
            hidden: self.hidden,
            deleted_at: self.deleted_at
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|d| d.with_timezone(&Utc)),
            project_id: self.project_id,
            scheduled_at: self.scheduled_at
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|d| d.with_timezone(&Utc)),
            scheduled_mins: self.scheduled_mins,
            sort_order: self.sort_order,
            subtasks: Vec::new(),
            blocked_by: Vec::new(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn row(overrides: impl FnOnce(&mut TaskRow)) -> TaskRow {
        let mut r = TaskRow {
            id: "id-1".into(),
            title: "t".into(),
            description: None,
            status: "Todo".into(),
            priority: "Medium".into(),
            category: "Work".into(),
            deadline: None,
            tags: "[]".into(),
            created_at: "2026-07-06T10:00:00+00:00".into(),
            updated_at: "2026-07-06T10:00:00+00:00".into(),
            completed_at: None,
            recurrence: "None".into(),
            hidden: false,
            deleted_at: None,
            project_id: None,
            scheduled_at: None,
            scheduled_mins: None,
            sort_order: 0,
        };
        overrides(&mut r);
        r
    }

    #[test]
    fn recurrence_db_roundtrip() {
        let cases = [
            Recurrence::None,
            Recurrence::Hourly,
            Recurrence::Daily,
            Recurrence::Weekly,
            Recurrence::Custom(4, RecurrenceUnit::Hours),
            Recurrence::Custom(90, RecurrenceUnit::Minutes),
            Recurrence::Custom(2, RecurrenceUnit::Weeks),
            Recurrence::Custom(10, RecurrenceUnit::Days),
            Recurrence::Weekdays(0b0000101), // Monday, Wednesday
            Recurrence::Weekdays(0b1111111), // every day
        ];
        for rec in cases {
            assert_eq!(Recurrence::from_db(&rec.to_db()), rec);
        }
    }

    #[test]
    fn recurrence_from_db_garbage_is_none() {
        assert_eq!(Recurrence::from_db("abrakadabra"), Recurrence::None);
        assert_eq!(Recurrence::from_db(""), Recurrence::None);
        assert_eq!(Recurrence::from_db("Custom(broken"), Recurrence::None);
        assert_eq!(Recurrence::from_db("Weekdays(0)"), Recurrence::None); // an empty mask is not recurring
        assert_eq!(Recurrence::from_db("Weekdays(broken"), Recurrence::None);
    }

    #[test]
    fn recurrence_to_duration() {
        assert_eq!(Recurrence::None.to_duration(), None);
        assert_eq!(Recurrence::Daily.to_duration(), Some(chrono::Duration::days(1)));
        assert_eq!(
            Recurrence::Custom(90, RecurrenceUnit::Minutes).to_duration(),
            Some(chrono::Duration::minutes(90))
        );
        // Weekdays is not a fixed interval, so to_duration does not apply (see next_occurrence)
        assert_eq!(Recurrence::Weekdays(0b1111111).to_duration(), None);
    }

    // --- next_occurrence: repeats by weekday ---

    fn utc_ymd(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        use chrono::TimeZone;
        Utc.with_ymd_and_hms(y, m, d, 12, 0, 0).unwrap()
    }

    #[test]
    fn weekdays_none_mask_is_not_recurring() {
        assert_eq!(Recurrence::Weekdays(0).next_occurrence(utc_ymd(2026, 7, 20)), None);
    }

    #[test]
    fn weekdays_next_occurrence_never_same_day_even_if_today_matches() {
        // 2026-07-20 is a Monday (bit 0). The mask includes Monday, but the next
        // occurrence must be 7 days out, not "today again".
        let monday = utc_ymd(2026, 7, 20);
        let mask_monday = 0b0000001;
        assert_eq!(
            Recurrence::Weekdays(mask_monday).next_occurrence(monday),
            Some(monday + chrono::Duration::days(7))
        );
    }

    #[test]
    fn weekdays_single_day_mask_finds_nearest_within_week() {
        // The mask covers Friday only (bit 4); today is Monday -> 4 days out.
        let monday = utc_ymd(2026, 7, 20);
        let mask_friday = 1u8 << 4;
        assert_eq!(
            Recurrence::Weekdays(mask_friday).next_occurrence(monday),
            Some(monday + chrono::Duration::days(4))
        );
    }

    #[test]
    fn weekdays_mask_spanning_weekend_picks_nearest_bit() {
        // The mask covers Sat+Sun (bits 5, 6); today is Friday -> tomorrow (Saturday).
        let friday = utc_ymd(2026, 7, 24);
        let mask_weekend = (1u8 << 5) | (1u8 << 6);
        assert_eq!(
            Recurrence::Weekdays(mask_weekend).next_occurrence(friday),
            Some(friday + chrono::Duration::days(1))
        );
    }

    #[test]
    fn weekdays_are_local_not_utc() {
        use chrono::TimeZone;
        // Monday 02:00 at UTC+5 is Sunday 21:00 UTC.
        let tz = chrono::FixedOffset::east_opt(5 * 3600).unwrap();
        let at = |d: u32| tz.with_ymd_and_hms(2026, 7, d, 2, 0, 0).unwrap().with_timezone(&Utc);
        let tuesday = Recurrence::Weekdays(1 << 1);
        assert_eq!(tuesday.next_occurrence_in(&tz, at(20)), Some(at(21)));
    }

    #[test]
    fn next_due_keeps_the_time_of_the_deadline() {
        let deadline = utc_ymd(2026, 7, 20); // 12:00
        let hours = chrono::Duration::hours;
        let days = chrono::Duration::days;
        let daily = Recurrence::Daily;
        // Ticked late the same day, ahead of time, and three days behind.
        assert_eq!(daily.next_due(Some(deadline), deadline + hours(9)), Some(deadline + days(1)));
        assert_eq!(daily.next_due(Some(deadline), deadline - hours(5)), Some(deadline + days(1)));
        assert_eq!(daily.next_due(Some(deadline), deadline + hours(75)), Some(deadline + days(4)));
        // Nothing to keep: counted from the moment of completion, as before.
        assert_eq!(daily.next_due(None, deadline), Some(deadline + days(1)));
        assert_eq!(Recurrence::None.next_due(Some(deadline), deadline), None);
        // Mondays, two weeks behind.
        let monday = Recurrence::Weekdays(1);
        assert_eq!(monday.next_due(Some(deadline), deadline + days(15)), Some(deadline + days(21)));
        // A zero step must neither hang nor divide by zero.
        let zero = Recurrence::Custom(0, RecurrenceUnit::Days);
        assert_eq!(zero.next_due(Some(deadline), deadline), Some(deadline));
    }

    #[test]
    fn non_weekdays_next_occurrence_matches_to_duration() {
        let now = utc_ymd(2026, 7, 20);
        assert_eq!(Recurrence::None.next_occurrence(now), None);
        assert_eq!(Recurrence::Daily.next_occurrence(now), Some(now + chrono::Duration::days(1)));
    }

    #[test]
    fn task_row_parses_valid_fields() {
        let task = row(|r| {
            r.status = "InProgress".into();
            r.priority = "Critical".into();
            r.category = "Health".into();
            r.tags = r#"["a","b"]"#.into();
            r.deadline = Some("2026-12-31T23:59:00+00:00".into());
        })
        .into_task();

        assert_eq!(task.status, "InProgress");
        assert_eq!(task.priority, Priority::Critical);
        assert_eq!(task.category, "Health");
        assert_eq!(task.tags, vec!["a", "b"]);
        assert!(task.deadline.is_some());
    }

    #[test]
    fn task_row_falls_back_on_garbage() {
        let task = row(|r| {
            r.status = "???".into();
            r.priority = "???".into();
            r.category = "???".into();
            r.tags = "not json".into();
            r.deadline = Some("not a date".into());
            r.created_at = "not a date".into();
        })
        .into_task();

        // The status, like the category, is read as is — validation happens on
        // write (valid_or_fallback), not on read.
        assert_eq!(task.status, "???");
        assert_eq!(task.priority, Priority::Medium);
        // The category is read as is (validation happens on write, against the table)
        assert_eq!(task.category, "???");
        assert!(task.tags.is_empty());
        assert_eq!(task.deadline, None);
        // A malformed date does not break parsing — "now" is substituted
        assert!(task.created_at <= Utc::now());
    }
}
