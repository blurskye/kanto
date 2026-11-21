//! Short relative times for sidebar rows, shared by the wide and phone layouts:
//! 40s, 12m, 3h, 2d, then the date ("Oct 17").

/// Seconds since the Unix epoch of a stored timestamp. Accepts plain seconds
/// and SQLite's `YYYY-MM-DD HH:MM:SS` (UTC), with an optional `T`, fraction or `Z`.
pub fn parse_timestamp(value: &str) -> Option<i64> {
    let value = value.trim();
    if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        return value.parse().ok();
    }
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = value.get(range)?;
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    };
    let bytes = value.as_bytes();
    if bytes.len() < 19
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b' ' | b'T')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second)
}

/// Short relative time for a sidebar row: 40s, 12m, 3h, 2d, then the date.
/// `at` and `now` are Unix seconds; a future time reads as 0s.
pub fn relative_time(at: Option<i64>, now: i64) -> String {
    let Some(at) = at.filter(|at| *at > 0) else {
        return String::new();
    };
    let seconds = now.saturating_sub(at).max(0);
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h", seconds / 3600)
    } else if seconds < 7 * 86_400 {
        format!("{}d", seconds / 86_400)
    } else {
        let (_, month, day) = civil_from_days(at.div_euclid(86_400));
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        format!("{} {day}", MONTHS[(month - 1) as usize])
    }
}

// Howard Hinnant's civil-date algorithms (proleptic Gregorian, UTC).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-11-14 12:00:00 UTC, as in the mock's time.test.ts.
    const NOW: i64 = 1_794_657_600;

    #[test]
    fn relative_times_are_short_and_stop_at_a_week() {
        assert_eq!(relative_time(None, NOW), "");
        assert_eq!(relative_time(Some(NOW - 29), NOW), "29s");
        assert_eq!(relative_time(Some(NOW - 12 * 60), NOW), "12m");
        assert_eq!(relative_time(Some(NOW - 13 * 3600), NOW), "13h");
        assert_eq!(relative_time(Some(NOW - 3 * 86_400), NOW), "3d");
        let month_ago = relative_time(Some(NOW - 30 * 86_400), NOW);
        assert!(!month_ago.ends_with('d'), "{month_ago}");
        assert_eq!(month_ago, "Oct 15");
        assert_eq!(relative_time(Some(NOW + 50), NOW), "0s");
    }

    #[test]
    fn stored_timestamps_parse_as_utc_seconds() {
        assert_eq!(parse_timestamp("2026-11-14 12:00:00"), Some(NOW));
        assert_eq!(parse_timestamp("2026-11-14T12:00:00.250Z"), Some(NOW));
        assert_eq!(parse_timestamp("1794657600"), Some(NOW));
        assert_eq!(parse_timestamp("1970-01-01 00:00:00"), Some(0));
        assert_eq!(parse_timestamp("2024-02-29 00:00:00"), Some(1_709_164_800));
        for bad in ["", "yesterday", "2026-13-01 00:00:00", "2026-11-14"] {
            assert_eq!(parse_timestamp(bad), None, "{bad}");
        }
    }
}
