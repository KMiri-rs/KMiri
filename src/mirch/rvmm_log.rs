//! What rust-vmm's virtio libraries say when a driver does something they
//! ignore: a register that does not exist, a status change out of order, a
//! queue whose size or rings are invalid. The libraries do not return an error
//! then; they log a warning and carry on. A KMiri device reports such a use
//! instead, so the warnings of `virtio-queue` and `virtio-device` are caught
//! here and reported once the library returns (`check`).
//!
//! Warnings of the device crates (`virtio-blk`) are not caught: there they
//! describe what the device answers the driver (an I/O error status).

use std::cell::RefCell;

use log::{Level, Log, Metadata, Record};

use crate::*;

/// The crates whose warnings mean "the driver did something the library
/// ignored".
const CAUGHT: &[&str] = &["virtio_queue", "virtio_device"];

struct Capture;

static CAPTURE: Capture = Capture;

thread_local! {
    static IGNORED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

impl Log for Capture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Warn
            && CAUGHT.iter().any(|krate| metadata.target().starts_with(krate))
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            let message = format!("{} ({})", record.args(), record.target());
            IGNORED.with(|ignored| ignored.borrow_mut().push(message));
        }
    }

    fn flush(&self) {}
}

/// Starts catching the warnings; done before a device that uses the
/// libraries is made.
pub fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        log::set_logger(&CAPTURE)
            .expect("KMiri catches the warnings of rust-vmm, so nothing else may set a `log` logger");
        log::set_max_level(log::LevelFilter::Warn);
    });
}

/// Reports the first warning the libraries gave since the last check.
pub fn check<'tcx>(who: &str) -> InterpResult<'tcx> {
    let ignored = IGNORED.with(|ignored| std::mem::take(&mut *ignored.borrow_mut()));
    if let Some(first) = ignored.first() {
        throw_unsup_format!("{who}: the driver did something the device library ignores: {first}");
    }
    interp_ok(())
}
