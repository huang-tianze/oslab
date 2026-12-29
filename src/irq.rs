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

const SUPERVISOR_TIMER: u16 = 5;

pub fn init_timer() {
    crate::csr::Scounteren::set(1u64 << 1);
    set_enable(SUPERVISOR_TIMER, true);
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
        if code == SUPERVISOR_TIMER as usize {
            crate::scheduler::on_timer_interrupt(from_user);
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
            // NOTE: lab7需要 exit(-233); 因而负数value合法
            let value = frame.x[10] as isize;
            crate::scheduler::exit_current(value as i64, 1);
        } else if syscall == abi::SYS_READ {
            let result = crate::io::read(frame.x[10], frame.x[11], frame.x[12]);
            frame.x[10] = result.unwrap_or_else(|code| code as usize);
            frame.sepc = frame.sepc.wrapping_add(4);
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
            let actual =
                crate::oslab_wrapper::space_brk(crate::page::current_root(), frame.x[10] as u64);
            frame.x[10] = actual as usize;
            frame.sepc = frame.sepc.wrapping_add(4);
        } else if syscall == abi::SYS_YIELD {
            frame.x[10] = 0;
            frame.sepc = frame.sepc.wrapping_add(4);
            crate::scheduler::yield_current();
            return;
        } else if syscall == abi::SYS_SLEEP {
            let result = sys_sleep(frame.x[10], frame.x[11]);

            frame.x[10] = match result {
                Ok(()) => 0,
                Err(code) => code as usize,
            };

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

fn sys_sleep(req_addr: usize, rem_addr: usize) -> Result<(), i64> {
    use crate::scheduler;
    use crate::task::WaitReason;
    use crate::timer;

    let req = read_user_timespec(req_addr)?;

    if rem_addr != 0 {
        crate::page::check_user_writable(crate::page::current_root(), rem_addr, 16)?;
    }

    let duration = timer::duration_ticks(req.seconds, req.nanoseconds)?;

    if duration == 0 {
        return Ok(());
    }

    let deadline = timer::now().checked_add(duration).ok_or(-abi::EOVERFLOW)?;

    scheduler::block_current(WaitReason::Sleep { deadline });

    Ok(())
}

fn read_user_timespec(addr: usize) -> Result<abi::oslab_timespec, i64> {
    let root = crate::page::current_root();

    let mut req = abi::oslab_timespec::default();

    let rc = unsafe {
        crate::lab_api::oslab_space_copy_in(
            root as *mut core::ffi::c_void,
            core::ptr::addr_of_mut!(req).cast(),
            addr as u64,
            core::mem::size_of::<abi::oslab_timespec>() as u64,
        )
    };

    if rc < 0 {
        return Err(rc);
    }

    Ok(req)
}
