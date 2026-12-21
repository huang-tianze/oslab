use core::{
    arch::asm,
    ptr::{read_volatile, write_volatile},
};

pub fn fence() {
    unsafe {
        asm!("fence iorw, iorw");
    }
}

/// # Safety
///
/// This function deref ptr
pub unsafe fn read_u8(ptr: usize) -> u8 {
    fence();
    let val = unsafe { read_u8_nofence(ptr) };
    fence();
    val
}

/// # Safety
///
/// This function deref ptr
pub unsafe fn read_u8_nofence(ptr: usize) -> u8 {
    unsafe { read_volatile(ptr as *const u8) }
}

pub fn write_u8(ptr: usize, data: u8) {
    fence();
    unsafe {
        write_volatile(ptr as *mut u8, data);
    }
    fence();
}
