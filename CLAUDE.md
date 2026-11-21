# Day Planner — Build Notes

## Architecture
- `core/` (`planner-core`, no Xous deps, host-tested): `date` (civil-day
  math, leap years, ISO weekday, month grid), `planner` (events with
  optional time and repetition, tasks, record JSON, ordering), and the
  screen state machine `Ui` returning `Effect`s.
- `src/main.rs` routes GAM messages (template pattern); `src/app.rs` maps
  keys, performs effects via `appkit::store::Store`, draws with
  `appkit::screen::Screen`. Today's date from `llio::LocalTime`.
- PDDB dict `planner.records`: one key per event (`e.<16 hex>`) and task
  (`k.<16 hex>`), random from `appkit::rng::Trng::try_u32` (fail closed),
  plus `view` (last date shown, written on background only if changed).
  Delete removes the key. Reload on basis change.

## Test / gate
```bash
cd core && cargo test
cd ../xous-dev-toolkit && bin/integrate --xous-root <xous-core> --grade -v ../precursor-planner
```
