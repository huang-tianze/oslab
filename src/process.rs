use crate::runtime::KernelCell;

const PROCESS_SLOTS: usize = 64;

#[derive(Clone, Copy)]
struct ProcessEntry {
    root: usize,
    task_refs: u32,
}

struct ProcessTable {
    entries: [ProcessEntry; PROCESS_SLOTS],
}

static PROCESS_TABLE: KernelCell<ProcessTable> = KernelCell::new(ProcessTable {
    entries: [ProcessEntry {
        root: 0,
        task_refs: 0,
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
        true
    })
}

pub fn contains(root: usize) -> bool {
    PROCESS_TABLE.with(|table| table.entries.iter().any(|entry| entry.root == root))
}

pub fn acquire_task(root: usize) -> bool {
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

pub fn release_task(root: usize) {
    PROCESS_TABLE.with(|table| {
        if let Some(entry) = table.entries.iter_mut().find(|entry| entry.root == root) {
            entry.task_refs = entry.task_refs.saturating_sub(1);
        }
    });
}

pub fn task_refs(root: usize) -> Option<u32> {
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
        true
    })
}
