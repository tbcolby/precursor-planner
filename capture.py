"""Renode capture sequence for Day Planner (not yet run).

Run from xous-dev-toolkit:
    python3 scripts/renode_capture.py --app planner --script ../precursor-planner/capture.py

Contract: run(ctl, outdir) -> number of failed steps. The app is already launched.
"""
import os


def run(ctl, outdir) -> int:
    failures = 0

    def shot(name):
        nonlocal failures
        if not ctl.try_screenshot(os.path.join(outdir, name)):
            failures += 1

    shot("01_day_empty.png")
    ctl.inject_key("a")                 # new event, cursor on Title
    ctl.inject_string("Standup")
    ctl.timed_key("Down", after=1.0)    # Date
    ctl.timed_key("Down", after=1.0)    # All day
    ctl.timed_key("Down", after=1.0)    # Hour
    ctl.timed_key("Right", after=1.0)   # 10
    ctl.timed_key("Down", after=1.0)    # Minute
    ctl.timed_key("Down", after=1.0)    # Priority
    ctl.timed_key("Down", after=1.0)    # Repeat
    ctl.timed_key("Right", after=1.0)   # Daily
    shot("02_event_form.png")
    ctl.timed_key("F1", after=1.5)      # save
    shot("03_day_with_event.png")
    ctl.inject_key("m")
    ctl.sleep(1.0)
    shot("04_month.png")
    ctl.timed_key("Down", after=1.0)
    ctl.inject_line("")                 # open the day a week later
    ctl.sleep(1.0)
    shot("05_next_week.png")
    ctl.inject_key("t")
    ctl.inject_key("a")
    ctl.inject_string("Buy stamps")
    ctl.inject_line("")
    ctl.sleep(1.5)
    shot("06_tasks.png")
    ctl.inject_line("")                 # mark done
    ctl.sleep(1.5)
    shot("07_task_done.png")
    ctl.timed_key("BackSpace", after=1.0)
    shot("08_back_to_day.png")
    return failures
