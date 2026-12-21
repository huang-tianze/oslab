//! this is only used by Lib `console`

use crate::{
    mmio::{fence, read_u8_nofence, write_u8},
    platform::UART0_BASE,
};

const UART: usize = UART0_BASE as usize;
const LSR: usize = UART + 0x05;
const RBR: usize = UART;
const THR: usize = UART;
const RX_READY: u8 = 1u8 << 0;
const TX_READY: u8 = 1u8 << 5;
const FINISHED: u8 = 1u8 << 6;

#[unsafe(no_mangle)]
pub extern "C" fn oslab_uart_put(byte: u8) {
    while (unsafe { read_u8_nofence(LSR) } & TX_READY) == 0u8 {}
    write_u8(THR, byte);
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_uart_try_get() -> i32 {
    match unsafe { read_u8_nofence(LSR) } & RX_READY {
        0 => -1,
        _ => unsafe { read_u8_nofence(RBR) as i32 },
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_uart_flush() {
    while unsafe { read_u8_nofence(LSR) } & FINISHED == 0 {}
    fence();
}
