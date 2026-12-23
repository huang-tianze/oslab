#![no_std]
//! 启动汇编把处理器交给我们的第一段 Rust 代码。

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
pub mod oslab_wrapper;
pub mod page;
pub mod process;
pub mod scheduler;
pub mod switch;
pub mod task;
pub mod timer;

pub use isa::*;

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

/// 汇编启动时已启用 Sv39，准备好内核栈和内核堆。
/// 函数签名中的 `!` 表示它不会返回给启动代码。
#[unsafe(no_mangle)]
pub extern "C" fn oslab_main() -> ! {
    page::init();
    irq::init();

    unsafe {
        lab_api::oslab_judge_lab_4_group_physical_pages_testcase();
        lab_api::oslab_judge_lab_3_testcase();
        lab_api::oslab_judge_lab_4_group_sv39_testcase();
    }

    console::flush();
    let _ = sbi::oslab_sbi_system_reset(0, 0);
    runtime::oslab_unimplemented()
}
