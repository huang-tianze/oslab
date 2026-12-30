use crate::isa::csr::Sscratch;
use crate::static_assert;
use crate::{abi, mq, scheduler};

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
        let (a0, a1, a2) = (frame.x[10], frame.x[11], frame.x[12]);
        let status = |result: Result<(), i64>| result.err().unwrap_or(0);
        let result = match frame.x[17] {
            abi::SYS_EXIT => scheduler::exit_current(a0 as i64, 1),
            abi::SYS_READ => crate::io::read(a0, a1, a2).map_or_else(|err| err, |n| n as i64),
            abi::SYS_WRITE if a0 == 1 || a0 == 2 => {
                crate::io::write(crate::page::current_root(), a1, a2)
            }
            abi::SYS_WRITE => -abi::EBADF,
            abi::SYS_BRK => {
                crate::oslab_wrapper::space_brk(crate::page::current_root(), a0 as u64) as i64
            }
            abi::SYS_YIELD => {
                scheduler::yield_current();
                0
            }
            abi::SYS_SLEEP => status(sys_sleep(a0, a1)),
            abi::SYS_MQ_CREATE => {
                mq::create(scheduler::current_id()).map_or_else(|err| err, |id| id as i64)
            }
            abi::SYS_MQ_SEND => status(mq::send(
                scheduler::current_id(),
                a0 as u64,
                mq::Input::User(a1),
            )),
            abi::SYS_MQ_RECV => status(mq::recv(a0 as u64, a1)),
            abi::SYS_MQ_DESTROY => status(mq::destroy(scheduler::current_id(), a0 as u64)),
            abi::SYS_SPAWN => crate::spawn::sys_spawn(
                a0 as u64,
                a1 as u64,
                a2 as u64,
                frame.x[13],
                frame.x[14] as u64,
            )
            .map_or_else(|err| err, |id| id as i64),
            abi::SYS_DISPLAY_SUBMIT => status(crate::display::sys_display_submit(
                a0,
                a1,
                a2,
                frame.x[13],
                frame.x[14],
            )),
            abi::SYS_INPUT_READ => crate::input::sys_input_read(a0, a1, a2),
            abi::SYS_FILE_CREATE => {
                crate::fs::sys_create(crate::page::current_root(), a0 as u64, a1 as u64)
            }
            abi::SYS_FILE_DELETE => {
                crate::fs::sys_delete(crate::page::current_root(), a0 as u64, a1 as u64)
            }
            abi::SYS_FILE_READ => crate::fs::sys_read(
                crate::page::current_root(),
                a0 as u64,
                a1 as u64,
                a2 as u64,
                frame.x[13] as u64,
            ),
            abi::SYS_FILE_WRITE => crate::fs::sys_write(
                crate::page::current_root(),
                a0 as u64,
                a1 as u64,
                a2 as u64,
                frame.x[13] as u64,
            ),
            abi::SYS_FILE_NEXT => {
                crate::fs::sys_next(crate::page::current_root(), a0 as u64, a1 as u64)
            }
            abi::SYS_FILE_STAT => {
                crate::fs::sys_stat(crate::page::current_root(), a0 as u64, a1 as u64, a2 as u64)
            }
            abi::SYS_FILE_RENAME => crate::fs::sys_rename(
                crate::page::current_root(),
                a0 as u64,
                a1 as u64,
                a2 as u64,
                frame.x[13] as u64,
            ),
            _ => -abi::ENOSYS,
        };

        frame.x[10] = result as usize;
        frame.sepc = frame.sepc.wrapping_add(4);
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
