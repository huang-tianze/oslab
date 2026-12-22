#![no_std]
//! 启动汇编把处理器交给我们的第一段 Rust 代码。

use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

// 在其他模块里可以用 crate::sbi 等名字调用这些库。
pub use oslab_abi as abi;
pub use oslab_console as console;
pub use oslab_kernel_heap as heap;
pub use oslab_runtime as runtime;
pub use oslab_sbi as sbi;

#[path = "../lib/lab_api.rs"]
pub mod lab_api;
#[path = "../config/platform.rs"]
pub mod platform;

pub mod io;
pub mod irq;
pub mod isa;
pub mod mmio;
pub mod timer;

pub use isa::*;

use crate::irq::{disable, enable, set_enable};

// 目前还没有串口驱动。实验一之后，可以在等待前打印 _info 帮助排错。
#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    let _ = oslab_console::oslab_println!("{}", info);
    runtime::oslab_kernel_panic()
}

#[macro_export]
macro_rules! static_assert {
    ($exp:expr $(,)?) => {
        const _: () = assert!($exp);
    };

    ($($exp:expr),* $(,)?) => {
        $(
            const _: () = assert!($exp);
        )*
    }
}

static TICKS: AtomicU64 = AtomicU64::new(0);

#[unsafe(no_mangle)]
pub extern "C" fn dispatch(f: &irq::Frame) {
    assert_ne!(f.sstatus & 0x100, 0);
    assert_eq!(f.scause, (1usize << 63) | 5);
    let n = TICKS.fetch_add(1, Relaxed);
    let next = if n < 3 {
        timer::now().wrapping_add(10_000)
    } else {
        u64::MAX
    };
    assert_eq!(sbi::oslab_sbi_time_set_timer(next).error, 0);
}

/// 汇编启动时已启用 Sv39，准备好内核栈和内核堆。
/// 函数签名中的 `!` 表示它不会返回给启动代码。
#[unsafe(no_mangle)]
pub extern "C" fn oslab_main() -> ! {
    let _ = console::oslab_println!("after ticks={}", TICKS.load(Relaxed));
    irq::init();
    let start = timer::now();
    assert_eq!(sbi::oslab_sbi_time_set_timer(start + 10_000).error, 0);
    set_enable(5, true);
    enable();

    while TICKS.load(Relaxed) < 3 && timer::now().wrapping_sub(start) < 10_000_000 {
        core::hint::spin_loop();
    }

    disable();
    let _ = sbi::oslab_sbi_time_set_timer(u64::MAX);
    let _ = console::oslab_println!("after ticks={}", TICKS.load(Relaxed));

    let _ = console::write_line(format_args!("UART done"));
    console::flush();
    let _ = sbi::oslab_sbi_system_reset(0, 0);
    runtime::oslab_unimplemented()
}
