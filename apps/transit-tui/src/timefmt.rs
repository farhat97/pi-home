//! Tiny date math shared by both agencies. No time zone database: CTA only
//! needs differences between two zone-less stamps, and Metra only needs the
//! US Central rules for placing GTFS wall-clock times on the Unix timeline.

/// Days since 1970-01-01 for a proleptic Gregorian date.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`]: `(year, month, day)`.
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Seconds for `YYYY-MM-DDTHH:MM:SS` as if it were UTC. Only meaningful for
/// differences between two stamps from the same zone. `None` if malformed.
pub fn parse_naive_ts(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !(b[10] == b'T' || b[10] == b' ') {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, se) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + se)
}

/// Day of week, 0 = Sunday, for days since the epoch.
fn weekday(days: i64) -> i64 {
    (days + 4).rem_euclid(7)
}

/// Days-since-epoch of the `n`th (1-based) Sunday of a month.
fn nth_sunday(y: i64, m: i64, n: i64) -> i64 {
    let first = days_from_civil(y, m, 1);
    first + (7 - weekday(first)) % 7 + (n - 1) * 7
}

/// UTC offset in seconds for America/Chicago at the given UTC instant
/// (US rules: CDT from the second Sunday of March 2:00 local to the first
/// Sunday of November 2:00 local).
pub fn chicago_offset_at_utc(utc: i64) -> i64 {
    let (y, _, _) = civil_from_days((utc - 6 * 3600).div_euclid(86_400));
    // 2:00 CST = 08:00 UTC at the start, 2:00 CDT = 07:00 UTC at the end.
    let start = nth_sunday(y, 3, 2) * 86_400 + 8 * 3600;
    let end = nth_sunday(y, 11, 1) * 86_400 + 7 * 3600;
    if (start..end).contains(&utc) {
        -5 * 3600
    } else {
        -6 * 3600
    }
}

/// Unix time for a GTFS service day plus an `HH:MM:SS` stop time, where the
/// hour may exceed 23 (service past midnight). GTFS counts that time from
/// "noon minus 12 hours" of the service day, so it is added to local midnight.
pub fn gtfs_local_to_unix(service_day: &str, hms: &str) -> Option<i64> {
    let day = parse_date_yyyymmdd(service_day)?;
    let secs = parse_hms(hms)?;
    // Local midnight in UTC: try both offsets and take the one that round-trips.
    let naive_midnight = day * 86_400;
    for off in [-5 * 3600, -6 * 3600] {
        let utc = naive_midnight - off;
        if chicago_offset_at_utc(utc) == off {
            // For stop times use the offset in force at the service day's start,
            // which is what GTFS's noon-minus-12h rule produces on DST days.
            return Some(utc + secs);
        }
    }
    // Spring-forward gap at midnight never occurs (changes happen at 2:00).
    Some(naive_midnight + 6 * 3600 + secs)
}

pub fn parse_hms(s: &str) -> Option<i64> {
    let mut it = s.trim().split(':');
    let h = it.next()?.parse::<i64>().ok()?;
    let m = it.next()?.parse::<i64>().ok()?;
    let sec = it.next().map_or(Some(0), |x| x.parse::<i64>().ok())?;
    (m < 60 && sec < 61 && h >= 0).then_some(h * 3600 + m * 60 + sec)
}

/// Days since epoch for `YYYYMMDD`.
pub fn parse_date_yyyymmdd(s: &str) -> Option<i64> {
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (y, m, d) = (
        s[0..4].parse().ok()?,
        s[4..6].parse().ok()?,
        s[6..8].parse().ok()?,
    );
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days_from_civil(y, m, d))
}

/// `YYYYMMDD` and weekday (0 = Sunday) of the Chicago-local date at `utc`.
pub fn chicago_date(utc: i64) -> (String, i64) {
    let local = utc + chicago_offset_at_utc(utc);
    let days = local.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    (format!("{y:04}{m:02}{d:02}"), weekday(days))
}

/// `7:42a` style local time for the Chicago wall clock.
pub fn chicago_clock(utc: i64) -> String {
    let local = (utc + chicago_offset_at_utc(utc)).rem_euclid(86_400);
    let (h, m) = (local / 3600, local % 3600 / 60);
    let (h12, ap) = match h {
        0 => (12, 'a'),
        1..=11 => (h, 'a'),
        12 => (12, 'p'),
        _ => (h - 12, 'p'),
    };
    format!("{h12}:{m:02}{ap}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip() {
        for days in [-1, 0, 1, 59, 60, 365, 11_017, 19_000, 20_800, 30_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    }

    #[test]
    fn naive_ts_differences() {
        let a = parse_naive_ts("2026-12-03T08:15:12").unwrap();
        let b = parse_naive_ts("2026-12-03T08:19:12").unwrap();
        assert_eq!(b - a, 240);
        // Midnight and year rollover.
        let a = parse_naive_ts("2026-12-31T23:58:00").unwrap();
        let b = parse_naive_ts("2027-01-01T00:03:00").unwrap();
        assert_eq!(b - a, 300);
        // Leap day.
        let a = parse_naive_ts("2028-02-28T23:59:00").unwrap();
        let b = parse_naive_ts("2028-03-01T00:01:00").unwrap();
        assert_eq!(b - a, 86_400 + 120);
    }

    #[test]
    fn naive_ts_rejects_garbage() {
        for bad in [
            "",
            "not a time",
            "2026-13-03T08:15:12",
            "2026-12-03 25:00:00",
            "2026-12-03",
        ] {
            assert_eq!(parse_naive_ts(bad), None, "{bad}");
        }
    }

    #[test]
    fn chicago_dst_boundaries() {
        // 2026: DST starts Sun Mar 8, ends Sun Nov 1.
        let t = |y: i64, m: i64, d: i64, h: i64| days_from_civil(y, m, d) * 86_400 + h * 3600;
        assert_eq!(chicago_offset_at_utc(t(2026, 3, 8, 7)), -6 * 3600); // 1:00 CST
        assert_eq!(chicago_offset_at_utc(t(2026, 3, 8, 8)), -5 * 3600); // 3:00 CDT
        assert_eq!(chicago_offset_at_utc(t(2026, 11, 1, 6)), -5 * 3600); // 1:00 CDT
        assert_eq!(chicago_offset_at_utc(t(2026, 11, 1, 7)), -6 * 3600); // 1:00 CST
        assert_eq!(chicago_offset_at_utc(t(2026, 7, 4, 12)), -5 * 3600);
        assert_eq!(chicago_offset_at_utc(t(2026, 12, 3, 12)), -6 * 3600);
    }

    #[test]
    fn gtfs_times_past_midnight_and_dst() {
        // 2026-12-03 is CST (UTC-6): 07:42 local = 13:42 UTC.
        let day = days_from_civil(2026, 12, 3) * 86_400;
        assert_eq!(
            gtfs_local_to_unix("20261203", "07:42:00"),
            Some(day + 13 * 3600 + 42 * 60)
        );
        // 25:10:00 is 01:10 the next day.
        assert_eq!(
            gtfs_local_to_unix("20261203", "25:10:00"),
            Some(day + 31 * 3600 + 10 * 60)
        );
        // Summer (CDT, UTC-5): 07:42 local = 12:42 UTC.
        let day = days_from_civil(2026, 7, 4) * 86_400;
        assert_eq!(
            gtfs_local_to_unix("20260704", "07:42:00"),
            Some(day + 12 * 3600 + 42 * 60)
        );
        assert_eq!(gtfs_local_to_unix("2026-07-04", "07:42:00"), None);
    }

    #[test]
    fn chicago_date_and_clock() {
        let utc = days_from_civil(2026, 12, 3) * 86_400 + 13 * 3600 + 42 * 60;
        assert_eq!(chicago_date(utc), ("20261203".into(), 4)); // Thursday
        assert_eq!(chicago_clock(utc), "7:42a");
        // 03:00 UTC Dec 4 is still Dec 3 evening in Chicago.
        let utc = days_from_civil(2026, 12, 4) * 86_400 + 3 * 3600;
        assert_eq!(chicago_date(utc).0, "20261203");
        assert_eq!(chicago_clock(utc), "9:00p");
        assert_eq!(
            chicago_clock(days_from_civil(2026, 12, 3) * 86_400 + 6 * 3600),
            "12:00a"
        );
    }
}
