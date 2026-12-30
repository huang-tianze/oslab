use crate::{abi, console, devices, gpu_session, lab_api, page, teaching};
use oslab_virtio_gpu::Error;

const BGRA8888: usize = 1;
const PIXEL_BYTES: usize = 4;

fn errno(error: Error) -> i64 {
    match error {
        Error::OutOfMemory => abi::ENOMEM,
        Error::InvalidGeometry => abi::EINVAL,
        _ => abi::EIO,
    }
}

fn present(
    width: u32,
    height: u32,
    fill: impl FnOnce(&mut [u8]) -> Result<(), i64>,
) -> Result<(), i64> {
    if devices::oslab_gpu_mmio().is_null() {
        return Err(-abi::ENODEV);
    }
    gpu_session::with_display(|gpu| {
        let pixels = gpu.prepare_frame(width, height).map_err(errno)?;
        fill(pixels)?;
        gpu.present_frame().map_err(errno)?;
        Ok(())
    })
    .map_err(|code| -code)
}

pub(crate) fn sys_display_submit(
    addr: usize,
    len: usize,
    width: usize,
    height: usize,
    format: usize,
) -> Result<(), i64> {
    if format != BGRA8888
        || !(1..=1280).contains(&width)
        || !(1..=720).contains(&height)
        || len != width * height * PIXEL_BYTES
    {
        return Err(-abi::EINVAL);
    }
    let root = page::current_root();
    page::check_user_readable(root, addr, len)?;
    present(width as u32, height as u32, |pixels| {
        let n = unsafe {
            lab_api::oslab_space_copy_in(
                root as *mut _,
                pixels.as_mut_ptr().cast(),
                addr as u64,
                pixels.len() as u64,
            )
        };
        if n < 0 {
            return Err(-n);
        }
        if n != len as i64 {
            return Err(abi::EFAULT);
        }
        Ok(())
    })
}

pub(crate) fn demo(mode: &str) -> Result<(), i32> {
    if mode == "draw" {
        present(80, 48, |pixels| {
            for (i, pixel) in pixels.chunks_exact_mut(PIXEL_BYTES).enumerate() {
                let yellow = (56..72).contains(&(i % 80)) && (4..20).contains(&(i / 80));
                pixel.copy_from_slice(if yellow {
                    &[0, 255, 255, 255]
                } else {
                    &[255, 0, 0, 255]
                });
            }
            Ok(())
        })
        .map_err(|code| code as i32)?;
    } else {
        unsafe { teaching::run(mode) }?;
    }
    let _ = console::oslab_println!("{}=0，回到串口终端按回车结束演示。", mode);
    while !matches!(console::try_get(), Some(b'\r' | b'\n')) {
        core::hint::spin_loop();
    }
    Ok(())
}
