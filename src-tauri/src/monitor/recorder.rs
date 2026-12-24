// Turns samples of "when was the last input" into rows of the activity log.
//
// Pure: no DB, no clock, no locks. Times are milliseconds of clock::now_ms, which counts
// through a suspend and does not jump when the system clock is corrected.
//
// Whether a quiet minute was work or absence is only known later: input either comes
// back before the idle threshold or it does not. So active time is held back until the
// next input confirms it, and nothing already written has to be taken back.
use super::activity::ActivityState;

/// Samples come every 15 seconds or more often. A longer silence means the machine slept.
const GAP_MS: i64 = 60_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Focus {
    pub app: Option<String>,
    pub domain: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub start: i64,
    pub end: i64,
    /// "Active", "Idle", or "Unknown": there is no system idle source, so silence in our
    /// own window may just as well be work in another one.
    pub state: &'static str,
    pub focus: Focus,
}

impl Span {
    /// Whole seconds, rounded at the boundaries, so that rows add up to the real time.
    pub fn secs(&self) -> i64 {
        let sec = |ms: i64| (ms + 500).div_euclid(1000);
        sec(self.end) - sec(self.start)
    }
}

#[derive(Debug, PartialEq)]
pub struct Sample {
    pub state: ActivityState,
    /// Set on a return after an absence. Never set without a system idle source: the
    /// number would be a guess about presence made from the focus of one window.
    pub away_mins: Option<i64>,
    /// Finished spans, ready to be written.
    pub spans: Vec<Span>,
}

pub struct Recorder {
    threshold: i64,
    flush: i64,
    prev: i64,
    last_input: i64,
    idle_since: Option<i64>,
    pending: Vec<Span>,
    ready: Vec<Span>,
}

impl Recorder {
    pub fn new(now: i64, idle_threshold_secs: u64, log_interval_secs: u64) -> Self {
        Self {
            threshold: idle_threshold_secs as i64 * 1000,
            flush: log_interval_secs as i64 * 1000,
            prev: now,
            last_input: now,
            idle_since: None,
            pending: vec![],
            ready: vec![],
        }
    }

    pub fn sample(&mut self, now: i64, last_input: i64, system_idle_known: bool, focus: Focus) -> Sample {
        let now = now.max(self.prev);
        let last_input = last_input.clamp(self.last_input, now);
        let was_idle = self.idle_since.is_some();
        let mut away_mins = None;

        let gap = now - self.prev > GAP_MS;
        if gap {
            // Nobody was watched during a suspend, so it is not written to the log, but
            // it is an absence all the same.
            if !was_idle {
                if now - self.last_input >= self.threshold {
                    self.go_idle(system_idle_known);
                } else {
                    self.confirm(self.prev);
                }
            }
            self.prev = now;
        }

        let quiet = now - last_input >= self.threshold;
        match self.idle_since {
            None => {
                self.pending.push(Span { start: self.prev, end: now, state: "Active", focus });
                self.last_input = last_input;
                if quiet {
                    self.go_idle(system_idle_known);
                }
            }
            Some(_) if quiet => {
                self.last_input = last_input;
                self.push_ready(Span { start: self.prev, end: now, state: idle_label(system_idle_known), focus: Focus::default() });
            }
            Some(since) => {
                let back = last_input.max(self.prev);
                self.push_ready(Span { start: self.prev, end: back, state: idle_label(system_idle_known), focus: Focus::default() });
                self.pending.push(Span { start: back, end: now, state: "Active", focus });
                self.last_input = last_input;
                self.idle_since = None;
                if system_idle_known {
                    away_mins = Some((last_input - since) / 60_000);
                }
            }
        }
        if self.idle_since.is_none() {
            // Without a system source quiet time cannot be told from work elsewhere, and
            // up to the threshold it is counted as work.
            self.confirm(if system_idle_known { last_input } else { now });
        }
        self.prev = now;

        let is_idle = self.idle_since.is_some();
        let collected = match (self.ready.first(), self.ready.last()) {
            (Some(a), Some(b)) => b.end - a.start,
            _ => 0,
        };
        // A second of slack: a timer that fires a touch early must not skip a write.
        let write = gap || is_idle != was_idle || collected >= self.flush - 1000;
        Sample {
            state: if is_idle { ActivityState::Idle } else { ActivityState::Active },
            away_mins,
            spans: if write { std::mem::take(&mut self.ready) } else { vec![] },
        }
    }

    fn go_idle(&mut self, system_idle_known: bool) {
        self.idle_since = Some(self.last_input);
        if !system_idle_known {
            self.confirm(i64::MAX);
            return;
        }
        self.confirm(self.last_input);
        for quiet in std::mem::take(&mut self.pending) {
            self.push_ready(Span { state: "Idle", focus: Focus::default(), ..quiet });
        }
    }

    /// Everything pending before `until` really was active.
    fn confirm(&mut self, until: i64) {
        for span in std::mem::take(&mut self.pending) {
            let cut = until.clamp(span.start, span.end);
            self.push_ready(Span { end: cut, ..span.clone() });
            if cut < span.end {
                self.pending.push(Span { start: cut, ..span });
            }
        }
    }

    fn push_ready(&mut self, span: Span) {
        if span.start == span.end {
            return;
        }
        match self.ready.last_mut() {
            Some(last) if last.end == span.start && last.state == span.state && last.focus == span.focus => {
                last.end = span.end;
            }
            _ => self.ready.push(span),
        }
    }
}

fn idle_label(system_idle_known: bool) -> &'static str {
    if system_idle_known { "Idle" } else { "Unknown" }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: i64 = 1000;
    const MIN: i64 = 60 * SEC;

    fn in_app(app: &str) -> Focus {
        Focus { app: Some(app.into()), domain: None }
    }

    // Samples every 15 seconds. The first input after an absence is seen one sample after
    // `leave` ends, so an absence is 15 seconds longer than its argument.
    struct Run {
        rec: Recorder,
        now: i64,
        known: bool,
        spans: Vec<Span>,
        away: Vec<i64>,
        state: ActivityState,
    }

    impl Run {
        fn new(log_interval_secs: u64, known: bool) -> Self {
            Self { rec: Recorder::new(0, 300, log_interval_secs), now: 0, known, spans: vec![], away: vec![], state: ActivityState::Active }
        }
        fn step(&mut self, now: i64, last_input: i64) {
            let s = self.rec.sample(now, last_input, self.known, in_app("editor"));
            self.now = now;
            self.spans.extend(s.spans);
            self.away.extend(s.away_mins);
            self.state = s.state;
        }
        fn work(&mut self, until: i64) {
            while self.now < until { let t = (self.now + 15 * SEC).min(until); self.step(t, t); }
        }
        fn leave(&mut self, until: i64) {
            let left = self.now;
            while self.now < until { let t = (self.now + 15 * SEC).min(until); self.step(t, left); }
        }
        fn total(&self, state: &str) -> i64 {
            // Together with what is confirmed but not due for writing yet.
            self.spans.iter().chain(&self.rec.ready).filter(|s| s.state == state).map(Span::secs).sum()
        }
    }

    #[test]
    fn a_break_is_idle_from_its_first_minute() {
        let mut r = Run::new(60, true);
        r.work(10 * MIN);
        r.leave(25 * MIN);
        assert_eq!(r.state, ActivityState::Idle);
        r.work(35 * MIN);
        assert_eq!(r.total("Idle"), 15 * 60 + 15, "начало перерыва записано как работа");
        assert_eq!(r.total("Active"), 20 * 60 - 15);
        assert_eq!(r.away, [15]);
    }

    #[test]
    fn a_short_pause_is_still_work() {
        let mut r = Run::new(60, true);
        r.work(5 * MIN);
        r.leave(9 * MIN);
        assert_eq!(r.state, ActivityState::Active);
        r.work(10 * MIN);
        assert_eq!((r.total("Active"), r.total("Idle")), (600, 0));
        assert!(r.away.is_empty());
    }

    // The threshold is inclusive.
    #[test]
    fn the_threshold_is_inclusive() {
        let mut r = Run::new(60, true);
        r.step(15 * SEC, 0);
        for t in 2..20 { r.step(t * 15 * SEC, 0); }
        r.step(5 * MIN - 1, 0);
        assert_eq!(r.state, ActivityState::Active);
        r.step(5 * MIN, 0);
        assert_eq!(r.state, ActivityState::Idle);
    }

    #[test]
    fn a_long_recording_interval_does_not_hide_an_absence() {
        let mut r = Run::new(600, true);
        r.work(10 * MIN);
        r.leave(19 * MIN);
        r.work(40 * MIN);
        assert_eq!(r.total("Idle"), 9 * 60 + 15);
        assert_eq!(r.total("Active"), 31 * 60 - 15);
    }

    #[test]
    fn a_suspend_is_an_absence_but_not_logged_time() {
        let mut r = Run::new(60, true);
        r.work(10 * MIN);
        // The idle ticker of the system source reports input before our first sample.
        r.step(70 * MIN, 70 * MIN);
        r.work(80 * MIN);
        assert_eq!(r.away, [60]);
        assert_eq!(r.total("Active"), 20 * 60, "сон ноутбука засчитан как работа");
        assert_eq!(r.total("Idle"), 0);
        // The hole is visible to whoever looks for continuous work.
        assert!(r.spans.windows(2).any(|w| w[1].start - w[0].end == 60 * MIN));
    }

    #[test]
    fn a_nap_shorter_than_the_threshold_is_not_a_return() {
        let mut r = Run::new(60, true);
        r.work(10 * MIN);
        r.step(12 * MIN, 12 * MIN);
        assert!(r.away.is_empty());
    }

    #[test]
    fn rounding_does_not_eat_time() {
        let mut rec = Recorder::new(0, 300, 10);
        let mut total = 0;
        for i in 1..=360 {
            // Jitter: every other tick is 2 ms late.
            let t = i * 10 * SEC + (i % 2) * 2;
            total += rec.sample(t, t, true, Focus::default()).spans.iter().map(Span::secs).sum::<i64>();
        }
        assert_eq!(total, 3600);
    }

    // The bug the user hit: an hour of work in other applications, then "you were away
    // for 360 minutes" on touching our window. Without a system source an absence is
    // neither announced nor logged as fact.
    #[test]
    fn without_a_system_source_absence_is_not_claimed() {
        let mut r = Run::new(60, false);
        r.work(MIN);
        r.leave(6 * 60 * MIN);
        assert_eq!(r.state, ActivityState::Idle);
        r.work(6 * 60 * MIN + MIN);
        assert!(r.away.is_empty());
        assert_eq!(r.total("Idle"), 0);
        assert_eq!(r.total("Unknown"), 6 * 3600 - 60 - 300 + 15);
        // Control: the same course of events with a source is announced.
        let mut r = Run::new(60, true);
        r.work(MIN);
        r.leave(6 * 60 * MIN);
        r.work(6 * 60 * MIN + MIN);
        assert_eq!(r.away, [359]);
    }

    #[test]
    fn each_application_gets_its_own_row() {
        let mut rec = Recorder::new(0, 300, 60);
        let mut spans = vec![];
        for (i, app) in ["a", "a", "b", "b"].into_iter().enumerate() {
            let t = (i as i64 + 1) * 15 * SEC;
            spans.extend(rec.sample(t, t, true, in_app(app)).spans);
        }
        let got: Vec<_> = spans.iter().map(|s| (s.focus.app.as_deref().unwrap(), s.secs())).collect();
        assert_eq!(got, [("a", 30), ("b", 30)]);
    }
}
