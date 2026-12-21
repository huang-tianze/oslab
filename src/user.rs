use core::arch::global_asm;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::abi;
use crate::irq::Trap;
use crate::lab_api::OslabUserResult;
use crate::sv39;

global_asm!(include_str!("user.S"));

unsafe extern "C" {
    fn oslab_trap_entry();
    fn oslab_user_enter(satp: usize, entry: usize, sp: usize, trap_top: usize) -> i64;
    fn oslab_user_exit(status: i64) -> !;
    static oslab_trap_stack: u8;
}

const TRAP_STACK_BYTES: usize = 16384;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static REASON: AtomicU64 = AtomicU64::new(0);

pub fn install() {
    let entry = oslab_trap_entry as *const () as usize;
    crate::irq::init(entry);
    for code in 0..crate::irq::EXC_KIND {
        if code != crate::irq::ECALL_FROM_U as usize {
            crate::irq::set_exc_handle(code as u16, Some(user_fault_handler));
        }
    }
    crate::irq::set_exc_handle(crate::irq::ECALL_FROM_U, Some(user_ecall_handler));
    crate::csr::write::<{ crate::csr::SSCRATCH }>(0);
}

fn trap_stack_top() -> usize {
    core::ptr::addr_of!(oslab_trap_stack) as usize + TRAP_STACK_BYTES
}

unsafe extern "C" fn user_ecall_handler(trap: *mut Trap) {
    let trap = unsafe { &mut *trap };
    let frame = unsafe { &mut *trap.frame };
    let from_user = (frame.sstatus & (1 << 8)) == 0;
    if !from_user || !ACTIVE.load(Ordering::Relaxed) {
        panic!("unexpected ecall: sepc={:#x}", frame.sepc);
    }
    let number = frame.x[17];
    if number == abi::SYS_EXIT {
        let code = frame.x[10] as i64;
        REASON.store(1, Ordering::Relaxed);
        unsafe { oslab_user_exit(code) }
    } else {
        frame.x[10] = (-abi::ENOSYS) as usize;
        trap.pc += 4;
    }
}

unsafe extern "C" fn user_fault_handler(trap: *mut Trap) {
    let trap = unsafe { &mut *trap };
    let frame = unsafe { &mut *trap.frame };
    let from_user = (frame.sstatus & (1 << 8)) == 0;
    if from_user && ACTIVE.load(Ordering::Relaxed) {
        REASON.store(2, Ordering::Relaxed);
        unsafe { oslab_user_exit(-abi::EFAULT) }
    } else {
        panic!(
            "unexpected exception: cause={:#x} sepc={:#x}",
            trap.cause, trap.pc
        );
    }
}

#[unsafe(no_mangle)]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "C" fn oslab_space_execute(
    space: *mut c_void,
    entry: u64,
    sp: u64,
    out: *mut OslabUserResult,
) -> i32 {
    let addr = out as usize;
    if out.is_null() || !addr.is_multiple_of(8) {
        return -(abi::EINVAL as i32);
    }
    let entry = entry as usize;
    let sp = sp as usize;
    if !(sv39::USER_START..sv39::USER_END).contains(&entry) || !entry.is_multiple_of(2) {
        return -(abi::EINVAL as i32);
    }
    if !(sv39::USER_START..=sv39::USER_END).contains(&sp) || !sp.is_multiple_of(16) {
        return -(abi::EINVAL as i32);
    }
    let Some(root) = sv39::space_root(space) else {
        return -(abi::EINVAL as i32);
    };
    if ACTIVE.swap(true, Ordering::Acquire) {
        return -(abi::EBUSY as i32);
    }
    REASON.store(0, Ordering::Relaxed);
    let satp = (8usize << 60) | (root >> 12);
    let status = unsafe { oslab_user_enter(satp, entry, sp, trap_stack_top()) };
    let reason = REASON.load(Ordering::Relaxed);
    unsafe {
        out.write(OslabUserResult { status, reason });
    }
    ACTIVE.store(false, Ordering::Release);
    0
}
