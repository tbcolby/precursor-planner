//! Screen state machine. Pure: the app crate maps device keys to [`Input`],
//! performs the returned [`Effect`] against the PDDB, reports back with
//! `on_persisted` / `on_deleted` / `on_delete_failed`, and draws the state.
//!
//! Every screen leaves on Backspace or F4 (the menu key `∴` never reaches
//! apps). On text fields Backspace deletes a character and cancels only once
//! the field is empty; F4 cancels, asking for a second press if something was
//! typed or changed.

use serde::{Deserialize, Serialize};

use crate::date::{weekday_name, Date};
use crate::entropy::Entropy;
use crate::planner::{
    event_of_skips, event_order, is_skips_key, new_key, skips_key, task_order, Event, Priority, Repeat, Skips, Task, Time,
    EVENT_PREFIX, MAX_TITLE, RECORD_VERSION, TASK_PREFIX,
};
use crate::quick::{self, Quick};

/// Date shown when the clock isn't set and no date was saved.
pub const FALLBACK_DATE: Date = Date { year: 2026, month: 1, day: 1 };
/// Minute field step.
pub const MINUTE_STEP: u8 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Backspace,
    F(u8),
    Char(char),
}

impl Input {
    fn is_back(self) -> bool { matches!(self, Input::Backspace | Input::F(4)) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Day,
    Month,
    Tasks,
    EventForm,
    TaskForm,
    ConfirmDelete,
    Week,
    /// Search as you type; with nothing typed, all that is coming.
    Search,
    Help,
}

/// Something a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    /// An event and the day it next happens (or happened).
    Event(String, Date),
    Task(String),
}

/// Longest search text.
const MAX_QUERY: usize = 30;

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    Leave,
    /// Write the record with this key (`Ui::record_json`), then call `on_persisted`.
    Persist(String),
    /// Delete this PDDB key, then call `on_deleted` / `on_delete_failed`.
    Delete(String),
    /// Delete all of these, reporting each like `Delete`.
    DeleteAll(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventEntry {
    pub key: String,
    pub event: Event,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEntry {
    pub key: String,
    pub task: Task,
}

/// The last date the user looked at, used to reopen there when the clock
/// isn't set (stored under the `view` key).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewState {
    pub version: u32,
    pub date: Date,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventField {
    Title,
    Date,
    AllDay,
    Hour,
    Minute,
    Priority,
    Repeat,
    Save,
}

pub const EVENT_FIELDS: [EventField; 8] = [
    EventField::Title,
    EventField::Date,
    EventField::AllDay,
    EventField::Hour,
    EventField::Minute,
    EventField::Priority,
    EventField::Repeat,
    EventField::Save,
];

impl EventField {
    pub fn label(self) -> &'static str {
        match self {
            EventField::Title => "Title",
            EventField::Date => "Date",
            EventField::AllDay => "All day",
            EventField::Hour => "Hour",
            EventField::Minute => "Minute",
            EventField::Priority => "Priority",
            EventField::Repeat => "Repeat",
            EventField::Save => "[ Save ]",
        }
    }

    fn index(self) -> usize { EVENT_FIELDS.iter().position(|&f| f == self).unwrap_or(0) }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventForm {
    pub editing: Option<String>,
    pub title: String,
    pub date: Date,
    pub all_day: bool,
    pub time: Time,
    pub priority: Priority,
    pub repeat: Repeat,
    pub field: EventField,
}

impl EventForm {
    fn new(date: Date) -> Self {
        EventForm {
            editing: None,
            title: String::new(),
            date,
            all_day: false,
            time: Time { hour: 9, minute: 0 },
            priority: Priority::Normal,
            repeat: Repeat::Never,
            field: EventField::Title,
        }
    }

    /// Hour and minute are skipped while the event is all-day.
    pub fn field_active(&self, f: EventField) -> bool {
        !(self.all_day && matches!(f, EventField::Hour | EventField::Minute))
    }

    fn step_field(&mut self, d: isize) {
        let mut i = self.field.index() as isize;
        loop {
            i += d;
            if i < 0 || i >= EVENT_FIELDS.len() as isize {
                return;
            }
            if self.field_active(EVENT_FIELDS[i as usize]) {
                self.field = EVENT_FIELDS[i as usize];
                return;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TaskForm {
    pub editing: Option<String>,
    pub title: String,
}

enum Record {
    Event(EventEntry),
    Task(TaskEntry),
    /// What was skipped of the event with this key before.
    Skips(String, Option<Skips>),
}

struct Pending {
    /// Key just created (`None` = an existing record was changed).
    created: Option<String>,
    /// Previous version of a changed record.
    old: Option<Record>,
    /// Screen to reopen if the write fails (a form, with input intact).
    reopen: Option<Screen>,
}

pub struct Ui {
    pub screen: Screen,
    pub events: Vec<EventEntry>,
    /// Sorted with [`task_order`].
    pub tasks: Vec<TaskEntry>,
    /// The day shown in the day view.
    pub date: Date,
    /// Today's local date, if the device clock is set.
    pub today: Option<Date>,
    pub day_cursor: usize,
    pub task_cursor: usize,
    /// Highlighted day in the month view.
    pub month_cursor: Date,
    pub event_form: EventForm,
    pub task_form: TaskForm,
    pub status: String,
    /// Stored records that couldn't be read (left untouched).
    pub unreadable: usize,
    delete_target: Option<String>,
    /// Asked whether all finished tasks go.
    pub clearing: bool,
    /// Days taken out of repeating events, by event key. `None` if a newer
    /// version wrote them: those are left alone.
    skips: Vec<(String, Option<Skips>)>,
    confirm_from: Screen,
    saved_view: Option<Date>,
    pending: Option<Pending>,
    /// F4 was pressed on a form with changes; a second F4 throws them away.
    discard_armed: bool,
    form_changed: bool,
    pub query: String,
    pub hits: Vec<Hit>,
    pub hit_cursor: usize,
    /// Where Search and Help go back to.
    back_to: Screen,
}

impl Ui {
    pub fn new(today: Option<Date>) -> Self {
        let date = today.unwrap_or(FALLBACK_DATE);
        Ui {
            screen: Screen::Day,
            events: Vec::new(),
            tasks: Vec::new(),
            date,
            today,
            day_cursor: 0,
            task_cursor: 0,
            month_cursor: date,
            event_form: EventForm::new(date),
            task_form: TaskForm::default(),
            status: String::new(),
            unreadable: 0,
            delete_target: None,
            clearing: false,
            skips: Vec::new(),
            confirm_from: Screen::Day,
            saved_view: None,
            pending: None,
            discard_armed: false,
            form_changed: false,
            query: String::new(),
            hits: Vec::new(),
            hit_cursor: 0,
            back_to: Screen::Day,
        }
    }

    /// Update today's date (start and foreground). If the clock just became
    /// available, jump to today; if today was on show and the day has
    /// changed, follow it.
    pub fn set_today(&mut self, today: Option<Date>) {
        if let Some(d) = today.filter(|_| self.today != today) {
            if self.today.is_none() || (self.today == Some(self.date) && self.screen == Screen::Day) {
                self.go_to(d);
            }
        }
        self.today = today;
    }

    /// The saved last-viewed date. Used only when the clock isn't set.
    pub fn set_saved_view(&mut self, v: Option<ViewState>) {
        let Some(v) = v.filter(|v| v.date.is_valid()) else { return };
        self.saved_view = Some(v.date);
        if self.today.is_none() {
            self.go_to(v.date);
        }
    }

    /// The view record to write when going to the background, if the shown
    /// date changed since it was last saved.
    pub fn view_to_save(&self) -> Option<ViewState> {
        (self.saved_view != Some(self.date)).then_some(ViewState { version: RECORD_VERSION, date: self.date })
    }

    pub fn on_view_saved(&mut self, v: ViewState) { self.saved_view = Some(v.date); }

    /// Replace all records (start, or after a basis change). Anything in
    /// progress is dropped so nothing from a locked basis lingers.
    pub fn set_records(&mut self, events: Vec<EventEntry>, mut tasks: Vec<TaskEntry>, unreadable: usize) {
        tasks.sort_by(|a, b| task_order(&a.task, &b.task));
        self.events = events;
        self.tasks = tasks;
        self.unreadable = unreadable;
        self.pending = None;
        self.delete_target = None;
        self.clearing = false;
        if matches!(self.screen, Screen::EventForm | Screen::TaskForm | Screen::ConfirmDelete) {
            self.event_form = EventForm::new(self.date);
            self.task_form = TaskForm::default();
            self.screen = Screen::Day;
        }
        if self.screen == Screen::Search {
            self.search();
        }
        self.clamp_cursors();
    }

    /// What the store holds of days taken out of events (`None` = unreadable).
    /// Call it before [`set_records`](Self::set_records).
    pub fn set_skips(&mut self, skips: Vec<(String, Option<Skips>)>) { self.skips = skips; }

    fn skips_of(&self, e: &EventEntry) -> Option<&Skips> {
        self.skips.iter().find(|s| s.0 == e.key).and_then(|s| s.1.as_ref()).filter(|s| s.belongs_to(&e.event))
    }

    /// Does it happen on `day`, with the days taken out?
    fn occurs(&self, e: &EventEntry, day: Date) -> bool { e.event.occurs_on(day) && !self.skips_of(e).is_some_and(|s| s.has(day)) }

    /// The next time it happens from `from` on, or its first date if it is over.
    fn next_from(&self, e: &EventEntry, from: Date) -> Date {
        let Some(s) = self.skips_of(e) else { return e.event.next_from(from) };
        let mut d = e.event.next_from(from);
        // At most every skipped day is in the way.
        for _ in 0..=s.days.len() {
            if d < from || s.until.is_some_and(|u| d > u) {
                return e.event.date.min(from.add_days(-1));
            }
            if !s.has(d) {
                return d;
            }
            d = e.event.next_from(d.add_days(1));
        }
        d
    }

    /// The next event of today at `minute` of the day or later, and the minutes until then.
    pub fn next_up(&self, minute: u16) -> Option<(usize, u16)> {
        let at = |t: Time| t.hour as u16 * 60 + t.minute as u16;
        self.events_on(self.today?)
            .into_iter()
            .filter_map(|i| Some((i, at(self.events[i].event.time?).checked_sub(minute)?)))
            .min_by_key(|x| x.1)
    }

    /// Events and tasks with every word of the query, soonest first, then
    /// what is over, then tasks.
    fn search(&mut self) {
        let words: Vec<String> = self.query.split_whitespace().map(str::to_lowercase).collect();
        let found = |title: &str| {
            let title = title.to_lowercase();
            words.iter().all(|w| title.contains(w.as_str()))
        };
        let from = self.today.unwrap_or(self.date);
        let mut events: Vec<(bool, i64, &EventEntry, Date)> = self
            .events
            .iter()
            .filter(|e| found(&e.event.title))
            .map(|e| {
                let d = self.next_from(e, from);
                let over = d < from;
                (over, if over { -d.to_days() } else { d.to_days() }, e, d)
            })
            .filter(|h| !(h.0 && words.is_empty()))
            .collect();
        events.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then_with(|| event_order(&a.2.event, &b.2.event)));
        let mut hits: Vec<Hit> = events.iter().map(|h| Hit::Event(h.2.key.clone(), h.3)).collect();
        if !words.is_empty() {
            hits.extend(self.tasks.iter().filter(|t| found(&t.task.title)).map(|t| Hit::Task(t.key.clone())));
        }
        self.hits = hits;
        self.hit_cursor = self.hit_cursor.min(self.hits.len().saturating_sub(1));
    }

    fn open_search(&mut self) {
        self.back_to = self.screen;
        self.query.clear();
        self.hit_cursor = 0;
        self.screen = Screen::Search;
        self.search();
    }

    fn key_search(&mut self, input: Input) -> Effect {
        match input {
            Input::F(4) => self.screen = self.back_to,
            Input::Up => self.hit_cursor = self.hit_cursor.saturating_sub(1),
            Input::Down => self.hit_cursor = (self.hit_cursor + 1).min(self.hits.len().saturating_sub(1)),
            Input::Enter => match self.hits.get(self.hit_cursor).cloned() {
                Some(Hit::Event(key, day)) => {
                    self.go_to(day);
                    self.day_cursor = self.day_events().iter().position(|&i| self.events[i].key == key).unwrap_or(0);
                    self.screen = Screen::Day;
                }
                Some(Hit::Task(key)) => {
                    self.task_cursor = self.tasks.iter().position(|t| t.key == key).unwrap_or(0);
                    self.screen = Screen::Tasks;
                }
                None => {}
            },
            Input::Backspace => {
                if self.query.pop().is_none() {
                    self.screen = self.back_to;
                } else {
                    self.hit_cursor = 0;
                    self.search();
                }
            }
            Input::Char(c) if !c.is_control() && self.query.chars().count() < MAX_QUERY => {
                self.query.push(c);
                self.hit_cursor = 0;
                self.search();
            }
            _ => {}
        }
        Effect::None
    }

    /// Put a one-off event off by a day.
    fn put_off(&mut self) -> Effect {
        let Some(old) = self.selected_event().cloned() else { return Effect::None };
        if old.event.repeat != Repeat::Never {
            self.status = "It repeats: Enter changes its date".into();
            return Effect::None;
        }
        let day = old.event.date.add_days(1);
        if day == old.event.date {
            return Effect::None; // the last day there is
        }
        let key = old.key.clone();
        if let Some(e) = self.events.iter_mut().find(|e| e.key == key) {
            e.event.date = day;
        }
        self.clamp_cursors();
        self.status = format!("Put off to {} {}", weekday_name(day), day.day);
        self.pending = Some(Pending { created: None, old: Some(Record::Event(old)), reopen: None });
        Effect::Persist(key)
    }

    /// Indices into `events` occurring on `day`, in day order.
    pub fn events_on(&self, day: Date) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.events.len()).filter(|&i| self.occurs(&self.events[i], day)).collect();
        v.sort_by(|&a, &b| event_order(&self.events[a].event, &self.events[b].event));
        v
    }

    pub fn day_events(&self) -> Vec<usize> { self.events_on(self.date) }

    pub fn open_task_count(&self) -> usize { self.tasks.iter().filter(|t| !t.task.done).count() }

    pub fn selected_event(&self) -> Option<&EventEntry> {
        self.day_events().get(self.day_cursor).map(|&i| &self.events[i])
    }

    pub fn selected_task(&self) -> Option<&TaskEntry> { self.tasks.get(self.task_cursor) }

    /// Title of the record awaiting delete confirmation.
    pub fn delete_title(&self) -> Option<&str> {
        let k = self.delete_target.as_deref()?;
        self.events
            .iter()
            .find(|e| e.key == k)
            .map(|e| e.event.title.as_str())
            .or_else(|| self.tasks.iter().find(|t| t.key == k).map(|t| t.task.title.as_str()))
    }

    pub fn delete_is_repeating(&self) -> bool {
        let k = self.delete_target.as_deref();
        self.events.iter().any(|e| Some(e.key.as_str()) == k && e.event.repeat != Repeat::Never)
    }

    /// JSON for the record with this key.
    pub fn record_json(&self, key: &str) -> Option<Vec<u8>> {
        if is_skips_key(key) {
            let event = event_of_skips(key);
            return self.skips.iter().find(|s| s.0 == event)?.1.as_ref().map(Skips::to_json);
        }
        if let Some(e) = self.events.iter().find(|e| e.key == key) {
            return Some(e.event.to_json());
        }
        self.tasks.iter().find(|t| t.key == key).map(|t| t.task.to_json())
    }

    fn clamp_cursors(&mut self) {
        self.day_cursor = self.day_cursor.min(self.day_events().len().saturating_sub(1));
        self.task_cursor = self.task_cursor.min(self.tasks.len().saturating_sub(1));
    }

    fn go_to(&mut self, d: Date) {
        self.date = d;
        self.month_cursor = d;
        self.day_cursor = 0;
    }

    fn next_seq(&self) -> u64 {
        let e = self.events.iter().map(|e| e.event.seq);
        let t = self.tasks.iter().map(|t| t.task.seq);
        e.chain(t).max().map_or(1, |m| m.saturating_add(1))
    }

    fn sort_tasks_following(&mut self, key: &str) {
        self.tasks.sort_by(|a, b| task_order(&a.task, &b.task));
        if let Some(i) = self.tasks.iter().position(|t| t.key == key) {
            self.task_cursor = i;
        }
    }

    pub fn on_key<E: Entropy + ?Sized>(&mut self, input: Input, entropy: &mut E) -> Effect {
        if self.pending.is_some() {
            return Effect::None; // waiting for the app to report a storage result
        }
        let form = matches!(self.screen, Screen::EventForm | Screen::TaskForm);
        if form && input == Input::F(4) && self.form_changed && !self.discard_armed {
            self.discard_armed = true;
            self.status = "Not saved yet. F4 again throws it away.".into();
            return Effect::None;
        }
        self.discard_armed = false;
        if !form && input == Input::F(1) && !matches!(self.screen, Screen::Help | Screen::ConfirmDelete | Screen::Search) {
            self.back_to = self.screen;
            self.screen = Screen::Help;
            return Effect::None;
        }
        if !form {
            self.form_changed = false;
        }
        if !(form && matches!(input, Input::Char(_))) {
            self.status.clear();
        }
        let before = (self.event_form.clone(), self.task_form.clone());
        let effect = self.route(input, entropy);
        if form {
            let field = self.event_form.field;
            self.form_changed |= self.task_form != before.1 || self.event_form != EventForm { field, ..before.0 };
        }
        effect
    }

    fn route<E: Entropy + ?Sized>(&mut self, input: Input, entropy: &mut E) -> Effect {
        match self.screen {
            Screen::Day => self.key_day(input),
            Screen::Month => self.key_month(input),
            Screen::Tasks => self.key_tasks(input),
            Screen::EventForm => self.key_event_form(input, entropy),
            Screen::TaskForm => self.key_task_form(input, entropy),
            Screen::ConfirmDelete => self.key_confirm(input),
            Screen::Week => self.key_week(input),
            Screen::Search => self.key_search(input),
            Screen::Help => {
                self.screen = self.back_to;
                Effect::None
            }
        }
    }

    fn jump_today(&mut self) {
        match self.today {
            Some(d) => self.go_to(d),
            None => self.status = "Clock not set".into(),
        }
    }

    fn key_day(&mut self, input: Input) -> Effect {
        let n = self.day_events().len();
        match input {
            i if i.is_back() => return Effect::Leave,
            Input::Left => self.go_to(self.date.add_days(-1)),
            Input::Right => self.go_to(self.date.add_days(1)),
            Input::Up => self.day_cursor = self.day_cursor.saturating_sub(1),
            Input::Down => {
                if self.day_cursor + 1 < n {
                    self.day_cursor += 1;
                }
            }
            Input::Char('a') | Input::Char('A') => {
                self.event_form = EventForm::new(self.date);
                self.screen = Screen::EventForm;
            }
            Input::Enter | Input::Char('e') | Input::Char('E') => {
                if let Some(e) = self.selected_event() {
                    let ev = &e.event;
                    self.event_form = EventForm {
                        editing: Some(e.key.clone()),
                        title: ev.title.clone(),
                        date: ev.date,
                        all_day: ev.time.is_none(),
                        time: ev.time.unwrap_or(Time { hour: 9, minute: 0 }),
                        priority: ev.priority,
                        repeat: ev.repeat,
                        field: EventField::Title,
                    };
                    self.screen = Screen::EventForm;
                }
            }
            Input::Char('d') | Input::Char('D') => {
                if let Some(k) = self.selected_event().map(|e| e.key.clone()) {
                    self.delete_target = Some(k);
                    self.confirm_from = Screen::Day;
                    self.screen = Screen::ConfirmDelete;
                }
            }
            Input::Char('t') | Input::Char('T') => self.screen = Screen::Tasks,
            Input::Char('m') | Input::Char('M') => {
                self.month_cursor = self.date;
                self.screen = Screen::Month;
            }
            Input::Char('n') | Input::Char('N') => self.jump_today(),
            Input::Char('w') | Input::Char('W') => {
                self.month_cursor = self.date;
                self.screen = Screen::Week;
            }
            Input::Char('p') | Input::Char('P') => return self.put_off(),
            Input::Char('s') | Input::Char('S') | Input::Char('/') => self.open_search(),
            _ => {}
        }
        Effect::None
    }

    /// Add an event on the day chosen in the week or month.
    fn add_on_cursor(&mut self) {
        self.go_to(self.month_cursor);
        self.event_form = EventForm::new(self.date);
        self.screen = Screen::EventForm;
    }

    /// The Monday of the week shown.
    pub fn week_start(&self) -> Date { self.month_cursor.add_days(-(self.month_cursor.weekday() as i64)) }

    fn key_week(&mut self, input: Input) -> Effect {
        match input {
            Input::Up => self.month_cursor = self.month_cursor.add_days(-1),
            Input::Down => self.month_cursor = self.month_cursor.add_days(1),
            Input::Left => self.month_cursor = self.month_cursor.add_days(-7),
            Input::Right => self.month_cursor = self.month_cursor.add_days(7),
            Input::Char('m') | Input::Char('M') => self.screen = Screen::Month,
            // The rest is the same as in the month.
            _ => return self.key_month(input),
        }
        Effect::None
    }

    fn key_month(&mut self, input: Input) -> Effect {
        match input {
            Input::Char('w') | Input::Char('W') => self.screen = Screen::Week,
            Input::Char('a') | Input::Char('A') => self.add_on_cursor(),
            Input::Char('s') | Input::Char('S') | Input::Char('/') => self.open_search(),
            // Back leaves the shown day unchanged.
            i if i.is_back() => self.screen = Screen::Day,
            Input::Left => self.month_cursor = self.month_cursor.add_days(-1),
            Input::Right => self.month_cursor = self.month_cursor.add_days(1),
            Input::Up => self.month_cursor = self.month_cursor.add_days(-7),
            Input::Down => self.month_cursor = self.month_cursor.add_days(7),
            Input::Char('[') => self.month_cursor = self.month_cursor.add_months(-1),
            Input::Char(']') => self.month_cursor = self.month_cursor.add_months(1),
            Input::Char('n') | Input::Char('N') => match self.today {
                Some(d) => self.month_cursor = d,
                None => self.status = "Clock not set".into(),
            },
            Input::Enter => {
                self.go_to(self.month_cursor);
                self.screen = Screen::Day;
            }
            _ => {}
        }
        Effect::None
    }

    fn key_tasks(&mut self, input: Input) -> Effect {
        match input {
            i if i.is_back() => self.screen = Screen::Day,
            Input::Up => self.task_cursor = self.task_cursor.saturating_sub(1),
            Input::Down => {
                if self.task_cursor + 1 < self.tasks.len() {
                    self.task_cursor += 1;
                }
            }
            Input::Enter | Input::Char(' ') | Input::Char('p') | Input::Char('P') => {
                let Some(old) = self.tasks.get(self.task_cursor).cloned() else { return Effect::None };
                let key = old.key.clone();
                let t = &mut self.tasks[self.task_cursor].task;
                if input == Input::Char('p') || input == Input::Char('P') {
                    t.priority = t.priority.cycle(1);
                } else {
                    t.done = !t.done;
                }
                // The cursor follows the task to its new place.
                self.sort_tasks_following(&key);
                self.pending = Some(Pending { created: None, old: Some(Record::Task(old)), reopen: None });
                return Effect::Persist(key);
            }
            Input::Char('a') | Input::Char('A') => {
                self.task_form = TaskForm::default();
                self.screen = Screen::TaskForm;
            }
            Input::Char('e') | Input::Char('E') => {
                if let Some(t) = self.selected_task() {
                    self.task_form = TaskForm { editing: Some(t.key.clone()), title: t.task.title.clone() };
                    self.screen = Screen::TaskForm;
                }
            }
            Input::Char('s') | Input::Char('S') | Input::Char('/') => self.open_search(),
            Input::Char('c') | Input::Char('C') => {
                if self.done_task_count() > 0 {
                    self.clearing = true;
                    self.confirm_from = Screen::Tasks;
                    self.screen = Screen::ConfirmDelete;
                } else {
                    self.status = "Nothing is finished yet".into();
                }
            }
            // Give a task a time: an event with its title, ready to save.
            Input::Char('t') | Input::Char('T') => {
                if let Some(t) = self.selected_task() {
                    let (title, priority) = (t.task.title.clone(), t.task.priority);
                    self.event_form = EventForm { title, priority, field: EventField::Date, ..EventForm::new(self.date) };
                    self.screen = Screen::EventForm;
                }
            }
            Input::Char('d') | Input::Char('D') => {
                if let Some(k) = self.selected_task().map(|t| t.key.clone()) {
                    self.delete_target = Some(k);
                    self.confirm_from = Screen::Tasks;
                    self.screen = Screen::ConfirmDelete;
                }
            }
            _ => {}
        }
        Effect::None
    }

    pub fn done_task_count(&self) -> usize { self.tasks.len() - self.open_task_count() }

    /// Take the day shown, or that and all after it, out of a repeating event.
    fn take_out(&mut self, all_after: bool) -> Effect {
        let key = self.delete_target.take();
        self.screen = self.confirm_from;
        let Some(e) = self.events.iter().find(|e| Some(&e.key) == key.as_ref()) else { return Effect::None };
        if all_after && self.date <= e.event.date {
            return Effect::Delete(e.key.clone()); // nothing would be left
        }
        let key = e.key.clone();
        let old = self.skips.iter().position(|s| s.0 == key).map(|i| self.skips.remove(i).1);
        if old == Some(None) {
            self.skips.push((key, None));
            self.status = "Its changes come from a newer version. Left alone.".into();
            return Effect::None;
        }
        let old = old.flatten();
        let mut new = old.clone().filter(|s| s.belongs_to(&e.event)).unwrap_or_else(|| Skips::of(&e.event));
        if all_after {
            new.until = Some(self.date.add_days(-1));
            self.status = "It ends the time before this".into();
        } else {
            new.add(self.date);
            self.status = "Not on this day. The others stay.".into();
        }
        self.skips.push((key.clone(), Some(new)));
        self.clamp_cursors();
        let effect = Effect::Persist(skips_key(&key));
        self.pending = Some(Pending { created: None, old: Some(Record::Skips(key, old)), reopen: None });
        effect
    }

    fn key_confirm(&mut self, input: Input) -> Effect {
        if core::mem::take(&mut self.clearing) {
            self.screen = self.confirm_from;
            if matches!(input, Input::Char('y' | 'Y')) {
                return Effect::DeleteAll(self.tasks.iter().filter(|t| t.task.done).map(|t| t.key.clone()).collect());
            }
            return Effect::None;
        }
        match input {
            Input::Char('j' | 'J') if self.delete_is_repeating() => self.take_out(false),
            Input::Char('e' | 'E') if self.delete_is_repeating() => self.take_out(true),
            Input::Char('y') | Input::Char('Y') => match self.delete_target.clone() {
                Some(k) if self.record_json(&k).is_some() => Effect::Delete(k),
                _ => {
                    self.screen = self.confirm_from;
                    Effect::None
                }
            },
            _ => {
                // Any other key cancels, back to where the delete started.
                self.delete_target = None;
                self.screen = self.confirm_from;
                Effect::None
            }
        }
    }

    fn cancel_event_form(&mut self) { self.screen = Screen::Day; }

    /// What the title of a new event says about its day and time.
    pub fn understood(&self) -> Option<Quick> {
        let f = &self.event_form;
        if f.editing.is_some() || f.field != EventField::Title {
            return None;
        }
        Some(quick::parse(&f.title, self.today.unwrap_or(f.date))).filter(Quick::is_more)
    }

    /// Move it from the title into the fields.
    fn take_understood(&mut self) {
        let Some(q) = self.understood() else { return };
        let f = &mut self.event_form;
        f.title = q.title;
        f.date = q.date.unwrap_or(f.date);
        f.repeat = q.repeat.unwrap_or(f.repeat);
        // A day without a time is the whole day.
        f.all_day = q.time.is_none();
        f.time = q.time.unwrap_or(f.time);
    }

    /// What the keys do on the selected field of the event form.
    pub fn field_hint(&self) -> &'static str {
        match self.event_form.field {
            EventField::Title if self.event_form.editing.is_some() => "Type a title",
            EventField::Title => "A day and time at the end work too: fri 14:30",
            EventField::Date => "←→ a day   [ ] a month",
            EventField::Hour => "←→ or type the hour",
            EventField::Minute => "←→ five minutes, or type them",
            EventField::AllDay | EventField::Priority | EventField::Repeat => "←→ change",
            EventField::Save => "Enter saves",
        }
    }

    fn key_event_form<E: Entropy + ?Sized>(&mut self, input: Input, entropy: &mut E) -> Effect {
        if matches!(input, Input::F(1) | Input::Down | Input::Enter) {
            self.take_understood();
        }
        let f = &mut self.event_form;
        match input {
            Input::F(4) => self.cancel_event_form(),
            Input::F(1) => return self.save_event(entropy),
            Input::Up => f.step_field(-1),
            Input::Down => f.step_field(1),
            Input::Backspace => match f.field {
                EventField::Title if !f.title.is_empty() => {
                    f.title.pop();
                }
                EventField::Title => self.cancel_event_form(),
                // Anywhere else it steps back, so a stray press loses nothing.
                _ => f.step_field(-1),
            },
            Input::Left | Input::Right => {
                let d = if input == Input::Left { -1 } else { 1 };
                match f.field {
                    EventField::Date => f.date = f.date.add_days(d as i64),
                    EventField::AllDay => f.all_day = !f.all_day,
                    EventField::Hour => f.time = f.time.add_hours(d),
                    EventField::Minute => f.time = f.time.add_minutes(d, MINUTE_STEP),
                    EventField::Priority => f.priority = f.priority.cycle(d as isize),
                    EventField::Repeat => f.repeat = f.repeat.cycle(d as isize),
                    EventField::Title | EventField::Save => {}
                }
            }
            Input::Enter => match f.field {
                EventField::Save => return self.save_event(entropy),
                EventField::AllDay => f.all_day = !f.all_day,
                EventField::Priority => f.priority = f.priority.cycle(1),
                EventField::Repeat => f.repeat = f.repeat.cycle(1),
                _ => f.step_field(1),
            },
            Input::Char(c) => {
                if f.field == EventField::Title && !c.is_control() && f.title.chars().count() < MAX_TITLE {
                    f.title.push(c);
                }
                let digit = c.to_digit(10).map(|d| d as u8);
                match (f.field, digit, c) {
                    (EventField::Hour, Some(d), _) => f.time = f.time.type_hour(d),
                    (EventField::Minute, Some(d), _) => f.time = f.time.type_minute(d),
                    (EventField::Date, _, '[') => f.date = f.date.add_months(-1),
                    (EventField::Date, _, ']') => f.date = f.date.add_months(1),
                    _ => {}
                }
            }
            Input::F(_) => {}
        }
        Effect::None
    }

    fn save_event<E: Entropy + ?Sized>(&mut self, entropy: &mut E) -> Effect {
        let mut f = self.event_form.clone();
        f.title = f.title.trim().to_string();
        if f.title.trim().is_empty() {
            self.status = "Title required".into();
            self.event_form.field = EventField::Title;
            return Effect::None;
        }
        let time = if f.all_day { None } else { Some(f.time) };
        let (key, pending) = match &f.editing {
            Some(k) => {
                let Some(e) = self.events.iter_mut().find(|e| &e.key == k) else {
                    self.status = "That event is gone".into();
                    self.screen = Screen::Day;
                    return Effect::None;
                };
                let old = e.clone();
                e.event.title = f.title.clone();
                e.event.date = f.date;
                e.event.time = time;
                e.event.priority = f.priority;
                e.event.repeat = f.repeat;
                (k.clone(), Pending { created: None, old: Some(Record::Event(old)), reopen: Some(Screen::EventForm) })
            }
            None => {
                let Some(key) = self.fresh_key(EVENT_PREFIX, entropy) else {
                    self.status = "TRNG error: not saved".into();
                    return Effect::None;
                };
                let seq = self.next_seq();
                self.events.push(EventEntry {
                    key: key.clone(),
                    event: Event {
                        version: RECORD_VERSION,
                        seq,
                        date: f.date,
                        time,
                        title: f.title.clone(),
                        priority: f.priority,
                        repeat: f.repeat,
                    },
                });
                (key.clone(), Pending { created: Some(key), old: None, reopen: Some(Screen::EventForm) })
            }
        };
        let occurs_here = self.events.iter().any(|e| e.key == key && self.occurs(e, self.date));
        if !occurs_here {
            self.go_to(f.date);
        }
        self.day_cursor = self.day_events().iter().position(|&i| self.events[i].key == key).unwrap_or(0);
        self.pending = Some(pending);
        self.screen = Screen::Day;
        Effect::Persist(key)
    }

    fn key_task_form<E: Entropy + ?Sized>(&mut self, input: Input, entropy: &mut E) -> Effect {
        let f = &mut self.task_form;
        match input {
            Input::F(4) => self.screen = Screen::Tasks,
            Input::Backspace => {
                if f.title.pop().is_none() {
                    self.screen = Screen::Tasks;
                }
            }
            Input::Enter | Input::F(1) => return self.save_task(entropy),
            Input::Char(c) => {
                if !c.is_control() && f.title.chars().count() < MAX_TITLE {
                    f.title.push(c);
                }
            }
            _ => {}
        }
        Effect::None
    }

    fn save_task<E: Entropy + ?Sized>(&mut self, entropy: &mut E) -> Effect {
        let mut f = self.task_form.clone();
        f.title = f.title.trim().to_string();
        if f.title.trim().is_empty() {
            self.status = "Title required".into();
            return Effect::None;
        }
        let (key, pending) = match &f.editing {
            Some(k) => {
                let Some(t) = self.tasks.iter_mut().find(|t| &t.key == k) else {
                    self.status = "That task is gone".into();
                    self.screen = Screen::Tasks;
                    return Effect::None;
                };
                let old = t.clone();
                t.task.title = f.title.clone();
                (k.clone(), Pending { created: None, old: Some(Record::Task(old)), reopen: Some(Screen::TaskForm) })
            }
            None => {
                let Some(key) = self.fresh_key(TASK_PREFIX, entropy) else {
                    self.status = "TRNG error: not saved".into();
                    return Effect::None;
                };
                let seq = self.next_seq();
                self.tasks.push(TaskEntry {
                    key: key.clone(),
                    task: Task { version: RECORD_VERSION, seq, title: f.title.clone(), done: false, priority: Priority::Normal },
                });
                (key.clone(), Pending { created: Some(key), old: None, reopen: Some(Screen::TaskForm) })
            }
        };
        self.sort_tasks_following(&key);
        self.pending = Some(pending);
        self.screen = Screen::Tasks;
        Effect::Persist(key)
    }

    /// A random key not already in use. A repeat means the TRNG is stuck
    /// (or astronomically unlucky); after a few tries, give up rather than
    /// overwrite an existing record.
    fn fresh_key<E: Entropy + ?Sized>(&self, prefix: &str, entropy: &mut E) -> Option<String> {
        for _ in 0..4 {
            let k = new_key(prefix, entropy).ok()?;
            if self.record_json(&k).is_none() {
                return Some(k);
            }
        }
        None
    }

    /// Result of an `Effect::Persist`. On failure the change is rolled back
    /// and a form is reopened with the user's input intact.
    pub fn on_persisted(&mut self, result: Result<(), &str>) {
        let Some(p) = self.pending.take() else { return };
        let Err(why) = result else { return };
        if let Some(k) = &p.created {
            self.events.retain(|e| &e.key != k);
            self.tasks.retain(|t| &t.key != k);
        }
        match p.old {
            Some(Record::Event(old)) => {
                if let Some(e) = self.events.iter_mut().find(|e| e.key == old.key) {
                    *e = old;
                }
            }
            Some(Record::Task(old)) => {
                let key = old.key.clone();
                if let Some(t) = self.tasks.iter_mut().find(|t| t.key == old.key) {
                    *t = old;
                }
                self.sort_tasks_following(&key);
            }
            Some(Record::Skips(key, old)) => {
                self.skips.retain(|s| s.0 != key);
                self.skips.extend(old.map(|s| (key, Some(s))));
            }
            None => {}
        }
        if let Some(s) = p.reopen {
            self.screen = s;
        }
        self.clamp_cursors();
        self.form_changed = p.reopen.is_some();
        self.status = format!("Not saved: {why}");
    }

    /// The PDDB key is gone: drop the record.
    pub fn on_deleted(&mut self, key: &str) {
        self.events.retain(|e| e.key != key);
        self.tasks.retain(|t| t.key != key);
        self.skips.retain(|s| s.0 != key);
        self.delete_target = None;
        self.screen = self.confirm_from;
        self.status = "Deleted".into();
        self.clamp_cursors();
    }

    pub fn on_delete_failed(&mut self, why: &str) {
        self.delete_target = None;
        self.screen = self.confirm_from;
        self.status = format!("Delete failed: {why}");
    }
}

#[cfg(test)]
mod tests;
