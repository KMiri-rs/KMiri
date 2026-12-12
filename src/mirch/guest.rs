//! The guest memory of rust-vmm's `vm-memory` crate, as a device sees it in
//! KMiri: every byte a device library reads or writes goes through a DMA
//! access (`dma.rs`), with all its checks.
//!
//! A library asks `GuestMemory::get_slices` for the memory it is about to
//! access, saying whether it reads, writes or both. It gets a buffer of its
//! own (a bounce buffer), never a pointer into the interpreter's memory. If it
//! reads, the buffer is first filled by `device_read`. Each write the library
//! makes to the buffer reports the bytes written through
//! `Bitmap::mark_dirty`, as for dirty-page tracking; those bytes are then
//! written by `device_write`, in the order the library wrote them.
//!
//! The library sees an error of a DMA access only as a failed access, which it
//! may handle as it likes; the error itself is kept and `Guest::finish`
//! returns it. After an error, every access fails without touching memory, so
//! the error is the first thing that went wrong.

use std::cell::RefCell;
use std::fmt;
use std::iter::FusedIterator;
use std::rc::Rc;

use vm_memory::bitmap::{BS, Bitmap, BitmapSlice, WithBitmapSlice};
use vm_memory::guest_memory::GuestMemorySliceIterator;
use vm_memory::{
    Bytes, GuestAddress, GuestMemory, GuestMemoryBackend, GuestMemoryError, GuestMemoryRegion,
    GuestMemoryRegionBytes, GuestUsize, Permissions, VolatileSlice,
};

use super::dma::{device_read, device_write};
use crate::*;

/// The interpreter, and the first error of a DMA access.
struct Sink<'a, 'tcx> {
    cx: RefCell<&'a mut MiriInterpCx<'tcx>>,
    error: RefCell<Option<InterpErrorInfo<'tcx>>>,
}

impl<'tcx> Sink<'_, 'tcx> {
    fn failed(&self) -> bool {
        self.error.borrow().is_some()
    }

    fn keep(&self, result: InterpResult<'tcx>) {
        if let Err(error) = result.report_err() {
            *self.error.borrow_mut() = Some(error);
        }
    }
}

/// A bounce buffer for `len` bytes at physical address `addr`, and what of it
/// has been written back (to find writes that bypass `mark_dirty`).
struct Bounce {
    addr: u64,
    writable: bool,
    buf: Box<[u8]>,
    flushed: RefCell<Box<[u8]>>,
}

/// Guest memory for a device library, for the duration of one call into it.
pub struct Guest<'a, 'tcx> {
    sink: Rc<Sink<'a, 'tcx>>,
    bounces: RefCell<Vec<Rc<Bounce>>>,
}

impl<'a, 'tcx> Guest<'a, 'tcx> {
    pub fn new(this: &'a mut MiriInterpCx<'tcx>) -> Self {
        Guest {
            sink: Rc::new(Sink { cx: RefCell::new(this), error: RefCell::new(None) }),
            bounces: RefCell::new(Vec::new()),
        }
    }

    /// Ends the use of the memory: returns the first error of a DMA access,
    /// or reports a write the library made without `mark_dirty` (which would
    /// be lost).
    pub fn finish(self) -> InterpResult<'tcx> {
        let Guest { sink, bounces } = self;
        for bounce in bounces.into_inner() {
            if bounce.buf != *bounce.flushed.borrow() {
                throw_unsup_format!(
                    "a device library changed guest memory at physical address {:#x} without reporting the write",
                    bounce.addr
                );
            }
        }
        let sink = Rc::into_inner(sink).expect("a slice of guest memory outlived its use");
        if let Some(error) = sink.error.into_inner() {
            return Err(error).into();
        }
        super::rvmm_log::check("a device library")
    }
}

/// Reads `len` bytes at `paddr` through `vm-memory`, as a device library does.
pub fn guest_read<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    paddr: u64,
    len: usize,
) -> InterpResult<'tcx, Vec<u8>> {
    let mut bytes = vec![0u8; len];
    let guest = Guest::new(this);
    let result = guest.read_slice(&mut bytes, GuestAddress(paddr));
    guest.finish()?;
    if let Err(error) = result {
        throw_unsup_format!("a device read of {len} bytes at {paddr:#x}: {error}");
    }
    interp_ok(bytes)
}

/// Writes `bytes` at `paddr` through `vm-memory`, as a device library does.
pub fn guest_write<'tcx>(
    this: &mut MiriInterpCx<'tcx>,
    paddr: u64,
    bytes: &[u8],
) -> InterpResult<'tcx> {
    let guest = Guest::new(this);
    let result = guest.write_slice(bytes, GuestAddress(paddr));
    guest.finish()?;
    if let Err(error) = result {
        throw_unsup_format!("a device write of {} bytes at {paddr:#x}: {error}", bytes.len());
    }
    interp_ok(())
}

/// The "dirty bitmap" of a bounce buffer: what the library writes to it is
/// written to the interpreter's memory when the library reports the write.
#[derive(Clone)]
pub struct Flush<'a, 'tcx> {
    sink: Rc<Sink<'a, 'tcx>>,
    bounce: Rc<Bounce>,
    offset: usize,
}

impl fmt::Debug for Flush<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Flush({:#x}+{})", self.bounce.addr, self.offset)
    }
}

impl<'a, 'tcx> WithBitmapSlice<'_> for Flush<'a, 'tcx> {
    type S = Self;
}

impl BitmapSlice for Flush<'_, '_> {}

impl<'tcx> Bitmap for Flush<'_, 'tcx> {
    fn mark_dirty(&self, offset: usize, len: usize) {
        let start = self.offset + offset;
        let bytes = &self.bounce.buf[start..start + len];
        self.bounce.flushed.borrow_mut()[start..start + len].copy_from_slice(bytes);
        if self.sink.failed() {
            return;
        }
        let paddr = self.bounce.addr + start as u64;
        if !self.bounce.writable {
            let refused = || -> InterpResult<'tcx> {
                throw_unsup_format!(
                    "a device library wrote {len} bytes at physical address {paddr:#x} to memory it asked to read only"
                )
            };
            self.sink.keep(refused());
            return;
        }
        let mut cx = self.sink.cx.borrow_mut();
        let result = device_write(&mut cx, paddr, bytes);
        drop(cx);
        self.sink.keep(result);
    }

    fn dirty_at(&self, _offset: usize) -> bool {
        false
    }

    fn slice_at(&self, offset: usize) -> Self {
        Flush { sink: self.sink.clone(), bounce: self.bounce.clone(), offset: self.offset + offset }
    }
}

struct One<'b, 'a, 'tcx>(Option<VolatileSlice<'b, Flush<'a, 'tcx>>>);

impl<'b, 'a, 'tcx> Iterator for One<'b, 'a, 'tcx> {
    type Item = Result<VolatileSlice<'b, Flush<'a, 'tcx>>, GuestMemoryError>;
    fn next(&mut self) -> Option<Self::Item> {
        self.0.take().map(Ok)
    }
}

impl FusedIterator for One<'_, '_, '_> {}

impl<'b, 'a, 'tcx> GuestMemorySliceIterator<'b, Flush<'a, 'tcx>> for One<'b, 'a, 'tcx> {}

impl<'a, 'tcx> GuestMemory for Guest<'a, 'tcx> {
    type PhysicalMemory = NoBackend;
    type Bitmap = Flush<'a, 'tcx>;

    /// Any range may be asked for; `dma.rs` checks the access when it is made.
    fn check_range(&self, addr: GuestAddress, count: usize, _access: Permissions) -> bool {
        addr.0.checked_add(count as u64).is_some()
    }

    fn get_slices<'b>(
        &'b self,
        addr: GuestAddress,
        count: usize,
        access: Permissions,
    ) -> Result<impl GuestMemorySliceIterator<'b, BS<'b, Flush<'a, 'tcx>>>, GuestMemoryError> {
        if self.sink.failed() || addr.0.checked_add(count as u64).is_none() {
            return Err(GuestMemoryError::InvalidGuestAddress(addr));
        }
        let readable = matches!(access, Permissions::Read | Permissions::ReadWrite);
        let writable = matches!(access, Permissions::Write | Permissions::ReadWrite);
        let buf = if readable {
            let mut cx = self.sink.cx.borrow_mut();
            let result = device_read(&mut cx, addr.0, count);
            drop(cx);
            match result.report_err() {
                Ok(bytes) => bytes,
                Err(error) => {
                    *self.sink.error.borrow_mut() = Some(error);
                    return Err(GuestMemoryError::InvalidGuestAddress(addr));
                }
            }
        } else {
            vec![0; count]
        };
        let bounce = Rc::new(Bounce {
            addr: addr.0,
            writable,
            flushed: RefCell::new(buf.clone().into_boxed_slice()),
            buf: buf.into_boxed_slice(),
        });
        let ptr = bounce.buf.as_ptr().cast_mut();
        self.bounces.borrow_mut().push(bounce.clone());
        let bitmap = Flush { sink: self.sink.clone(), bounce, offset: 0 };
        // SAFETY: the buffer lives in `self.bounces` until `finish`, which
        // takes `self` and so comes after every slice of it; nothing else
        // accesses it.
        Ok(One(Some(unsafe { VolatileSlice::with_bitmap(ptr, count, bitmap, None) })))
    }
}

/// `GuestMemory` names a type of host memory behind the guest's; there is
/// none here (`physical_memory` is `None`).
pub struct NoBackend;
pub struct NoRegion;

impl GuestMemoryRegion for NoRegion {
    type B = ();
    fn len(&self) -> GuestUsize {
        0
    }
    fn start_addr(&self) -> GuestAddress {
        GuestAddress(0)
    }
    fn bitmap(&self) {}
}

impl GuestMemoryRegionBytes for NoRegion {}

impl GuestMemoryBackend for NoBackend {
    type R = NoRegion;
    fn iter(&self) -> impl Iterator<Item = &NoRegion> {
        std::iter::empty()
    }
}
