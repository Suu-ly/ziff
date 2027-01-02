use chrono::{DateTime, FixedOffset};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub fn exact(time: DateTime<FixedOffset>) -> String {
    time.format("%-d %b %Y at %-I:%M %p").to_string()
}

pub fn relative_time(timestamp: i64, now: i64) -> String {
    let seconds = now.abs_diff(timestamp);
    let units = [
        (31_536_000, "year"),
        (2_592_000, "month"),
        (604_800, "week"),
        (86_400, "day"),
        (3600, "hour"),
        (60, "minute"),
    ];
    let Some((unit, name)) = units.into_iter().find(|(unit, _)| seconds >= *unit) else {
        return "just now".into();
    };
    let n = seconds / unit;
    let span = format!("{n} {name}{}", if n == 1 { "" } else { "s" });
    if timestamp <= now {
        format!("{span} ago")
    } else {
        format!("in {span}")
    }
}
