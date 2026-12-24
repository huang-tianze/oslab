use crate::abi;
use crate::isa::csr::Sscratch;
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
    Sscratch::write(0);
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
    pub sscratch_restore: usize,
}

static_assert! {
    core::mem::size_of::<Frame>() == 304,
    core::mem::offset_of!(Frame,x) == 0,
    core::mem::offset_of!(Frame,sstatus) == 256,
    core::mem::offset_of!(Frame,sepc) == 264,
    core::mem::offset_of!(Frame,scause) == 272,
    core::mem::offset_of!(Frame,stval) == 280,
    core::mem::offset_of!(Frame,sscratch_restore) == 288
}

core::arch::global_asm!(include_str!("trap.S"));

unsafe extern "C" {
    fn trap_entry();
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
                crate::scheduler::exit_current(-abi::EINVAL, 2);
            } else {
                crate::scheduler::exit_current(value as i64, 1);
            }
        } else if syscall == abi::SYS_WRITE {
            let fd = frame.x[10];
            let result = if fd != 1 && fd != 2 {
                -abi::EBADF
            } else {
                crate::io::write(crate::page::current_root(), frame.x[11], frame.x[12])
            };
            frame.x[10] = result as usize;
            frame.sepc = frame.sepc.wrapping_add(4);
        } else if syscall == abi::SYS_BRK {
            let actual = crate::oslab_wrapper::space_brk(
                crate::page::current_root(),
                frame.x[10] as u64,
            );
            frame.x[10] = actual as usize;
            frame.sepc = frame.sepc.wrapping_add(4);
        } else if syscall == abi::SYS_YIELD {
            frame.x[10] = 0;
            frame.sepc = frame.sepc.wrapping_add(4);
            crate::scheduler::yield_current();
            return;
        } else if syscall == abi::SYS_FILE_CREATE
            || syscall == abi::SYS_FILE_DELETE
            || syscall == abi::SYS_FILE_READ
            || syscall == abi::SYS_FILE_WRITE
            || syscall == abi::SYS_FILE_NEXT
            || syscall == abi::SYS_FILE_STAT
            || syscall == abi::SYS_FILE_RENAME
        {
            let root = crate::page::current_root();
            let a0 = frame.x[10] as u64;
            let a1 = frame.x[11] as u64;
            let a2 = frame.x[12] as u64;
            let a3 = frame.x[13] as u64;
            let result = match syscall {
                abi::SYS_FILE_CREATE => crate::fs::sys_create(root, a0, a1),
                abi::SYS_FILE_DELETE => crate::fs::sys_delete(root, a0, a1),
                abi::SYS_FILE_READ => crate::fs::sys_read(root, a0, a1, a2, a3),
                abi::SYS_FILE_WRITE => crate::fs::sys_write(root, a0, a1, a2, a3),
                abi::SYS_FILE_NEXT => crate::fs::sys_next(root, a0, a1),
                abi::SYS_FILE_STAT => crate::fs::sys_stat(root, a0, a1, a2),
                abi::SYS_FILE_RENAME => crate::fs::sys_rename(root, a0, a1, a2, a3),
                _ => -abi::ENOSYS,
            };
            frame.x[10] = result as usize;
            frame.sepc = frame.sepc.wrapping_add(4);
        } else {
            frame.x[10] = (-abi::ENOSYS) as usize;
            frame.sepc = frame.sepc.wrapping_add(4);
        }
        return;
    }

    // any exception
    if from_user {
        crate::scheduler::exit_current(-abi::EFAULT, 2);
    }

    panic!(
        "unexpected trap: scause={:#x} sepc={:#x} stval={:#x}",
        frame.scause, frame.sepc, frame.stval
    );
}
