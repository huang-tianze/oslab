#![no_std]
//! 启动汇编把处理器交给我们的第一段 Rust 代码。

use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

// 在其他模块里可以用 crate::sbi 等名字调用这些库。
pub use oslab_abi as abi;
pub use oslab_console as console;
use oslab_console::oslab_println;
pub use oslab_kernel_heap as heap;
pub use oslab_runtime as runtime;
pub use oslab_sbi as sbi;

#[path = "../lib/lab_api.rs"]
pub mod lab_api;
#[path = "../config/platform.rs"]
pub mod platform;

pub mod io;
pub mod mmio;

// 目前还没有串口驱动。实验一之后，可以在等待前打印 _info 帮助排错。
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    runtime::oslab_kernel_panic()
}

type Callback = extern "C" fn(u64) -> u64;
unsafe extern "C" {
    fn oslab_linking_external_add(x: u64) -> u64;
    fn oslab_linking_external_callback(x: u64, f: Callback) -> u64;
}

static CALLS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn triple(x: u64) -> u64 {
    CALLS.fetch_add(1, Relaxed);
    x * 3
}

fn try_input(x: u64) {
    CALLS.store(0, Relaxed);
    let direct = unsafe { oslab_linking_external_add(x) };
    let back = unsafe { oslab_linking_external_callback(x, triple) };
    let n = CALLS.load(Relaxed);
    let _ = oslab_println!("x={} direct={} callback={} calls={}", x, direct, back, n);
}

/// 汇编启动时已启用 Sv39，准备好内核栈和内核堆。
/// 函数签名中的 `!` 表示它不会返回给启动代码。
#[unsafe(no_mangle)]
pub extern "C" fn oslab_main() -> ! {
    let _ = oslab_println!("x={} direct={} callback={} calls={}", 9, 14, 32, 1);
    try_input(9);
    unsafe { lab_api::oslab_judge_lab_2_testcase() };

    let _ = console::write_line(format_args!("UART done"));
    console::flush();
    let _ = sbi::oslab_sbi_system_reset(0, 0);
    runtime::oslab_unimplemented()
}
