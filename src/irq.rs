use core::cell::UnsafeCell;

use crate::abi;
use crate::isa::csr::{Satp, Sscratch};
use crate::isa::fence::fence_i;
use crate::static_assert;

pub fn disable() {
    crate::csr::SStatus::clear(1u64 << 1);
}

pub fn enable() {
    crate::csr::SStatus::set(1u64 << 1);
}

pub fn init() {
    disable();
    crate::csr::Sie::write(0);
    crate::csr::Stvec::write(trap_entry as *const () as u64);
    crate::csr::Sscratch::write(0);
}

pub fn set_enable(source: u16, enable: bool) {
    let mask = 1u64 << source;
    if enable {
        crate::csr::Sie::set(mask);
    } else {
        crate::csr::Sie::clear(mask);
    }
}

#[repr(C, align(16))]
pub struct Frame {
    pub x: [usize; 32],
    pub sstatus: usize,
    pub sepc: usize,
    pub scause: usize,
    pub stval: usize,
    pub kernel_sp: usize,
}

static_assert! {
    core::mem::size_of::<Frame>() == 304,
    core::mem::offset_of!(Frame,x) == 0,
    core::mem::offset_of!(Frame,sstatus) == 256,
    core::mem::offset_of!(Frame,sepc) == 264,
    core::mem::offset_of!(Frame,scause) == 272,
    core::mem::offset_of!(Frame,stval) == 280,
    core::mem::offset_of!(Frame,kernel_sp) == 288
}

core::arch::global_asm!(include_str!("trap.S"));

unsafe extern "C" {
    fn trap_entry();
    fn enter_user(
        satp: usize,
        entry: usize,
        sp: usize,
        trap_stack_top: usize,
        context: *mut KernelContext,
    ) -> isize;
    fn __oslab_resume();
}

#[repr(C, align(16))]
pub struct KernelContext {
    pub x: [usize; 32],
    pub sstatus: usize,
    pub satp: usize,
}

struct StaticCell<T>(UnsafeCell<T>);

unsafe impl<T> Sync for StaticCell<T> {}

impl<T> StaticCell<T> {
    const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }

    fn ptr(&self) -> *mut T {
        self.0.get()
    }
}

const TRAP_STACK_BYTES: usize = 16 * 1024;

#[repr(C, align(16))]
struct TrapStack([u8; TRAP_STACK_BYTES]);

static KERNEL_CONTEXT: StaticCell<KernelContext> = StaticCell::new(KernelContext {
    x: [0; 32],
    sstatus: 0,
    satp: 0,
});

static TRAP_STACK: StaticCell<TrapStack> = StaticCell::new(TrapStack([0; TRAP_STACK_BYTES]));

static_assert!(core::mem::size_of::<KernelContext>() == 272);

pub fn execute_user(root: usize, entry: usize, sp: usize) -> isize {
    Sscratch::write(0);
    let satp = crate::page::satp_for(root);
    let trap_stack_top = TRAP_STACK.ptr() as usize + TRAP_STACK_BYTES;
    let context = KERNEL_CONTEXT.ptr();
    unsafe { enter_user(satp, entry, sp, trap_stack_top, context) }
}

fn finish_user(frame: &mut Frame, value: isize) {
    unsafe {
        let context = &*KERNEL_CONTEXT.ptr();
        frame.x.copy_from_slice(&context.x);
        frame.x[10] = value as usize;

        let target_satp = context.satp;
        if Satp::read() as usize != target_satp {
            Satp::write(target_satp as u64);
            crate::page::flush_tlb();
        }
        fence_i();

        frame.sepc = __oslab_resume as *const () as usize;
        frame.kernel_sp = 0;

        let old_sstatus = context.sstatus;
        let mut sstatus = old_sstatus & !((1usize << 1) | (1usize << 5) | (1usize << 8));
        if old_sstatus & (1usize << 1) != 0 {
            sstatus |= 1usize << 5;
        }
        sstatus |= 1usize << 8;
        frame.sstatus = sstatus;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn dispatch(frame: &mut Frame) {
    let from_user = frame.sstatus & (1usize << 8) == 0;
    let interrupt = frame.scause & (1usize << 63) != 0;
    let code = frame.scause & !(1usize << 63);

    if interrupt {
        if code == 5 {
            let _ = crate::sbi::oslab_sbi_time_set_timer(u64::MAX);
            return;
        }
        panic!(
            "unexpected interrupt: scause={:#x} sepc={:#x}",
            frame.scause, frame.sepc
        );
    }

    if from_user && code == 8 {
        let syscall = frame.x[17];
        if syscall == abi::SYS_EXIT {
            let value = frame.x[10] as isize;
            if value < 0 || value > i32::MAX as isize {
                finish_user(frame, -(abi::EINVAL as isize));
            } else {
                finish_user(frame, value);
            }
        } else {
            frame.x[10] = (-abi::ENOSYS) as usize;
            frame.sepc = frame.sepc.wrapping_add(4);
        }
        return;
    }

    if from_user {
        finish_user(frame, -(abi::EFAULT as isize));
        return;
    }

    panic!(
        "unexpected trap: scause={:#x} sepc={:#x} stval={:#x}",
        frame.scause, frame.sepc, frame.stval
    );
}
