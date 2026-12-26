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

/// "just now", "4m ago", "2h ago", "3d ago", then "Dec 19". Empty when `iso` is not a time.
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

/// "Dec 19, 9:05 PM", or `iso` itself when it is not a time.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_relative_times() {
        let now = parse_ms("2026-12-21T15:00:00.000Z").unwrap();
        for (iso, expected) in [
            ("2026-12-21T14:59:40.000Z", "just now"),
            ("2026-12-21T15:10:00.000Z", "just now"),
            ("2026-12-21T14:59:10.000Z", "1m ago"),
            ("2026-12-21T14:45:00.000Z", "15m ago"),
            ("2026-12-21T12:00:00.000Z", "3h ago"),
            ("2026-12-19T15:00:00.000Z", "2d ago"),
            ("2026-12-01T23:30:00.000Z", "Dec 1"),
            ("not-a-date", ""),
            ("", ""),
        ] {
            assert_eq!(format_relative_time(iso, now, 0), expected, "{iso}");
        }
        assert_eq!(
            format_relative_time("2026-12-01T23:30:00Z", now, 60),
            "Dec 2"
        );
    }

    #[test]
    fn formats_full_times_in_the_local_zone() {
        assert_eq!(
            format_full_timestamp("2026-12-19T21:05:00Z", 0),
            "Dec 19, 9:05 PM"
        );
        assert_eq!(
            format_full_timestamp("2026-12-19T00:00:00Z", 0),
            "Dec 19, 12:00 AM"
        );
        assert_eq!(
            format_full_timestamp("2026-12-19T12:30:00Z", 0),
            "Dec 19, 12:30 PM"
        );
        assert_eq!(
            format_full_timestamp("2027-01-01T01:00:00Z", -120),
            "Dec 31, 11:00 PM"
        );
        assert_eq!(format_full_timestamp("soon", 0), "soon");
    }
}
