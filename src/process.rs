use crate::runtime::KernelCell;

const PROCESS_SLOTS: usize = 64;

#[derive(Clone, Copy)]
struct ProcessEntry {
    root: usize,
    task_refs: u32,
    brk_initial: usize,
    brk_current: usize,
}

struct ProcessTable {
    entries: [ProcessEntry; PROCESS_SLOTS],
}

static PROCESS_TABLE: KernelCell<ProcessTable> = KernelCell::new(ProcessTable {
    entries: [ProcessEntry {
        root: 0,
        task_refs: 0,
        brk_initial: 0,
        brk_current: 0,
    }; PROCESS_SLOTS],
});

pub fn register(root: usize) -> bool {
    if root == 0 {
        return false;
    }
    PROCESS_TABLE.with(|table| {
        if table.entries.iter().any(|entry| entry.root == root) {
            return false;
        }
        let Some(slot) = table.entries.iter_mut().find(|entry| entry.root == 0) else {
            return false;
        };
        slot.root = root;
        slot.task_refs = 0;
        slot.brk_initial = 0;
        slot.brk_current = 0;
        true
    })
}

pub fn contains(root: usize) -> bool {
    PROCESS_TABLE.with(|table| table.entries.iter().any(|entry| entry.root == root))
}

pub fn acquire_task_ref(root: usize) -> bool {
    PROCESS_TABLE.with(|table| {
        let Some(entry) = table.entries.iter_mut().find(|entry| entry.root == root) else {
            return false;
        };
        let Some(next) = entry.task_refs.checked_add(1) else {
            return false;
        };
        entry.task_refs = next;
        true
    })
}

pub fn release_task_ref(root: usize) {
    PROCESS_TABLE.with(|table| {
        if let Some(entry) = table.entries.iter_mut().find(|entry| entry.root == root) {
            entry.task_refs = entry.task_refs.saturating_sub(1);
        }
    });
}

pub fn task_ref_count(root: usize) -> Option<u32> {
    PROCESS_TABLE.with(|table| {
        table
            .entries
            .iter()
            .find(|entry| entry.root == root)
            .map(|entry| entry.task_refs)
    })
}

pub fn remove(root: usize) -> bool {
    PROCESS_TABLE.with(|table| {
        let Some(entry) = table.entries.iter_mut().find(|entry| entry.root == root) else {
            return false;
        };
        if entry.task_refs != 0 {
            return false;
        }
        entry.root = 0;
        entry.brk_initial = 0;
        entry.brk_current = 0;
        true
    })
}

pub fn init_brk(root: usize, brk_initial: usize) -> i32 {
    if !(0x10000..=0x3ffffdf000).contains(&brk_initial) || brk_initial & (4096 - 1) != 0 {
        return -22;
    }
    PROCESS_TABLE.with(|table| {
        if let Some(entry) = table.entries.iter_mut().find(|entry| entry.root == root) {
            if entry.brk_current != 0 || entry.brk_initial != 0 {
                -17
            } else {
                entry.brk_initial = brk_initial;
                entry.brk_current = brk_initial;
                0
            }
        } else {
            -22
        }
    })
}

pub fn brk_state(root: usize) -> Option<(usize, usize)> {
    PROCESS_TABLE.with(|table| {
        let entry = table.entries.iter().find(|entry| entry.root == root)?;
        if entry.brk_initial == 0 {
            None
        } else {
            Some((entry.brk_initial, entry.brk_current))
        }
    })
}

pub fn set_brk_current(root: usize, current: usize) -> bool {
    PROCESS_TABLE.with(|table| {
        if let Some(entry) = table.entries.iter_mut().find(|entry| entry.root == root) {
            entry.brk_current = current;
            true
        } else {
            false
        }
    })
}
