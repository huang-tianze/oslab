use crate::static_assert;

#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Context {
    pub ra: usize,
    pub sp: usize,
    pub s: [usize; 12], // s0-s11 (x8-x9, x18-x27)
}
static_assert! {
    core::mem::size_of::<Context>() == 112,
    core::mem::offset_of!(Context, ra) == 0,
    core::mem::offset_of!(Context, sp) == 8,
    core::mem::offset_of!(Context, s) == 16,
}
impl Context {
    pub const fn zeroed() -> Self {
        Self {
            ra: 0,
            sp: 0,
            s: [0; 12],
        }
    }

    pub fn init_user(
        &mut self,
        kernel_stack_top: usize,
        user_entry: usize,
        user_sp: usize,
        user_gp: usize,
        argc: usize,
    ) {
        *self = Self {
            ra: user_bootstrap as *const () as usize,
            sp: kernel_stack_top,
            s: [0; 12],
        };
        self.s[0] = user_entry;
        self.s[1] = user_sp;
        self.s[2] = user_gp;
        self.s[3] = kernel_stack_top;
        self.s[4] = argc;
    }
}

core::arch::global_asm!(include_str!("context.S"));

unsafe extern "C" {
    pub fn switch_context(prev: *mut Context, next: *const Context);
    fn user_bootstrap();
}
