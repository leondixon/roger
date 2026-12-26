pub const MINUTE_MS: i64 = 60_000;
pub const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CivilTime {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millis: u32,
    /// Sunday is 0.
    pub weekday: usize,
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((month as i64 + 9) % 12) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn civil_from_ms(ms: i64) -> CivilTime {
    let days = ms.div_euclid(DAY_MS);
    let in_day = ms.rem_euclid(DAY_MS) as u32;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    CivilTime {
        year: yoe + era * 400 + i64::from(month <= 2),
        month,
        day: (doy - (153 * mp + 2) / 5 + 1) as u32,
        hour: in_day / 3_600_000,
        minute: in_day / 60_000 % 60,
        second: in_day / 1000 % 60,
        millis: in_day % 1000,
        weekday: (days + 4).rem_euclid(7) as usize,
    }
}

pub fn iso_from_ms(ms: i64) -> String {
    let t = civil_from_ms(ms);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        t.year, t.month, t.day, t.hour, t.minute, t.second, t.millis
    )
}

fn digits(text: &str, len: usize) -> Option<(i64, &str)> {
    let head = text.get(..len)?;
    if !head.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((head.parse().ok()?, &text[len..]))
}

fn parse_offset_minutes(text: &str) -> Option<i64> {
    if text.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let sign = match text.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let (hours, rest) = digits(&text[1..], 2)?;
    let (minutes, rest) = digits(rest.strip_prefix(':').unwrap_or(rest), 2)?;
    rest.is_empty().then_some(sign * (hours * 60 + minutes))
}

/// Parses the RFC 3339 timestamps the backend sends; a missing offset is read as UTC.
pub fn parse_iso_ms(raw: &str) -> Option<i64> {
    let (year, rest) = digits(raw.trim(), 4)?;
    let (month, rest) = digits(rest.strip_prefix('-')?, 2)?;
    let (day, rest) = digits(rest.strip_prefix('-')?, 2)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let date_ms = days_from_civil(year, month as u32, day as u32) * DAY_MS;
    if rest.is_empty() {
        return Some(date_ms);
    }
    let rest = rest.strip_prefix(['T', 't', ' '])?;
    let (hour, rest) = digits(rest, 2)?;
    let (minute, mut rest) = digits(rest.strip_prefix(':')?, 2)?;
    let mut second = 0;
    let mut millis = 0;
    if let Some(after) = rest.strip_prefix(':') {
        (second, rest) = digits(after, 2)?;
        if let Some(fraction) = rest.strip_prefix('.') {
            let len = fraction.bytes().take_while(u8::is_ascii_digit).count();
            if len == 0 {
                return None;
            }
            millis = format!("{:0<3}", &fraction[..len.min(3)]).parse().ok()?;
            rest = &fraction[len..];
        }
    }
    if hour > 24 || minute > 59 || second > 59 {
        return None;
    }
    let offset = if rest.is_empty() {
        0
    } else {
        parse_offset_minutes(rest.trim_start())?
    };
    Some(date_ms + ((hour * 60 + minute - offset) * 60 + second) * 1000 + millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_iso_timestamps() {
        for iso in [
            "2026-12-23T19:40:00.000Z",
            "1970-01-01T00:00:00.000Z",
            "2024-02-29T23:59:59.999Z",
            "1969-12-31T23:59:59.001Z",
        ] {
            assert_eq!(iso_from_ms(parse_iso_ms(iso).unwrap()), iso);
        }
    }

    #[test]
    fn reads_offsets_and_nanoseconds() {
        let base = parse_iso_ms("2026-12-23T19:40:00Z").unwrap();
        assert_eq!(parse_iso_ms("2026-12-23T21:40:00+02:00"), Some(base));
        assert_eq!(
            parse_iso_ms("2026-12-23T19:40:00.123456789Z"),
            Some(base + 123)
        );
        assert_eq!(civil_from_ms(base).weekday, 3);
    }

    #[test]
    fn rejects_text_that_is_not_a_date() {
        for raw in [
            "",
            "bad",
            "not-a-date",
            "soon",
            "2026-13-01",
            "2026-12-23Tnope",
            "日本語日本",
        ] {
            assert_eq!(parse_iso_ms(raw), None, "{raw}");
        }
    }
}
