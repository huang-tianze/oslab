//! this is only used by Lib `console`
#[path = "../config/platform.rs"]
pub mod platform;

const UART: usize = platform::UART0_BASE as usize;
const LSR: usize = UART + 0x05;
const RBR: usize = UART;
const THR: usize = UART;
const RX_READY: u8 = 1u8 << 0;
const TX_READY: u8 = 1u8 << 5;
const FINISHED: u8 = 1u8 << 6;

unsafe fn uart_read(addr: usize) -> u8 {
    unsafe { core::ptr::read_volatile((addr) as *const u8) }
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_uart_put(byte: u8) {
    unsafe {
        while (uart_read(LSR) & TX_READY) == 0u8 {}
        core::ptr::write_volatile(THR as *mut u8, byte);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_uart_try_get() -> i32 {
    unsafe {
        match uart_read(LSR) & RX_READY {
            0 => -1,
            _ => uart_read(RBR) as i32,
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_uart_flush() {
    unsafe { while uart_read(LSR) & FINISHED == 0 {} }
}
