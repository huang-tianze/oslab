#![no_std]
//! 启动汇编把处理器交给我们的第一段 Rust 代码。

use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

// 在其他模块里可以用 crate::sbi 等名字调用这些库。
pub use oslab_abi as abi;
pub use oslab_console as console;
pub use oslab_kernel_heap as heap;
pub use oslab_runtime as runtime;
pub use oslab_sbi as sbi;

use crate::{
    io::putchar,
    lab_api::{
        oslab_course_input_count, oslab_course_input_name, oslab_course_input_size,
        oslab_judge_lab_2_testcase,
    },
};

#[path = "../lib/lab_api.rs"]
pub mod lab_api;
#[path = "../config/platform.rs"]
pub mod platform;

pub mod io;
pub mod isa;
pub mod mmio;

// 目前还没有串口驱动。实验一之后，可以在等待前打印 _info 帮助排错。
#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    let _ = oslab_console::oslab_println!("{}", info);
    runtime::oslab_kernel_panic()
}

type Callback = unsafe extern "C" fn(u64) -> u64;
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
    let _ = console::oslab_println!("x={} direct={} callback={} calls={}", x, direct, back, n);
}

/// 汇编启动时已启用 Sv39，准备好内核栈和内核堆。
/// 函数签名中的 `!` 表示它不会返回给启动代码。
#[unsafe(no_mangle)]
pub extern "C" fn oslab_main() -> ! {
    {
        try_input(7);
    }

    {
        let b = core::alloc::Layout::from_size_align(32, 16).unwrap();
        let heap_mem = heap::fallible_allocate(b).unwrap();
        unsafe {
            let heap_mem = heap_mem.as_ptr();
            *heap_mem.add(31) = 1;
            let _ = console::oslab_println!("{}", *heap_mem.add(31));
        }
        unsafe {
            heap::deallocate(
                heap_mem,
                core::alloc::Layout::from_size_align(32, 16).unwrap(),
            );
        }
    }

    unsafe {
        let cnt = oslab_course_input_count();
        let _ = console::oslab_println!("{cnt}");
        for i in 0..cnt {
            let _ = console::oslab_println!("{} ", oslab_course_input_size(i));
            let mut c = oslab_course_input_name(i);
            while *c != b'\0' {
                putchar(*c);
                c = c.add(1);
            }
            putchar(b'\n');
        }
    }

    unsafe {
        oslab_judge_lab_2_testcase();
    }

    let _ = console::write_line(format_args!("UART done"));
    console::flush();
    let _ = sbi::oslab_sbi_system_reset(0, 0);
    runtime::oslab_unimplemented()
}
