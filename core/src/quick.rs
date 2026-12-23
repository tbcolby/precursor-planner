//! "Lunch with Otto fri 13:15": a day, a time and a repetition at the end of a
//! title, so that adding something is one line. Only words at the very end
//! count, and only in a new event; the form shows what was understood.

use crate::date::Date;
use crate::planner::{Repeat, Time};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quick {
    pub title: String,
    pub date: Option<Date>,
    pub time: Option<Time>,
    pub repeat: Option<Repeat>,
}

const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
const MONTHS: [&str; 12] = [
    "january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december",
];

/// `fri`, `friday`; at least three letters.
fn named(list: &[&str], w: &str) -> Option<usize> { list.iter().position(|n| w.len() >= 3 && n.starts_with(w)) }

/// `14:30`, `9:05`, `2pm`, `2:30pm`.
fn time(w: &str) -> Option<Time> {
    let (digits, half) = match (w.strip_suffix("am"), w.strip_suffix("pm")) {
        (Some(d), _) => (d, Some(0)),
        (_, Some(d)) => (d, Some(12)),
        _ => (w, None),
    };
    let (h, m) = match digits.split_once(':') {
        Some((h, m)) if m.len() == 2 => (h, m),
        None if half.is_some() => (digits, "0"),
        _ => return None,
    };
    if h.is_empty() || h.len() > 2 || !(h.bytes().chain(m.bytes())).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m): (u8, u8) = (h.parse().ok()?, m.parse().ok()?);
    match half {
        None => Time::new(h, m),
        Some(add) if (1..=12).contains(&h) => Time::new(h % 12 + add, m),
        Some(_) => None,
    }
}

/// Read the end of `text`. `today` is where "tomorrow" and "fri" count from.
pub fn parse(text: &str, today: Date) -> Quick {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    let mut q = Quick { title: String::new(), date: None, time: None, repeat: None };
    // The first word is always title.
    while words.len() > 1 {
        let w = words[words.len() - 1].to_lowercase();
        let before = words[words.len() - 2].to_lowercase();
        let repeat = match w.as_str() {
            "daily" => Some(Repeat::Daily),
            "weekly" => Some(Repeat::Weekly),
            "monthly" => Some(Repeat::Monthly),
            "yearly" => Some(Repeat::Yearly),
            _ => None,
        };
        // "24 dec" or "dec 24": the next one there is.
        let number = |s: &str| s.parse::<u8>().ok().filter(|_| s.len() <= 2);
        let month_day = match (number(&before), named(&MONTHS, &w), named(&MONTHS, &before), number(&w)) {
            (Some(d), Some(m), _, _) | (_, _, Some(m), Some(d)) => {
                (0..=8).filter_map(|y| Date::new(today.year + y, m as u8 + 1, d)).find(|&x| x >= today)
            }
            _ => None,
        };
        let day = match w.as_str() {
            "today" => Some(today),
            "tomorrow" => Some(today.add_days(1)),
            _ => named(&DAYS, &w).map(|n| today.add_days((n as i64 - today.weekday() as i64 - 1).rem_euclid(7) + 1)),
        };
        let used = if repeat.is_some() && q.repeat.is_none() {
            q.repeat = repeat;
            1
        } else if q.time.is_none() && time(&w).is_some() {
            q.time = time(&w);
            1
        } else if q.date.is_none() && month_day.is_some() && words.len() > 2 {
            q.date = month_day;
            2
        } else if q.date.is_none() && day.is_some() {
            q.date = day;
            1
        } else if matches!(w.as_str(), "at" | "on") && (q.date.is_some() || q.time.is_some()) {
            // "Lunch on fri at 13:15"
            1
        } else {
            break;
        };
        words.truncate(words.len() - used);
    }
    q.title = words.join(" ");
    q
}

impl Quick {
    /// Was there more than a title?
    pub fn is_more(&self) -> bool { self.date.is_some() || self.time.is_some() || self.repeat.is_some() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Friday.
    fn today() -> Date { Date::new(2026, 11, 20).unwrap() }

    fn p(s: &str) -> (String, Option<String>, Option<String>, Option<Repeat>) {
        let q = parse(s, today());
        (q.title, q.date.map(|d| format!("{}-{:02}-{:02}", d.year, d.month, d.day)), q.time.map(|t| t.to_string()), q.repeat)
    }

    fn is(s: &str, title: &str, date: Option<&str>, time: Option<&str>) {
        let (t, d, h, _) = p(s);
        assert_eq!((t.as_str(), d.as_deref(), h.as_deref()), (title, date, time), "{s}");
    }

    #[test]
    fn days_and_times_at_the_end() {
        is("Lunch with Otto tue 13:15", "Lunch with Otto", Some("2026-11-24"), Some("13:15"));
        is("Lunch 13:15 Tuesday", "Lunch", Some("2026-11-24"), Some("13:15"));
        is("Call home tomorrow at 9am", "Call home", Some("2026-11-21"), Some("09:00"));
        is("Lunch on tue at 13:15", "Lunch", Some("2026-11-24"), Some("13:15"));
        is("Dentist 3 dec 2:30pm", "Dentist", Some("2026-12-03"), Some("14:30"));
        is("Dentist jan 5", "Dentist", Some("2027-01-05"), None);
        is("Party fri", "Party", Some("2026-11-27"), None);
        is("Night 12am today", "Night", Some("2026-11-20"), Some("00:00"));
        is("Noon 12pm", "Noon", None, Some("12:00"));
        assert_eq!(p("Band mon 19:00 weekly").3, Some(Repeat::Weekly));
        is("Leap 29 feb", "Leap", Some("2028-02-29"), None);
    }

    #[test]
    fn ordinary_titles_stay_as_they_are() {
        for s in ["Friday", "Buy 12 eggs", "Read chapter 5", "Room 1430", "Meet at 25:00", "Sun cream", "Flight BA 12", "13:15", "Pay 30 feb", "May", "Mo", "x 1:2pm", "é 99"] {
            is(s, s, None, None);
        }
    }

    #[test]
    fn nothing_makes_it_fail() {
        let mut x = 9u32;
        let bits = ["mon", "at", "12", "pm", "9:3", "dec", "31", "\u{e9}", "weekly", "24:00", "on", " ", "am", ":", "7am"];
        for _ in 0..20_000 {
            let s: String = (0..6).map(|_| { x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); bits[(x >> 9) as usize % bits.len()] }).collect::<Vec<_>>().join(if x & 256 == 0 { " " } else { "" });
            let q = parse(&s, today());
            assert_eq!(q.title.is_empty(), s.trim().is_empty(), "{s}");
            assert!(q.date.is_none_or(|d| d.is_valid() && d >= today()));
        }
    }
}
