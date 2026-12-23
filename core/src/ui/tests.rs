use super::*;
use crate::entropy::testing::{Broken, Stuck, XorShift};

fn d(y: i32, m: u8, day: u8) -> Date { Date::new(y, m, day).unwrap() }

fn ui() -> Ui { Ui::new(Some(d(2026, 11, 20))) }

thread_local! {
    // One generator per test thread, so successive saves get distinct keys.
    static RNG: std::cell::RefCell<XorShift> = std::cell::RefCell::new(XorShift(0x2545_f491));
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
