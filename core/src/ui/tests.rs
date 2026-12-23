use super::*;
use crate::entropy::testing::{Broken, Stuck, XorShift};

fn d(y: i32, m: u8, day: u8) -> Date { Date::new(y, m, day).unwrap() }

fn ui() -> Ui { Ui::new(Some(d(2026, 11, 20))) }

thread_local! {
    // One generator per test thread, so successive saves get distinct keys.
    static RNG: std::cell::RefCell<XorShift> = const { std::cell::RefCell::new(XorShift(0x2545_f491)) };
}

fn key(u: &mut Ui, i: Input) -> Effect { RNG.with(|r| u.on_key(i, &mut *r.borrow_mut())) }

fn typ(u: &mut Ui, s: &str) {
    for c in s.chars() {
        assert_eq!(key(u, Input::Char(c)), Effect::None);
    }
}

fn add_event(u: &mut Ui, title: &str) -> String {
    key(u, Input::Char('a'));
    typ(u, title);
    let Effect::Persist(k) = key(u, Input::F(1)) else { panic!("no persist: {}", u.status) };
    u.on_persisted(Ok(()));
    k
}

fn add_task(u: &mut Ui, title: &str) -> String {
    key(u, Input::Char('a'));
    typ(u, title);
    let Effect::Persist(k) = key(u, Input::Enter) else { panic!("no persist: {}", u.status) };
    u.on_persisted(Ok(()));
    k
}

fn task_titles(u: &Ui) -> Vec<&str> { u.tasks.iter().map(|t| t.task.title.as_str()).collect() }

#[test]
fn every_screen_exits_on_backspace_and_f4() {
    for back in [Input::Backspace, Input::F(4)] {
        let mut u = ui();
        assert_eq!(key(&mut u, back), Effect::Leave);
        // Event form (empty title) -> Day
        key(&mut u, Input::Char('a'));
        assert_eq!(u.screen, Screen::EventForm);
        key(&mut u, back);
        assert_eq!(u.screen, Screen::Day);
        // Month -> Day
        key(&mut u, Input::Char('m'));
        assert_eq!(u.screen, Screen::Month);
        key(&mut u, back);
        assert_eq!(u.screen, Screen::Day);
        // Tasks -> Day; task form -> Tasks
        key(&mut u, Input::Char('t'));
        key(&mut u, Input::Char('a'));
        assert_eq!(u.screen, Screen::TaskForm);
        key(&mut u, back);
        assert_eq!(u.screen, Screen::Tasks);
        add_task(&mut u, "x");
        key(&mut u, Input::Char('d'));
        assert_eq!(u.screen, Screen::ConfirmDelete);
        key(&mut u, back);
        assert_eq!(u.screen, Screen::Tasks);
        key(&mut u, back);
        assert_eq!(u.screen, Screen::Day);
        // Confirm (event) -> Day
        add_event(&mut u, "e");
        key(&mut u, Input::Char('d'));
        key(&mut u, back);
        assert_eq!(u.screen, Screen::Day);
    }
}

#[test]
fn f4_cancels_event_form_with_text_on_any_field() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, "Dentist");
    key(&mut u, Input::Down);
    key(&mut u, Input::F(4));
    assert_eq!((u.screen, u.event_form.title.as_str()), (Screen::EventForm, "Dentist"), "asks first");
    assert!(u.status.contains("F4 again"));
    key(&mut u, Input::Right); // changed my mind
    key(&mut u, Input::F(4));
    assert_eq!(u.screen, Screen::EventForm);
    key(&mut u, Input::F(4));
    assert_eq!(u.screen, Screen::Day);
    assert!(u.events.is_empty());
    // Nothing changed: nothing to ask.
    add_event(&mut u, "Lunch");
    key(&mut u, Input::Enter);
    key(&mut u, Input::Down);
    key(&mut u, Input::F(4));
    assert_eq!(u.screen, Screen::Day);
    // Tasks too.
    key(&mut u, Input::Char('t'));
    key(&mut u, Input::Char('a'));
    typ(&mut u, "x");
    key(&mut u, Input::F(4));
    assert_eq!(u.screen, Screen::TaskForm);
    key(&mut u, Input::F(4));
    assert_eq!(u.screen, Screen::Tasks);
}

#[test]
fn backspace_outside_the_title_loses_nothing() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, "Dentist");
    key(&mut u, Input::Down);
    key(&mut u, Input::Down);
    key(&mut u, Input::Backspace);
    assert_eq!((u.screen, u.event_form.field), (Screen::EventForm, EventField::Date));
    assert_eq!(u.event_form.title, "Dentist");
}

#[test]
fn times_can_be_typed_and_dates_moved_by_month() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, " Train ");
    key(&mut u, Input::Down);
    typ(&mut u, "]]");
    key(&mut u, Input::Down);
    key(&mut u, Input::Down);
    typ(&mut u, "17");
    key(&mut u, Input::Down);
    typ(&mut u, "09");
    typ(&mut u, "42");
    let Effect::Persist(_) = key(&mut u, Input::F(1)) else { panic!() };
    u.on_persisted(Ok(()));
    let e = &u.events[0].event;
    assert_eq!((e.time, e.date, e.title.as_str()), (Time::new(17, 42), d(2027, 1, 20), "Train"));
    for h in 0..24u8 {
        let t = Time { hour: 9, minute: 0 }.type_hour(h / 10).type_hour(h % 10);
        assert_eq!(t.hour, h);
    }
    for m in 0..60u8 {
        let t = Time { hour: 9, minute: 55 }.type_minute(m / 10).type_minute(m % 10);
        assert_eq!(t.minute, m);
    }
}

#[test]
fn today_moves_on_overnight() {
    let mut u = ui();
    u.set_today(Some(d(2026, 11, 21)));
    assert_eq!(u.date, d(2026, 11, 21));
    key(&mut u, Input::Right); // looking at another day: stay there
    u.set_today(Some(d(2026, 11, 25)));
    assert_eq!(u.date, d(2026, 11, 22));
}

/// Audit regression: arrows were Apple PUA codes, so hour, minute and
/// priority were unreachable and every event was 9:00 Normal.
#[test]
fn form_fields_reachable_and_editable() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, "Standup");
    key(&mut u, Input::Down); // Date
    key(&mut u, Input::Down); // All day
    key(&mut u, Input::Down); // Hour
    assert_eq!(u.event_form.field, EventField::Hour);
    key(&mut u, Input::Right);
    key(&mut u, Input::Down); // Minute
    key(&mut u, Input::Right);
    key(&mut u, Input::Right);
    key(&mut u, Input::Right);
    key(&mut u, Input::Down); // Priority
    key(&mut u, Input::Right);
    key(&mut u, Input::Down); // Repeat
    key(&mut u, Input::Right);
    key(&mut u, Input::Right);
    key(&mut u, Input::Down);
    assert_eq!(u.event_form.field, EventField::Save);
    let Effect::Persist(k) = key(&mut u, Input::Enter) else { panic!() };
    u.on_persisted(Ok(()));
    let e = &u.events.iter().find(|e| e.key == k).unwrap().event;
    assert_eq!(e.time, Time::new(10, 15));
    assert_eq!(e.priority, Priority::High);
    assert_eq!(e.repeat, Repeat::Weekly);
    assert_eq!(e.date, d(2026, 11, 20));
}

#[test]
fn all_day_skips_time_fields() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, "Holiday");
    key(&mut u, Input::Down);
    key(&mut u, Input::Down);
    key(&mut u, Input::Enter); // all day on
    key(&mut u, Input::Down);
    assert_eq!(u.event_form.field, EventField::Priority);
    key(&mut u, Input::Up);
    assert_eq!(u.event_form.field, EventField::AllDay);
    let Effect::Persist(k) = key(&mut u, Input::F(1)) else { panic!() };
    u.on_persisted(Ok(()));
    assert_eq!(u.events.iter().find(|e| e.key == k).unwrap().event.time, None);
}

/// Audit regression: editing to an empty title silently kept the old one.
#[test]
fn empty_title_is_refused() {
    let mut u = ui();
    let k = add_event(&mut u, "Lunch");
    key(&mut u, Input::Enter);
    assert_eq!(u.event_form.editing.as_deref(), Some(k.as_str()));
    for _ in 0..5 {
        key(&mut u, Input::Backspace);
    }
    typ(&mut u, "  ");
    assert_eq!(key(&mut u, Input::F(1)), Effect::None);
    assert_eq!(u.status, "Title required");
    assert_eq!(u.screen, Screen::EventForm);
    key(&mut u, Input::Char('t'));
    let mut u2 = ui();
    key(&mut u2, Input::Char('t'));
    key(&mut u2, Input::Char('a'));
    assert_eq!(key(&mut u2, Input::Enter), Effect::None);
    assert_eq!(u2.status, "Title required");
}

/// Audit regression (E0506): editing the selected event. Also: edits keep
/// the key and roll back if the write fails.
#[test]
fn edit_event_in_place_and_roll_back() {
    let mut u = ui();
    let k = add_event(&mut u, "Gym");
    key(&mut u, Input::Char('e'));
    typ(&mut u, "!");
    assert_eq!(key(&mut u, Input::F(1)), Effect::Persist(k.clone()));
    u.on_persisted(Ok(()));
    assert_eq!(u.events.len(), 1);
    assert_eq!(u.events[0].event.title, "Gym!");
    key(&mut u, Input::Char('e'));
    typ(&mut u, "?");
    key(&mut u, Input::F(1));
    // keys ignored while the write is outstanding
    assert_eq!(key(&mut u, Input::Char('a')), Effect::None);
    u.on_persisted(Err("io"));
    assert_eq!(u.events[0].event.title, "Gym!");
    assert_eq!(u.screen, Screen::EventForm);
    assert_eq!(u.event_form.title, "Gym!?");
}

#[test]
fn new_event_failure_removes_it() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, "X");
    key(&mut u, Input::F(1));
    u.on_persisted(Err("full"));
    assert!(u.events.is_empty());
    assert_eq!(u.status, "Not saved: full");
}

#[test]
fn trng_failure_saves_nothing() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, "X");
    assert_eq!(u.on_key(Input::F(1), &mut Broken), Effect::None);
    assert_eq!(u.status, "TRNG error: not saved");
    assert!(u.events.is_empty());
}

#[test]
fn moving_event_date_follows_it() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, "Trip");
    key(&mut u, Input::Down);
    for _ in 0..12 {
        key(&mut u, Input::Right);
    }
    key(&mut u, Input::F(1));
    u.on_persisted(Ok(()));
    assert_eq!(u.date, d(2026, 12, 2));
    assert_eq!(u.selected_event().unwrap().event.title, "Trip");
}

#[test]
fn day_events_sorted_and_recurring_shown() {
    let mut u = ui();
    let ev = |seq, date, time: Option<Time>, title: &str, repeat| EventEntry {
        key: format!("e.{seq:016x}"),
        event: Event { version: 1, seq, date, time, title: title.into(), priority: Priority::Normal, repeat },
    };
    u.set_records(
        vec![
            ev(1, d(2026, 11, 20), Time::new(14, 0), "late", Repeat::Never),
            ev(2, d(2026, 11, 20), None, "allday", Repeat::Never),
            ev(3, d(2026, 11, 6), Time::new(9, 0), "biweekly?", Repeat::Weekly),
            ev(4, d(2026, 11, 21), None, "tomorrow", Repeat::Never),
            ev(5, d(2025, 11, 20), None, "birthday", Repeat::Yearly),
        ],
        vec![],
        1,
    );
    let titles: Vec<&str> = u.day_events().iter().map(|&i| u.events[i].event.title.as_str()).collect();
    assert_eq!(titles, vec!["allday", "birthday", "biweekly?", "late"]);
    assert_eq!(u.unreadable, 1);
    key(&mut u, Input::Right);
    assert_eq!(u.day_events().len(), 1);
}

/// Audit regression: after toggling, the cursor stayed on the old index, so
/// Enter twice toggled two different tasks.
#[test]
fn toggling_a_task_keeps_cursor_on_it() {
    let mut u = ui();
    key(&mut u, Input::Char('t'));
    add_task(&mut u, "a");
    add_task(&mut u, "b");
    add_task(&mut u, "c");
    assert_eq!(task_titles(&u), vec!["a", "b", "c"]);
    u.task_cursor = 0;
    let Effect::Persist(k) = key(&mut u, Input::Enter) else { panic!() };
    u.on_persisted(Ok(()));
    assert_eq!(task_titles(&u), vec!["b", "c", "a"]);
    assert_eq!(u.selected_task().unwrap().key, k);
    key(&mut u, Input::Enter);
    u.on_persisted(Ok(()));
    assert_eq!(task_titles(&u), vec!["a", "b", "c"]);
    assert!(u.tasks.iter().all(|t| !t.task.done));
}

#[test]
fn priority_change_follows_and_rolls_back() {
    let mut u = ui();
    key(&mut u, Input::Char('t'));
    add_task(&mut u, "a");
    add_task(&mut u, "b");
    u.task_cursor = 1;
    key(&mut u, Input::Char('p')); // Normal -> High, moves to top
    assert_eq!(task_titles(&u), vec!["b", "a"]);
    assert_eq!(u.task_cursor, 0);
    u.on_persisted(Err("io"));
    assert_eq!(task_titles(&u), vec!["a", "b"]);
    assert_eq!(u.selected_task().unwrap().task.title, "b");
    assert_eq!(u.screen, Screen::Tasks);
}

/// Audit regression: cancelling a task delete dropped you into the day view.
#[test]
fn cancel_delete_returns_to_origin() {
    let mut u = ui();
    key(&mut u, Input::Char('t'));
    add_task(&mut u, "a");
    key(&mut u, Input::Char('d'));
    assert_eq!(u.delete_title(), Some("a"));
    key(&mut u, Input::Char('n'));
    assert_eq!(u.screen, Screen::Tasks);
}

#[test]
fn delete_waits_for_storage() {
    let mut u = ui();
    key(&mut u, Input::Char('t'));
    let k = add_task(&mut u, "a");
    key(&mut u, Input::Char('d'));
    assert_eq!(key(&mut u, Input::Char('y')), Effect::Delete(k.clone()));
    u.on_delete_failed("io");
    assert_eq!(u.tasks.len(), 1);
    key(&mut u, Input::Char('d'));
    key(&mut u, Input::Char('y'));
    u.on_deleted(&k);
    assert!(u.tasks.is_empty());
    assert_eq!(u.screen, Screen::Tasks);
    assert_eq!(u.status, "Deleted");
}

/// Audit regression: in the month view Back and Enter both committed the cursor.
#[test]
fn month_back_keeps_date_enter_commits() {
    let mut u = ui();
    key(&mut u, Input::Char('m'));
    key(&mut u, Input::Down);
    key(&mut u, Input::Right);
    assert_eq!(u.month_cursor, d(2026, 11, 28));
    key(&mut u, Input::Backspace);
    assert_eq!(u.date, d(2026, 11, 20));
    key(&mut u, Input::Char('m'));
    key(&mut u, Input::Down);
    key(&mut u, Input::Down);
    assert_eq!(u.month_cursor, d(2026, 12, 4)); // crosses the month boundary
    key(&mut u, Input::Enter);
    assert_eq!(u.date, d(2026, 12, 4));
    assert_eq!(u.screen, Screen::Day);
}

#[test]
fn month_paging_clamps_day() {
    let mut u = Ui::new(Some(d(2026, 1, 31)));
    key(&mut u, Input::Char('m'));
    key(&mut u, Input::Char(']'));
    assert_eq!(u.month_cursor, d(2026, 2, 28));
    key(&mut u, Input::Char('['));
    key(&mut u, Input::Char('['));
    assert_eq!(u.month_cursor, d(2025, 12, 28));
    key(&mut u, Input::Char('n'));
    assert_eq!(u.month_cursor, d(2026, 1, 31));
}

#[test]
fn day_navigation_crosses_year_and_leap_day() {
    let mut u = Ui::new(Some(d(2024, 2, 28)));
    key(&mut u, Input::Right);
    assert_eq!(u.date, d(2024, 2, 29));
    key(&mut u, Input::Right);
    assert_eq!(u.date, d(2024, 3, 1));
    let mut u = Ui::new(Some(d(2026, 12, 31)));
    key(&mut u, Input::Right);
    assert_eq!(u.date, d(2027, 1, 1));
    key(&mut u, Input::Char('n'));
    assert_eq!(u.date, d(2026, 12, 31));
}

/// Audit regression: the planner always opened on 2026-01-01. With a clock
/// it opens on today; without one, on the last date viewed.
#[test]
fn start_date_from_clock_or_saved_view() {
    let mut u = ui();
    u.set_saved_view(Some(ViewState { version: 1, date: d(2025, 5, 5) }));
    assert_eq!(u.date, d(2026, 11, 20));

    let mut u = Ui::new(None);
    assert_eq!(u.date, FALLBACK_DATE);
    u.set_saved_view(Some(ViewState { version: 1, date: d(2025, 5, 5) }));
    assert_eq!(u.date, d(2025, 5, 5));
    assert_eq!(u.view_to_save(), None);
    key(&mut u, Input::Right);
    let v = u.view_to_save().unwrap();
    assert_eq!(v.date, d(2025, 5, 6));
    u.on_view_saved(v);
    assert_eq!(u.view_to_save(), None);
    key(&mut u, Input::Char('n'));
    assert_eq!(u.status, "Clock not set");
    u.set_today(Some(d(2026, 11, 20)));
    assert_eq!(u.date, d(2026, 11, 20));
}

#[test]
fn reload_drops_in_progress_form() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, "secret");
    u.set_records(vec![], vec![], 0);
    assert_eq!(u.screen, Screen::Day);
    assert!(u.event_form.title.is_empty());
}

#[test]
fn seq_derived_from_all_records() {
    let mut u = ui();
    u.set_records(
        vec![],
        vec![TaskEntry {
            key: "k.0000000000000001".into(),
            task: Task { version: 1, seq: 99, title: "old".into(), done: false, priority: Priority::Low },
        }],
        0,
    );
    let k = add_event(&mut u, "new");
    assert_eq!(u.events.iter().find(|e| e.key == k).unwrap().event.seq, 100);
}

#[test]
fn title_limit_counts_characters() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, &"ü".repeat(60));
    assert_eq!(u.event_form.title.chars().count(), MAX_TITLE);
}

#[test]
fn delete_of_repeating_event_is_flagged() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, "Weekly");
    for _ in 0..6 {
        key(&mut u, Input::Down);
    }
    key(&mut u, Input::Right);
    key(&mut u, Input::F(1));
    u.on_persisted(Ok(()));
    key(&mut u, Input::Char('d'));
    assert!(u.delete_is_repeating());
}

#[test]
fn stuck_trng_never_overwrites_a_record() {
    let mut u = ui();
    key(&mut u, Input::Char('t'));
    key(&mut u, Input::Char('a'));
    typ(&mut u, "one");
    assert!(matches!(u.on_key(Input::Enter, &mut Stuck(5)), Effect::Persist(_)));
    u.on_persisted(Ok(()));
    key(&mut u, Input::Char('a'));
    typ(&mut u, "two");
    assert_eq!(u.on_key(Input::Enter, &mut Stuck(5)), Effect::None);
    assert_eq!(u.status, "TRNG error: not saved");
    assert_eq!(u.tasks.len(), 1);
}

fn event(date: Date, title: &str, repeat: Repeat) -> Event {
    Event { version: 1, seq: 1, date, time: None, title: title.into(), priority: Priority::Normal, repeat }
}

/// Against `occurs_on`, a day at a time, over month ends and leap days.
#[test]
fn next_time_matches_a_day_by_day_scan() {
    for start in [d(2024, 2, 29), d(2026, 1, 31), d(2026, 12, 30), d(2026, 11, 20)] {
        for repeat in [Repeat::Daily, Repeat::Weekly, Repeat::Monthly, Repeat::Yearly] {
            let e = event(start, "x", repeat);
            for n in (0..1600).step_by(7) {
                let from = start.add_days(n - 40);
                let slow = (0..3000).map(|i| from.add_days(i)).find(|&x| e.occurs_on(x)).unwrap();
                assert_eq!(e.next_from(from), slow, "{start} {repeat:?} from {from}");
            }
        }
    }
    // 2100 is not a leap year.
    assert_eq!(event(d(2024, 2, 29), "x", Repeat::Yearly).next_from(d(2096, 3, 1)), d(2104, 2, 29));
    assert_eq!(event(d(2026, 1, 1), "x", Repeat::Never).next_from(d(2027, 1, 1)), d(2026, 1, 1));
}

#[test]
fn search_finds_events_and_tasks() {
    let mut u = ui(); // today is 20 November 2026
    let e = |k: &str, e: Event| EventEntry { key: k.into(), event: e };
    u.set_records(
        vec![
            e("old", event(d(2026, 11, 2), "Dentist", Repeat::Never)),
            e("new", event(d(2026, 12, 2), "Dentist again", Repeat::Never)),
            e("tea", event(d(2026, 11, 2), "Tea with a dentist", Repeat::Weekly)),
        ],
        vec![],
        0,
    );
    key(&mut u, Input::Char('t'));
    add_task(&mut u, "Ring the DENTIST");
    key(&mut u, Input::Char('s'));
    assert_eq!(u.hits.len(), 2, "nothing typed: what is coming");
    typ(&mut u, "dent");
    let days: Vec<Option<Date>> = u.hits.iter().map(|h| if let Hit::Event(_, x) = h { Some(*x) } else { None }).collect();
    assert_eq!(days, [Some(d(2026, 11, 23)), Some(d(2026, 12, 2)), Some(d(2026, 11, 2)), None]);
    key(&mut u, Input::Down);
    key(&mut u, Input::Enter);
    assert_eq!((u.screen, u.date), (Screen::Day, d(2026, 12, 2)));
    key(&mut u, Input::Char('/'));
    typ(&mut u, "ring");
    key(&mut u, Input::Enter);
    assert_eq!(u.screen, Screen::Tasks);
    key(&mut u, Input::Char('s'));
    typ(&mut u, "zz");
    key(&mut u, Input::Enter);
    assert_eq!(u.screen, Screen::Search, "nothing found, nothing to open");
    for _ in 0..3 {
        key(&mut u, Input::Backspace);
    }
    assert_eq!(u.screen, Screen::Tasks, "back where it was opened");
}

#[test]
fn week_view_moves_and_opens() {
    let mut u = ui(); // a Friday
    key(&mut u, Input::Char('w'));
    assert_eq!((u.screen, u.week_start()), (Screen::Week, d(2026, 11, 16)));
    key(&mut u, Input::Down);
    key(&mut u, Input::Down);
    assert_eq!(u.week_start(), d(2026, 11, 16));
    key(&mut u, Input::Down);
    assert_eq!(u.week_start(), d(2026, 11, 23));
    for _ in 0..6 {
        key(&mut u, Input::Right);
    }
    assert_eq!(u.month_cursor, d(2027, 1, 4));
    key(&mut u, Input::Char('a'));
    assert_eq!((u.screen, u.event_form.date), (Screen::EventForm, d(2027, 1, 4)));
    key(&mut u, Input::F(4));
    assert_eq!((u.screen, u.date), (Screen::Day, d(2027, 1, 4)));
    key(&mut u, Input::Char('w'));
    key(&mut u, Input::Char('n'));
    key(&mut u, Input::Enter);
    assert_eq!((u.screen, u.date), (Screen::Day, d(2026, 11, 20)));
    key(&mut u, Input::F(1));
    assert_eq!(u.screen, Screen::Help);
    key(&mut u, Input::Backspace);
    assert_eq!(u.screen, Screen::Day);
}

#[test]
fn putting_off_and_planning_a_task() {
    let mut u = ui();
    let k = add_event(&mut u, "Paint");
    assert_eq!(key(&mut u, Input::Char('p')), Effect::Persist(k.clone()));
    assert!(u.day_events().is_empty());
    u.on_persisted(Err("full"));
    assert_eq!(u.day_events().len(), 1, "back again when it can't be saved");
    key(&mut u, Input::Char('p'));
    u.on_persisted(Ok(()));
    assert_eq!(u.events[0].event.date, d(2026, 11, 21));
    u.events[0].event.repeat = Repeat::Daily;
    key(&mut u, Input::Right);
    assert_eq!(key(&mut u, Input::Char('p')), Effect::None);
    key(&mut u, Input::Char('t'));
    add_task(&mut u, "Hang it");
    key(&mut u, Input::Char('t'));
    assert_eq!((u.screen, u.event_form.title.as_str()), (Screen::EventForm, "Hang it"));
    let Effect::Persist(_) = key(&mut u, Input::F(1)) else { panic!() };
    u.on_persisted(Ok(()));
    assert_eq!((u.events.len(), u.tasks.len()), (2, 1));
}

#[test]
fn damaged_records_never_panic() {
    let whole = event(d(2028, 2, 29), "é\"}{", Repeat::Yearly).to_json();
    let mut tail = whole.clone();
    tail.extend_from_slice(b":2}}");
    assert!(Event::from_json(&tail).is_ok(), "stale bytes after a record are ignored");
    for i in 0..whole.len() {
        assert!(Event::from_json(&whole[..i]).is_err());
        for bad in 0..=255 {
            let mut b = whole.clone();
            b[i] = bad;
            if let Ok(e) = Event::from_json(&b) {
                assert!(e.date.is_valid() && e.occurs_on(e.date));
                e.next_from(d(9999, 12, 31));
            }
        }
    }
}

/// Random keys with writes that fail now and then: no panic, the cursors
/// stay on something, and nothing half-saved stays in memory.
#[test]
fn random_keys() {
    let mut u = ui();
    let mut saved: std::collections::BTreeMap<String, Vec<u8>> = Default::default();
    let mut s = 7u32;
    let mut r = |n: u32| {
        s = s.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (s >> 8) % n
    };
    let letters: Vec<char> = "aedtmnwps/y[]x 19".chars().collect();
    for i in 0..60_000 {
        let k = match r(12) {
            0 => Input::Up,
            1 => Input::Down,
            2 => Input::Left,
            3 => Input::Right,
            4 | 5 => Input::Enter,
            6 => Input::Backspace,
            7 => Input::F(1 + r(4) as u8),
            _ => Input::Char(letters[r(letters.len() as u32) as usize]),
        };
        let ok = r(4) > 0;
        match key(&mut u, k) {
            Effect::Persist(k) if ok => {
                saved.insert(k.clone(), u.record_json(&k).unwrap());
                u.on_persisted(Ok(()));
            }
            Effect::Persist(_) => u.on_persisted(Err("full")),
            Effect::Delete(k) if ok => {
                saved.remove(&skips_key(&k));
                saved.remove(&k);
                u.on_deleted(&k);
            }
            Effect::DeleteAll(all) => {
                for k in all.iter().take(if ok { all.len() } else { 1 }) {
                    saved.remove(k);
                    u.on_deleted(k);
                }
            }
            Effect::Delete(_) => u.on_delete_failed("busy"),
            _ => {}
        }
        assert!(u.date.is_valid() && u.month_cursor.is_valid());
        assert!(u.day_cursor == 0 || u.day_cursor < u.day_events().len());
        assert!(u.task_cursor == 0 || u.task_cursor < u.tasks.len());
        if i % 500 == 0 {
            assert_eq!(u.events.len() + u.tasks.len() + u.skips.len(), saved.len());
            assert!(saved.iter().all(|(k, v)| u.record_json(k).as_ref() == Some(v)));
        }
    }
    assert!(saved.len() > 20);
}

/// Add "band" on Mondays from 23 November 2026 and show the second one.
fn band() -> (Ui, String) {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, "band mon 19:00 weekly");
    assert_eq!(u.understood().unwrap().title, "band");
    let Effect::Persist(k) = key(&mut u, Input::F(1)) else { panic!() };
    u.on_persisted(Ok(()));
    assert_eq!((u.date, u.day_events().len()), (d(2026, 11, 23), 1));
    let e = &u.events[0].event;
    assert_eq!((e.title.as_str(), e.time, e.repeat), ("band", Time::new(19, 0), Repeat::Weekly));
    for _ in 0..7 {
        key(&mut u, Input::Right);
    }
    (u, k)
}

fn on(u: &Ui, days: &[u8]) -> Vec<usize> { days.iter().map(|&n| u.events_on(if n > 20 { d(2026, 11, n) } else { d(2026, 12, n) }).len()).collect() }

#[test]
fn one_time_can_be_taken_out_of_many() {
    let (mut u, k) = band();
    assert_eq!(on(&u, &[23, 30, 7, 14]), [1, 1, 1, 1]);
    key(&mut u, Input::Char('d'));
    let x = skips_key(&k);
    assert_eq!(key(&mut u, Input::Char('j')), Effect::Persist(x.clone()));
    let saved = u.record_json(&x).unwrap();
    // A failed write puts the day back.
    u.on_persisted(Err("full"));
    assert_eq!((on(&u, &[23, 30, 7]), u.status.as_str()), (vec![1, 1, 1], "Not saved: full"));
    key(&mut u, Input::Char('d'));
    key(&mut u, Input::Char('j'));
    u.on_persisted(Ok(()));
    assert_eq!((on(&u, &[23, 30, 7]), u.screen), (vec![1, 0, 1], Screen::Day));
    // The same after a restart; without the second record it is whole again.
    let mut again = ui();
    again.set_skips(vec![(k.clone(), Skips::from_json(&saved).ok())]);
    again.set_records(u.events.clone(), vec![], 0);
    assert_eq!(on(&again, &[23, 30, 7]), [1, 0, 1]);
    // Search names a day on which it happens.
    again.set_today(Some(d(2026, 11, 24)));
    key(&mut again, Input::Char('s'));
    assert_eq!(again.hits, [Hit::Event(k, d(2026, 12, 7))]);
}

#[test]
fn a_repetition_can_end() {
    let (mut u, k) = band();
    key(&mut u, Input::Char('d'));
    assert_eq!(key(&mut u, Input::Char('e')), Effect::Persist(skips_key(&k)));
    u.on_persisted(Ok(()));
    assert_eq!(on(&u, &[23, 30, 7, 14]), [1, 0, 0, 0]);
    u.set_today(Some(d(2026, 12, 1)));
    key(&mut u, Input::Char('s'));
    assert!(u.hits.is_empty(), "nothing is coming: {:?}", u.hits);
    key(&mut u, Input::F(4));
    // Ending it on its first day leaves nothing, so it goes.
    u.go_to(d(2026, 11, 23));
    key(&mut u, Input::Char('d'));
    assert_eq!(key(&mut u, Input::Char('e')), Effect::Delete(k.clone()));
    u.on_deleted(&k);
    assert!(u.events.is_empty() && u.skips.is_empty());
}

/// Moving the event to other days must not leave it hidden by the old ones.
#[test]
fn a_changed_event_forgets_what_was_taken_out() {
    let (mut u, _) = band();
    key(&mut u, Input::Char('d'));
    key(&mut u, Input::Char('e'));
    u.on_persisted(Ok(()));
    u.go_to(d(2026, 11, 23));
    keys(&mut u, &[Input::Enter, Input::Down, Input::Right, Input::F(1)]);
    u.on_persisted(Ok(()));
    assert_eq!(on(&u, &[23, 24, 30, 1, 8]), [0, 1, 0, 1, 1]);
}

fn keys(u: &mut Ui, all: &[Input]) {
    for &i in all {
        key(u, i);
    }
}

#[test]
fn skips_of_a_newer_version_are_left_alone() {
    let (mut u, k) = band();
    let newer = Skips::from_json(br#"{"version":2,"other":1}"#);
    assert!(newer.is_err() && Skips::from_json(b"{\"version\":1").is_err() && Skips::from_json(b"").is_err());
    u.set_skips(vec![(k, newer.ok())]);
    key(&mut u, Input::Char('d'));
    assert_eq!(key(&mut u, Input::Char('j')), Effect::None);
    assert_eq!(on(&u, &[23, 30]), [1, 1]);
}

#[test]
fn what_was_understood_shows_and_can_be_changed() {
    let mut u = ui();
    key(&mut u, Input::Char('a'));
    typ(&mut u, "trip 3 dec");
    assert_eq!(u.understood().unwrap().date, Some(d(2026, 12, 3)));
    key(&mut u, Input::Enter);
    let f = &u.event_form;
    assert_eq!((f.title.as_str(), f.date, f.all_day, f.field), ("trip", d(2026, 12, 3), true, EventField::Date));
    key(&mut u, Input::Right);
    key(&mut u, Input::F(1));
    u.on_persisted(Ok(()));
    assert_eq!(u.date, d(2026, 12, 4));
    // An old title is never read that way.
    key(&mut u, Input::Enter);
    typ(&mut u, " fri");
    assert!(u.understood().is_none());
    key(&mut u, Input::F(1));
    assert_eq!(u.events[0].event.title, "trip fri");
}

#[test]
fn finished_tasks_can_be_cleared() {
    let mut u = ui();
    key(&mut u, Input::Char('t'));
    key(&mut u, Input::Char('c'));
    assert_eq!(u.screen, Screen::Tasks);
    let keys: Vec<String> = ["a", "b", "c"].iter().map(|t| add_task(&mut u, t)).collect();
    for k in &keys[..2] {
        u.sort_tasks_following(k);
        key(&mut u, Input::Enter);
        u.on_persisted(Ok(()));
    }
    key(&mut u, Input::Char('c'));
    key(&mut u, Input::Char('n'));
    assert_eq!((u.tasks.len(), u.screen), (3, Screen::Tasks));
    key(&mut u, Input::Char('c'));
    assert_eq!(key(&mut u, Input::Char('y')), Effect::DeleteAll(keys[..2].to_vec()));
    for k in &keys[..2] {
        u.on_deleted(k);
    }
    assert_eq!((task_titles(&u), u.screen), (vec!["c"], Screen::Tasks));
}

#[test]
fn the_next_thing_today() {
    let mut u = ui();
    for t in ["b 13:15", "a 9:00", "all today", "c 13:15 tomorrow"] {
        key(&mut u, Input::Char('a'));
        typ(&mut u, t);
        key(&mut u, Input::F(1));
        u.on_persisted(Ok(()));
    }
    let next = |m| u.next_up(m).map(|(i, w)| (u.events[i].event.title.as_str(), w));
    assert_eq!((next(0), next(540), next(541), next(800)), (Some(("a", 540)), Some(("a", 0)), Some(("b", 254)), None));
}
