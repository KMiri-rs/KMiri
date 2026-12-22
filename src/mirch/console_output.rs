//! What the machine's console shows: the bytes that the kernel stores in its transmit
//! register (`boot_info.rs`) and gives the virtio console (`virtio_console.rs`), and
//! those that a program writes there through `miri_write_to_stdout`, in order.
//! Input that arrives once the kernel has printed a text, whichever way it
//! printed it, watches for the text here (`InputQueue`), as a person or a test
//! harness watching the console does: the bytes that a virtio console receives
//! and the keys of a virtio keyboard (`virtio_input.rs`).

use std::cell::RefCell;
use std::collections::VecDeque;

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
fn watch_console() -> usize {
    WATCHERS.with(|watchers| {
        let mut watchers = watchers.borrow_mut();
        watchers.push(Vec::new());
        watchers.len() - 1
    })
}

/// What the console showed since `watcher` last looked.
fn console_take(watcher: usize) -> Vec<u8> {
    WATCHERS.with(|watchers| std::mem::take(&mut watchers.borrow_mut()[watcher]))
}

/// The input of a device that the KMiri config lists, in order. An entry
/// arrives `delay` nanoseconds after the console has shown its `after` text
/// since the previous entry arrived (`after` empty: from then on). The text is
/// looked for whenever a device is accessed or acts, and before the next basic
/// block after the kernel printed.
pub struct InputQueue<T> {
    /// The entries that have not arrived: `after`, `delay` and the input.
    entries: VecDeque<(Vec<u8>, u64, T)>,
    /// The watch on the console, if an entry waits for a text.
    watcher: Option<usize>,
    /// The end of what the console showed since the previous entry arrived
    /// that can still be the start of the next entry's text.
    shown: Vec<u8>,
    /// When the next entry arrives, once its text was shown.
    due: Option<u64>,
}

impl<T> InputQueue<T> {
    pub fn new(entries: impl Iterator<Item = (Vec<u8>, u64, T)>) -> Self {
        let entries: VecDeque<_> = entries.collect();
        let watcher =
            entries.iter().any(|(after, _, _)| !after.is_empty()).then(watch_console);
        InputQueue { entries, watcher, shown: Vec::new(), due: None }
    }

    /// When the next entry arrives, if its text was shown.
    pub fn due(&self) -> Option<u64> {
        self.due
    }

    /// The input that has arrived by `now` since the last call.
    pub fn arrived(&mut self, now: u64) -> Vec<T> {
        if let Some(watcher) = self.watcher {
            let bytes = console_take(watcher);
            if !self.entries.is_empty() {
                self.shown.extend_from_slice(&bytes);
            }
        }
        let mut arrived = Vec::new();
        while let Some((after, delay, _)) = self.entries.front() {
            if self.due.is_none() {
                let found = after.is_empty()
                    || self.shown.windows(after.len()).any(|window| window == &after[..]);
                if !found {
                    let keep = after.len().saturating_sub(1).min(self.shown.len());
                    self.shown.drain(..self.shown.len() - keep);
                    break;
                }
                self.due = Some(now.saturating_add(*delay));
            }
            if self.due.is_some_and(|due| due > now) {
                break;
            }
            arrived.push(self.entries.pop_front().unwrap().2);
            self.due = None;
            self.shown.clear();
        }
        arrived
    }
}
