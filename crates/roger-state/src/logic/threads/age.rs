use super::time::{civil_from_ms, parse_ms};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MINUTE_MS: i64 = 60_000;

fn local_ms(ms: i64, utc_offset_minutes: i32) -> i64 {
    ms + i64::from(utc_offset_minutes) * MINUTE_MS
}

fn month_day(local_ms: i64) -> String {
    let date = civil_from_ms(local_ms);
    format!("{} {}", MONTHS[date.month as usize - 1], date.day)
}

pub fn format_relative_time(iso: &str, now_ms: i64, utc_offset_minutes: i32) -> String {
    let Some(ms) = parse_ms(iso) else {
        return String::new();
    };
    let seconds = (now_ms - ms).max(0) / 1000;
    match seconds {
        0..45 => "just now".into(),
        45..3_600 => format!("{}m ago", (seconds / 60).max(1)),
        3_600..86_400 => format!("{}h ago", seconds / 3_600),
        86_400..604_800 => format!("{}d ago", seconds / 86_400),
        _ => month_day(local_ms(ms, utc_offset_minutes)),
    }
}

pub fn format_date(iso: &str, utc_offset_minutes: i32) -> String {
    let Some(ms) = parse_ms(iso) else {
        return iso.to_owned();
    };
    let local = local_ms(ms, utc_offset_minutes);
    format!("{}, {}", month_day(local), civil_from_ms(local).year)
}

pub fn format_full_timestamp(iso: &str, utc_offset_minutes: i32) -> String {
    let Some(ms) = parse_ms(iso) else {
        return iso.to_owned();
    };
    let local = local_ms(ms, utc_offset_minutes);
    let minute_of_day = local.div_euclid(MINUTE_MS).rem_euclid(24 * 60);
    let (hour, minute) = (minute_of_day / 60, minute_of_day % 60);
    let half = if hour < 12 { "AM" } else { "PM" };
    let hour = (hour + 11) % 12 + 1;
    format!("{}, {hour}:{minute:02} {half}", month_day(local))
}
