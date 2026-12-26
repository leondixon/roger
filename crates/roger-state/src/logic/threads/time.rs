const DAY_MS: i64 = 86_400_000;

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

pub(super) struct CivilDate {
    pub year: i64,
    pub month: i64,
    pub day: i64,
}

pub(super) fn civil_from_ms(ms: i64) -> CivilDate {
    let days = ms.div_euclid(DAY_MS) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    CivilDate {
        year: year_of_era + era * 400 + i64::from(month <= 2),
        month,
        day: day_of_year - (153 * shifted + 2) / 5 + 1,
    }
}

fn number(text: &str, from: usize, len: usize) -> Option<i64> {
    let part = text.get(from..from + len)?;
    part.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| part.parse().ok())?
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn offset_ms(zone: &str) -> Option<i64> {
    // why: the backend always writes a zone, so a missing one is read as UTC, not as local time.
    if zone.is_empty() || zone.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let sign = match zone.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let minutes = match zone.len() {
        6 if zone.as_bytes()[3] == b':' => number(zone, 4, 2)?,
        5 => number(zone, 3, 2)?,
        _ => return None,
    };
    Some(sign * (number(zone, 1, 2)? * 60 + minutes) * 60_000)
}

/// Milliseconds since the epoch for an RFC 3339 timestamp or a plain date.
pub(super) fn parse_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    let bytes = text.as_bytes();
    let (year, month, day) = (
        number(text, 0, 4)?,
        number(text, 5, 2)?,
        number(text, 8, 2)?,
    );
    let is_date = bytes[4] == b'-'
        && bytes[7] == b'-'
        && (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day);
    if !is_date {
        return None;
    }
    let midnight = days_from_civil(year, month, day) * DAY_MS;
    if bytes.len() == 10 {
        return Some(midnight);
    }
    if !matches!(bytes[10], b'T' | b't' | b' ') || bytes.get(13) != Some(&b':') {
        return None;
    }
    let (hour, minute) = (number(text, 11, 2)?, number(text, 14, 2)?);
    let mut rest = text.get(16..)?;
    let mut second = 0;
    let mut millis = 0;
    if rest.starts_with(':') {
        second = number(rest, 1, 2)?;
        rest = &rest[3..];
        if let Some(fraction) = rest.strip_prefix('.') {
            let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return None;
            }
            millis = format!("{:0<3}", &fraction[..digits])[..3].parse().ok()?;
            rest = &fraction[digits..];
        }
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let time = ((hour * 60 + minute) * 60 + second) * 1_000 + millis;
    Some(midnight + time - offset_ms(rest)?)
}

pub(super) fn to_iso(ms: i64) -> String {
    let date = civil_from_ms(ms);
    let time = ms.rem_euclid(DAY_MS);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        date.year,
        date.month,
        date.day,
        time / 3_600_000,
        time / 60_000 % 60,
        time / 1_000 % 60,
        time % 1_000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc3339_and_plain_dates() {
        assert_eq!(parse_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_ms("1970-01-02"), Some(DAY_MS));
        assert_eq!(parse_ms("2026-12-23T12:00:00Z"), Some(1_798_027_200_000));
        assert_eq!(
            parse_ms("2026-12-23T12:00:00.123456+00:00"),
            Some(1_798_027_200_123)
        );
        assert_eq!(
            parse_ms("2026-12-23T14:00:00+02:00"),
            Some(1_798_027_200_000)
        );
        assert_eq!(
            parse_ms("2026-12-23T07:00:00-0500"),
            Some(1_798_027_200_000)
        );
        for bad in [
            "",
            "soon",
            "2026-13-01",
            "2026-02-30",
            "2026-12-23T25:00:00Z",
            "2026-12-23é",
        ] {
            assert_eq!(parse_ms(bad), None, "{bad}");
        }
    }

    #[test]
    fn writes_what_it_reads() {
        for iso in [
            "2026-12-23T12:34:56.789Z",
            "2024-02-29T00:00:00.000Z",
            "1969-12-31T23:59:59.999Z",
        ] {
            assert_eq!(parse_ms(iso).map(to_iso).as_deref(), Some(iso));
        }
    }
}
