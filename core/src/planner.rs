//! Events (with optional time and repetition) and tasks, their stored
//! record formats (one PDDB key each), ordering, and occurrence rules.

use core::cmp::Ordering;
use core::fmt;

use serde::{Deserialize, Serialize};

use crate::date::Date;
use crate::entropy::{Entropy, EntropyError};

pub const RECORD_VERSION: u32 = 1;
pub const EVENT_PREFIX: &str = "e.";
pub const TASK_PREFIX: &str = "k.";
/// Days on which a repeating event doesn't happen; same digits as the event's key.
pub const SKIPS_PREFIX: &str = "x.";
pub const MAX_TITLE: usize = 40;

/// Time of day, 24-hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Time {
    pub hour: u8,
    pub minute: u8,
}

impl Time {
    pub fn new(hour: u8, minute: u8) -> Option<Self> { (hour < 24 && minute < 60).then_some(Self { hour, minute }) }

    pub fn is_valid(&self) -> bool { self.hour < 24 && self.minute < 60 }

    /// Step the hour, wrapping 23 <-> 0.
    pub fn add_hours(self, d: i32) -> Self { Self { hour: (self.hour as i32 + d).rem_euclid(24) as u8, ..self } }

    /// Type a digit into the hour: `1` then `4` gives 14.
    pub fn type_hour(self, digit: u8) -> Self {
        let n = self.hour * 10 + digit;
        Self { hour: if n < 24 { n } else { digit }, ..self }
    }

    /// Type a digit into the minute: `4` then `7` gives 47.
    pub fn type_minute(self, digit: u8) -> Self {
        let n = self.minute as u16 * 10 + digit as u16;
        Self { minute: if n < 60 { n as u8 } else { digit }, ..self }
    }

    /// Step the minute by `step`, wrapping within the hour, and snapping to
    /// a multiple of `step`.
    pub fn add_minutes(self, d: i32, step: u8) -> Self {
        let step = step.max(1) as i32;
        let snapped = self.minute as i32 / step * step;
        let m = if snapped != self.minute as i32 && d < 0 { snapped } else { snapped + d * step };
        Self { minute: m.rem_euclid(60) as u8, ..self }
    }
}

impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{:02}:{:02}", self.hour, self.minute) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Priority {
    Low,
    Normal,
    High,
}

impl Priority {
    pub fn label(self) -> &'static str {
        match self {
            Priority::Low => "Low",
            Priority::Normal => "Normal",
            Priority::High => "High",
        }
    }

    pub fn cycle(self, d: isize) -> Priority {
        const ALL: [Priority; 3] = [Priority::Low, Priority::Normal, Priority::High];
        let i = ALL.iter().position(|&p| p == self).unwrap_or(1) as isize;
        ALL[(i + d).rem_euclid(3) as usize]
    }

    /// Sort rank: High first.
    fn rank(self) -> u8 {
        match self {
            Priority::High => 0,
            Priority::Normal => 1,
            Priority::Low => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeat {
    Never,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

impl Repeat {
    pub fn label(self) -> &'static str {
        match self {
            Repeat::Never => "Never",
            Repeat::Daily => "Daily",
            Repeat::Weekly => "Weekly",
            Repeat::Monthly => "Monthly",
            Repeat::Yearly => "Yearly",
        }
    }

    pub fn cycle(self, d: isize) -> Repeat {
        const ALL: [Repeat; 5] = [Repeat::Never, Repeat::Daily, Repeat::Weekly, Repeat::Monthly, Repeat::Yearly];
        let i = ALL.iter().position(|&r| r == self).unwrap_or(0) as isize;
        ALL[(i + d).rem_euclid(5) as usize]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub version: u32,
    /// Creation order (ties); derived from stored records, max + 1.
    pub seq: u64,
    /// First (or only) occurrence.
    pub date: Date,
    /// `None` = all day.
    pub time: Option<Time>,
    pub title: String,
    pub priority: Priority,
    pub repeat: Repeat,
}

impl Event {
    /// Whether the event happens on `day`. Monthly events on the 29th–31st
    /// skip months without that day; yearly events on 29 February occur
    /// only in leap years. Nothing occurs before the first date.
    pub fn occurs_on(&self, day: Date) -> bool {
        if day < self.date {
            return false;
        }
        match self.repeat {
            Repeat::Never => day == self.date,
            Repeat::Daily => true,
            Repeat::Weekly => (day.to_days() - self.date.to_days()) % 7 == 0,
            Repeat::Monthly => day.day == self.date.day,
            Repeat::Yearly => day.month == self.date.month && day.day == self.date.day,
        }
    }

    /// The first time it happens on `from` or later. A one-off that is over
    /// gives its own date.
    pub fn next_from(&self, from: Date) -> Date {
        if from <= self.date {
            return self.date;
        }
        match self.repeat {
            Repeat::Never => self.date,
            Repeat::Daily => from,
            Repeat::Weekly => from.add_days((self.date.to_days() - from.to_days()).rem_euclid(7)),
            // At most every other month has no 31st; 29 February can be
            // eight years away.
            Repeat::Monthly => (0..4)
                .map(|m| Date { day: 1, ..from }.add_months(m))
                .filter_map(|m| Date::new(m.year, m.month, self.date.day))
                .find(|&d| d >= from)
                .unwrap_or(self.date),
            Repeat::Yearly => (0..=8)
                .filter_map(|y| Date::new(from.year + y, self.date.month, self.date.day))
                .find(|&d| d >= from)
                .unwrap_or(self.date),
        }
    }

    fn valid(&self) -> bool {
        self.date.is_valid()
            && self.time.is_none_or(|t| t.is_valid())
            && !self.title.trim().is_empty()
            && self.title.chars().count() <= MAX_TITLE
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub version: u32,
    pub seq: u64,
    pub title: String,
    pub done: bool,
    pub priority: Priority,
}

impl Task {
    fn valid(&self) -> bool { !self.title.trim().is_empty() && self.title.chars().count() <= MAX_TITLE }
}

/// What was taken out of a repeating event. Kept beside the event, so that
/// versions before 0.4 still read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skips {
    pub version: u32,
    /// The start and rhythm these days belong to. If the event is given
    /// others, the days mean nothing any more.
    pub date: Date,
    pub repeat: Repeat,
    pub days: Vec<Date>,
    /// The last day it can happen.
    pub until: Option<Date>,
}

/// Skipped days kept for one event.
const MAX_SKIPS: usize = 400;

impl Skips {
    pub fn of(e: &Event) -> Self { Skips { version: RECORD_VERSION, date: e.date, repeat: e.repeat, days: Vec::new(), until: None } }

    pub fn belongs_to(&self, e: &Event) -> bool { e.repeat != Repeat::Never && self.date == e.date && self.repeat == e.repeat }

    pub fn has(&self, day: Date) -> bool { self.until.is_some_and(|u| day > u) || self.days.contains(&day) }

    pub fn add(&mut self, day: Date) {
        if !self.days.contains(&day) {
            self.days.push(day);
            let extra = self.days.len().saturating_sub(MAX_SKIPS);
            self.days.drain(..extra);
        }
    }

    pub fn to_json(&self) -> Vec<u8> { serde_json::to_vec(self).expect("skips serialize") }

    pub fn from_json(bytes: &[u8]) -> Result<Self, RecordError> {
        decode(bytes, |s: &Skips| s.date.is_valid() && s.days.iter().chain(&s.until).all(Date::is_valid))
    }
}

/// The key of an event's [`Skips`], and back.
pub fn skips_key(event: &str) -> String { event.replacen(EVENT_PREFIX, SKIPS_PREFIX, 1) }

pub fn event_of_skips(key: &str) -> String { key.replacen(SKIPS_PREFIX, EVENT_PREFIX, 1) }

pub fn is_skips_key(name: &str) -> bool { is_key(name, SKIPS_PREFIX) }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordError {
    Parse,
    NewerVersion(u32),
    Invalid,
}

#[derive(Deserialize)]
struct VersionOnly {
    version: u32,
}

/// The record at the start, whatever stale bytes follow it.
fn first<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, RecordError> {
    match serde_json::Deserializer::from_slice(bytes).into_iter::<T>().next() {
        Some(Ok(t)) => Ok(t),
        _ => Err(RecordError::Parse),
    }
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8], valid: impl Fn(&T) -> bool) -> Result<T, RecordError> {
    let v: VersionOnly = first(bytes)?;
    if v.version > RECORD_VERSION {
        return Err(RecordError::NewerVersion(v.version));
    }
    let t: T = first(bytes)?;
    if valid(&t) {
        Ok(t)
    } else {
        Err(RecordError::Invalid)
    }
}

impl Event {
    pub fn to_json(&self) -> Vec<u8> { serde_json::to_vec(self).expect("event serializes") }

    pub fn from_json(bytes: &[u8]) -> Result<Self, RecordError> { decode(bytes, Event::valid) }
}

impl Task {
    pub fn to_json(&self) -> Vec<u8> { serde_json::to_vec(self).expect("task serializes") }

    pub fn from_json(bytes: &[u8]) -> Result<Self, RecordError> { decode(bytes, Task::valid) }
}

fn is_key(name: &str, prefix: &str) -> bool {
    name.len() == prefix.len() + 16
        && name.starts_with(prefix)
        && name[prefix.len()..].bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn is_event_key(name: &str) -> bool { is_key(name, EVENT_PREFIX) }

pub fn is_task_key(name: &str) -> bool { is_key(name, TASK_PREFIX) }

/// A random key name (not a counter, so it can't collide with a record in
/// a basis that is currently locked).
pub fn new_key<E: Entropy + ?Sized>(prefix: &str, e: &mut E) -> Result<String, EntropyError> {
    let hi = e.try_u32()?;
    let lo = e.try_u32()?;
    Ok(format!("{prefix}{hi:08x}{lo:08x}"))
}

/// Day order: all-day events first, then by time, then creation order.
pub fn event_order(a: &Event, b: &Event) -> Ordering {
    let key = |e: &Event| (e.time.is_some(), e.time, e.seq);
    key(a).cmp(&key(b))
}

/// Task order: open before done, then High → Low, then creation order.
pub fn task_order(a: &Task, b: &Task) -> Ordering {
    (a.done, a.priority.rank(), a.seq).cmp(&(b.done, b.priority.rank(), b.seq))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entropy::testing::{Broken, Seq};

    fn d(y: i32, m: u8, day: u8) -> Date { Date::new(y, m, day).unwrap() }

    fn ev(date: Date, repeat: Repeat) -> Event {
        Event {
            version: 1,
            seq: 1,
            date,
            time: None,
            title: "x".into(),
            priority: Priority::Normal,
            repeat,
        }
    }

    #[test]
    fn one_off_occurs_once() {
        let e = ev(d(2026, 11, 20), Repeat::Never);
        assert!(e.occurs_on(d(2026, 11, 20)));
        assert!(!e.occurs_on(d(2026, 11, 21)));
        assert!(!e.occurs_on(d(2027, 11, 20)));
    }

    #[test]
    fn weekly_across_month_and_year() {
        let e = ev(d(2026, 12, 25), Repeat::Weekly);
        assert!(!e.occurs_on(d(2026, 12, 18)));
        assert!(e.occurs_on(d(2027, 1, 1)));
        assert!(e.occurs_on(d(2027, 1, 8)));
        assert!(!e.occurs_on(d(2027, 1, 9)));
        assert!(e.occurs_on(d(2028, 12, 22)));
    }

    #[test]
    fn monthly_on_31st_skips_short_months() {
        let e = ev(d(2026, 1, 31), Repeat::Monthly);
        assert!(e.occurs_on(d(2026, 3, 31)));
        assert!(!e.occurs_on(d(2026, 2, 28)));
        assert!(!e.occurs_on(d(2026, 4, 30)));
        assert!(!e.occurs_on(d(2025, 12, 31)));
    }

    #[test]
    fn yearly_leap_day_only_in_leap_years() {
        let e = ev(d(2024, 2, 29), Repeat::Yearly);
        assert!(!e.occurs_on(d(2025, 2, 28)));
        assert!(!e.occurs_on(d(2025, 3, 1)));
        assert!(e.occurs_on(d(2028, 2, 29)));
        assert!(!e.occurs_on(d(2100, 2, 28)));
    }

    #[test]
    fn daily_from_start() {
        let e = ev(d(2026, 11, 20), Repeat::Daily);
        assert!(!e.occurs_on(d(2026, 11, 19)));
        assert!(e.occurs_on(d(2026, 11, 20)));
        assert!(e.occurs_on(d(2030, 1, 1)));
    }

    #[test]
    fn time_steps_wrap() {
        let t = Time::new(23, 55).unwrap();
        assert_eq!(t.add_hours(1), Time::new(0, 55).unwrap());
        assert_eq!(Time::new(0, 0).unwrap().add_hours(-1), Time::new(23, 0).unwrap());
        assert_eq!(t.add_minutes(1, 5), Time::new(23, 0).unwrap());
        assert_eq!(Time::new(9, 0).unwrap().add_minutes(-1, 5), Time::new(9, 55).unwrap());
        assert_eq!(Time::new(9, 7).unwrap().add_minutes(1, 5), Time::new(9, 10).unwrap());
        assert_eq!(Time::new(9, 7).unwrap().add_minutes(-1, 5), Time::new(9, 5).unwrap());
        assert!(Time::new(24, 0).is_none());
        assert_eq!(Time::new(9, 5).unwrap().to_string(), "09:05");
    }

    #[test]
    fn event_ordering() {
        let mut a = ev(d(2026, 1, 1), Repeat::Never);
        a.time = Some(Time::new(9, 0).unwrap());
        a.seq = 1;
        let mut b = a.clone();
        b.time = None;
        b.seq = 5;
        let mut c = a.clone();
        c.time = Some(Time::new(8, 30).unwrap());
        c.seq = 9;
        let mut v = vec![a.clone(), b.clone(), c.clone()];
        v.sort_by(event_order);
        assert_eq!(v, vec![b, c, a]);
    }

    #[test]
    fn task_ordering() {
        let t = |seq, done, priority| Task { version: 1, seq, title: "t".into(), done, priority };
        let mut v = [t(1, true, Priority::High), t(2, false, Priority::Low), t(3, false, Priority::High), t(4, false, Priority::Low)];
        v.sort_by(task_order);
        let seqs: Vec<u64> = v.iter().map(|t| t.seq).collect();
        assert_eq!(seqs, vec![3, 2, 4, 1]);
    }

    #[test]
    fn records_round_trip_and_validate() {
        let mut e = ev(d(2024, 2, 29), Repeat::Yearly);
        e.time = Some(Time::new(7, 45).unwrap());
        assert_eq!(Event::from_json(&e.to_json()), Ok(e.clone()));
        let mut bad = e.clone();
        bad.title = "   ".into();
        assert_eq!(Event::from_json(&bad.to_json()), Err(RecordError::Invalid));
        bad = e.clone();
        bad.time = Some(Time { hour: 25, minute: 0 });
        assert_eq!(Event::from_json(&bad.to_json()), Err(RecordError::Invalid));
        bad = e.clone();
        bad.version = 3;
        assert_eq!(Event::from_json(&bad.to_json()), Err(RecordError::NewerVersion(3)));
        let t = Task { version: 1, seq: 2, title: "Call".into(), done: true, priority: Priority::Low };
        assert_eq!(Task::from_json(&t.to_json()), Ok(t));
        assert_eq!(Task::from_json(b"{"), Err(RecordError::Parse));
    }

    #[test]
    fn keys() {
        let k = new_key(EVENT_PREFIX, &mut Seq(vec![1, 2], 0)).unwrap();
        assert_eq!(k, "e.0000000100000002");
        assert!(is_event_key(&k));
        assert!(!is_task_key(&k));
        assert!(new_key(TASK_PREFIX, &mut Broken).is_err());
    }

    #[test]
    fn cycles() {
        assert_eq!(Priority::High.cycle(1), Priority::Low);
        assert_eq!(Priority::Low.cycle(-1), Priority::High);
        assert_eq!(Repeat::Yearly.cycle(1), Repeat::Never);
        assert_eq!(Repeat::Never.cycle(-1), Repeat::Yearly);
    }
}
