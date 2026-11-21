# Day Planner — agent notes

Rebuilt 2026-11-20 on `precursor-appkit` (strategy R from the portfolio
remediation plan). Read `CLAUDE.md` for layout. Invariants with tests in
`core/`:

- Date math is exact: leap years, month lengths, day/month stepping across
  year ends, weekdays checked against known dates, every day 1970–2100
  round-trips.
- Repetition: monthly events on the 29th–31st skip short months; yearly
  events on 29 February occur only in leap years.
- Record keys are random and allocated only on save; `seq` is derived from
  stored records. Failed saves roll back.
- The task cursor follows a task when sorting moves it.
- Every screen exits on Backspace or F4; month view Back never changes
  the date.
