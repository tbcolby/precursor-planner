//! Drawing, storage and clock plumbing for Day Planner. All decisions are
//! made by `planner_core::Ui`; this file maps keys to it, carries out its
//! effects against the PDDB, and draws its state.

use gam::menu::Point;
use gam::GlyphStyle;
use planner_core::date::{month_grid, weekday_name, WEEKDAYS};
use planner_core::planner::{is_event_key, is_task_key, Repeat};
use planner_core::ui::EVENT_FIELDS;
use planner_core::{
    Date, Effect, Entropy, EntropyError, Event, EventEntry, EventField, Input, Screen, Task, TaskEntry, Ui, ViewState,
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
                    Some(bytes) => self.store.write_bytes(&k, &bytes),
                    None => Err(std::io::Error::new(std::io::ErrorKind::NotFound, "record gone")),
                };
                match result {
                    Ok(()) => self.ui.on_persisted(Ok(())),
                    Err(e) => {
                        log::error!("persist failed: {:?}", e.kind());
                        self.ui.on_persisted(Err(&e.kind().to_string()));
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
            let msg = format!("{} unreadable record(s) left untouched", self.ui.unreadable);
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
        }
        self.canvas.flush();
    }

    fn day_title(&self, d: Date) -> String {
        let mut s = format!("{} {}", weekday_name(d), d);
        if self.ui.today == Some(d) {
            s.push_str(" · today");
        }
        s
    }

    fn draw_day(&mut self) {
        let d = self.ui.date;
        let top = self.canvas.header(&self.day_title(d));
        let bottom = self.footer_and_status("←→ day · A add · ⏎ edit · D del · M month · T tasks · ⌫");
        let h = self.canvas.line_height(GlyphStyle::Small);
        let open = self.ui.open_task_count();
        self.canvas.text(top, GlyphStyle::Small, &format!("{open} open task(s)"));
        let top = top + h;
        let idx = self.ui.day_events();
        if idx.is_empty() {
            let w = self.canvas.size().x;
            self.canvas.text_in(
                Point::new(MARGIN, top + 10),
                Point::new(w - MARGIN, bottom),
                GlyphStyle::Regular,
                "No events. A adds one; N jumps to today.",
            );
            return;
        }
        let labels: Vec<String> = idx
            .iter()
            .map(|&i| {
                let e = &self.ui.events[i].event;
                let when = e.time.map_or_else(|| "all day".to_string(), |t| t.to_string());
                let rep = if e.repeat == Repeat::Never { "" } else { " ↻" };
                format!("{:<7} {} {}{}", when, e.priority.marker(), e.title, rep)
            })
            .collect();
        self.day_list.selected = self.ui.day_cursor;
        self.day_list.clamp(labels.len(), self.visible_rows);
        self.visible_rows = self.canvas.list(top, bottom, &labels, &self.day_list).max(1);
    }

    fn draw_month(&self) {
        let cur = self.ui.month_cursor;
        let ym = cur.year_month();
        let top = self.canvas.header(&format!("{ym}"));
        let bottom = self.footer_and_status("arrows move · [ ] month · ⏎ open · N today · ⌫ back");
        let w = self.canvas.size().x;
        let cell_w = (w - 2 * MARGIN) / 7;
        let row_h = ((bottom - top) / 8).max(self.canvas.line_height(GlyphStyle::Regular));
        let x = |col: usize| MARGIN + col as isize * cell_w;
        for (col, name) in WEEKDAYS.iter().enumerate() {
            self.canvas.text_in(
                Point::new(x(col) + 4, top),
                Point::new(x(col) + cell_w - 1, top + row_h),
                GlyphStyle::Small,
                name,
            );
        }
        for (row, week) in month_grid(ym).iter().enumerate() {
            let y = top + row_h * (row as isize + 1);
            for (col, cell) in week.iter().enumerate() {
                let Some(day) = *cell else { continue };
                let date = Date { year: ym.year, month: ym.month, day };
                let n = self.ui.events_on(date).len();
                let dots = match n {
                    0 => "",
                    1 => "·",
                    _ => "··",
                };
                let tl = Point::new(x(col) + 1, y + 1);
                let br = Point::new(x(col) + cell_w - 2, y + row_h - 2);
                self.canvas.text_in(Point::new(tl.x + 3, tl.y + 1), br, GlyphStyle::Regular, &format!("{day}{dots}"));
                if date == cur {
                    self.canvas.frame(tl, br, 2);
                }
                if self.ui.today == Some(date) {
                    // Underline the real today (not the selection).
                    self.canvas.line(Point::new(tl.x + 3, br.y - 1), Point::new(br.x - 3, br.y - 1));
                }
            }
        }
        let n = self.ui.events_on(cur).len();
        self.canvas.text(bottom - self.canvas.line_height(GlyphStyle::Small), GlyphStyle::Small, &format!("{cur}: {n} event(s)"));
    }

    fn draw_tasks(&mut self) {
        let top = self.canvas.header(&format!("Tasks ({} open)", self.ui.open_task_count()));
        let bottom = self.footer_and_status("⏎ done · P priority · A add · E edit · D del · ⌫");
        if self.ui.tasks.is_empty() {
            let w = self.canvas.size().x;
            self.canvas.text_in(
                Point::new(MARGIN, top + 10),
                Point::new(w - MARGIN, bottom),
                GlyphStyle::Regular,
                "No tasks. A adds one.",
            );
            return;
        }
        let labels: Vec<String> = self
            .ui
            .tasks
            .iter()
            .map(|t| format!("[{}] {} {}", if t.task.done { "x" } else { " " }, t.task.priority.marker(), t.task.title))
            .collect();
        self.task_list.selected = self.ui.task_cursor;
        self.task_list.clamp(labels.len(), self.visible_rows);
        self.visible_rows = self.canvas.list(top, bottom, &labels, &self.task_list).max(1);
    }

    fn draw_event_form(&self) {
        let f = &self.ui.event_form;
        let mut y = self.canvas.header(if f.editing.is_some() { "Edit event" } else { "New event" });
        self.footer_and_status("↑↓ field · ←→ change · F1 save · F4 cancel");
        for field in EVENT_FIELDS {
            let value = match field {
                EventField::Title => format!("{}_", f.title),
                EventField::Date => format!("{} {}", weekday_name(f.date), f.date),
                EventField::AllDay => (if f.all_day { "yes" } else { "no" }).to_string(),
                EventField::Hour | EventField::Minute if f.all_day => "--".to_string(),
                EventField::Hour => format!("{:02}", f.time.hour),
                EventField::Minute => format!("{:02}", f.time.minute),
                EventField::Priority => f.priority.label().to_string(),
                EventField::Repeat => f.repeat.label().to_string(),
                EventField::Save => String::new(),
            };
            let marker = if f.field == field { "▸" } else { " " };
            let line = if field == EventField::Save {
                format!("{marker} {}", field.label())
            } else {
                format!("{marker} {:<9}{value}", field.label())
            };
            y += self.canvas.text(y, GlyphStyle::Regular, &line);
        }
        y += 8;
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
        self.footer_and_status("type · ⏎ save · F4 cancel");
        y += self.canvas.text(y, GlyphStyle::Regular, &format!("{}_", f.title));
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
        y += self.canvas.text(y, GlyphStyle::Regular, title);
        let note = if self.ui.delete_is_repeating() {
            "Deletes every repetition of this event."
        } else {
            "Removes the record from the PDDB."
        };
        self.canvas.text(y + 6, GlyphStyle::Small, note);
    }
}
