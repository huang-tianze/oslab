use crate::page;
use crate::process;
use crate::runtime::KernelCell;
use crate::switch::{Context, switch_context};
use crate::task::{self, TASK_SLOTS, Task, TaskState};

struct SchedulerState {
    tasks: [Option<Task>; TASK_SLOTS],
    current: Option<usize>,
    runner_context: usize,
    cursor: usize,
    next_id: u64,
}

static SCHEDULER: KernelCell<SchedulerState> = KernelCell::new(SchedulerState {
    tasks: [None; TASK_SLOTS],
    current: None,
    runner_context: 0,
    cursor: 0,
    next_id: 1,
});

pub struct ExitInfo {
    pub status: i64,
    pub reason: u32,
}

pub fn add_task(
    root: usize,
    user_entry: usize,
    user_sp: usize,
    user_gp: usize,
    argc: usize,
    owns_process: bool,
) -> Result<u64, i32> {
    let Some(slot) = SCHEDULER.with(|s| s.tasks.iter().position(|slot| slot.is_none())) else {
        return Err(-(crate::abi::EAGAIN as i32));
    };
    if !process::acquire_task(root) {
        return Err(-(crate::abi::EINVAL as i32));
    }
    let Some(id) = SCHEDULER.with(|s| {
        let id = s.next_id;
        let next = id.checked_add(1)?;
        s.next_id = next;
        Some(id)
    }) else {
        process::release_task(root);
        return Err(-(crate::abi::EOVERFLOW as i32));
    };
    let kernel_stack_top = task::kernel_stack_top(slot);
    let mut context = Context::zeroed();
    context.init_user(kernel_stack_top, user_entry, user_sp, user_gp, argc);
    let stored = SCHEDULER.with(|s| {
        if s.tasks[slot].is_some() {
            return false;
        }
        s.tasks[slot] = Some(Task {
            id,
            root,
            context,
            state: TaskState::Ready,
            exit_status: 0,
            exit_reason: 0,
            owns_process,
        });
        true
    });
    if !stored {
        process::release_task(root);
        return Err(-(crate::abi::EAGAIN as i32));
    }
    Ok(id)
}

pub fn task_root(id: u64) -> Option<usize> {
    SCHEDULER.with(|s| {
        s.tasks
            .iter()
            .flatten()
            .find(|task| task.id == id)
            .map(|task| task.root)
    })
}

fn task_state(id: u64) -> Option<TaskState> {
    SCHEDULER.with(|s| {
        s.tasks
            .iter()
            .flatten()
            .find(|task| task.id == id)
            .map(|task| task.state)
    })
}

fn take_ready() -> Option<(usize, usize)> {
    SCHEDULER.with(|s| -> Option<(usize, usize)> {
        for step in 0..TASK_SLOTS {
            let idx = (s.cursor + step) % TASK_SLOTS;
            let ready_root = match s.tasks[idx].as_mut() {
                Some(task) if task.state == TaskState::Ready => {
                    task.state = TaskState::Running;
                    Some(task.root)
                }
                _ => None,
            };
            if let Some(root) = ready_root {
                s.current = Some(idx);
                s.cursor = (idx + 1) % TASK_SLOTS;
                return Some((idx, root));
            }
        }
        None
    })
}

fn run_scheduler(target: Option<u64>) -> Result<(), i32> {
    if SCHEDULER.with(|s| s.runner_context != 0) {
        return Err(-(crate::abi::EBUSY as i32));
    }
    if let Some(id) = target {
        match task_state(id) {
            None => return Err(-(crate::abi::ENOENT as i32)),
            Some(TaskState::Exited) => return Ok(()),
            _ => {}
        }
    }

    let caller_root = page::current_root();
    let mut kernel_ctx = Context::zeroed();
    let runner_addr = &mut kernel_ctx as *mut Context as usize;
    SCHEDULER.with(|s| {
        s.runner_context = runner_addr;
    });

    let outcome = (|| -> Result<(), i32> {
        loop {
            if let Some(id) = target {
                match task_state(id) {
                    None => return Err(-(crate::abi::ENOENT as i32)),
                    Some(TaskState::Exited) => break,
                    _ => {}
                }
            }

            let Some((idx, root)) = take_ready() else {
                if target.is_some() {
                    return Err(-(crate::abi::EAGAIN as i32));
                }
                break;
            };

            let context_ptr = SCHEDULER.with(|s| {
                &s.tasks[idx]
                    .as_ref()
                    .expect("scheduler: task missing")
                    .context as *const Context
            });
            page::activate(root);
            unsafe { switch_context(&mut kernel_ctx, context_ptr) };

            SCHEDULER.with(|s| {
                if let Some(current) = s.current
                    && s.tasks[current].is_some_and(|task| task.state != TaskState::Running)
                {
                    s.current = None;
                }
            });
        }
        Ok(())
    })();

    SCHEDULER.with(|s| {
        s.current = None;
        s.runner_context = 0;
    });
    page::activate(caller_root);
    crate::isa::fence::fence_i();
    outcome
}

pub fn run_all() -> i32 {
    match run_scheduler(None) {
        Ok(()) => 0,
        Err(code) => code,
    }
}

pub fn wait_for_exit(id: u64) -> Result<(), i32> {
    run_scheduler(Some(id))
}

pub fn reap_task(id: u64) -> Option<ExitInfo> {
    let removed = SCHEDULER.with(|s| {
        let slot = s
            .tasks
            .iter()
            .position(|slot| matches!(slot, Some(task) if task.id == id))?;
        let task = s.tasks[slot]?;
        if task.state != TaskState::Exited {
            return None;
        }
        s.tasks[slot] = None;
        Some(task)
    })?;

    process::release_task(removed.root);
    if removed.owns_process {
        page::flush_tlb();
        page::destroy_user_root(removed.root);
        process::remove(removed.root);
    }
    Some(ExitInfo {
        status: removed.exit_status,
        reason: removed.exit_reason,
    })
}

pub fn run_once() -> i32 {
    if SCHEDULER.with(|s| s.runner_context != 0) {
        return -(crate::abi::EBUSY as i32);
    }
    let Some((idx, root)) = take_ready() else {
        return 0;
    };
    let caller_root = page::current_root();
    let mut kernel_ctx = Context::zeroed();
    let runner_addr = &mut kernel_ctx as *mut Context as usize;
    SCHEDULER.with(|s| {
        s.runner_context = runner_addr;
    });
    let context_ptr = SCHEDULER.with(|s| {
        &s.tasks[idx]
            .as_ref()
            .expect("scheduler: task missing")
            .context as *const Context
    });
    page::activate(root);
    unsafe { switch_context(&mut kernel_ctx, context_ptr) };
    SCHEDULER.with(|s| {
        s.current = None;
        s.runner_context = 0;
    });
    page::activate(caller_root);
    crate::isa::fence::fence_i();
    0
}

pub fn yield_current() {
    let (task_ctx, runner_addr) = SCHEDULER.with(|s| {
        let idx = s.current.expect("scheduler: yield without current task");
        let runner = s.runner_context;
        let task = s.tasks[idx]
            .as_mut()
            .expect("scheduler: current task missing");
        task.state = TaskState::Ready;
        (&mut task.context as *mut Context, runner)
    });
    assert_ne!(runner_addr, 0, "scheduler: missing runner context");
    unsafe { switch_context(task_ctx, runner_addr as *const Context) };
}

pub fn exit_current(status: i64, reason: u32) -> ! {
    let (task_ctx, runner_addr) = SCHEDULER.with(|s| {
        let idx = s.current.expect("scheduler: exit without current task");
        let runner = s.runner_context;
        let task = s.tasks[idx]
            .as_mut()
            .expect("scheduler: current task missing");
        task.state = TaskState::Exited;
        task.exit_status = status;
        task.exit_reason = reason;
        (&mut task.context as *mut Context, runner)
    });
    assert_ne!(runner_addr, 0, "scheduler: missing runner context");
    unsafe { switch_context(task_ctx, runner_addr as *const Context) };
    unreachable!("exited task resumed")
}
