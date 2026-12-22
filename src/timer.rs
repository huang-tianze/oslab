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
