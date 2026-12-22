//! Small helpers: time without a date library, JavaScript-compatible text slicing, redaction.
use regex::{Captures, Regex};
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

pub fn home_str() -> String {
    home().to_string_lossy().trim_end_matches('/').to_string()
}

/// `~/x` for a path under the home folder.
pub fn tilde(path: &std::path::Path) -> String {
    let p = path.to_string_lossy().to_string();
    match p.strip_prefix(&home_str()) {
        Some(rest) => format!("~{rest}"),
        None => p,
    }
}

pub fn log(msg: &str) {
    use std::io::Write;
    // A full disk must not stop the caller: println! would panic.
    let _ = writeln!(std::io::stdout(), "{} {msg}", &iso(now_ms())[..19].replace('T', " "));
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

/// `Date.prototype.toISOString`.
pub fn iso(ms: i64) -> String {
    let (y, m, d) = civil_from_days(ms.div_euclid(86_400_000));
    let r = ms.rem_euclid(86_400_000);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", r / 3_600_000, r / 60_000 % 60, r / 1000 % 60, r % 1000)
}

/// Milliseconds of an ISO timestamp with a `Z` or `±hh:mm` offset.
pub fn parse_iso(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    if b.len() < 20 || b[10] != b'T' {
        return None;
    }
    let mut t = (days_from_civil(n(0..4)?, n(5..7)?, n(8..10)?) * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?) * 1000;
    let mut i = 19;
    if b[i] == b'.' {
        let start = i + 1;
        i = start + b[start..].iter().take_while(|c| c.is_ascii_digit()).count();
        t += format!("{:0<3}", &s[start..i]).get(..3)?.parse::<i64>().ok()?;
    }
    match *b.get(i)? {
        b'Z' => Some(t),
        sign @ (b'+' | b'-') => {
            let off = (n(i + 1..i + 3)? * 60 + n(i + 4..i + 6)?) * 60_000;
            Some(if sign == b'+' { t - off } else { t + off })
        }
        _ => None,
    }
}

/// Local calendar day (YYYY-MM-DD) in this Mac's time zone.
pub fn local_day(ms: i64) -> String {
    let t = ms.div_euclid(1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

/// Local midnight of a civil date; month may overflow (13 = next January).
pub fn local_midnight(y: i64, m: i64, d: i64) -> i64 {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = (y - 1900) as i32;
    tm.tm_mon = (m - 1) as i32;
    tm.tm_mday = d as i32;
    tm.tm_isdst = -1;
    unsafe { libc::mktime(&mut tm) as i64 * 1000 }
}

pub fn split_day(day: &str) -> (i64, i64, i64) {
    let mut p = day.split('-').map(|x| x.parse().unwrap_or(1));
    (p.next().unwrap_or(1970), p.next().unwrap_or(1), p.next().unwrap_or(1))
}

pub fn add_days(day: &str, n: i64) -> String {
    let (y, m, d) = split_day(day);
    let (y, m, d) = civil_from_days(days_from_civil(y, m, d) + n);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn is_day(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
}

/// `String.prototype.slice(0, n)`, which counts UTF-16 units. Half a surrogate pair is stored as U+FFFD.
pub fn js_slice(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let mut units = 0;
    for (i, c) in s.char_indices() {
        if units + c.len_utf16() > n {
            return if units < n { format!("{}\u{fffd}", &s[..i]) } else { s[..i].to_string() };
        }
        units += c.len_utf16();
    }
    s.to_string()
}

fn mask(m: &str) -> String {
    format!("{}…[redacted]", js_slice(m, 4))
}

static SECRETS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?-u:\b)sk[-_][A-Za-z0-9_-]{8,}",
        r"(?-u:\b)(ghp|gho|ghs|github_pat)_[A-Za-z0-9_]{10,}",
        r"(?-u:\b)AKIA[0-9A-Z]{12,}",
        r"(?-u:\b)xox[abpr]-[A-Za-z0-9-]{10,}",
        r"(?-u:\b)[A-Za-z0-9_-]{24,}\.[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{20,}(?-u:\b)",
    ]
    .iter()
    .map(|r| Regex::new(r).unwrap())
    .collect()
});

/// Masks anything that looks like a credential in transcript text before it is stored.
pub fn redact(text: &str) -> String {
    let mut out = text.to_string();
    for re in SECRETS.iter() {
        if re.is_match(&out) {
            out = re.replace_all(&out, |c: &Captures| mask(&c[0])).into_owned();
        }
    }
    out
}

static ARG_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?-u:\b)(sk[-_][A-Za-z0-9_-]{8,}|(?:ghp|gho|ghs|github_pat)_[A-Za-z0-9_]{10,}|AKIA[0-9A-Z]{12,}|xox[abpr]-[A-Za-z0-9-]{10,})|((?:token|key|secret|password|passwd|apikey|api-key)[=:\s]+)\S+").unwrap()
});

/// Masks credential-looking values in command lines, including `--token value`.
pub fn redact_args(text: &str) -> String {
    ARG_SECRET
        .replace_all(text, |c: &Captures| match c.get(2) {
            Some(prefix) => format!("{}[redacted]", prefix.as_str()),
            None => mask(&c[0]),
        })
        .into_owned()
}

unsafe extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut libc::c_void, goal: usize) -> usize;
}

/// Returns freed heap pages to macOS after a burst of work.
pub fn release_memory() {
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_round_trip_and_offsets() {
        assert_eq!(iso(1_796_000_000_123), "2026-11-30T00:53:20.123Z");
        assert_eq!(parse_iso("2026-11-30T00:53:20.123Z"), Some(1_796_000_000_123));
        assert_eq!(parse_iso("2026-12-12T15:00:00+01:00"), parse_iso("2026-12-12T14:00:00Z"));
        assert_eq!(parse_iso("nope"), None);
    }

    #[test]
    fn day_arithmetic_crosses_months() {
        assert_eq!(add_days("2026-12-31", 1), "2027-01-01");
        assert_eq!(add_days("2028-03-01", -1), "2028-02-29");
        assert!(is_day("2026-12-22") && !is_day("2026-1-22"));
    }

    #[test]
    fn slices_like_javascript() {
        assert_eq!(js_slice("añb", 2), "añ");
        assert_eq!(js_slice("a😀b", 2), "a\u{fffd}");
        assert_eq!(js_slice("a😀b", 3), "a😀");
    }

    #[test]
    fn masks_credentials() {
        assert_eq!(redact("use sk-abcdefghijkl now"), "use sk-a…[redacted] now");
        assert_eq!(redact_args("run --token hunter2 -v"), "run --token [redacted] -v");
        assert_eq!(redact_args("MYTOKEN=abc"), "MYTOKEN=[redacted]");
        assert_eq!(redact_args("ghp_abcdefghijkl"), "ghp_…[redacted]");
    }
}
