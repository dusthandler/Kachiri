//! Hora local ↔ segundos desde 1970. MTP cuenta las fechas de los archivos en hora local.

/// Segundos desde 1970 → los mismos, como si la hora local fuera UTC.
#[cfg(windows)]
pub fn unix_to_local(secs: u64) -> i64 {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
    let mut local = SYSTEMTIME::default();
    match unsafe { SystemTimeToTzSpecificLocalTime(None, &to_system(secs as i64), &mut local) } {
        Ok(()) => from_system(&local),
        Err(_) => secs as i64,
    }
}

/// Lo contrario de `unix_to_local`, con el horario de verano que tocara en esa fecha.
#[cfg(windows)]
pub fn local_to_unix(local: i64) -> u64 {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::TzSpecificLocalTimeToSystemTime;
    let mut utc = SYSTEMTIME::default();
    match unsafe { TzSpecificLocalTimeToSystemTime(None, &to_system(local), &mut utc) } {
        Ok(()) => from_system(&utc).max(0) as u64,
        Err(_) => local.max(0) as u64,
    }
}

#[cfg(unix)]
pub fn unix_to_local(secs: u64) -> i64 {
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&(secs as libc::time_t), &mut tm).is_null() {
            return secs as i64;
        }
        days_of(tm.tm_year as i64 + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32) * 86400
            + tm.tm_hour as i64 * 3600
            + tm.tm_min as i64 * 60
            + tm.tm_sec as i64
    }
}

#[cfg(unix)]
pub fn local_to_unix(local: i64) -> u64 {
    let (days, rem) = (local.div_euclid(86400), local.rem_euclid(86400));
    let (y, m, d) = civil(days);
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = (y - 1900) as _;
        tm.tm_mon = m as i32 - 1;
        tm.tm_mday = d as i32;
        tm.tm_hour = (rem / 3600) as i32;
        tm.tm_min = (rem % 3600 / 60) as i32;
        tm.tm_sec = (rem % 60) as i32;
        tm.tm_isdst = -1;
        libc::mktime(&mut tm).max(0) as u64
    }
}

/// Días desde 1970 → (año, mes, día).
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub fn days_of(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

#[cfg(windows)]
fn to_system(secs: i64) -> windows::Win32::Foundation::SYSTEMTIME {
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let (y, m, d) = civil(days);
    windows::Win32::Foundation::SYSTEMTIME {
        wYear: y as u16,
        wMonth: m as u16,
        wDayOfWeek: (days + 4).rem_euclid(7) as u16,
        wDay: d as u16,
        wHour: (rem / 3600) as u16,
        wMinute: (rem % 3600 / 60) as u16,
        wSecond: (rem % 60) as u16,
        wMilliseconds: 0,
    }
}

#[cfg(windows)]
fn from_system(s: &windows::Win32::Foundation::SYSTEMTIME) -> i64 {
    days_of(s.wYear as i64, s.wMonth as u32, s.wDay as u32) * 86400 + s.wHour as i64 * 3600 + s.wMinute as i64 * 60 + s.wSecond as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for t in [1_000_000_000u64, 1_720_000_000, 1_797_811_200] {
            assert_eq!(local_to_unix(unix_to_local(t)), t);
        }
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(days_of(2026, 12, 21), 20808);
    }
}
