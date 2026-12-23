//! Drawing, storage and clock plumbing for Day Planner. All decisions are
//! made by `planner_core::Ui`; this file maps keys to it, carries out its
//! effects against the PDDB, and draws its state.

use gam::menu::{PixelColor, Point};
use gam::GlyphStyle;
use planner_core::date::{month_grid, month_name, weekday_name, WEEKDAYS};
use planner_core::planner::{is_event_key, is_skips_key, is_task_key, event_of_skips, skips_key, Priority, Repeat};
use planner_core::ui::EVENT_FIELDS;
use planner_core::{
    Date, Effect, Entropy, EntropyError, Event, EventEntry, EventField, Hit, Input, Screen, Skips, Task, TaskEntry, Ui, ViewState,
};
use precursor_appkit::keys::Key;
use precursor_appkit::layout::ListState;
use precursor_appkit::pump::Pump;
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
    /// The records couldn't be listed, which is not the same as there being none.
    unlisted: bool,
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
    /// Minute of the day, if the clock is set.
    minute: Option<u16>,
    /// Moves the sun.
    pump: Option<Pump>,
}

/// Time between looks at the clock.
pub const TICK_MS: usize = 20_000;

const HELP: &str = "The day
←→ another day, N today
A add, Enter edit, D delete, or skip once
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
C clear the finished ones
T give it a time: an event with its name

Type a day and a time with the title:
lunch with Otto fri 13:15";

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
            unlisted: false,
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
            minute: None,
            pump: None,
        };
        app.update_clock();
        app.reload();
        app
    }

    pub fn attach_pump(&mut self, pump: Pump) { self.pump = Some(pump); }

    /// Read the clock. True if the minute changed.
    fn update_clock(&mut self) -> bool {
        let ms = self.clock.get_local_time_ms();
        let minute = ms.map(|ms| (ms / 60_000 % 1440) as u16);
        self.ui.set_today(ms.map(Date::from_epoch_ms));
        core::mem::replace(&mut self.minute, minute) != minute
    }

    /// True if the screen shows something else now.
    pub fn tick(&mut self) -> bool { self.update_clock() && self.ui.screen == Screen::Day }

    pub fn screen(&self) -> &Canvas { &self.canvas }

    /// (Re)load every record. Runs at start and whenever a basis is locked or
    /// unlocked, so data from a locked basis leaves memory and the screen.
    pub fn reload(&mut self) {
        self.unlisted = false;
        let mut events = Vec::new();
        let mut tasks = Vec::new();
        let mut skips = Vec::new();
        let mut unreadable = 0;
        match self.store.keys() {
            Ok(names) => {
                for name in names {
                    let (ev, task, skip) = (is_event_key(&name), is_task_key(&name), is_skips_key(&name));
                    if !ev && !task && !skip {
                        continue;
                    }
                    let bytes = match self.store.read_bytes(&name) {
                        Ok(Some(b)) => b,
                        Ok(None) => continue,
                        Err(e) => {
                            log::warn!("couldn't read {}: {:?}", name, e.kind());
                            unreadable += 1;
                            if skip {
                                // Known to be there, so that it isn't written over.
                                skips.push((event_of_skips(&name), None));
                            }
                            continue;
                        }
                    };
                    if skip {
                        let read = Skips::from_json(&bytes);
                        unreadable += usize::from(read.is_err());
                        skips.push((event_of_skips(&name), read.ok()));
                        continue;
                    }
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
                self.unlisted = true;
            }
        }
        self.ui.set_skips(skips);
        self.ui.set_records(events, tasks, unreadable);
        let view = match self.store.read_bytes(VIEW_KEY) {
            Ok(Some(b)) => serde_json::from_slice::<ViewState>(&b).ok(),
            _ => None,
        };
        self.ui.set_saved_view(view);
    }

    fn delete(&mut self, k: &str) {
        match self.store.delete(k) {
            Ok(()) => {
                if is_event_key(k) {
                    self.store.delete(&skips_key(k)).ok();
                }
                self.ui.on_deleted(k);
            }
            Err(e) => {
                log::error!("delete failed: {:?}", e.kind());
                self.ui.on_delete_failed(&e.kind().to_string());
            }
        }
    }

    pub fn on_key(&mut self, key: Key) -> Action {
        self.update_clock();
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
                        self.ui.on_persisted(Err("storage is full or failing"));
                    }
                }
            }
            Effect::Delete(k) => self.delete(&k),
            Effect::DeleteAll(all) => all.iter().for_each(|k| self.delete(k)),
        }
        Action::Stay
    }

    /// Re-read the clock (it may have been set, or the day changed) and redraw.
    pub fn on_foreground(&mut self) {
        self.update_clock();
        if let Some(p) = &self.pump {
            p.run();
        }
        self.canvas.refresh_size();
        if self.unlisted {
            self.reload();
        }
        self.draw();
    }

    /// Remember the shown date, only if it changed (used when there is no clock).
    pub fn on_background(&mut self) {
        if let Some(p) = &self.pump {
            p.stop();
        }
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
        let status = if self.unlisted && self.ui.status.is_empty() { "Couldn't read what is saved. It was left alone." } else { &self.ui.status };
        if !status.is_empty() {
            self.canvas.text(bottom - h, GlyphStyle::Small, status);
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

    /// The week around the day shown, with a mark for each event. Returns its bottom.
    fn draw_strip(&self, top: isize) -> isize {
        let c = &self.canvas;
        let (small, reg) = (c.line_height(GlyphStyle::Small), c.line_height(GlyphStyle::Regular));
        let cell = (c.size().x - 2 * MARGIN) / 7;
        let monday = self.ui.date.add_days(-(self.ui.date.weekday() as i64));
        let height = small + reg + 14;
        let mut marks = Vec::new();
        for n in 0..7 {
            let day = monday.add_days(n as i64);
            let x = MARGIN + n * cell;
            c.text_centered(Point::new(x, top + 2), Point::new(x + cell, top + 2 + small), GlyphStyle::Small, WEEKDAYS[n as usize]);
            let style = if self.ui.today == Some(day) { GlyphStyle::Bold } else { GlyphStyle::Regular };
            c.text_centered(Point::new(x, top + 2 + small), Point::new(x + cell, top + 2 + small + reg), style, &day.day.to_string());
            if self.ui.today == Some(day) {
                marks.push((Point::new(x + 12, top + 2 + small + reg), Point::new(x + cell - 13, top + 3 + small + reg)));
            }
            let events = self.ui.events_on(day).len().min(5) as isize;
            for i in 0..events {
                let x = x + (cell - events * 6 + 2) / 2 + i * 6;
                marks.push((Point::new(x, top + small + reg + 7), Point::new(x + 3, top + small + reg + 10)));
            }
            if day == self.ui.date {
                c.frame(Point::new(x + 1, top), Point::new(x + cell - 2, top + height), 2);
            }
        }
        c.fill_rects(marks, PixelColor::Dark);
        top + height
    }

    /// The day from midnight to midnight: the sun's way over the horizon, a
    /// flag for each event with a time, and where the sun or the moon is now.
    fn draw_sky(&self, top: isize) -> isize {
        let c = &self.canvas;
        let (w, small) = (c.size().x, c.line_height(GlyphStyle::Small));
        let (x0, len) = (MARGIN + 8, w - 2 * MARGIN - 16);
        let ground = top + 56;
        let at = |minute: isize| x0 + len * minute / 1440;
        // Up at six, down at six, highest at noon.
        let height = |minute: isize| 50 - 50 * (minute - 720) * (minute - 720) / (360 * 360);
        let mut dots: Vec<(Point, Point)> = (360..=1080).step_by(20).map(|m| (at(m), ground - height(m))).map(|(x, y)| (Point::new(x, y), Point::new(x, y))).collect();
        dots.push((Point::new(MARGIN, ground), Point::new(w - MARGIN, ground)));
        for m in (0..=1440).step_by(180) {
            dots.push((Point::new(at(m), ground), Point::new(at(m), ground + if m % 360 == 0 { 5 } else { 2 })));
        }
        for e in self.ui.day_events().iter().map(|&i| &self.ui.events[i].event) {
            let Some(t) = e.time else { continue };
            let x = at(t.hour as isize * 60 + t.minute as isize);
            let tall = if e.priority == Priority::High { 22 } else { 15 };
            dots.push((Point::new(x, ground - tall), Point::new(x + 1, ground)));
            dots.extend((0..4).map(|i| (Point::new(x, ground - tall + i), Point::new(x + 9 - 2 * i, ground - tall + i))));
            dots.extend((0..3).map(|i| (Point::new(x, ground - tall + 4 + i), Point::new(x + 5 + 2 * i, ground - tall + 4 + i))));
        }
        c.fill_rects(dots, PixelColor::Dark);
        if self.ui.today == Some(self.ui.date) {
            if let Some(now) = self.minute.map(|m| m as isize) {
                let day = (360..=1080).contains(&now);
                let p = (at(now) as i32, (ground - if day { height(now) } else { 38 }) as i32);
                if day {
                    c.circles([(p, 6)], 1, true);
                    let ray = |x: i32, y: i32| ((p.0 + 9 * x / 10, p.1 + 9 * y / 10), (p.0 + 12 * x / 10, p.1 + 12 * y / 10));
                    c.lines([(10, 0), (-10, 0), (0, 10), (0, -10), (7, 7), (-7, 7), (7, -7), (-7, -7)].map(|(x, y)| ray(x, y)), c.content_area(), 1);
                } else {
                    // A crescent: rows of a circle without another one beside it.
                    let half = |r: isize, y: isize| (0..=r).rev().find(|x| x * x + y * y <= r * r).unwrap_or(0);
                    let (x, y) = (p.0 as isize, p.1 as isize);
                    c.fill_rects(
                        (-7..=7).map(|r: isize| {
                            let right = if r.abs() <= 6 { 4 - half(6, r) - 1 } else { half(7, r) };
                            (Point::new(x - half(7, r), y + r), Point::new(x + right.min(half(7, r)), y + r))
                        }),
                        PixelColor::Dark,
                    );
                }
            }
        }
        for (m, name) in [(360, "6"), (720, "12"), (1080, "18")] {
            c.text_centered(Point::new(at(m) - 14, ground + 5), Point::new(at(m) + 14, ground + 5 + small), GlyphStyle::Small, name);
        }
        ground + 6 + small
    }

    fn draw_day(&mut self) {
        let top = self.canvas.header(&self.day_title(self.ui.date)) + 2;
        let mut bottom = self.footer_and_status("←→ day · A add · W week · M month · T tasks · F1 help");
        let events = self.ui.day_events();
        let labels: Vec<String> = events.iter().map(|&i| Self::event_label(&self.ui.events[i].event)).collect();
        if let Some(l) = labels.get(self.ui.day_cursor) {
            bottom = self.full_text(bottom, l);
        }
        let mut top = self.draw_strip(top) + 6;
        top = self.draw_sky(top) + 4;
        let small = self.canvas.line_height(GlyphStyle::Small);
        let next = self.minute.filter(|_| self.ui.today == Some(self.ui.date)).and_then(|m| self.ui.next_up(m));
        if let Some((i, wait)) = next {
            let title = &self.ui.events[i].event.title;
            let text = match (wait / 60, wait % 60) {
                (0, 0) => format!("Now: {title}"),
                (0, m) => format!("{title} in {m} min"),
                (h, 0) => format!("{title} in {h} h"),
                (h, m) => format!("{title} in {h} h {m} min"),
            };
            self.canvas.text(top, GlyphStyle::Small, &text);
        } else if self.ui.today == Some(self.ui.date) && !labels.is_empty() && self.minute.is_some() {
            self.canvas.text(top, GlyphStyle::Small, "Nothing more with a time today.");
        }
        top += small + 4;
        let row_h = self.canvas.line_height(GlyphStyle::Regular) + 4;
        // What's left to do goes under the day, where there is room for it.
        let mut open: Vec<String> =
            self.ui.tasks.iter().filter(|t| !t.task.done).map(|t| Self::task_label(&t.task)).collect();
        // The day comes first, but a long one leaves room to see that there are tasks.
        let rows = (labels.len().max(1) as isize).min(((bottom - top) / row_h - if open.is_empty() { 0 } else { 2 }).max(1));
        let used = top + rows * row_h + 8;
        let room = ((bottom - used - 6) / row_h - 1).max(0) as usize;
        let more = open.len().saturating_sub(room);
        open.truncate(room);
        let list_bottom = if open.is_empty() { bottom } else { used };
        if labels.is_empty() {
            let text = if self.unlisted { "Couldn't read your planner just now." } else if self.ui.today == Some(self.ui.date) { "Nothing planned today. A adds something." } else { "Nothing planned. A adds something, N goes to today." };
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
        let weeks = month_grid(ym).iter().filter(|w| w.iter().any(|d| d.is_some())).count() as isize;
        // Like the one on the wall: lines between the days, and days that are over are struck out.
        let mut marks: Vec<(Point, Point)> = (0..=weeks).map(|n| (Point::new(x(0), y + n * row_h), Point::new(x(7) - 1, y + n * row_h))).collect();
        marks.extend((0..=7).map(|n| (Point::new((x(n)).min(x(7) - 1), y), Point::new((x(n)).min(x(7) - 1), y + weeks * row_h))));
        let mut struck = Vec::new();
        for week in month_grid(ym).iter().filter(|w| w.iter().any(|d| d.is_some())) {
            for (col, cell) in week.iter().enumerate() {
                let Some(day) = *cell else { continue };
                let date = Date { year: ym.year, month: ym.month, day };
                let tl = Point::new(x(col) + 1, y + 1);
                let br = Point::new(x(col) + cell_w - 2, y + row_h - 2);
                c.text_in(Point::new(tl.x + 4, tl.y + 3), Point::new(br.x - 2, tl.y + 3 + reg), GlyphStyle::Regular, &day.to_string());
                // One mark for each event, as many as fit.
                for (i, &e) in self.ui.events_on(date).iter().enumerate().take(5) {
                    let p = Point::new(tl.x + 4 + i as isize * 7, br.y - 4);
                    // An important one stands taller.
                    let tall = if self.ui.events[e].event.priority == Priority::High { 13 } else { 6 };
                    marks.push((Point::new(p.x, p.y - tall), Point::new(p.x + 4, p.y)));
                }
                if self.ui.today == Some(date) {
                    // Underline the real today (not the selection).
                    marks.push((Point::new(tl.x + 4, tl.y + 2 + reg), Point::new(tl.x + 22, tl.y + 4 + reg)));
                }
                if self.ui.today.is_some_and(|t| date < t) {
                    struck.push(((br.x as i32 - 14, tl.y as i32 + 5), (br.x as i32 - 5, tl.y as i32 + 14)));
                    struck.push(((br.x as i32 - 14, tl.y as i32 + 14), (br.x as i32 - 5, tl.y as i32 + 5)));
                }
                if date == cur {
                    c.frame(tl, br, 2);
                }
            }
            y += row_h;
        }
        c.fill_rects(marks, PixelColor::Dark);
        c.lines(struck, c.content_area(), 1);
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
            self.canvas.text(top + 6, GlyphStyle::Regular, if self.unlisted { "Couldn't read your tasks just now." } else { "Nothing to do. A adds something." });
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
        if let Some(q) = self.ui.understood() {
            // What the end of the title was taken for, before it is.
            let mut parts = vec![self.day_title(q.date.unwrap_or(f.date))];
            parts.push(q.time.map_or("all day".into(), |t| t.to_string()));
            parts.extend(q.repeat.map(|r| r.label().to_lowercase()));
            let (w, h) = (self.canvas.size().x, self.canvas.line_height(GlyphStyle::Bold));
            y += 6;
            self.canvas.frame(Point::new(MARGIN, y), Point::new(w - MARGIN, y + 2 * h + 14), 1);
            self.canvas.text_in(Point::new(MARGIN + 6, y + 5), Point::new(w - 10, y + 5 + h), GlyphStyle::Bold, &q.title);
            self.canvas.text_in(Point::new(MARGIN + 6, y + 8 + h), Point::new(w - 10, y + 8 + 2 * h), GlyphStyle::Regular, &parts.join(", "));
            y += 2 * h + 22;
        }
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
        if self.ui.clearing {
            let n = self.ui.done_task_count();
            let y = self.canvas.header("Clear the finished tasks?");
            self.footer_and_status("Y clear them · any other key cancels");
            let text = if n == 1 { "One is done. It can't be brought back.".into() } else { format!("{n} are done. They can't be brought back.") };
            self.canvas.para(y + 6, y + 80, GlyphStyle::Regular, &text);
            return;
        }
        let mut y = self.canvas.header("Delete?");
        self.footer_and_status(if self.ui.delete_is_repeating() { "J just this day · E end it · Y all · F4 cancel" } else { "Y delete · any other key cancels" });
        let Some(title) = self.ui.delete_title() else { return };
        y += self.canvas.para(y, y + 60, GlyphStyle::Regular, title) - y;
        let note = if self.ui.delete_is_repeating() {
            "It repeats.\n\nJ  Just this day goes, the others stay.\nE  End it: this day and all after it go.\nY  All of it goes, the days before too."
        } else {
            "This can't be undone."
        };
        self.canvas.para(y + 10, y + 200, GlyphStyle::Regular, note);
    }
}
