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

pub mod elf;
pub mod fs;
pub mod io;
pub mod irq;
pub mod isa;
mod mq;
pub mod oslab_wrapper;
pub mod page;
pub mod process;
pub mod scheduler;
mod spawn;
pub mod switch;
pub mod task;
mod teaching;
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

fn run_shell() -> Result<(), i32> {
    let shell = spawn::from_file(&["shell"], scheduler::Launch::Joinable)?;
    let owner_rc = scheduler::set_stdin_owner(shell);
    let (mut status, mut reason) = (0, 0);
    let rc = unsafe { lab_api::oslab_task_join(shell, &mut status, &mut reason) };
    if rc != 0 {
        return Err(rc);
    }
    let _ = console::oslab_println!("shell reason={} status={}", reason, status);
    if owner_rc != 0 {
        return Err(owner_rc);
    }
    Ok(())
}

fn shell_session() -> Result<(), i32> {
    unsafe extern "C" {
        static mut __ramdisk_start: u8;
        static __ramdisk_used_end: u8;
    }
    let start = &raw mut __ramdisk_start;
    let end = &raw const __ramdisk_used_end;
    let rc = fs::mount(start, (end as usize - start as usize) as u64);
    if rc != 0 {
        return Err(rc);
    }
    let session = unsafe { teaching::run("files") }.and_then(|()| run_shell());
    let end = fs::unmount();
    session.and(if end == 0 { Ok(()) } else { Err(end) })
}

/// 汇编启动时已启用 Sv39，准备好内核栈和内核堆。
/// 函数签名中的 `!` 表示它不会返回给启动代码。
#[unsafe(no_mangle)]
pub extern "C" fn oslab_main() -> ! {
    page::init();
    irq::init();
    irq::init_timer();

    // interactive shell, make build OSLAB_SHELL=1 && make run
    if option_env!("OSLAB_SHELL") == Some("1") {
        if let Err(rc) = shell_session() {
            let _ = console::oslab_println!("session error={}", rc);
        }
    } else {
        unsafe { lab_api::oslab_judge_lab_10_testcase() };
    }

    console::flush();
    let _ = sbi::oslab_sbi_system_reset(0, 0);
    runtime::oslab_unimplemented()
}
