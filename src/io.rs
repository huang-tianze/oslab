pub mod uart {
    #![allow(non_upper_case_globals)]

    use crate::platform::UART0_BASE;
    const uart0: usize = UART0_BASE as usize;

    #[allow(clippy::identity_op)]
    const thr: *mut u8 = (uart0 + 0x00) as *mut u8; // Transmitter Holding Register
    #[allow(clippy::identity_op)]
    const rbr: *const u8 = (uart0 + 0x00) as *const u8; // Receiver Buffer Register
    const lsr: *const u8 = (uart0 + 0x05) as *const u8; // Line Status Register

    #[allow(unused)]
    const lcr: usize = uart0 + 0x03; // Line Control Register
    #[allow(unused)]
    const ier: usize = uart0 + 0x01; // Interrupt Enable Register

    const dr: u8 = 1 << 0; // Data Ready
    const thre: u8 = 1 << 5; // Transmitter Holding Register Empty
    const finished: u8 = 1 << 6;

    pub fn putchar(ch: u8) {
        loop {
            if unsafe { core::ptr::read_volatile(lsr) } & thre != 0 {
                break;
            }
        }
        unsafe { core::ptr::write_volatile(thr, ch) }
    }

    pub fn try_getchar(ch: &mut u8) -> bool {
        if unsafe { core::ptr::read_volatile(lsr) } & dr != 0 {
            *ch = unsafe { core::ptr::read_volatile(rbr) };
            true
        } else {
            false
        }
    }

    pub fn flush() {
        loop {
            if unsafe { core::ptr::read_volatile(lsr) } & finished != 0 {
                break;
            }
        }
    }
}

pub use uart::*;
