//! RFC 3339 dates and the local forms, and IP addresses, checked by their grammar with no library. A `time` with its
//! offset is [`crate::full_time`]. JSON Schema 2020-12 section 7.2.1 lets a validator assert `format`.

use crate::http_date::{YEAR_DIGITS, days_in_month, is_day};

/// Digits of a month, day, hour, minute or second.
const FIELD_DIGITS: usize = 2;
/// The last hour, minute and second (`60` is the leap second).
const LAST: (u32, u32, u32) = (23, 59, 60);

/// Returns `n` ASCII digits at the start of `s` as a number, and the rest.
fn digits(s: &str, n: usize) -> Option<(u32, &str)> {
    let (head, rest) = s.split_at_checked(n)?;
    head.bytes().all(|b| b.is_ascii_digit()).then(|| (head.parse().ok(), rest)).and_then(|(v, r)| Some((v?, r)))
}

/// Returns the two digits after `separator` at the start of `s` as a number, and the rest.
fn field(s: &str, separator: char) -> Option<(u32, &str)> {
    digits(s.strip_prefix(separator)?, FIELD_DIGITS)
}

/// Returns RFC 3339 `full-date`: `YYYY-MM-DD` with a real day.
#[must_use]
pub(crate) fn is_date(s: &str) -> bool {
    let parsed = (|| {
        let (y, s) = digits(s, YEAR_DIGITS)?;
        let (m, s) = field(s, '-')?;
        let (d, s) = field(s, '-')?;
        Some(s.is_empty() && (1..=days_in_month(y.into(), m.into())?).contains(&d.into()))
    })();
    parsed == Some(true)
}

/// Returns `HH:MM:SS` and an optional `.fraction`: (hour, minute, second, rest).
fn partial_time(s: &str) -> Option<(u32, u32, u32, &str)> {
    let (h, s) = digits(s, FIELD_DIGITS)?;
    let (m, s) = field(s, ':')?;
    let (sec, mut s) = field(s, ':')?;
    if let Some(frac) = s.strip_prefix('.') {
        let n = frac.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        s = frac.get(n..)?;
    }
    let (last_hour, last_minute, leap_second) = LAST;
    (h <= last_hour && m <= last_minute && sec <= leap_second).then_some((h, m, sec, s))
}

/// Returns a time without an offset (`OpenAPI`'s `time-local`).
#[must_use]
pub(crate) fn is_time_local(s: &str) -> bool {
    let (_, last_minute, _) = LAST;
    partial_time(s).is_some_and(|(_, _, sec, rest)| rest.is_empty() && sec <= last_minute)
}

/// `YYYY-MM-DDTHH:MM:SS`, the part of a date-time whose shape is fixed: `0` stands for a digit.
const STAMP: &[u8; 19] = b"0000-00-00T00:00:00";
/// Returns whether each byte of `bytes` fits its byte of [`STAMP`]. Every byte is checked, with no early exit, so the
/// loop compiles to vector instructions.
fn shaped(bytes: &[u8]) -> bool {
    bytes.len() == STAMP.len()
        && bytes.iter().zip(STAMP).fold(true, |ok, (&b, &shape)| {
            ok & match shape {
                b'0' => b.is_ascii_digit(),
                b'T' => (b | ASCII_LOWER) == b't',
                _ => b == shape,
            }
        })
}

/// Returns the `len` digits at `at` of a text that [`shaped`] accepted as a number.
fn number(bytes: &[u8], at: usize, len: usize) -> i64 {
    bytes.get(at..at + len).map_or(0, |d| d.iter().fold(0, |n, b| n * DECIMAL + i64::from(b - b'0')))
}

/// Where the month, day, hour, minute and second of a [`STAMP`] start.
const STAMP_FIELDS: [usize; 5] = [5, 8, 11, 14, 17];

/// Returns RFC 3339 `date-time`: a date, `T` (or `t`) and a full time. The numbers of its fixed part are read from its
/// bytes once they are [`shaped`].
#[must_use]
pub(crate) fn is_date_time(s: &str) -> bool {
    let Some((stamp, rest)) = s.split_at_checked(STAMP.len()) else { return false };
    let stamp = stamp.as_bytes();
    if !shaped(stamp) {
        return false;
    }
    let year = number(stamp, 0, YEAR_DIGITS);
    let [month, day, hour, minute, second] = STAMP_FIELDS.map(|at| number(stamp, at, FIELD_DIGITS));
    is_day(year, month, day) && crate::full_time::completes(hour, minute, second, rest)
}

/// The base of the digits of a date.
const DECIMAL: i64 = 10;

/// The bit that makes an ASCII letter lowercase.
const ASCII_LOWER: u8 = 0x20;

/// Returns a date-time without an offset (`OpenAPI`'s `date-time-local`).
#[must_use]
pub(crate) fn is_date_time_local(s: &str) -> bool {
    s.split_once(['T', 't']).is_some_and(|(d, t)| is_date(d) && is_time_local(t))
}

/// The octets of an IPv4 address.
const OCTETS: usize = 4;

/// Returns RFC 2673 dotted quad: four decimal octets without leading zeros.
#[must_use]
pub(crate) fn is_ipv4(s: &str) -> bool {
    let mut octets = 0;
    s.split('.').all(|p| {
        octets += 1;
        octets <= OCTETS
            && !p.is_empty()
            && p.bytes().all(|b| b.is_ascii_digit())
            && (p.len() == 1 || !p.starts_with('0'))
            && p.parse::<u8>().is_ok()
    }) && octets == OCTETS
}

/// Returns RFC 4291 section 2.2 text forms, with `::` and an IPv4 tail.
#[must_use]
pub(crate) fn is_ipv6(s: &str) -> bool {
    s.is_ascii() && s.parse::<std::net::Ipv6Addr>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_addresses_follow_their_rfcs() {
        assert!(is_date("2020-02-29") && !is_date("2021-02-29") && !is_date("2020-13-01") && !is_date("20-01-01"));
        assert!(is_date("2000-02-29") && !is_date("1900-02-29") && !is_date("2020-00-10") && !is_date("2020-04-31"));
        assert!(is_date_time("1963-06-19T08:30:06.283185Z") && !is_date_time("1963-06-19 08:30:06Z"));
        assert!(
            is_time_local("12:30:00.5") && !is_time_local("12:30:00Z") && is_date_time_local("2024-06-01t12:30:00")
        );
        assert!(is_ipv4("192.168.0.1") && !is_ipv4("087.10.0.1") && !is_ipv4("256.0.0.1"));
        assert!(is_ipv6("::ffff:192.168.0.1") && !is_ipv6("12345::"));
    }

    /// The single pass over the stamp says what the date check and the time check said apart, on each byte changed.
    #[test]
    fn a_date_time_reads_as_its_date_and_its_time() {
        let apart =
            |s: &str| s.split_once(['T', 't']).is_some_and(|(d, t)| is_date(d) && crate::full_time::is_full_time(t));
        let seeds = [
            "2024-06-19T08:30:06Z",
            "2016-12-31t23:59:60.5z",
            "2016-12-31T18:59:60-05:00",
            "2020-02-29T00:00:00+14:00",
        ];
        let swaps = ["0", "9", "-", ":", "T", "t", "Z", "z", " ", ".", "+", "x", "é"];
        for seed in seeds {
            assert!(is_date_time(seed), "{seed}");
            for at in 0..seed.len() {
                let (cut, tail) = seed.split_at(at);
                let after = tail.get(1..).unwrap_or_default();
                for swap in swaps {
                    let changed = format!("{cut}{swap}{after}");
                    assert_eq!(is_date_time(&changed), apart(&changed), "{changed}");
                }
                assert_eq!(is_date_time(cut), apart(cut), "{cut}");
            }
        }
        assert!(!is_date_time("2024-06-19 08:30Z") && !is_date_time("2021-02-29T08:30:06Z"));
    }

    #[test]
    fn a_local_time_has_hours_and_minutes_in_range() {
        assert!(is_time_local("23:59:59"));
        assert!(!is_time_local("24:00:00") && !is_time_local("12:60:00"));
    }
}
