//! What the machine's console shows: the bytes that the 16550 UART
//! (`uart16550.rs`), the virtio console (`virtio_console.rs`) and semihosting
//! write to standard output, and those that a kernel writes there itself
//! through `miri_write_to_stdout` (as OSTD's `early_print` does under KMiri),
//! in order. Input that arrives once the kernel has printed a text, whichever
//! way it printed it, watches for the text here, as a person or a test harness
//! watching the console does: the keys of a virtio keyboard
//! (`virtio_input.rs`).

use std::cell::RefCell;

thread_local! {
    /// For each watcher, what the console showed since it last looked.
    static WATCHERS: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
}

/// The console shows `bytes`. Returns whether something watches it: a
/// kernel that printed them itself, not through a device, then has the
/// devices look at them before the next basic block
/// (`MiriMachine::next_device_event`), as no device access brings them up to
/// the time.
pub fn console_shows(bytes: &[u8]) -> bool {
    WATCHERS.with(|watchers| {
        let mut watchers = watchers.borrow_mut();
        for shown in watchers.iter_mut() {
            shown.extend_from_slice(bytes);
        }
        !watchers.is_empty()
    })
}

/// A new watcher of the console, which sees what it shows from now on.
pub fn watch_console() -> usize {
    WATCHERS.with(|watchers| {
        let mut watchers = watchers.borrow_mut();
        watchers.push(Vec::new());
        watchers.len() - 1
    })
}

/// What the console showed since `watcher` last looked.
pub fn console_take(watcher: usize) -> Vec<u8> {
    WATCHERS.with(|watchers| std::mem::take(&mut watchers.borrow_mut()[watcher]))
}
