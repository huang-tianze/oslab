use core::arch::asm;

pub fn now() -> u64 {
    let mut val: u64 = 0;
    unsafe {
        asm! {
            "rdtime {}",
            out(reg) val
        }
    }
    val
}
