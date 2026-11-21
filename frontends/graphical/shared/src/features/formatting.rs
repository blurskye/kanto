//! Shared display formatting for token counts and provider costs.
//!
//! One implementation for the desktop, mobile and web surfaces; the previous
//! copies had already drifted in their `None` handling.

/// Compact token count, e.g. `1.2M`, `12.3K`, `950`.
pub(crate) fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}K", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

/// Provider cost; `None` renders an explicit unknown marker rather than `$0`.
pub(crate) fn format_cost(cost: Option<f64>) -> String {
    match cost {
        Some(0.0) => "$0.00".to_owned(),
        Some(cost) if cost < 0.01 => format!("${cost:.4}"),
        Some(cost) => format!("${cost:.2}"),
        None => "—".to_owned(),
    }
}

/// Time in a fixed UTC offset, to the minute, e.g. `2026-10-08 11:41`.
pub(crate) fn local_datetime(unix: i64, offset_minutes: i32) -> String {
    let (year, month, day, hour, minute, _) = local_parts(unix, offset_minutes);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

/// The value a `datetime-local` input shows. It keeps the seconds so the
/// boundary shown is exactly the boundary queried.
pub(crate) fn local_input_value(unix: i64, offset_minutes: i32) -> String {
    let (year, month, day, hour, minute, second) = local_parts(unix, offset_minutes);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}")
}

fn local_parts(unix: i64, offset_minutes: i32) -> (i64, i64, i64, i64, i64, i64) {
    let local = unix + i64::from(offset_minutes) * 60;
    let (year, month, day) = civil_from_days(local.div_euclid(86_400));
    let seconds = local.rem_euclid(86_400);
    (
        year,
        month,
        day,
        seconds / 3_600,
        seconds % 3_600 / 60,
        seconds % 60,
    )
}

/// Reads `YYYY-MM-DDTHH:MM` (or with a space, or with seconds) in a fixed UTC offset.
pub(crate) fn parse_local_datetime(value: &str, offset_minutes: i32) -> Option<i64> {
    let value = value.trim().replace(' ', "T");
    let (date, time) = value.split_once('T')?;
    let mut date_parts = date.split('-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (
        date_parts.next()??,
        date_parts.next()??,
        date_parts.next()??,
    );
    if date_parts.next().is_some() {
        return None;
    }
    let mut time_parts = time.split(':').map(|part| part.parse::<i64>().ok());
    let (hour, minute) = (time_parts.next()??, time_parts.next()??);
    let second = match time_parts.next() {
        Some(second) => second?,
        None => 0,
    };
    if time_parts.next().is_some()
        || !(1..=12).contains(&month)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&minute)
        || !(0..60).contains(&second)
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    // Rejects dates such as 31 February instead of letting them roll over.
    if civil_from_days(days) != (year, month, day) {
        return None;
    }
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second - i64::from(offset_minutes) * 60)
}

/// Howard Hinnant's proleptic Gregorian day arithmetic; days are counted from 1970-01-01.
pub(crate) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_datetime_uses_the_fixed_offset() {
        assert_eq!(local_datetime(1_791_459_672, 0), "2026-10-08 11:41");
        assert_eq!(local_datetime(0, 90), "1970-01-01 01:30");
        assert_eq!(local_datetime(0, -60), "1969-12-31 23:00");
    }

    #[test]
    fn input_value_round_trips_to_the_second() {
        let unix = 1_791_459_672;
        assert_eq!(local_input_value(unix, 0), "2026-10-08T11:41:12");
        for offset in [0, 330, -480] {
            let text = local_input_value(unix, offset);
            assert_eq!(parse_local_datetime(&text, offset), Some(unix));
        }
        assert_eq!(parse_local_datetime("1970-01-01T01:30", 90), Some(0));
        assert_eq!(parse_local_datetime("1970-01-01T01:30:15", 90), Some(15));
    }

    #[test]
    fn parse_rejects_impossible_and_partial_values() {
        assert_eq!(parse_local_datetime("2026-02-31T00:00", 0), None);
        assert_eq!(parse_local_datetime("2026-13-01T00:00", 0), None);
        assert_eq!(parse_local_datetime("2026-10-08", 0), None);
        assert_eq!(parse_local_datetime("", 0), None);
    }
}
