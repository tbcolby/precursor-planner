//! Drawing, storage and clock plumbing for Day Planner. All decisions are
//! made by `planner_core::Ui`; this file maps keys to it, carries out its
//! effects against the PDDB, and draws its state.

use gam::menu::{PixelColor, Point};
use gam::GlyphStyle;
use planner_core::date::{month_grid, month_name, weekday_name, WEEKDAYS};
use planner_core::planner::{is_event_key, is_task_key, Priority, Repeat};
use planner_core::ui::EVENT_FIELDS;
use planner_core::{
    Date, Effect, Entropy, EntropyError, Event, EventEntry, EventField, Hit, Input, Screen, Task, TaskEntry, Ui, ViewState,
};
use precursor_appkit::keys::Key;
use precursor_appkit::layout::ListState;
use precursor_appkit::rng::Trng;
use precursor_appkit::screen::{Screen as Canvas, MARGIN};
use precursor_appkit::store::Store;

/// PDDB dictionary: one key per event (`e.<16 hex>`) and per task
/// (`k.<16 hex>`), plus `view` (last date shown).
pub const DICT: &str = "planner.records";
const VIEW_KEY: &str = "view";

#[derive(PartialEq, Eq)]
pub enum Action {
    Stay,
    Leave,
}

/// The hardware TRNG as a fallible entropy source (names new records).
struct TrngSource<'a>(&'a Trng);

impl Entropy for TrngSource<'_> {
    fn try_u32(&mut self) -> Result<u32, EntropyError> { self.0.try_u32().map_err(|_| EntropyError) }
}

fn to_input(key: Key) -> Input {
    match key {
        Key::Up => Input::Up,
        Key::Down => Input::Down,
        Key::Left => Input::Left,
        Key::Right => Input::Right,
        Key::Enter => Input::Enter,
        Key::Backspace => Input::Backspace,
        Key::F(n) => Input::F(n),
        Key::Char(c) => Input::Char(c),
    }
}

pub struct App {
    canvas: Canvas,
    store: Store,
    trng: Trng,
    clock: llio::LocalTime,
    ui: Ui,
    day_list: ListState,
    task_list: ListState,
    visible_rows: usize,
    search_list: ListState,
    search_rows: usize,
}

const HELP: &str = "The day
←→ another day, N today
A add, Enter edit, D delete
P put a one-off event off to the next day
W the week, M the month, T tasks
S search, or see all that is coming

Week and month
Arrows move, Enter opens the day
A adds something on it
[ ] another month

Tasks
Enter done or not, P priority
A add, E edit, D delete
T give it a time: an event with its name

Backspace or F4 goes back.
On a form, F1 saves.";

/// `Store::write_bytes` deletes the old record first, so a write that fails
/// (a full store) would lose it. Put the old one back if that happens.
fn write_or_restore(store: &Store, key: &str, bytes: &[u8]) -> std::io::Result<()> {
    let old = store.read_bytes(key)?;
    store.write_bytes(key, bytes).inspect_err(|_| {
        if let Some(old) = old {
            store.write_bytes(key, &old).ok();
        }
    })
}

/// The end of a line being typed, so the cursor is always in view.
fn typing(s: &str, most: usize) -> String {
    let n = s.chars().count();
    if n <= most {
        format!("{s}_")
    } else {
        format!("…{}_", s.chars().skip(n - most + 1).collect::<String>())
    }
}

impl App {
    pub fn new(xns: &xous_names::XousNames, canvas: Canvas, store: Store) -> Self {
        let trng = Trng::new(xns).expect("can't connect to TRNG");
        let mut clock = llio::LocalTime::new();
        let today = clock.get_local_time_ms().map(Date::from_epoch_ms);
        let mut app = Self {
            canvas,
            store,
            trng,
            clock,
            ui: Ui::new(today),
            day_list: ListState::default(),
            task_list: ListState::default(),
            visible_rows: 1,
            search_list: ListState::default(),
            search_rows: 1,
        };
        app.reload();
        app
    }

    pub fn screen(&self) -> &Canvas { &self.canvas }

    /// (Re)load every record. Runs at start and whenever a basis is locked or
    /// unlocked, so data from a locked basis leaves memory and the screen.
    pub fn reload(&mut self) {
        let mut events = Vec::new();
        let mut tasks = Vec::new();
        let mut unreadable = 0;
        match self.store.keys() {
            Ok(names) => {
                for name in names {
                    let (ev, task) = (is_event_key(&name), is_task_key(&name));
                    if !ev && !task {
                        continue;
                    }
                    let bytes = match self.store.read_bytes(&name) {
                        Ok(Some(b)) => b,
                        Ok(None) => continue,
                        Err(e) => {
                            log::warn!("couldn't read {}: {:?}", name, e.kind());
                            unreadable += 1;
                            continue;
                        }
                    };
                    let ok = if ev {
                        Event::from_json(&bytes).map(|event| events.push(EventEntry { key: name.clone(), event }))
                    } else {
                        Task::from_json(&bytes).map(|task| tasks.push(TaskEntry { key: name.clone(), task }))
                    };
                    if let Err(e) = ok {
                        log::warn!("record {} unreadable: {:?}", name, e);
                        unreadable += 1;
                    }
                }
            }
            Err(e) => {
                log::error!("couldn't list records: {:?}", e.kind());
                self.ui.status = "Couldn't read the planner".into();
            }
        }
        self.ui.set_records(events, tasks, unreadable);
        let view = match self.store.read_bytes(VIEW_KEY) {
            Ok(Some(b)) => serde_json::from_slice::<ViewState>(&b).ok(),
            _ => None,
        };
        self.ui.set_saved_view(view);
    }

    pub fn on_key(&mut self, key: Key) -> Action {
        match self.ui.on_key(to_input(key), &mut TrngSource(&self.trng)) {
            Effect::None => {}
            Effect::Leave => return Action::Leave,
            Effect::Persist(k) => {
                let result = match self.ui.record_json(&k) {
                    Some(bytes) => write_or_restore(&self.store, &k, &bytes),
                    None => Err(std::io::Error::new(std::io::ErrorKind::NotFound, "record gone")),
                };
                match result {
                    Ok(()) => self.ui.on_persisted(Ok(())),
                    Err(e) => {
                        log::error!("persist failed: {:?}", e.kind());
                        self.ui.on_persisted(Err("storage is full or failing"));
                    }
                }
            }
            Effect::Delete(k) => match self.store.delete(&k) {
                Ok(()) => self.ui.on_deleted(&k),
                Err(e) => {
                    log::error!("delete failed: {:?}", e.kind());
                    self.ui.on_delete_failed(&e.kind().to_string());
                }
            },
        }
        Action::Stay
    }

    /// Re-read the clock (it may have been set, or the day changed) and redraw.
    pub fn on_foreground(&mut self) {
        let today = self.clock.get_local_time_ms().map(Date::from_epoch_ms);
        self.ui.set_today(today);
        self.canvas.refresh_size();
        self.draw();
    }

    /// Remember the shown date, only if it changed (used when there is no clock).
    pub fn on_background(&mut self) {
        if let Some(v) = self.ui.view_to_save() {
            match serde_json::to_vec(&v) {
                Ok(bytes) => match self.store.write_bytes(VIEW_KEY, &bytes) {
                    Ok(()) => self.ui.on_view_saved(v),
                    Err(e) => log::warn!("couldn't save view: {:?}", e.kind()),
                },
                Err(e) => log::warn!("couldn't encode view: {:?}", e),
            }
        }
    }

    fn footer_and_status(&self, hint: &str) -> isize {
        let mut bottom = self.canvas.footer(hint);
        let h = self.canvas.line_height(GlyphStyle::Small);
        if !self.ui.status.is_empty() {
            self.canvas.text(bottom - h, GlyphStyle::Small, &self.ui.status);
            bottom -= h;
        }
        if self.ui.unreadable > 0 {
            let msg = format!("Couldn't read {} saved item(s). They were left alone.", self.ui.unreadable);
            self.canvas.text(bottom - h, GlyphStyle::Small, &msg);
            bottom -= h;
        }
        bottom
    }

    pub fn draw(&mut self) {
        self.canvas.clear();
        match self.ui.screen {
            Screen::Day => self.draw_day(),
            Screen::Month => self.draw_month(),
            Screen::Tasks => self.draw_tasks(),
            Screen::EventForm => self.draw_event_form(),
            Screen::TaskForm => self.draw_task_form(),
            Screen::ConfirmDelete => self.draw_confirm(),
            Screen::Week => self.draw_week(),
            Screen::Search => self.draw_search(),
            Screen::Help => self.draw_help(),
        }
        self.canvas.flush();
    }

    fn day_title(&self, d: Date) -> String {
        let mut s = format!("{} {} {} {}", weekday_name(d), d.day, month_name(d.month), d.year);
        if self.ui.today == Some(d) {
            s.push_str(" · today");
        }
        s
    }

    fn event_label(e: &Event) -> String {
        let when = e.time.map_or_else(|| "all day".to_string(), |t| t.to_string());
        let mark = if e.priority == Priority::High { "! " } else { "" };
        let rep = if e.repeat == Repeat::Never { String::new() } else { format!(" · {}", e.repeat.label().to_lowercase()) };
        format!("{when}  {mark}{}{rep}", e.title)
    }

    fn task_label(t: &Task) -> String {
        let mark = if t.priority == Priority::High { "! " } else { "" };
        let low = if t.priority == Priority::Low { " · low" } else { "" };
        format!("[{}] {mark}{}{low}", if t.done { "x" } else { " " }, t.title)
    }

    /// The whole of a selected line that may be cut off in the list.
    fn full_text(&self, bottom: isize, label: &str) -> isize {
        if label.chars().count() <= 38 {
            return bottom;
        }
        let h = self.canvas.line_height(GlyphStyle::Small);
        self.canvas.text(bottom - h, GlyphStyle::Small, label);
        bottom - h - 2
    }

    fn draw_day(&mut self) {
        let top = self.canvas.header(&self.day_title(self.ui.date)) + 2;
        let mut bottom = self.footer_and_status("←→ day · A add · W week · M month · T tasks · F1 help");
        let labels: Vec<String> =
            self.ui.day_events().iter().map(|&i| Self::event_label(&self.ui.events[i].event)).collect();
        if let Some(l) = labels.get(self.ui.day_cursor) {
            bottom = self.full_text(bottom, l);
        }
        let row_h = self.canvas.line_height(GlyphStyle::Regular) + 4;
        // What's left to do goes under the day, where there is room for it.
        let mut open: Vec<String> =
            self.ui.tasks.iter().filter(|t| !t.task.done).map(|t| Self::task_label(&t.task)).collect();
        let used = top + labels.len().max(2) as isize * row_h + 10;
        let room = ((bottom - used) / row_h - 1).max(0) as usize;
        let more = open.len().saturating_sub(room.min(6));
        open.truncate(room.min(6));
        let list_bottom = if open.is_empty() { bottom } else { used };
        if labels.is_empty() {
            let text = if self.ui.today == Some(self.ui.date) { "Nothing planned today. A adds something." } else { "Nothing planned. A adds something, N goes to today." };
            self.canvas.text(top + 4, GlyphStyle::Regular, text);
        } else {
            self.day_list.selected = self.ui.day_cursor;
            self.day_list.clamp(labels.len(), self.visible_rows);
            self.visible_rows = self.canvas.list(top, list_bottom, &labels, &self.day_list).max(1);
        }
        if open.is_empty() {
            return;
        }
        let mut y = used;
        let w = self.canvas.size().x;
        self.canvas.line(Point::new(MARGIN, y), Point::new(w - MARGIN, y));
        y += 6;
        let title = if more > 0 { format!("To do, and {more} more in T") } else { "To do".to_string() };
        y += self.canvas.text(y, GlyphStyle::Bold, &title) + 4;
        for t in &open {
            self.canvas.text_in(Point::new(MARGIN + 2, y), Point::new(w - MARGIN, y + row_h - 4), GlyphStyle::Regular, t);
            y += row_h;
        }
    }

    fn draw_month(&self) {
        let cur = self.ui.month_cursor;
        let ym = cur.year_month();
        let top = self.canvas.header(&format!("{ym}"));
        let bottom = self.footer_and_status("arrows · [ ] month · Enter open · A add · W week · N today");
        let c = &self.canvas;
        let (small, reg) = (c.line_height(GlyphStyle::Small), c.line_height(GlyphStyle::Regular));
        let cell_w = (c.size().x - 2 * MARGIN) / 7;
        let row_h = ((bottom - top - small) / 9).max(reg);
        let x = |col: usize| MARGIN + col as isize * cell_w;
        for (col, name) in WEEKDAYS.iter().enumerate() {
            c.text_in(Point::new(x(col) + 4, top), Point::new(x(col) + cell_w - 1, top + small), GlyphStyle::Small, name);
        }
        let mut y = top + small + 2;
        for week in month_grid(ym).iter().filter(|w| w.iter().any(|d| d.is_some())) {
            for (col, cell) in week.iter().enumerate() {
                let Some(day) = *cell else { continue };
                let date = Date { year: ym.year, month: ym.month, day };
                let tl = Point::new(x(col) + 1, y + 1);
                let br = Point::new(x(col) + cell_w - 2, y + row_h - 2);
                c.text_in(Point::new(tl.x + 4, tl.y + 3), Point::new(br.x - 2, tl.y + 3 + reg), GlyphStyle::Regular, &day.to_string());
                // One mark for each event, as many as fit.
                for i in 0..self.ui.events_on(date).len().min(5) as isize {
                    let p = Point::new(tl.x + 4 + i * 7, br.y - 8);
                    c.fill(p, Point::new(p.x + 4, p.y + 4), PixelColor::Dark);
                }
                if self.ui.today == Some(date) {
                    // Underline the real today (not the selection).
                    c.fill(Point::new(tl.x + 4, tl.y + 3 + reg), Point::new(tl.x + 20, tl.y + 4 + reg), PixelColor::Dark);
                }
                if date == cur {
                    c.frame(tl, br, 2);
                }
            }
            y += row_h;
        }
        // The chosen day, so finding something doesn't mean opening every day.
        y += 6;
        c.line(Point::new(MARGIN, y), Point::new(c.size().x - MARGIN, y));
        y += 4;
        y += c.text(y, GlyphStyle::Bold, &self.day_title(cur)) + 2;
        let events = self.ui.events_on(cur);
        if events.is_empty() {
            c.text(y, GlyphStyle::Small, "Nothing planned");
        }
        let room = ((bottom - y) / small).max(1) as usize;
        for (n, &i) in events.iter().enumerate().take(room) {
            let last = n + 1 == room && events.len() > room;
            let text = if last { format!("and {} more", events.len() - n) } else { Self::event_label(&self.ui.events[i].event) };
            y += c.text(y, GlyphStyle::Small, &text);
        }
    }

    fn draw_week(&self) {
        let c = &self.canvas;
        let start = self.ui.week_start();
        let end = start.add_days(6);
        let top = c.header(&format!("{} {} to {} {} {}", start.day, month_name(start.month), end.day, month_name(end.month), end.year));
        let bottom = self.footer_and_status("↑↓ day · ←→ week · Enter open · A add · F4 back");
        let (w, small, reg) = (c.size().x, c.line_height(GlyphStyle::Small), c.line_height(GlyphStyle::Regular));
        let h = (bottom - top) / 7;
        let room = ((h - 6) / small).max(1) as usize;
        for n in 0..7 {
            let day = start.add_days(n as i64);
            let y = top + n * h;
            c.text_in(Point::new(MARGIN + 6, y + 4), Point::new(78, y + 4 + reg), GlyphStyle::Bold, &format!("{} {}", weekday_name(day), day.day));
            if self.ui.today == Some(day) {
                c.text_in(Point::new(MARGIN + 6, y + 6 + reg), Point::new(66, y + 6 + reg + small), GlyphStyle::Small, "today");
            }
            let events = self.ui.events_on(day);
            for (row, &i) in events.iter().enumerate().take(room) {
                let last = row + 1 == room && events.len() > room;
                let text = if last { format!("and {} more", events.len() - row) } else { Self::event_label(&self.ui.events[i].event) };
                let y = y + 5 + row as isize * small;
                c.text_in(Point::new(82, y), Point::new(w - MARGIN - 4, y + small), GlyphStyle::Small, &text);
            }
            if n > 0 {
                c.line(Point::new(MARGIN, y), Point::new(w - MARGIN, y));
            }
        }
        let n = self.ui.month_cursor.weekday() as isize;
        c.frame(Point::new(2, top + n * h + 1), Point::new(w - 3, top + (n + 1) * h - 1), 2);
    }

    fn draw_search(&mut self) {
        let mut y = self.canvas.header("Search");
        let bottom = self.footer_and_status("Type to find · ↑↓ choose · Enter open · F4 back");
        let (w, reg) = (self.canvas.size().x, self.canvas.line_height(GlyphStyle::Regular));
        self.canvas.text_in(Point::new(MARGIN + 6, y + 5), Point::new(w - MARGIN - 6, y + 5 + reg), GlyphStyle::Regular, &typing(&self.ui.query, 34));
        self.canvas.frame(Point::new(MARGIN, y), Point::new(w - MARGIN, y + reg + 9), 1);
        y += reg + 14;
        let none = self.ui.query.trim().is_empty();
        let text = match (none, self.ui.hits.len()) {
            (true, 0) => "Nothing coming up".to_string(),
            (true, _) => "Coming up".to_string(),
            (_, 0) => "Nothing found".to_string(),
            (_, n) => format!("{n} found"),
        };
        y += self.canvas.text(y, GlyphStyle::Bold, &text) + 4;
        let year = self.ui.today.unwrap_or(self.ui.date).year;
        let labels: Vec<String> = self
            .ui
            .hits
            .iter()
            .map(|h| match h {
                Hit::Event(k, d) => {
                    let title = self.ui.events.iter().find(|e| &e.key == k).map_or("", |e| e.event.title.as_str());
                    let when = format!("{} {} {}", weekday_name(*d), d.day, month_name(d.month).chars().take(3).collect::<String>());
                    if d.year == year { format!("{when}  {title}") } else { format!("{when} {}  {title}", d.year) }
                }
                Hit::Task(k) => self.ui.tasks.iter().find(|t| &t.key == k).map_or(String::new(), |t| Self::task_label(&t.task)),
            })
            .collect();
        if labels.is_empty() {
            return;
        }
        self.search_list.selected = self.ui.hit_cursor;
        self.search_list.clamp(labels.len(), self.search_rows);
        self.search_rows = self.canvas.list(y, bottom, &labels, &self.search_list).max(1);
    }

    fn draw_help(&self) {
        let top = self.canvas.header("Help");
        let bottom = self.footer_and_status("Any key: close");
        self.canvas.para(top, bottom, GlyphStyle::Regular, HELP);
    }

    fn draw_tasks(&mut self) {
        let top = self.canvas.header(&format!("Tasks ({} open)", self.ui.open_task_count()));
        let mut bottom = self.footer_and_status("Enter done · A add · E edit · T give it a time · F1 help");
        if self.ui.tasks.is_empty() {
            self.canvas.text(top + 6, GlyphStyle::Regular, "Nothing to do. A adds something.");
            return;
        }
        let labels: Vec<String> = self.ui.tasks.iter().map(|t| Self::task_label(&t.task)).collect();
        if let Some(l) = labels.get(self.ui.task_cursor) {
            bottom = self.full_text(bottom, l);
        }
        self.task_list.selected = self.ui.task_cursor;
        self.task_list.clamp(labels.len(), self.visible_rows);
        self.visible_rows = self.canvas.list(top, bottom, &labels, &self.task_list).max(1);
    }

    fn draw_event_form(&self) {
        let f = &self.ui.event_form;
        let mut y = self.canvas.header(if f.editing.is_some() { "Edit event" } else { "New event" });
        self.footer_and_status("↑↓ field · F1 save · F4 cancel");
        for field in EVENT_FIELDS {
            let value = match field {
                EventField::Title if f.field != field => f.title.clone(),
                EventField::Title => typing(&f.title, 22),
                EventField::Date => self.day_title(f.date),
                EventField::AllDay => (if f.all_day { "yes" } else { "no" }).to_string(),
                EventField::Hour | EventField::Minute if f.all_day => "--".to_string(),
                EventField::Hour => format!("{:02}", f.time.hour),
                EventField::Minute => format!("{:02}", f.time.minute),
                EventField::Priority => f.priority.label().to_string(),
                EventField::Repeat => f.repeat.label().to_string(),
                EventField::Save => String::new(),
            };
            let marker = if f.field == field { "▸ " } else { "  " };
            let (w, h) = (self.canvas.size().x, self.canvas.line_height(GlyphStyle::Regular));
            self.canvas.text_in(Point::new(MARGIN + 2, y), Point::new(92, y + h), GlyphStyle::Regular, &format!("{marker}{}", field.label()));
            if !value.is_empty() {
                self.canvas.text_in(Point::new(96, y), Point::new(w - MARGIN, y + h), GlyphStyle::Regular, &value);
            }
            y += h + 6;
        }
        y += 8;
        y += self.canvas.text(y, GlyphStyle::Small, self.ui.field_hint()) + 4;
        if f.editing.is_some() && f.repeat != Repeat::Never {
            y += self.canvas.text(y, GlyphStyle::Small, "Changes apply to every repetition.");
        }
        let basis = match &f.editing {
            Some(k) => self.store.basis_of(k).ok().flatten(),
            None => self.store.target_basis(),
        };
        self.canvas.text(y, GlyphStyle::Small, &format!("Saves to basis: {}", basis.unwrap_or_else(|| "?".into())));
    }

    fn draw_task_form(&self) {
        let f = &self.ui.task_form;
        let mut y = self.canvas.header(if f.editing.is_some() { "Edit task" } else { "New task" });
        self.footer_and_status("Enter save · F4 cancel");
        y += self.canvas.text(y, GlyphStyle::Regular, &typing(&f.title, 30));
        let basis = match &f.editing {
            Some(k) => self.store.basis_of(k).ok().flatten(),
            None => self.store.target_basis(),
        };
        self.canvas.text(y + 8, GlyphStyle::Small, &format!("Saves to basis: {}", basis.unwrap_or_else(|| "?".into())));
    }

    fn draw_confirm(&self) {
        let mut y = self.canvas.header("Delete?");
        self.footer_and_status("Y delete · any other key cancels");
        let Some(title) = self.ui.delete_title() else { return };
        y += self.canvas.para(y, y + 60, GlyphStyle::Regular, title) - y;
        let note = if self.ui.delete_is_repeating() {
            "Deletes every repetition of this event."
        } else {
            "This can't be undone."
        };
        self.canvas.text(y + 6, GlyphStyle::Small, note);
    }
}
