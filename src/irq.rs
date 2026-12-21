use core::cell::UnsafeCell;

use crate::csr;

pub fn disable() {
    csr::clear::<{ csr::SSTATUS }>(1 << 1);
}

pub fn enable() {
    csr::set::<{ csr::SSTATUS }>(1 << 1);
}

// 气笑了，namespace和mod不分，csr::status::sie 位和 csr::SIE 一样名字了
pub fn save_and_disable() -> bool {
    let status = csr::read_and_clear_imm::<{ csr::SSTATUS }, 2>();
    status & 2 != 0
}

pub fn init(trap: usize) {
    disable();
    csr::write::<{ csr::SIE }>(0);
    csr::write::<{ csr::STVEC }>(trap);
}

pub fn set_enable(source: u16, enable: bool) {
    let mask = 1 << source;
    if enable {
        csr::set::<{ csr::SIE }>(mask);
    } else {
        csr::clear::<{ csr::SIE }>(mask);
    }
}

#[repr(C, align(16))]
pub struct TrapFrame {
    pub x: [usize; 32],
    pub sstatus: usize,
    pub sepc: usize,
    pub scause: usize,
    pub stval: usize,
    pub kernel_sp: usize,
}

// 感谢 rust 至今没有一个稳定的 ABI ，使得我可以练习键盘打字速度
// 奥，严格来说，应该感谢没有 std::is_standard_layout_v<T>
const _: () = {
    assert!(core::mem::size_of::<TrapFrame>() == 304);
    assert!(core::mem::offset_of!(TrapFrame, sstatus) == 256);
    assert!(core::mem::offset_of!(TrapFrame, sepc) == 264);
    assert!(core::mem::offset_of!(TrapFrame, scause) == 272);
    assert!(core::mem::offset_of!(TrapFrame, stval) == 280);
    assert!(core::mem::offset_of!(TrapFrame, kernel_sp) == 288);
};

// 函数指针呢？
pub type IrqHandler = unsafe extern "C" fn();
pub type ExcHandler = unsafe extern "C" fn(*mut Trap);

#[repr(C)]
pub struct Trap {
    pub cause: usize,
    pub pc: usize,
    pub value: usize,
    pub frame: *mut TrapFrame,
}

pub const IRQ_KIND: usize = 16;
pub const EXC_KIND: usize = 16;
pub const ECALL_FROM_U: u16 = 8;
pub const S_TIMER: u16 = 5;

struct Tables {
    irq: [Option<IrqHandler>; IRQ_KIND],
    exc: [Option<ExcHandler>; EXC_KIND],
}

struct HandlerSet(UnsafeCell<Tables>);
unsafe impl Sync for HandlerSet {}

static HANDLERS: HandlerSet = HandlerSet(UnsafeCell::new(Tables {
    irq: [None; IRQ_KIND],
    exc: [None; EXC_KIND],
}));

pub fn set_irq_handle(source: u16, callback: Option<IrqHandler>) {
    let saved = save_and_disable();
    let index = source as usize;
    if index < IRQ_KIND {
        unsafe {
            (*HANDLERS.0.get()).irq[index] = callback;
        }
    }
    if saved {
        enable();
    }
}

pub fn set_exc_handle(code: u16, callback: Option<ExcHandler>) {
    let saved = save_and_disable();
    let index = code as usize;
    if index < EXC_KIND {
        unsafe {
            (*HANDLERS.0.get()).exc[index] = callback;
        }
    }
    if saved {
        enable();
    }
}

fn irq_handler(source: usize) -> Option<IrqHandler> {
    if source < IRQ_KIND {
        unsafe { (*HANDLERS.0.get()).irq[source] }
    } else {
        None
    }
}

fn exc_handler(code: usize) -> Option<ExcHandler> {
    if code < EXC_KIND {
        unsafe { (*HANDLERS.0.get()).exc[code] }
    } else {
        None
    }
}

#[allow(clippy::missing_safety_doc)]
pub unsafe extern "C" fn timer_handler() {
    let _ = crate::sbi::oslab_sbi_time_set_timer(u64::MAX);
}

#[unsafe(no_mangle)]
extern "C" fn oslab_trap_dispatch(frame: &mut TrapFrame) {
    let cause = frame.scause;
    if (cause >> 63) != 0 {
        let source = cause & !(1usize << 63);
        match irq_handler(source) {
            Some(handler) => unsafe { handler() },
            None => panic!("unregistered interrupt: {}", source),
        }
        return;
    }
    if cause < EXC_KIND {
        if let Some(handler) = exc_handler(cause) {
            let mut trap = Trap {
                cause,
                pc: frame.sepc,
                value: frame.stval,
                frame: frame as *mut TrapFrame,
            };
            unsafe { handler(&mut trap) };
            frame.sepc = trap.pc;
            return;
        }
        panic!("unregistered exception: {}", cause);
    }
    panic!(
        "unexpected trap: scause={:#x} sepc={:#x}",
        cause, frame.sepc
    );
}
