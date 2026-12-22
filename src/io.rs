pub mod uart {
    #![allow(non_upper_case_globals)]
    use crate::{isa::fence::fence, mmio, platform::UART0_BASE};
    const uart0: usize = UART0_BASE as usize;

    #[allow(clippy::identity_op)]
    const thr: usize = uart0 + 0x00; // Transmitter Holding Register
    #[allow(clippy::identity_op)]
    const rbr: usize = uart0 + 0x00; // Receiver Buffer Register
    const lsr: usize = uart0 + 0x05; // Line Status Register

    #[allow(unused)]
    const lcr: usize = uart0 + 0x03; // Line Control Register
    #[allow(unused)]
    const ier: usize = uart0 + 0x01; // Interrupt Enable Register

    const dr: u8 = 1 << 0; // Data Ready
    const thre: u8 = 1 << 5; // Transmitter Holding Register Empty
    const finished: u8 = 1 << 6;

    pub fn putchar(ch: u8) {
        loop {
            if mmio::read8_nofence(lsr) & thre != 0 {
                break;
            }
        }
        mmio::write8(thr, ch);
    }

    pub fn try_getchar(ch: &mut u8) -> bool {
        if mmio::read8_nofence(lsr) & dr != 0 {
            *ch = mmio::read8(rbr);
            true
        } else {
            false
        }
    }

    pub fn flush() {
        loop {
            if mmio::read8_nofence(lsr) & finished != 0 {
                break;
            }
        }
        fence();
    }
}

pub use uart::*;

/// Lab.1
#[unsafe(no_mangle)]
pub extern "C" fn oslab_uart_put(byte: u8) {
    putchar(byte);
}

/// Lab.1
#[unsafe(no_mangle)]
pub extern "C" fn oslab_uart_try_get() -> i32 {
    let mut ch = 0;
    match try_getchar(&mut ch) {
        true => ch as i32,
        false => -1,
    }
}

/// Lab.1
#[unsafe(no_mangle)]
pub extern "C" fn oslab_uart_flush() {
    flush();
}
