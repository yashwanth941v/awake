pub mod json;
pub mod macos;
pub mod policy;
pub mod updates;

pub const SERVICE_NAME: &str = "com.yashwanth.awake.guard";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn control_name() -> String {
    let uid = unsafe { libc::getuid() };
    format!("com.yashwanth.awake.control.{uid}")
}

pub fn monotonic_secs() -> f64 {
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock_id: libc::clockid_t) -> u64;
    }
    unsafe {
        let ns = clock_gettime_nsec_np(libc::CLOCK_MONOTONIC_RAW);
        (ns as f64) / 1e9
    }
}

pub fn unix_now_secs() -> f64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Format a Unix timestamp as ISO 8601 UTC string (e.g. `2027-01-02T18:30:00Z`).
pub fn format_iso8601_utc(unix_secs: f64) -> String {
    let secs = unix_secs.round() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::gmtime_r(&secs, &mut tm);
    }
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

/// Format a Unix timestamp as local short time (e.g. `3:45 PM` or `15:45` depending on locale).
pub fn format_local_short_time(unix_secs: f64) -> String {
    let secs = unix_secs.round() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&secs, &mut tm);
    }
    let hour24 = tm.tm_hour;
    let ampm = if hour24 >= 12 { "PM" } else { "AM" };
    let hour12 = match hour24 % 12 {
        0 => 12,
        h => h,
    };
    format!("{hour12}:{:02} {ampm}", tm.tm_min)
}
