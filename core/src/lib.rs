//! Pure logic for Day Planner: calendar date math, events (with optional
//! time and repetition) and tasks, their stored record formats, and the
//! screen state machine. No Xous dependencies; unit-tested on the host.

pub mod date;
pub mod entropy;
pub mod planner;
pub mod quick;
pub mod ui;

pub use date::{Date, YearMonth};
pub use entropy::{Entropy, EntropyError};
pub use planner::{Event, Priority, Repeat, Skips, Task, Time};
pub use ui::{Effect, EventEntry, EventField, Hit, Input, Screen, TaskEntry, Ui, ViewState};
