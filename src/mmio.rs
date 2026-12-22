use core::ptr::{read_volatile, write_volatile};

use crate::isa::fence::fence;

pub fn read8_nofence(addr: usize) -> u8 {
    unsafe { read_volatile(addr as *const u8) }
}

pub fn read8(addr: usize) -> u8 {
    fence();
    let r = read8_nofence(addr);
    fence();
    r
}

pub fn read64_nofence(addr: usize) -> u64 {
    unsafe { read_volatile(addr as *const u64) }
}

pub fn read64(addr: usize) -> u64 {
    fence();
    let r = read64_nofence(addr);
    fence();
    r
}

pub fn write8(addr: usize, data: u8) {
    unsafe {
        write_volatile(addr as *mut u8, data);
    }
}

pub fn write64(addr: usize, data: u64) {
    unsafe {
        write_volatile(addr as *mut u64, data);
    }
}
