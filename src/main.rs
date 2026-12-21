#![no_std]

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

pub mod csr;
pub mod io;
pub mod irq;
pub mod mmio;
pub mod pager;
pub mod sv39;
pub mod timer;
pub mod user;

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    let _ = oslab_println!("panic! {}", info);
    runtime::oslab_kernel_panic()
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_main() -> ! {
    pager::install_direct_map();
    sv39::init();
    user::install();
    irq::set_irq_handle(irq::S_TIMER, Some(irq::timer_handler));

    unsafe {
        lab_api::oslab_judge_lab_4_group_physical_pages_testcase();
        lab_api::oslab_judge_lab_3_testcase();
        lab_api::oslab_judge_lab_4_group_sv39_testcase();
    }

    let _ = sbi::oslab_sbi_system_reset(0, 0);
    runtime::oslab_unimplemented()
}
