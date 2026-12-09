//! TAI time and the sample index (MXL time: index = TAI time x 48000).

pub const NANOS: u64 = 1_000_000_000;
pub const SAMPLE_RATE: u64 = 48_000;

/// Nanoseconds since the TAI epoch (`CLOCK_TAI`, the clock MXL uses).
pub fn tai_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: valid timespec; CLOCK_TAI exists on Linux.
    unsafe { libc::clock_gettime(libc::CLOCK_TAI, &mut ts) };
    ts.tv_sec as u64 * NANOS + ts.tv_nsec as u64
}

/// Sleep until the absolute TAI time `ns`. Returns early on a signal.
pub fn sleep_until_tai(ns: u64) {
    let ts = libc::timespec {
        tv_sec: (ns / NANOS) as libc::time_t,
        tv_nsec: (ns % NANOS) as libc::c_long,
    };
    // SAFETY: valid timespec.
    unsafe {
        libc::clock_nanosleep(
            libc::CLOCK_TAI,
            libc::TIMER_ABSTIME,
            &ts,
            std::ptr::null_mut(),
        )
    };
}

/// The 48 kHz sample index at TAI time `ns`.
pub fn index_at(ns: u64) -> u64 {
    (u128::from(ns) * u128::from(SAMPLE_RATE) / u128::from(NANOS)) as u64
}

/// The TAI time of sample index `index`.
pub fn time_of(index: u64) -> u64 {
    (u128::from(index) * u128::from(NANOS)).div_ceil(u128::from(SAMPLE_RATE)) as u64
}

/// `CLOCK_TAI - CLOCK_REALTIME` in seconds. Must be 37 (dmf-mxl/mxl#609).
pub fn tai_offset_s() -> i64 {
    let mut tai = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let mut real = tai;
    // SAFETY: valid timespecs.
    unsafe {
        libc::clock_gettime(libc::CLOCK_TAI, &mut tai);
        libc::clock_gettime(libc::CLOCK_REALTIME, &mut real);
    }
    tai.tv_sec - real.tv_sec
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_and_time_round_trip() {
        for index in [0u64, 1, 47_999, 48_000, 1_234_567_890_123] {
            assert_eq!(index_at(time_of(index)), index);
        }
    }
}
