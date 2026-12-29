/// 1ms 时间片 = 10MHz / 1000
pub const QUANTUM_TICKS: u64 = crate::platform::TIMEBASE_FREQUENCY_HZ / 1000;

pub fn next_stdin_poll(now: u64) -> u64 {
    now.saturating_add(crate::platform::TIMEBASE_FREQUENCY_HZ / 1000)
}

pub fn now() -> u64 {
    let r;
    unsafe {
        core::arch::asm! {
            "rdtime {}",
            out(reg) r,
        }
    }
    r
}

pub fn ticks_to_ns(ticks: u64) -> u64 {
    (ticks as u128 * 1_000_000_000u128 / crate::platform::TIMEBASE_FREQUENCY_HZ as u128) as u64
}

// NOTE: sleep的接口是ns为单位，但是tick = 100ns ，ns2ticks需要上取整
pub fn duration_ticks(seconds: i64, nanos: i64) -> Result<u64, i64> {
    if seconds < 0 || !(0..1_000_000_000).contains(&nanos) {
        return Err(-crate::abi::EINVAL);
    }

    let freq = crate::platform::TIMEBASE_FREQUENCY_HZ as u128;

    let ns = seconds as u128 * 1_000_000_000 + nanos as u128;

    let ticks = (ns * freq).div_ceil(1_000_000_000);

    if ticks >= (1u128 << 63) {
        return Err(-crate::abi::EOVERFLOW);
    }

    Ok(ticks as u64)
}

pub fn set_timer(deadline: u64) {
    let ret = crate::sbi::oslab_sbi_time_set_timer(deadline);

    assert_eq!(ret.error, 0, "SBI TIME failed");
}

pub fn cancel() {
    set_timer(u64::MAX);
}

pub fn next_quantum() -> u64 {
    now()
        .checked_add(QUANTUM_TICKS)
        .expect("quantum deadline overflow")
}

pub fn expired(now: u64, deadline: u64) -> bool {
    now.wrapping_sub(deadline) < (1u64 << 63)
}
