//! CSR 读写封装，对应 C++ 的 `template <auto R> struct CSR<R>`。
//!
//! 映射关系：
//! - 模板参数 `R`              → `CsrReg<NUM, WRITABLE>` 的 const 泛型参数
//! - `Traits<R>::Value`        → 这里统一用 `u64`（Word）表示
//! - `Traits<R>::Mask` 重载    → 任意 `impl Into<u64>` 的掩码类型都可传入
//! - `requires(Traits::writable)` → 写操作只实现于 `CsrReg<NUM, true>`
//! - `asm volatile` + `"memory"`  → `asm!` 默认即 volatile；不写 `nomem`
//!   等价于 memory clobber（允许编译器认为它读写内存）

use super::reg::CsrReg;

impl<const NUM: u16, const WRITABLE: bool> CsrReg<NUM, WRITABLE> {
    /// `csrr`：读取 CSR。
    #[inline(always)]
    pub fn read() -> u64 {
        let value: u64;
        unsafe {
            core::arch::asm!(
                "csrr {0}, {1}",
                out(reg) value,
                const NUM,
                options(nostack, preserves_flags),
            );
        }
        value
    }
}

impl<const NUM: u16> CsrReg<NUM, true> {
    /// `csrw`：写入 CSR。
    #[inline(always)]
    pub fn write(value: u64) {
        unsafe {
            core::arch::asm!(
                "csrw {0}, {1}",
                const NUM,
                in(reg) value,
                options(nostack, preserves_flags),
            );
        }
    }

    /// `csrs`：置位（接受 Word 或 `Into<u64>` 的掩码）。
    #[inline(always)]
    pub fn set(mask: impl Into<u64>) {
        let mask: u64 = mask.into();
        unsafe {
            core::arch::asm!(
                "csrs {0}, {1}",
                const NUM,
                in(reg) mask,
                options(nostack, preserves_flags),
            );
        }
    }

    /// `csrc`：清位（接受 Word 或 `Into<u64>` 的掩码）。
    #[inline(always)]
    pub fn clear(mask: impl Into<u64>) {
        let mask: u64 = mask.into();
        unsafe {
            core::arch::asm!(
                "csrc {0}, {1}",
                const NUM,
                in(reg) mask,
                options(nostack, preserves_flags),
            );
        }
    }

    /// `csrrw`：原子读改写，返回旧值。
    #[inline(always)]
    pub fn read_and_write(value: u64) -> u64 {
        let old: u64;
        unsafe {
            core::arch::asm!(
                "csrrw {0}, {1}, {2}",
                out(reg) old,
                const NUM,
                in(reg) value,
                options(nostack, preserves_flags),
            );
        }
        old
    }

    /// `csrrs`：原子置位，返回旧值。
    #[inline(always)]
    pub fn read_and_set(mask: impl Into<u64>) -> u64 {
        let mask: u64 = mask.into();
        let old: u64;
        unsafe {
            core::arch::asm!(
                "csrrs {0}, {1}, {2}",
                out(reg) old,
                const NUM,
                in(reg) mask,
                options(nostack, preserves_flags),
            );
        }
        old
    }

    /// `csrrc`：原子清位，返回旧值。
    #[inline(always)]
    pub fn read_and_clear(mask: impl Into<u64>) -> u64 {
        let mask: u64 = mask.into();
        let old: u64;
        unsafe {
            core::arch::asm!(
                "csrrc {0}, {1}, {2}",
                out(reg) old,
                const NUM,
                in(reg) mask,
                options(nostack, preserves_flags),
            );
        }
        old
    }

    /// `csrrwi`：zimm 为 5 位无符号立即数（0..=31）。
    #[inline(always)]
    pub fn read_and_write_imm<const IMM: u64>() -> u64 {
        const {
            assert!(IMM <= 31, "csrrwi zimm is a 5-bit unsigned immediate");
        }
        let old: u64;
        unsafe {
            core::arch::asm!(
                "csrrwi {0}, {1}, {2}",
                out(reg) old,
                const NUM,
                const IMM,
                options(nostack, preserves_flags),
            );
        }
        old
    }

    /// `csrrsi`：zimm 为 5 位无符号立即数（0..=31）。
    #[inline(always)]
    pub fn read_and_set_imm<const IMM: u64>() -> u64 {
        const {
            assert!(IMM <= 31, "csrrsi zimm is a 5-bit unsigned immediate");
        }
        let old: u64;
        unsafe {
            core::arch::asm!(
                "csrrsi {0}, {1}, {2}",
                out(reg) old,
                const NUM,
                const IMM,
                options(nostack, preserves_flags),
            );
        }
        old
    }

    /// `csrrci`：zimm 为 5 位无符号立即数（0..=31）。
    #[inline(always)]
    pub fn read_and_clear_imm<const IMM: u64>() -> u64 {
        const {
            assert!(IMM <= 31, "csrrci zimm is a 5-bit unsigned immediate");
        }
        let old: u64;
        unsafe {
            core::arch::asm!(
                "csrrci {0}, {1}, {2}",
                out(reg) old,
                const NUM,
                const IMM,
                options(nostack, preserves_flags),
            );
        }
        old
    }
}
