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

#[path = "../lib/virtio/kernel_hal.rs"]
mod kernel_hal;
oslab_virtio_gpu::kernel_session!(gpu_session, crate::kernel_hal::KernelHal);

mod devices;
mod display;
mod dma;
pub mod elf;
pub mod fs;
mod input;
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

fn shell_session(setup: Option<&str>) -> Result<(), i32> {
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
    let init = setup.map_or(Ok(()), |mode| unsafe { teaching::run(mode) });
    let session = init.and_then(|()| run_shell());
    let end = fs::unmount();
    session.and(if end == 0 { Ok(()) } else { Err(end) })
}

fn interactive(mode: &str) -> Result<(), i32> {
    let start = gpu_session::oslab_display_start();
    if start != 0 {
        return Err(start);
    }
    let session = match mode {
        "draw" | "frame" | "graphics" => display::demo(mode),
        "play" => shell_session(Some("install-play")),
        "files" => shell_session(Some("files")),
        _ => shell_session(None),
    };
    let stop = gpu_session::oslab_display_stop();
    let _ = console::oslab_println!("session={} stop={}", session.err().unwrap_or(0), stop);
    session.and(if stop == 0 { Ok(()) } else { Err(stop) })
}

/// 汇编启动时已启用 Sv39，准备好内核栈和内核堆。
/// 函数签名中的 `!` 表示它不会返回给启动代码。
#[unsafe(no_mangle)]
pub extern "C" fn oslab_main() -> ! {
    page::init();
    irq::init();
    irq::init_timer();

    let mode = option_env!("OSLAB_SHELL");
    let has_app = option_env!("OSLAB_APP").is_some_and(|app| !app.is_empty());
    devices::probe(matches!(mode, Some("draw" | "frame" | "graphics")));
    if mode.is_none() && !has_app {
        unsafe {
            lab_api::oslab_judge_lab_1_testcase();
            lab_api::oslab_judge_lab_2_testcase();
            lab_api::oslab_judge_lab_3_testcase();
            lab_api::oslab_judge_lab_4_testcase();
            lab_api::oslab_judge_lab_5_testcase();
            lab_api::oslab_judge_lab_6_testcase();
            lab_api::oslab_judge_lab_7_testcase();
            lab_api::oslab_judge_lab_8_testcase();
            lab_api::oslab_judge_lab_9_testcase();
            lab_api::oslab_judge_lab_9_group_extensions_testcase();
            lab_api::oslab_judge_lab_10_testcase();
            lab_api::oslab_judge_lab_11_testcase();
        }
    }
    if let Err(rc) = input::init() {
        let _ = console::oslab_println!("keyboard error={}", rc);
    }
    let session = match mode {
        None if has_app => interactive("1"),
        Some(name @ ("1" | "files" | "play" | "draw" | "frame" | "graphics")) => interactive(name),
        _ => {
            unsafe { lab_api::oslab_judge_lab_12_testcase() };
            if mode == Some("after") {
                let _ = console::oslab_println!("[lab12] 开始交互，请在下一个提示符后输入命令。");
                interactive("play")
            } else {
                Ok(())
            }
        }
    };
    if let Err(rc) = session {
        let _ = console::oslab_println!("session error={}", rc);
    }

    console::flush();
    let _ = sbi::oslab_sbi_system_reset(0, 0);
    runtime::oslab_unimplemented()
}
