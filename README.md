# precursor-planner: Day Planner

A day planner for the [Precursor](https://precursor.dev): events by day (timed or all-day, one-off or repeating), a month calendar, and a task list. Data is stored in the PDDB, which encrypts it at rest.

## Features

- **Day view**: the selected day's events, all-day first, then by time, with the open tasks under them where there is room. Above them the week with a mark for each event, and the day from midnight to midnight: a flag for each event with a time, and the sun (or at night the moon) where it is now. It is a drawing, not astronomy: the sun always rises at six. Below it says how long until the next thing. Opens on today's date from the device clock.
- **Month view**: calendar grid (Monday first), days that are over struck out, with a mark for each event (up to five, taller for important ones) and the chosen day's events listed below. The selected day is framed; the real today is underlined.
- **Add in one line**: a day, a time and a repetition at the end of a new title are understood, and shown before you save. `Lunch with Otto fri 13:15`, `Dentist 3 dec 2:30pm`, `Band mon 19:00 weekly`. Editing an old title never does this.
- **Skip once**: take a single day out of a repeating event, or end it from a day on.
- **Events** with title, date, time or all-day, priority (Low, Normal, High `!`), and repetition: never, daily, weekly, monthly, yearly. Repeating events say so (`· weekly`). A monthly event on the 29th–31st skips months without that day; a yearly event on 29 February occurs only in leap years.
- **Tasks** with done/open and priority. Open tasks first, then High → Low, then oldest first; the cursor stays on a task when it moves.
- **Week view**: seven days at once, up to three lines each.
- **Search** as you type over events and tasks, soonest first. With nothing typed it lists all that is coming.
- Put a one-off event off to the next day with one key; give a task a time (an event with its title; the task stays).
- Edit in place, delete with confirmation. Clear all finished tasks at once.

## Keys

| Screen | Key | Action |
|---|---|---|
| Day | ← → | Previous / next day |
| | ↑ ↓ | Move between events |
| | A | Add an event on this day |
| | Enter or E | Edit the selected event |
| | D | Delete the selected event (asks Y). If it repeats: J just this day, E end it here, Y all of it |
| | P | Put a one-off event off to the next day |
| | W | Week view |
| | M | Month view |
| | S or / | Search (also in the week, month and tasks) |
| | F1 | Help (also in the week, month and tasks) |
| | T | Task list |
| | N | Jump to today |
| | Backspace / F4 | Leave the app |
| Week | ↑ ↓ / ← → | Move a day / a week |
| | Enter, A, M, N | Open the day, add on it, month, today |
| | Backspace / F4 | Back to the day view, date unchanged |
| Month | ← → ↑ ↓ | Move a day / a week (crosses months) |
| | [ ] | Previous / next month |
| | N | Today |
| | A / W | Add on the selected day / week view |
| | Enter | Open the selected day |
| | Backspace / F4 | Back to the day view, date unchanged |
| Tasks | ↑ ↓ | Move |
| | Enter or Space | Toggle done |
| | P | Cycle priority |
| | A / E | Add / edit title |
| | T | Give it a time: opens a new event with its title |
| | D | Delete (asks Y) |
| | C | Clear the finished tasks (asks Y) |
| | Backspace / F4 | Back to the day view |
| Search | type, ↑ ↓, Enter | Find, choose, open |
| | Backspace | Delete a character; when empty, back |
| | F4 | Back |
| Event form | ↑ ↓ | Move between fields (hour/minute skipped when all-day) |
| | ← → | Change date (a day), all-day, hour, minute (5 min), priority, repeat |
| | digits, [ ] | Type the hour or minute; move the date by a month |
| | Enter | Toggle / cycle the field, or next field; on [Save], save |
| | type | Title (up to 40 characters) |
| | F1 | Save |
| | Backspace | Delete a character; on an empty title, cancel; on another field, back one field |
| | F4 | Cancel; asks for a second F4 if anything was changed |
| Task form | type, Enter or F1 | Title, save |
| | Backspace | Delete a character; on an empty title, cancel |
| | F4 | Cancel; asks for a second F4 if anything was changed |
| Delete | Y | Delete; any other key cancels, back where you were |

The menu key `∴` opens the system menu; the app never sees it.

## Storage

PDDB dictionary `planner.records`:

- One key per event, `e.<16 random hex>`: `{"version":1, "seq", "date":{"year","month","day"}, "time":{"hour","minute"}|null, "title", "priority", "repeat"}`.
- One key per task, `k.<16 random hex>`: `{"version":1, "seq", "title", "done", "priority"}`.
- What was taken out of a repeating event, `x.<the event's 16 digits>`: `{"version":1, "date", "repeat", "days":[...], "until"}`. The days count only while the event keeps that date and repetition. Versions before 0.4 ignore this record and show every day.
- `view`: `{"version":1, "date"}`, the last date shown. Written when the app goes to the background, only if the date changed; used to reopen there when the clock isn't set.

Behaviour:

- Key names come from the TRNG; if it fails, nothing is saved ("TRNG error: not saved"). `seq` orders ties and is derived from the stored records, so there is no separate counter to fall out of step.
- Each change writes only the affected record (the new version is written next to the old one first, so a power cut leaves one of the two). A failed write is rolled back on screen and the form reopens with your input.
- New records go to the most recently unlocked basis, shown on the forms ("Saves to basis"); edits rewrite a record in its own basis.
- When a basis is locked or unlocked everything is reloaded, so records from a locked basis leave memory and the screen, and any form in progress is discarded.
- A record that can't be parsed, fails validation, or was written by a newer version is counted as unreadable (shown on screen) and left untouched.
- Delete removes the record's PDDB key and syncs. The PDDB does not overwrite old flash pages immediately, so this is not secure erasure.

## Limitations

- Editing a repeating event changes every repetition. To move a single one, skip it and add a new event. A skipped day comes back only by changing the event's date or repetition.
- No reminders or alarms: the app does nothing in the background.
- No import/export.
- If the device clock (time zone) has not been set, the planner opens on the last date viewed (or 1 January 2026) and "today" is not marked. Set the time in the Precursor preferences; the app picks it up next time it comes to the front.
- The 0.1.0 keys (`planner.data` / `events`, `tasks`, `next_id`) are not migrated: that version never compiled, so no device has such data.
- **Not tested on a real device.** Used on real Xous in an emulator, with records written by the version before.

## Build and test

```bash
cd core && cargo test                                   # host tests
cd xous-dev-toolkit && bin/integrate --xous-root ~/xous-core --grade ../precursor-planner
cd ~/xous-core && cargo xtask run planner                # hosted mode
```

Layout: `core/` (`planner-core`: date math, days and times in titles, events, tasks, record formats, screen state machine; no Xous deps), `src/main.rs` (message routing), `src/app.rs` (drawing, PDDB, clock, TRNG on `precursor-appkit`).

---

Made by Tyler Colby, [Colby's Data Movers, LLC](https://colbysdatamovers.com). Issues: [GitHub](https://github.com/tbcolby/precursor-planner/issues).

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE).
