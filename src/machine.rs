//! Global machine state as well as implementation of the interpreter engine
//! `Machine` trait.

use std::alloc::Layout;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::{fmt, process};

use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use rustc_abi::{Align, ExternAbi, Size};
use rustc_apfloat::{Float, FloatConvert};
use rustc_ast::Mutability;
use rustc_ast::expand::allocator::{self, SpecialAllocatorMethod};
use rustc_attr_ir::{InlineAttr, Linkage};
use rustc_data_structures::either::Either;
use rustc_data_structures::fx::{FxHashMap, FxHashSet};
#[allow(unused)]
use rustc_data_structures::static_assert_size;
use rustc_hir::def::DefKind;
use rustc_log::tracing;
use rustc_middle::middle::codegen_fn_attrs::{CodegenFnAttrFlags, TargetFeatureKind};
use rustc_middle::mir;
use rustc_middle::query::TyCtxtAt;
use rustc_middle::ty::layout::{
    HasTyCtxt, HasTypingEnv, LayoutCx, LayoutError, LayoutOf, TyAndLayout,
};
use rustc_middle::ty::{self, AtomicOrdering, Instance, Ty, TyCtxt};
use rustc_session::config::InliningThreshold;
use rustc_span::def_id::{CrateNum, DefId};
use rustc_span::{Span, Symbol};
use rustc_symbol_mangling::mangle_internal_symbol;
use rustc_target::callconv::FnAbi;
use rustc_target::spec::{Arch, Os};

use crate::alloc_addresses::EvalContextExt;
use crate::concurrency::data_race::{self, NaReadType, NaWriteType};
use crate::concurrency::scheduler::DelayedCallbacks;
use crate::concurrency::thread::StackAddrRecord;
use crate::concurrency::{
    AllocDataRaceHandler, GenmcCtx, GenmcEvalContextExt as _, GlobalDataRaceHandler, weak_memory,
};
use crate::data_structures::range_object_map::RangeObjectMap;
use crate::debugger::reachability;
use crate::helpers::{adjust_stack_addr, is_no_core};
use crate::mirch::{self, IrqConfigToml, PageState, SmpConfigToml, TypedKind};
use crate::*;

/// First real-time signal.
/// `signal(7)` says this must be between 32 and 64 and specifies 34 or 35
/// as typical values.
pub const SIGRTMIN: i32 = 34;

/// Last real-time signal.
/// `signal(7)` says it must be between 32 and 64 and specifies
/// `SIGRTMAX` - `SIGRTMIN` >= 8 (which is the value of `_POSIX_RTSIG_MAX`)
pub const SIGRTMAX: i32 = 42;

/// Each anonymous global (constant, vtable, function pointer, ...) has multiple addresses, but only
/// this many. Since const allocations are never deallocated, choosing a new [`AllocId`] and thus
/// base address for each evaluation would produce unbounded memory usage.
const ADDRS_PER_ANON_GLOBAL: usize = 32;

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum AlignmentCheck {
    /// Do not check alignment.
    None,
    /// Check alignment "symbolically", i.e., using only the requested alignment for an allocation and not its real base address.
    Symbolic,
    /// Check alignment on the actual physical integer address.
    Int,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum RejectOpWith {
    /// Isolated op is rejected with an abort of the machine.
    Abort,

    /// If not Abort, miri returns an error for an isolated op.
    /// Following options determine if user should be warned about such error.
    /// Do not print warning about rejected isolated op.
    NoWarning,

    /// Print a warning about rejected isolated op, with backtrace.
    Warning,

    /// Print a warning about rejected isolated op, without backtrace.
    WarningWithoutBacktrace,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum IsolatedOp {
    /// Reject an op requiring communication with the host. By
    /// default, miri rejects the op with an abort. If not, it returns
    /// an error code, and prints a warning about it. Warning levels
    /// are controlled by `RejectOpWith` enum.
    Reject(RejectOpWith),

    /// Execute op requiring communication with the host, i.e. disable isolation.
    Allow,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum BacktraceStyle {
    /// Prints a terser backtrace which ideally only contains relevant information.
    Short,
    /// Prints a backtrace with all possible information.
    Full,
    /// Prints only the frame that the error occurs in.
    Off,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ValidationMode {
    /// Do not perform any kind of validation.
    No,
    /// Validate the interior of the value, but not things behind references.
    Shallow,
    /// Fully recursively validate references.
    Deep,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum FloatRoundingErrorMode {
    /// Apply a random error (the default).
    Random,
    /// Don't apply any error.
    None,
    /// Always apply the maximum error (with a random sign).
    Max,
}

/// Extra data stored with each stack frame
pub struct FrameExtra<'tcx> {
    /// Extra data for the Borrow Tracker.
    pub borrow_tracker: Option<borrow_tracker::FrameState>,

    /// If this is Some(), then this is a special "catch unwind" frame (the frame of `try_fn`
    /// called by `try`). When this frame is popped during unwinding a panic,
    /// we stop unwinding, use the `CatchUnwindData` to handle catching.
    pub catch_unwind: Option<CatchUnwindData<'tcx>>,

    /// If `measureme` profiling is enabled, holds timing information
    /// for the start of this frame. When we finish executing this frame,
    /// we use this to register a completed event with `measureme`.
    pub timing: Option<measureme::DetachedTiming>,

    /// Indicates how user-relevant this frame is. `#[track_caller]` frames are never relevant.
    /// Frames from user-relevant crates are maximally relevant; frames from other crates are less
    /// relevant.
    pub user_relevance: u8,

    /// Data race detector per-frame data.
    pub data_race: Option<data_race::FrameState>,

    /// Whether this is the frame of an interrupt entry that KMiri called between
    /// two steps of the frame below it. Returning from it resumes that frame
    /// where it stopped, which may be in the middle of a basic block.
    pub irq_resume: bool,
}

impl<'tcx> std::fmt::Debug for FrameExtra<'tcx> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Omitting `timing`, it does not support `Debug`.
        let FrameExtra {
            borrow_tracker,
            catch_unwind,
            timing: _,
            user_relevance,
            data_race,
            irq_resume,
        } = self;
        f.debug_struct("FrameData")
            .field("borrow_tracker", borrow_tracker)
            .field("catch_unwind", catch_unwind)
            .field("user_relevance", user_relevance)
            .field("data_race", data_race)
            .field("irq_resume", irq_resume)
            .finish()
    }
}

impl VisitProvenance for FrameExtra<'_> {
    fn visit_provenance(&self, visit: &mut VisitWith<'_>) {
        let FrameExtra {
            catch_unwind,
            borrow_tracker,
            timing: _,
            user_relevance: _,
            data_race: _,
            irq_resume: _,
        } = self;

        catch_unwind.visit_provenance(visit);
        borrow_tracker.visit_provenance(visit);
    }
}

/// Extra memory kinds
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum MiriMemoryKind {
    /// kernel-managed memory, which is located in pseudo physical memory.
    Kernel,
    /// A `[[pool]]`: memory that an allocator of the kernel manages. It lives as
    /// long as the machine.
    Pool,
    /// `__rust_alloc` memory.
    Rust,
    /// `miri_alloc` memory.
    Miri,
    /// `malloc` memory.
    C,
    /// Windows `HeapAlloc` memory.
    WinHeap,
    /// Windows "local" memory (to be freed with `LocalFree`)
    WinLocal,
    /// Memory for args, errno, env vars, and other parts of the machine-managed environment.
    /// This memory may leak.
    Machine,
    /// Memory allocated by the runtime, e.g. for readdir. Separate from `Machine` because we clean
    /// it up (or expect the user to invoke operations that clean it up) and leak-check it.
    Runtime,
    /// Globals copied from `tcx`.
    /// This memory may leak.
    Global,
    /// Memory for extern statics.
    /// This memory may leak.
    ExternStatic,
    /// Memory for thread-local statics.
    /// This memory may leak.
    Tls,
    /// Memory mapped directly by the program.
    Mmap,
    /// Memory allocated for `getaddrinfo` result.
    SocketAddress,
}

impl From<MiriMemoryKind> for MemoryKind {
    #[inline(always)]
    fn from(kind: MiriMemoryKind) -> MemoryKind {
        MemoryKind::Machine(kind)
    }
}

impl MayLeak for MiriMemoryKind {
    #[inline(always)]
    fn may_leak(self) -> bool {
        use self::MiriMemoryKind::*;
        match self {
            Rust | Miri | C | WinHeap | WinLocal | Runtime | Kernel => false,
            Machine | Global | ExternStatic | Tls | Mmap | SocketAddress | Pool => true,
        }
    }
}

impl MiriMemoryKind {
    /// Whether we have a useful allocation span for an allocation of this kind.
    fn should_save_allocation_span(self) -> bool {
        use self::MiriMemoryKind::*;
        match self {
            // Heap allocations are fine since the `Allocation` is created immediately.
            Rust | Miri | C | WinHeap | WinLocal | Mmap | Kernel => true,
            // Everything else is unclear, let's not show potentially confusing spans.
            Machine | Global | ExternStatic | Tls | Runtime | SocketAddress | Pool => false,
        }
    }
}

impl fmt::Display for MiriMemoryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use self::MiriMemoryKind::*;
        match self {
            Kernel => write!(f, "Kernel"),
            Pool => write!(f, "kernel allocator pool"),
            Rust => write!(f, "Rust heap"),
            Miri => write!(f, "Miri bare-metal heap"),
            C => write!(f, "C heap"),
            WinHeap => write!(f, "Windows heap"),
            WinLocal => write!(f, "Windows local memory"),
            Machine => write!(f, "machine-managed memory"),
            Runtime => write!(f, "language runtime memory"),
            Global => write!(f, "global (static or const)"),
            ExternStatic => write!(f, "extern static"),
            Tls => write!(f, "thread-local static"),
            Mmap => write!(f, "mmap"),
            SocketAddress => write!(f, "socket address"),
        }
    }
}

pub type MemoryKind = interpret::MemoryKind<MiriMemoryKind>;

/// Pointer provenance.
// This needs to be `Eq`+`Hash` because the `Machine` trait needs that because validity checking
// *might* be recursive and then it has to track which places have already been visited.
// These implementations are a bit questionable, and it means we may check the same place multiple
// times with different provenance, but that is in general not wrong.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provenance {
    /// For pointers with concrete provenance. we exactly know which allocation they are attached to
    /// and what their borrow tag is.
    Concrete {
        alloc_id: AllocId,
        /// Borrow Tracker tag.
        tag: BorTag,
    },
    /// Pointers with wildcard provenance are created on int-to-ptr casts. According to the
    /// specification, we should at that point angelically "guess" a provenance that will make all
    /// future uses of this pointer work, if at all possible. Of course such a semantics cannot be
    /// actually implemented in Miri. So instead, we approximate this, erroring on the side of
    /// accepting too much code rather than rejecting correct code: a pointer with wildcard
    /// provenance "acts like" any previously exposed pointer. Each time it is used, we check
    /// whether *some* exposed pointer could have done what we want to do, and if the answer is yes
    /// then we allow the access. This allows too much code in two ways:
    /// - The same wildcard pointer can "take the role" of multiple different exposed pointers on
    ///   subsequent memory accesses.
    /// - In the aliasing model, we don't just have to know the borrow tag of the pointer used for
    ///   the access, we also have to update the aliasing state -- and that update can be very
    ///   different depending on which borrow tag we pick! Stacked Borrows has support for this by
    ///   switching to a stack that is only approximately known, i.e. we over-approximate the effect
    ///   of using *any* exposed pointer for this access, and only keep information about the borrow
    ///   stack that would be true with all possible choices.
    Wildcard,
}

/// The "extra" information a pointer has over a regular AllocId.
#[derive(Copy, Clone, PartialEq)]
pub enum ProvenanceExtra {
    Concrete(BorTag),
    Wildcard,
}

#[cfg(target_pointer_width = "64")]
static_assert_size!(StrictPointer, 24);
// Pointer does not fit as the layout algorithm isn't smart enough (but also, we tried using
// pattern types to get a larger niche that makes this fit and it didn't improve performance).
// #[cfg(target_pointer_width = "64")]
//static_assert_size!(Pointer, 24);
#[cfg(target_pointer_width = "64")]
static_assert_size!(Scalar, 32);

impl fmt::Debug for Provenance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Provenance::Concrete { alloc_id, tag } => {
                // Forward `alternate` flag to `alloc_id` printing.
                if f.alternate() {
                    write!(f, "[{alloc_id:#?}]")?;
                } else {
                    write!(f, "[{alloc_id:?}]")?;
                }
                // Print Borrow Tracker tag.
                write!(f, "{tag:?}")?;
            }
            Provenance::Wildcard => {
                write!(f, "[wildcard]")?;
            }
        }
        Ok(())
    }
}

impl interpret::Provenance for Provenance {
    /// We use absolute addresses in the `offset` of a `StrictPointer`.
    const OFFSET_IS_ADDR: bool = true;

    /// Miri implements wildcard provenance.
    const WILDCARD: Option<Self> = Some(Provenance::Wildcard);

    fn get_alloc_id(self) -> Option<AllocId> {
        match self {
            Provenance::Concrete { alloc_id, .. } => Some(alloc_id),
            Provenance::Wildcard => None,
        }
    }

    fn fmt(ptr: &interpret::Pointer<Self>, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (prov, addr) = ptr.into_raw_parts(); // offset is absolute address
        write!(f, "{:#x}", addr.bytes())?;
        if f.alternate() {
            write!(f, "{prov:#?}")?;
        } else {
            write!(f, "{prov:?}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for ProvenanceExtra {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProvenanceExtra::Concrete(pid) => write!(f, "{pid:?}"),
            ProvenanceExtra::Wildcard => write!(f, "<wildcard>"),
        }
    }
}

impl ProvenanceExtra {
    pub fn and_then<T>(self, f: impl FnOnce(BorTag) -> Option<T>) -> Option<T> {
        match self {
            ProvenanceExtra::Concrete(pid) => f(pid),
            ProvenanceExtra::Wildcard => None,
        }
    }
}

/// Extra per-allocation data
#[derive(Debug)]
pub struct AllocExtra<'tcx> {
    /// Global state of the borrow tracker, if enabled.
    pub borrow_tracker: Option<borrow_tracker::AllocState>,
    /// Extra state for data race detection.
    ///
    /// Invariant: The enum variant must match the enum variant in the `data_race` field on `MiriMachine`
    pub data_race: AllocDataRaceHandler,
    /// A backtrace to where this allocation was allocated.
    /// As this is recorded for leak reports, it only exists
    /// if this allocation is leakable. The backtrace is not
    /// pruned yet; that should be done before printing it.
    pub backtrace: Option<Vec<FrameInfo<'tcx>>>,
    /// Some shims implement APIs that manipulate opaque data stored in memory, or that attach
    /// extra data to particular memory locations. This is where we store that data.
    pub meta_objs: RangeObjectMap<Box<dyn MetaObj>>,
}

// We need a `Clone` impl because the machine passes `Allocation` through `Cow`...
// but that should never end up actually cloning our `AllocExtra`.
impl<'tcx> Clone for AllocExtra<'tcx> {
    fn clone(&self) -> Self {
        panic!("our allocations should never be cloned");
    }
}

impl VisitProvenance for AllocExtra<'_> {
    fn visit_provenance(&self, visit: &mut VisitWith<'_>) {
        let AllocExtra { borrow_tracker, data_race, backtrace: _, meta_objs: _ } = self;

        borrow_tracker.visit_provenance(visit);
        data_race.visit_provenance(visit);
    }
}

/// Precomputed layouts of primitive types
pub struct PrimitiveLayouts<'tcx> {
    pub unit: TyAndLayout<'tcx>,
    pub i8: TyAndLayout<'tcx>,
    pub i16: TyAndLayout<'tcx>,
    pub i32: TyAndLayout<'tcx>,
    pub i64: TyAndLayout<'tcx>,
    pub i128: TyAndLayout<'tcx>,
    pub isize: TyAndLayout<'tcx>,
    pub u8: TyAndLayout<'tcx>,
    pub u16: TyAndLayout<'tcx>,
    pub u32: TyAndLayout<'tcx>,
    pub u64: TyAndLayout<'tcx>,
    pub u128: TyAndLayout<'tcx>,
    pub usize: TyAndLayout<'tcx>,
    pub bool: TyAndLayout<'tcx>,
    pub unit_ptr_mut: TyAndLayout<'tcx>,   // *mut ()
    pub unit_ptr_const: TyAndLayout<'tcx>, // *const ()
    pub void_ptr_mut: TyAndLayout<'tcx>,   // *mut c_void
    pub void_ptr_const: TyAndLayout<'tcx>, // *const c_void
    pub fn_ptr: TyAndLayout<'tcx>,         // extern "C" fn()
}

impl<'tcx> PrimitiveLayouts<'tcx> {
    fn new(layout_cx: LayoutCx<'tcx>) -> Result<Self, &'tcx LayoutError<'tcx>> {
        let tcx = layout_cx.tcx();

        let unit_ptr_mut = Ty::new_mut_ptr(tcx, tcx.types.unit);
        let unit_ptr_const = Ty::new_imm_ptr(tcx, tcx.types.unit);
        // We fall back to `()` if the lang item is missing, so `no_core` works better with Miri.
        let c_void = match tcx.lang_items().c_void() {
            Some(c_void) => ty::Instance::mono(tcx, c_void).ty(tcx, layout_cx.typing_env),
            None => tcx.types.unit,
        };
        let void_ptr_mut = Ty::new_mut_ptr(tcx, c_void);
        let void_ptr_const = Ty::new_imm_ptr(tcx, c_void);

        let sig_kind = ty::FnSigKind::default()
            .set_abi(ExternAbi::C { unwind: false })
            .set_safety(rustc_hir::Safety::Safe);
        let fn_ptr =
            Ty::new_fn_ptr(tcx, ty::Binder::dummy(tcx.mk_fn_sig([], tcx.types.unit, sig_kind)));

        Ok(Self {
            unit: layout_cx.layout_of(tcx.types.unit)?,
            i8: layout_cx.layout_of(tcx.types.i8)?,
            i16: layout_cx.layout_of(tcx.types.i16)?,
            i32: layout_cx.layout_of(tcx.types.i32)?,
            i64: layout_cx.layout_of(tcx.types.i64)?,
            i128: layout_cx.layout_of(tcx.types.i128)?,
            isize: layout_cx.layout_of(tcx.types.isize)?,
            u8: layout_cx.layout_of(tcx.types.u8)?,
            u16: layout_cx.layout_of(tcx.types.u16)?,
            u32: layout_cx.layout_of(tcx.types.u32)?,
            u64: layout_cx.layout_of(tcx.types.u64)?,
            u128: layout_cx.layout_of(tcx.types.u128)?,
            usize: layout_cx.layout_of(tcx.types.usize)?,
            bool: layout_cx.layout_of(tcx.types.bool)?,
            unit_ptr_mut: layout_cx.layout_of(unit_ptr_mut)?,
            unit_ptr_const: layout_cx.layout_of(unit_ptr_const)?,
            void_ptr_mut: layout_cx.layout_of(void_ptr_mut)?,
            void_ptr_const: layout_cx.layout_of(void_ptr_const)?,
            fn_ptr: layout_cx.layout_of(fn_ptr)?,
        })
    }

    pub fn uint(&self, size: Size) -> Option<TyAndLayout<'tcx>> {
        match size.bits() {
            8 => Some(self.u8),
            16 => Some(self.u16),
            32 => Some(self.u32),
            64 => Some(self.u64),
            128 => Some(self.u128),
            _ => None,
        }
    }

    pub fn int(&self, size: Size) -> Option<TyAndLayout<'tcx>> {
        match size.bits() {
            8 => Some(self.i8),
            16 => Some(self.i16),
            32 => Some(self.i32),
            64 => Some(self.i64),
            128 => Some(self.i128),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IrqSource {
    Timer,
    Test,
    Ipi,
    /// A level of the CLINT (`mirch/clint.rs`).
    Clint,
    /// The external interrupt of the PLIC (`mirch/plic.rs`).
    Plic,
    /// A message of the I/O APIC (`mirch/ioapic.rs`).
    IoApic,
    /// A message that a PCI function wrote to the local APIC: MSI-X
    /// (`mirch/msix.rs`).
    Msi,
    /// An interrupt that the config injects: a random one of
    /// `random_vectors`, or one at a program point (`[[irq.inject]]`).
    Injected,
}

/// A pending simulated interrupt, delivered to the entry on the current Miri thread.
pub(crate) struct PendingIrq {
    pub(crate) vector: u8,
    pub(crate) event_id: u64,
    pub(crate) source: IrqSource,
    pub(crate) clock: Option<crate::concurrency::VClock>,
}

/// An interrupt a context is handling. It belongs to the context, not to the
/// CPU: a kernel may switch to another context inside the handler, and the
/// interrupted context finishes the handler when it is switched back to,
/// possibly on another CPU. A handler that sets the interrupt flag can be
/// interrupted in turn, as on the hardware, so a context handles a stack of
/// them (`MiriMachine::irq_active`).
pub(crate) struct ActiveIrq {
    pub(crate) event_id: u64,
    pub(crate) vector: u8,
    pub(crate) source: IrqSource,
    pub(crate) stack_depth: usize,
    pub(crate) was_enabled: bool,
}

pub(crate) struct CpuIrqState {
    pub(crate) enabled: bool,
    pub(crate) pending: VecDeque<PendingIrq>,
    /// The level interrupts that are masked on this CPU, one bit per vector
    /// (`kern_miri_irq_source_set_enabled`).
    pub(crate) masked_sources: [u64; 4],
    /// Whether the CPU has taken an interrupt of its local timer. Until then
    /// the injection counters of `[irq]` leave the timer alone
    /// (`MiriMachine::maybe_queue_timer_irq`).
    pub(crate) local_timer_ticked: bool,
}

impl CpuIrqState {
    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            pending: VecDeque::new(),
            masked_sources: [0; 4],
            local_timer_ticked: false,
        }
    }
}

/// The machine itself.
///
/// If you add anything here that stores machine values, remember to update
/// `visit_all_machine_values`!
pub struct MiriMachine<'tcx> {
    // We carry a copy of the global `TyCtxt` for convenience, so methods taking just `&Evaluator` have `tcx` access.
    pub tcx: TyCtxt<'tcx>,

    /// Global data for borrow tracking.
    pub borrow_tracker: Option<borrow_tracker::GlobalState>,

    /// Depending on settings, this will be `None`,
    /// global data for a data race detector,
    /// or the context required for running in GenMC mode.
    ///
    /// Invariant: The enum variant must match the enum variant of `AllocDataRaceHandler` in the `data_race` field of all `AllocExtra`.
    pub data_race: GlobalDataRaceHandler,

    /// Ptr-int-cast module global data.
    pub alloc_addresses: alloc_addresses::GlobalState,

    /// A set that contains `AllocId`s of cpu-local `Allocation`s
    pub cpu_local_alloc_set: RefCell<FxHashSet<AllocId>>,

    /// The copies of the CPU-local section that the program made with
    /// `kern_miri_link_section_copy`.
    pub cpu_local_copies: RefCell<Vec<crate::alloc_addresses::CpuLocalCopy>>,

    /// Environment variables.
    pub(crate) env_vars: EnvVars<'tcx>,

    /// Return place of the main function.
    pub(crate) main_fn_ret_place: Option<MPlaceTy<'tcx>>,

    /// Program arguments (`Option` because we can only initialize them after creating the ecx).
    /// These are *pointers* to argc/argv because macOS.
    /// We also need the full command line as one string because of Windows.
    pub(crate) argc: Option<Pointer>,
    pub(crate) argv: Option<Pointer>,
    pub(crate) cmd_line: Option<Pointer>,
    /// The binary we pretend to be.
    pub(crate) current_exe: Option<PathBuf>,

    /// TLS state.
    pub(crate) tls: TlsData<'tcx>,

    /// What should Miri do when an op requires communicating with the host,
    /// such as accessing host env vars, random number generation, and
    /// file system access.
    pub(crate) isolated_op: IsolatedOp,

    /// Whether to enforce the validity invariant.
    pub(crate) validation: ValidationMode,

    /// The table of file descriptors.
    pub(crate) fds: shims::FdTable,
    /// The table of directory descriptors.
    pub(crate) dirs: shims::DirTable,

    /// Managing file descriptors whose readiness needs to be updated.
    pub(crate) delayed_callbacks: Rc<DelayedCallbacks>,

    /// This machine's monotone clock.
    pub(crate) monotonic_clock: MonotonicClock,
    /// The command line a semihosting `SYS_GET_CMDLINE` request returns: the
    /// program arguments joined by spaces.
    pub(crate) semihosting_cmdline: String,

    /// The set of threads.
    pub(crate) threads: ThreadManager<'tcx>,

    /// Handles blocking I/O and polling for completion.
    pub(crate) blocking_io: BlockingIoManager,

    /// Task pointer to `ThreadId` mapping.
    /// Threads that run kernel tasks (created by `kern_miri_context_create` or
    /// `kern_miri_init_ap`). A task finds its thread through the id stored in
    /// its saved context, not through this set.
    pub(crate) kernel_threads: FxHashSet<ThreadId>,
    /// Kernel threads that ended because the memory holding their stack was
    /// freed (`alloc_addresses/kernel_object.rs`).
    pub(crate) stackless_threads: FxHashSet<ThreadId>,
    /// The page frames that hold the stacks of kernel threads, each with its
    /// thread: freeing a frame ends the thread (`end_threads_on_frames`).
    pub(crate) stack_frames: std::collections::BTreeSet<(u64, ThreadId)>,
    /// The local that is being freed of a thread that ends because its stack
    /// memory is gone. Its address may no longer be mapped, so it is found by
    /// its allocation alone (`ptr_get_alloc`).
    pub(crate) ended_thread_local: std::cell::Cell<Option<AllocId>>,

    /// Stores which thread is eligible to run on which CPUs.
    /// This has no effect at all, it is just tracked to produce the correct result
    /// in `sched_getaffinity`
    /// This will be `None` when running `#![no_core]` crates.
    pub(crate) thread_cpu_affinity: Option<FxHashMap<ThreadId, shims::CpuAffinityMask>>,

    /// Precomputed `TyLayout`s for primitive data types that are commonly used inside Miri.
    pub(crate) layouts: PrimitiveLayouts<'tcx>,

    /// Allocations that are considered roots of static memory (that may leak).
    pub(crate) static_roots: Vec<AllocId>,

    /// The `measureme` profiler used to record timing information about
    /// the emulated program.
    profiler: Option<measureme::Profiler>,
    /// Used with `profiler` to cache the `StringId`s for event names
    /// used with `measureme`.
    string_cache: FxHashMap<String, measureme::StringId>,

    /// Cache of `Instance` exported under the given `Symbol` name.
    /// `None` means no `Instance` exported under the given name is found.
    pub(crate) exported_symbols_cache: RefCell<FxHashMap<Symbol, Option<Instance<'tcx>>>>,

    /// Cache of whether a foreign symbol resolves to an exported non-foreign item.
    pub(crate) foreign_symbol_resolution_cache: RefCell<FxHashMap<Symbol, bool>>,
    /// Physical addresses for unresolved foreign symbols, configured through `kmiri.toml`.
    pub(crate) foreign_symbol_addr_map: FxHashMap<Symbol, u64>,
    /// KMiri: `DefId` of the `unwinding` crate's `_Unwind_RaiseException`, if it is linked.
    /// The outer `None` means it has not been looked up yet.
    pub(crate) kmiri_raise_exception: Option<Option<DefId>>,
    /// KMiri: `DefId` of the `unwinding` crate's `_Unwind_Backtrace`, if it is linked.
    /// The outer `None` means it has not been looked up yet.
    pub(crate) kmiri_backtrace: Option<Option<DefId>>,
    /// KMiri: `DefId` of `core::arch::x86_64::__cpuid_count`, if it exists on the target.
    /// The outer `None` means it has not been looked up yet.
    pub(crate) kmiri_cpuid_count: Option<Option<DefId>>,

    /// The set of function instances discovered from the entry point.
    pub(crate) reachable_function_instances: reachability::Reachability,

    /// Equivalent setting as RUST_BACKTRACE on encountering an error.
    pub(crate) backtrace_style: BacktraceStyle,

    /// Crates which are considered user-relevant for the purposes of error reporting.
    pub(crate) user_relevant_crates: Vec<CrateNum>,

    /// Mapping extern static names to their pointer.
    pub(crate) extern_statics: FxHashMap<Symbol, StrictPointer>,
    /// Statics with `import_linkage` have an extra indirection
    /// (<https://github.com/rust-lang/rust/issues/156468>) so we keep them in a separate table.
    pub(crate) extern_statics_imports: FxHashMap<Symbol, StrictPointer>,
    /// A pointer to the allocation we provide for non-existent weak symbols.
    pub(crate) extern_static_weak_import_default: Option<StrictPointer>,
    /// The statics placed in a `[[link_section]]`: each lives in the section
    /// array, at the pointer recorded here for the allocation of the static. As
    /// a linker places them, the static and its element of the section are the
    /// same memory.
    pub(crate) link_section_statics: FxHashMap<AllocId, StrictPointer>,

    /// Deferred unsupported foreign item error discovered while materializing function pointers.
    /// `fn_ptr` in rustc calls `global_root_pointer(...).unwrap()`, so we cannot report an error
    /// at that point without causing an ICE. Report at the next interpreter checkpoint instead
    /// (`expose_provenance` for `ptr as usize`, local writes, and terminators). Do not let the
    /// caller observe the fake address (KMiri#76).
    pub(crate) pending_unsupported_foreign_item: RefCell<Option<String>>,

    /// The random number generator used for resolving non-determinism.
    /// Needs to be queried by ptr_to_int, hence needs interior mutability.
    pub(crate) rng: RefCell<StdRng>,

    /// The allocator used for the machine's `AllocBytes` in native-libs mode.
    pub(crate) allocator: Option<Rc<RefCell<crate::alloc::isolated_alloc::IsolatedAlloc>>>,

    /// The allocation IDs to report when they are being allocated
    /// (helps for debugging memory leaks and use after free bugs).
    pub(crate) tracked_alloc_ids: FxHashSet<AllocId>,
    /// For the tracked alloc ids, also report read/write accesses.
    track_alloc_accesses: bool,

    /// Controls whether alignment of memory accesses is being checked.
    pub(crate) check_alignment: AlignmentCheck,

    /// Failure rate of compare_exchange_weak, between 0.0 and 1.0
    pub(crate) cmpxchg_weak_failure_rate: f64,

    /// The probability of the active thread being preempted at the end of each basic block.
    pub(crate) preemption_rate: f64,

    /// If `Some`, we will report the current stack every N basic blocks.
    pub(crate) report_progress: Option<u32>,
    // The total number of blocks that have been executed.
    pub(crate) basic_block_count: u64,
    /// The total number of steps (MIR statements and terminators) that have
    /// been executed.
    pub(crate) step_count: u64,

    /// KMiri's optional IRQ model, configured only through `-Zkmiri-toml`.
    pub(crate) irq_config: IrqConfigToml,
    pub(crate) irq_cpus: Vec<CpuIrqState>,
    /// The interrupts each context is inside the handlers of, outermost first.
    /// A CPU is handling an interrupt while the context it runs is in this map.
    pub(crate) irq_active: FxHashMap<ThreadId, Vec<ActiveIrq>>,
    pub(crate) irq_rng: StdRng,
    /// The state of the interrupts at program points (`mirch/irq_points.rs`).
    pub(crate) irq_points: mirch::IrqPoints<'tcx>,
    /// Configuration of the simulated CPUs.
    pub(crate) smp_config: SmpConfigToml,
    /// Random choices about which CPU runs next.
    pub(crate) smp_rng: StdRng,
    pub(crate) next_irq_event_id: u64,
    pub(crate) irq_entry: Option<Instance<'tcx>>,
    /// The time that went by while every CPU was halted, which the periodic
    /// tick of `[irq]` (`tick_interval_basic_blocks`) counts on top of
    /// `irq_count`, as a timer counts time whether or not a CPU executes.
    pub(crate) periodic_tick_phase: u64,

    /// Handle of the optional shared object file for native functions.
    #[cfg(all(feature = "native-lib", unix))]
    pub native_lib: Vec<(libloading::Library, std::path::PathBuf)>,
    #[cfg(not(all(feature = "native-lib", unix)))]
    pub native_lib: Vec<!>,
    /// A memory location for exchanging the current `ecx` pointer with native code.
    #[cfg(all(feature = "native-lib", unix))]
    pub native_lib_ecx_interchange: &'static std::cell::Cell<usize>,

    /// Run a garbage collector for BorTags every N basic blocks.
    pub(crate) gc_interval: u32,
    /// The number of blocks that passed since the last BorTag GC pass.
    pub(crate) since_gc: u32,

    /// The number of CPUs to be reported by miri.
    pub(crate) num_cpus: u32,

    /// Determines Miri's page size and associated values
    pub(crate) page_size: u64,
    pub(crate) stack_addr: u64,
    pub(crate) stack_size: u64,

    /// Page table checker. The value is a paddr.
    pub(crate) pt_checker: Option<usize>,

    /// Whether to collect a backtrace when each allocation is created, just in case it leaks.
    pub(crate) collect_leak_backtraces: bool,

    /// The spans we will use to report where an allocation was created and deallocated in
    /// diagnostics.
    pub(crate) allocation_spans: RefCell<FxHashMap<AllocId, (Span, Option<Span>)>>,

    /// For each allocation, an offset inside that allocation that was deemed aligned even for
    /// symbolic alignment checks. This cannot be stored in `AllocExtra` since it needs to be
    /// tracked for vtables and function allocations as well as regular allocations.
    ///
    /// Invariant: the promised alignment will never be less than the native alignment of the
    /// allocation.
    pub(crate) symbolic_alignment: RefCell<FxHashMap<AllocId, (Size, Align)>>,

    /// A cache of "data range" computations for unions (i.e., the offsets of non-padding bytes).
    union_data_ranges: FxHashMap<Ty<'tcx>, RangeSet>,

    /// (Foreign) symbols that are synthesized as part of the allocator shim: the key indicates the
    /// name of the symbol being synthesized; the value indicates whether this should invoke some
    /// other symbol or whether this has special allocator semantics.
    pub(crate) allocator_shim_symbols: FxHashMap<Symbol, Either<Symbol, SpecialAllocatorMethod>>,
    /// Cache for `mangle_internal_symbol`.
    pub(crate) mangle_internal_symbol_cache: FxHashMap<&'static str, String>,

    /// Whether floating-point operations can behave non-deterministically.
    pub float_nondet: bool,
    /// Whether floating-point operations can have a non-deterministic rounding error.
    pub float_rounding_error: FloatRoundingErrorMode,

    /// Whether Miri artificially introduces short reads/writes on file descriptors.
    pub short_fd_operations: bool,

    /// Optional interactive debugger handle.
    pub debugger: Option<crate::debugger::MiriDebuggerHandle<'tcx>>,

    /// Captured stdout/stderr chunks from the interpreted program for debugger UI.
    pub debugger_output: RefCell<Vec<(bool, String)>>,

    pub kmiri_toml: Option<Box<KMiriConfigToml>>,

    /// The devices of the KMiri config on the device bus (`mirch/bus.rs`),
    /// other than the CLINT and the PLIC. A slot is empty while its device
    /// acts.
    pub(crate) devices: Vec<Option<Box<dyn mirch::Device>>>,
    /// The earliest time (`clock`) at which one of `devices` changes by itself
    /// (`Device::next_event`); `u64::MAX` if none will.
    pub(crate) next_device_event: u64,
    /// The HPET (`mirch/hpet.rs`) has legacy replacement routing on: its
    /// timer 0 has the interrupt of the PIT (`mirch/pit.rs`).
    pub(crate) hpet_legacy: bool,
    /// The machine's virtual time (`mirch/clock.rs`).
    pub(crate) clock: mirch::Clock,
    /// The device of `devices` that is acting, by the base of its window, and
    /// whether it acts on its own (`true`) rather than on an MMIO access; kept
    /// when it fails, for the error report (`device_acting_note`).
    pub(crate) device_acting: Option<(u64, bool)>,
    /// Whether a DMA access (`mirch/dma.rs`) is under way; kept when it
    /// fails, for the error report (`device_acting_note`).
    pub(crate) in_dma: bool,
    /// What the kernel handed to devices (`kern_miri_dma_map`).
    pub(crate) dma_mappings: mirch::DmaMappings,
    /// The CLINT of the KMiri config.
    pub(crate) clint: Option<mirch::Clint>,
    /// The PLIC of the KMiri config.
    pub(crate) plic: Option<mirch::Plic>,
    pub(crate) ioapic: Option<mirch::IoApic>,
    /// Where the ACPI tables (`mirch/acpi.rs`) lie, once the kernel asked for them.
    pub(crate) acpi_base: std::cell::Cell<Option<u64>>,
    /// Where the `[initrd]` lies, once the kernel asked for it.
    pub(crate) initrd_base: std::cell::Cell<Option<u64>>,
    /// Where the `cmdline` lies, once the kernel asked for it.
    pub(crate) cmdline_base: std::cell::Cell<Option<u64>>,
    /// The ranges of reserved memory that `kern_miri_initrd` and
    /// `kern_miri_cmdline` filled, as `(base, size)`.
    pub(crate) boot_blobs: RefCell<Vec<(u64, u64)>>,
    /// The positions of the user programs in their steps (`shims/kmiri_user.rs`).
    pub(crate) user_script: RefCell<crate::shims::kmiri_user::UserScript>,
    /// For each CPU, the user program that computes on it (`start_user_run`).
    pub(crate) user_runs: Vec<Option<crate::shims::kmiri_user::UserRun>>,
    /// The CPU registers that have been written (`mirch/cpu_regs.rs`), by
    /// CPU, kind and index.
    pub(crate) cpu_regs: RefCell<FxHashMap<(usize, mirch::CpuRegKind, u32), u64>>,

    /// Whether `exit` has been called (or, equivalently, `main` has returned).
    /// It is UB to call `exit` again.
    pub exit_called: bool,
    pub halt_disabled_noted: bool,
}

impl<'tcx> MiriMachine<'tcx> {
    pub(crate) fn queue_irq(&mut self, cpu: usize, vector: u8, source: IrqSource) -> u64 {
        let event_id = self.next_irq_event_id;
        self.next_irq_event_id = self.next_irq_event_id.wrapping_add(1);
        self.irq_cpus[cpu].pending.push_back(PendingIrq { vector, event_id, source, clock: None });
        if self.irq_wakes(cpu) {
            self.threads.set_cpu_halted(cpu, false);
        }
        event_id
    }

    /// Delivers a message of the I/O APIC from pin `pin`: vector `vector` to
    /// the local APIC of the CPU with ID `dest` (KMiri's CPU numbers are the
    /// APIC IDs), or of every CPU if `dest` is 0xff. A local APIC holds one
    /// request per vector, so a request for a vector already pending merges
    /// with it; a destination that is no CPU drops the message.
    pub(crate) fn queue_ioapic_irq(&mut self, dest: u8, vector: u8, pin: u32) {
        self.queue_apic_message(dest, vector, IrqSource::IoApic, "ioapic", format!("pin={pin}"));
    }

    /// Delivers a message that the function in PCI slot `slot` wrote to the
    /// local APIC of CPU `dest` (every CPU if 0xff), as `queue_ioapic_irq`
    /// does for a message of the I/O APIC.
    pub(crate) fn queue_msi(&mut self, dest: u8, vector: u8, slot: u8) {
        self.queue_apic_message(dest, vector, IrqSource::Msi, "msi", format!("slot={slot}"));
    }

    fn queue_apic_message(
        &mut self,
        dest: u8,
        vector: u8,
        source: IrqSource,
        kind: &str,
        origin: String,
    ) {
        let cpus: Vec<usize> = if dest == 0xff {
            (0..self.irq_cpus.len()).collect()
        } else if usize::from(dest) < self.irq_cpus.len() {
            vec![usize::from(dest)]
        } else {
            vec![]
        };
        for cpu in cpus {
            let merged = self.irq_cpus[cpu].pending.iter().any(|pending| pending.vector == vector);
            let event_id = if merged { None } else { Some(self.queue_irq(cpu, vector, source)) };
            if self.irq_config.trace() {
                eprintln!(
                    "KMiri IRQ: event={} cpu={cpu} action={kind}-{} vector={vector} source={source:?} {origin} block={}",
                    event_id.map_or("-".to_string(), |id| id.to_string()),
                    if merged { "merged" } else { "queued" },
                    self.basic_block_count,
                );
            }
        }
    }

    pub(crate) fn queue_ipi(
        &mut self,
        cpu: usize,
        vector: u8,
        clock: Option<crate::concurrency::VClock>,
    ) -> (u64, bool) {
        if let Some(existing) = self.irq_cpus[cpu]
            .pending
            .iter_mut()
            .find(|p| p.source == IrqSource::Ipi && p.vector == vector)
        {
            if let Some(new_clock) = clock {
                match &mut existing.clock {
                    Some(existing_clock) => existing_clock.join(&new_clock),
                    None => existing.clock = Some(new_clock),
                }
            }
            let event_id = existing.event_id;
            if self.irq_wakes(cpu) {
                self.threads.set_cpu_halted(cpu, false);
            }
            return (event_id, true);
        }
        let event_id = self.next_irq_event_id;
        self.next_irq_event_id = self.next_irq_event_id.wrapping_add(1);
        self.irq_cpus[cpu].pending.push_back(PendingIrq {
            vector,
            event_id,
            source: IrqSource::Ipi,
            clock,
        });
        if self.irq_wakes(cpu) {
            self.threads.set_cpu_halted(cpu, false);
        }
        (event_id, false)
    }

    /// Whether CPU `cpu` is inside an interrupt handler: whether the context it
    /// runs is.
    pub(crate) fn cpu_in_irq(&self, cpu: usize) -> bool {
        self.cpu_irq_depth(cpu) != 0
    }

    /// How many interrupts the context that CPU `cpu` runs is handling: 0
    /// outside a handler, 2 or more in a handler that an interrupt arrived in.
    pub(crate) fn cpu_irq_depth(&self, cpu: usize) -> usize {
        let context = if cpu == self.threads.active_cpu {
            Some(self.threads.active_thread())
        } else {
            self.threads.cpu_thread(cpu)
        };
        context.and_then(|thread| self.irq_active.get(&thread)).map_or(0, Vec::len)
    }

    /// The machine's virtual time now (`mirch/clock.rs`).
    pub(crate) fn time_now(&self) -> u64 {
        self.clock.now(self.basic_block_count)
    }

    /// The program of user cursor `cursor` computes in user mode for `left`
    /// more ticks (a `run` step) on the active CPU. The CPU executes nothing
    /// meanwhile and is halted, as in `kern_miri_wait_for_interrupt`, until
    /// the time is over or an interrupt that it takes in user mode comes
    /// (`wake_user_runs`); the other CPUs go on, and the time goes by as they
    /// execute, or jumps when all are halted (`concurrency/scheduler.rs`). An
    /// interrupt that is there already stops the program at once.
    pub(crate) fn start_user_run(&mut self, cursor: usize, left: u64) {
        let cpu = self.threads.active_cpu;
        let start = self.time_now();
        let now_in = self.irq_deliverable(cpu);
        self.user_runs[cpu] = Some(crate::shims::kmiri_user::UserRun {
            cursor,
            start,
            end: start.saturating_add(left),
            stopped: now_in.then_some(start),
        });
        if !now_in {
            self.threads.set_cpu_halted(cpu, true);
        }
    }

    /// Before each basic block: a CPU whose user program computes
    /// (`start_user_run`) wakes when the time is over, and the time a CPU of
    /// one left user mode, woken by an interrupt, is kept.
    pub(crate) fn wake_user_runs(&mut self) {
        if self.user_runs.iter().all(Option::is_none) {
            return;
        }
        let now = self.time_now();
        for cpu in 0..self.user_runs.len() {
            let Some(run) = &mut self.user_runs[cpu] else { continue };
            if run.stopped.is_some() {
                continue;
            }
            if !self.threads.is_cpu_halted(cpu) {
                run.stopped = Some(now);
            } else if now >= run.end {
                run.stopped = Some(run.end);
                self.threads.set_cpu_halted(cpu, false);
            }
        }
    }

    /// Whether an interrupt wakes halted CPU `cpu`: one pending
    /// (`irq_pending`), or, while its user program computes
    /// (`start_user_run`), one it can take now (`irq_deliverable`). One that
    /// an `[[irq.inject]]` entry holds back has not come yet, so the program
    /// goes on.
    pub(crate) fn irq_wakes(&self, cpu: usize) -> bool {
        if self.user_run_end(cpu).is_some() {
            self.irq_deliverable(cpu)
        } else {
            self.irq_pending(cpu)
        }
    }

    /// When the user program that computes on halted CPU `cpu` is done, if
    /// one does (`start_user_run`).
    pub(crate) fn user_run_end(&self, cpu: usize) -> Option<u64> {
        self.user_runs[cpu].filter(|run| run.stopped.is_none()).map(|run| run.end)
    }

    /// Moves the time on to `time` while every CPU is halted. The periodic
    /// tick of `[irq]` counts this time too (`periodic_tick_phase`), so it
    /// keeps its period across the halt.
    pub(crate) fn skip_halted_time(&mut self, time: u64) {
        let skipped = time.wrapping_sub(self.time_now());
        self.periodic_tick_phase = self.periodic_tick_phase.wrapping_add(skipped);
        self.clock.set(time, self.basic_block_count);
    }

    /// For an error in a DMA access (`mirch/dma.rs`): which device made the
    /// access, and what the code in the report is.
    pub(crate) fn device_acting_note(&self) -> Option<String> {
        let (base, on_its_own) = self.device_acting.filter(|_| self.in_dma)?;
        Some(if on_its_own {
            format!(
                "this access was made by the device at {base:#x} (DMA), acting on its own when its time came; the code shown here is what the active CPU was running then"
            )
        } else {
            format!(
                "this access was made by the device at {base:#x} (DMA), acting on the MMIO access shown here"
            )
        })
    }

    /// Whether the level interrupt `vector` is unmasked on CPU `cpu`.
    pub(crate) fn irq_source_enabled(&self, cpu: usize, vector: u8) -> bool {
        self.irq_cpus[cpu].masked_sources[usize::from(vector / 64)] & (1 << (vector % 64)) == 0
    }

    pub(crate) fn set_irq_source_enabled(&mut self, cpu: usize, vector: u8, enabled: bool) {
        let word = &mut self.irq_cpus[cpu].masked_sources[usize::from(vector / 64)];
        if enabled {
            *word &= !(1 << (vector % 64));
        } else {
            *word |= 1 << (vector % 64);
        }
    }

    /// The interrupt lines of the devices: for each, the device's index, the
    /// line and how many times the device has asserted it so far
    /// (`Device::irq_lines`).
    pub(crate) fn device_irq_lines(&self) -> Vec<(usize, u32, u64)> {
        self.devices
            .iter()
            .enumerate()
            .filter_map(|(index, device)| Some((index, device.as_ref()?)))
            .flat_map(|(index, device)| {
                device.irq_lines().into_iter().map(move |(line, asserts)| (index, line, asserts))
            })
            .collect()
    }

    /// Whether a device raises the level interrupt `vector` of CPU `cpu`,
    /// masked or not.
    pub(crate) fn irq_level_raised(&self, cpu: usize, vector: u8) -> bool {
        if vector == mirch::PLIC_EXTERNAL_VECTOR
            && let Some(plic) = &self.plic
        {
            // The PLIC model has one target, CPU 0.
            return cpu == 0 && plic.interrupts(&self.device_irq_lines());
        }
        self.clint
            .as_ref()
            .is_some_and(|clint| clint.vector_raised(cpu, vector, self.time_now()))
    }

    /// The level interrupt to deliver to CPU `cpu`: raised and not masked. The
    /// software interrupt goes first, then the timer, then the external
    /// interrupt: the one with the lowest `mcause` code, as QEMU takes them
    /// without the AIA extension (`riscv_cpu_pending_to_irq`;
    /// `dev/qemu-reference/riscv-interrupts`). The RISC-V privileged
    /// specification has the external interrupt first, then software, then
    /// the timer.
    fn pending_level(&self, cpu: usize) -> Option<(u8, IrqSource)> {
        [
            (mirch::CLINT_SOFTWARE_VECTOR, IrqSource::Clint),
            (mirch::CLINT_TIMER_VECTOR, IrqSource::Clint),
            (mirch::PLIC_EXTERNAL_VECTOR, IrqSource::Plic),
        ]
        .into_iter()
        .find(|&(vector, _)| {
            self.irq_source_enabled(cpu, vector) && self.irq_level_raised(cpu, vector)
        })
    }

    /// Whether an interrupt for CPU `cpu` is pending: a queued one, or a level
    /// that is raised and not masked.
    pub(crate) fn irq_pending(&self, cpu: usize) -> bool {
        !self.irq_cpus[cpu].pending.is_empty() || self.pending_level(cpu).is_some()
    }

    /// Whether an interrupt for CPU `cpu` can be delivered now: one that
    /// `irq_pending` sees and no `[[irq.inject]]` entry holds back.
    pub(crate) fn irq_deliverable(&self, cpu: usize) -> bool {
        self.irq_cpus[cpu].pending.iter().any(|pending| !self.irq_points.holds(pending.vector))
            || self.deliverable_level(cpu).is_some()
    }

    /// The level interrupt that `pending_level` gives, or one after it if a
    /// `[[irq.inject]]` entry holds that one back.
    fn deliverable_level(&self, cpu: usize) -> Option<(u8, IrqSource)> {
        if self.irq_points.holds_none() {
            return self.pending_level(cpu);
        }
        [
            (mirch::PLIC_EXTERNAL_VECTOR, IrqSource::Plic),
            (mirch::CLINT_SOFTWARE_VECTOR, IrqSource::Clint),
            (mirch::CLINT_TIMER_VECTOR, IrqSource::Clint),
        ]
        .into_iter()
        .find(|&(vector, _)| {
            !self.irq_points.holds(vector)
                && self.irq_source_enabled(cpu, vector)
                && self.irq_level_raised(cpu, vector)
        })
    }

    /// Takes the next interrupt to deliver to CPU `cpu` (`irq_deliverable`): a
    /// queued one first, then a pending level.
    pub(crate) fn take_deliverable_irq(&mut self, cpu: usize) -> Option<PendingIrq> {
        let queue = &self.irq_cpus[cpu].pending;
        if let Some(i) = queue.iter().position(|pending| !self.irq_points.holds(pending.vector)) {
            return self.irq_cpus[cpu].pending.remove(i);
        }
        let (vector, source) = self.deliverable_level(cpu)?;
        let event_id = self.next_irq_event_id;
        self.next_irq_event_id = self.next_irq_event_id.wrapping_add(1);
        Some(PendingIrq { vector, event_id, source, clock: None })
    }

    /// The local timer of CPU `cpu`, if it runs and its interrupt is not
    /// masked: the time at which it next expires (which may have come) and the
    /// vector of its interrupt. It is the CLINT's timer of the CPU, whose
    /// `mtimecmp` of all ones is no deadline, or the timer of the CPU's local
    /// APIC.
    pub(crate) fn local_timer(&self, cpu: usize) -> Option<(u64, u8)> {
        if let Some(clint) = &self.clint {
            let time = clint.mtimecmp(cpu);
            return (time != u64::MAX
                && self.irq_source_enabled(cpu, mirch::CLINT_TIMER_VECTOR))
            .then_some((time, mirch::CLINT_TIMER_VECTOR));
        }
        self.devices.iter().flatten().find_map(|device| device.local_timer(cpu))
    }

    /// What the injection counters of `[irq]` count up to now (`unit`).
    pub(crate) fn irq_count(&self) -> u64 {
        match self.irq_config.unit() {
            mirch::IrqUnit::BasicBlock => self.basic_block_count,
            mirch::IrqUnit::Statement => self.step_count,
        }
    }

    /// Queues the interrupt that the injection counters of `[irq]` give CPU
    /// `cpu` now, if any, and returns its event, vector, and source: the timer
    /// vector, or for a random injection one of `random_vectors` if given.
    ///
    /// The timer interrupt is the one of the CPU's local timer
    /// (`local_timer`), which expires early: time moves on to when it expires,
    /// and the timer's device raises the interrupt as it does when that time
    /// comes by itself (`advance_due_devices`), so nothing is queued here. A
    /// timer that does not run, or whose interrupt is masked, gives nothing.
    /// The counters only shorten the wait between two interrupts of a timer
    /// that ticks: until the CPU has taken a first interrupt of its timer,
    /// which came by itself, they do nothing. Before that the kernel does not
    /// use the timer as its tick yet; it may be measuring the timer's rate
    /// with it, a long count that is not meant to expire.
    pub(crate) fn maybe_queue_timer_irq(&mut self, cpu: usize) -> Option<(u64, u8, IrqSource)> {
        // A tick while a handler runs with interrupts off is dropped, not kept
        // pending until the handler returns. A handler that turns interrupts
        // on can take the tick there (a nested interrupt).
        if !self.irq_config.enabled() || (self.cpu_in_irq(cpu) && !self.irq_cpus[cpu].enabled) {
            return None;
        }

        let count = self.irq_count();
        let periodic = self.irq_config.tick_interval_basic_blocks() != 0
            && count
                .wrapping_add(self.periodic_tick_phase)
                .is_multiple_of(self.irq_config.tick_interval_basic_blocks());
        let fixed = self.irq_config.inject_at_basic_blocks().contains(&count);
        let random = self.irq_config.random_injection_rate() > 0.0
            && self.irq_rng.random_bool(self.irq_config.random_injection_rate());
        if !(periodic || fixed || random) {
            return None;
        }

        self.irq_entry?;
        let vectors = self.irq_config.random_vectors();
        let (vector, source) = if !(periodic || fixed) && !vectors.is_empty() {
            (vectors[self.irq_rng.random_range(0..vectors.len())], IrqSource::Injected)
        } else {
            if !self.irq_cpus[cpu].local_timer_ticked {
                return None;
            }
            let (time, vector) = self.local_timer(cpu)?;
            if time > self.time_now() {
                self.clock.set(time, self.basic_block_count);
                if self.irq_config.trace() {
                    eprintln!(
                        "KMiri IRQ: cpu={cpu} action=timer-expired vector={vector} time={time} block={}",
                        self.basic_block_count,
                    );
                }
            }
            return None;
        };
        Some((self.queue_irq(cpu, vector, source), vector, source))
    }

    /// Queues what the injection counters give the active CPU and the halted
    /// CPUs (`maybe_queue_timer_irq`), and wakes a halted CPU that has an
    /// interrupt pending. This runs before every terminator, or with
    /// `unit = "statement"` after every step.
    pub(crate) fn tick_irq_timers(&mut self) {
        let active_cpu = self.threads.active_cpu;
        if let Some((event_id, vector, source)) = self.maybe_queue_timer_irq(active_cpu) {
            self.trace_timer_queued(active_cpu, event_id, vector, source);
        }
        for cpu in 0..self.threads.num_cpus() {
            if self.threads.is_cpu_halted(cpu) {
                // A level that became pending (the CLINT timer passing the CPU's
                // compare value) wakes the CPU.
                if self.irq_wakes(cpu) {
                    self.threads.set_cpu_halted(cpu, false);
                }
                if let Some((event_id, vector, source)) = self.maybe_queue_timer_irq(cpu) {
                    self.trace_timer_queued(cpu, event_id, vector, source);
                }
            }
        }
    }

    fn trace_timer_queued(&self, cpu: usize, event_id: u64, vector: u8, source: IrqSource) {
        if self.irq_config.trace() {
            eprintln!(
                "KMiri IRQ: event={event_id} cpu={cpu} action={}-queued vector={vector} source={source:?} block={} IF={} pending={}{}",
                if source == IrqSource::Timer { "timer" } else { "random" },
                self.basic_block_count,
                self.irq_cpus[cpu].enabled,
                self.irq_cpus[cpu].pending.len(),
                if self.irq_config.unit() == mirch::IrqUnit::Statement {
                    format!(" step={}", self.step_count)
                } else {
                    String::new()
                },
            );
        }
    }

    /// Ends the innermost interrupt that `thread`, which has just taken a step
    /// on CPU `cpu`, is handling if its handler has returned (the stack is back
    /// at the interrupted depth), and returns it.
    ///
    /// What the return does to the CPU's interrupt flag depends on the
    /// architecture. x86 `iret` restores the flags saved on entry. Elsewhere
    /// (RISC-V `mret`, Arm `eret`) the flag comes from a per-CPU register that
    /// the kernel's trap return code sets, and that code is the program's own,
    /// so the flag is left as the program set it.
    pub(crate) fn finish_irq_if_returned(
        &mut self,
        thread: ThreadId,
        cpu: usize,
    ) -> Option<ActiveIrq> {
        let stack = self.irq_active.get_mut(&thread)?;
        let thread_ref = self.threads.thread_ref(thread);
        // A context that ended inside the handler never returns from it, but
        // its CPU leaves the handler all the same, and every handler the
        // context was in.
        if thread_ref.is_terminated() {
            let mut stack = self.irq_active.remove(&thread).unwrap();
            let innermost = stack.pop();
            let outermost = stack.first().or(innermost.as_ref()).unwrap();
            if matches!(self.tcx.sess.target.arch, Arch::X86 | Arch::X86_64) {
                self.irq_cpus[cpu].enabled = outermost.was_enabled;
            }
            return innermost;
        }
        if thread_ref.stack_len() > stack.last().unwrap().stack_depth {
            return None;
        }
        let active = stack.pop().unwrap();
        if stack.is_empty() {
            self.irq_active.remove(&thread);
        }
        if matches!(self.tcx.sess.target.arch, Arch::X86 | Arch::X86_64) {
            self.irq_cpus[cpu].enabled = active.was_enabled;
        }
        Some(active)
    }

    /// Create a new MiriMachine.
    ///
    /// Invariant: `genmc_ctx.is_some() == config.genmc_config.is_some()`
    pub(crate) fn new(
        config: &MiriConfig,
        layout_cx: LayoutCx<'tcx>,
        genmc_ctx: Option<Rc<GenmcCtx>>,
    ) -> Self {
        let tcx = layout_cx.tcx();
        let user_relevant_crates = Self::get_user_relevant_crates(tcx, config);
        let layouts =
            PrimitiveLayouts::new(layout_cx).expect("Couldn't get layouts of primitive types");
        let profiler = config.measureme_out.as_ref().map(|out| {
            let crate_name =
                tcx.sess.opts.crate_name.clone().unwrap_or_else(|| "unknown-crate".to_string());
            let pid = process::id();
            // We adopt the same naming scheme for the profiler output that rustc uses. In rustc,
            // the PID is padded so that the nondeterministic value of the PID does not spread
            // nondeterminism to the allocator. In Miri we are not aiming for such performance
            // control, we just pad for consistency with rustc.
            let filename = format!("{crate_name}-{pid:07}");
            let path = Path::new(out).join(filename);
            measureme::Profiler::new(path).expect("Couldn't create `measureme` profiler")
        });
        let irq_config =
            config.kmiri_toml.as_ref().map(|toml| toml.irq().clone()).unwrap_or_default();
        let irq_rng = StdRng::seed_from_u64(irq_config.random_seed());
        let irq_enabled_at_start = irq_config.enabled_at_start();
        let smp_config =
            config.kmiri_toml.as_ref().map(|toml| toml.smp().clone()).unwrap_or_default();
        let irq_points = mirch::IrqPoints::new(&irq_config, &smp_config);
        let smp_rng = StdRng::seed_from_u64(smp_config.seed());
        let rng = StdRng::seed_from_u64(config.seed.unwrap_or(0));
        let borrow_tracker = config.borrow_tracker.map(|bt| bt.instantiate_global_state(config));
        let data_race = if config.genmc_config.is_some() {
            // `genmc_ctx` persists across executions, so we don't create a new one here.
            GlobalDataRaceHandler::Genmc(genmc_ctx.unwrap())
        } else if config.data_race_detector {
            GlobalDataRaceHandler::Vclocks(Box::new(data_race::GlobalState::new(config)))
        } else {
            GlobalDataRaceHandler::None
        };
        // Determine page size, stack address, and stack size.
        // These values are mostly meaningless, but the stack address is also where we start
        // allocating physical integer addresses for all allocations.
        let page_size = if let Some(page_size) = config.page_size {
            page_size
        } else {
            let target = &tcx.sess.target;
            match target.arch {
                Arch::Wasm32 | Arch::Wasm64 => 64 * 1024, // https://webassembly.github.io/spec/core/exec/runtime.html#memory-instances
                Arch::AArch64 if target.is_like_darwin => {
                    // No "definitive" source, but see:
                    // https://www.wwdcnotes.com/notes/wwdc20/10214/
                    // https://github.com/ziglang/zig/issues/11308 etc.
                    16 * 1024
                }
                _ => 4 * 1024,
            }
        };
        // On 16bit targets, 32 pages is more than the entire address space!
        let stack_addr = if tcx.pointer_size().bits() < 32 { page_size } else { page_size * 32 };
        let stack_size =
            if tcx.pointer_size().bits() < 32 { page_size * 4 } else { page_size * 16 };
        assert!(
            usize::try_from(config.num_cpus).unwrap() <= shims::cpu_affinity::MAX_CPUS,
            "miri only supports up to {} CPUs, but {} were configured",
            shims::cpu_affinity::MAX_CPUS,
            config.num_cpus
        );
        let threads = ThreadManager::new(config);
        let thread_cpu_affinity =
            if matches!(&tcx.sess.target.os, Os::Linux | Os::FreeBsd | Os::Android)
                && !is_no_core(tcx)
            {
                let mut affinity = FxHashMap::default();
                affinity.insert(
                    threads.active_thread(),
                    shims::CpuAffinityMask::new(&layout_cx, config.num_cpus),
                );
                Some(affinity)
            } else {
                None
            };
        let blocking_io = BlockingIoManager::new(config.isolated_op == IsolatedOp::Allow)
            .expect("Couldn't create poll instance");
        let alloc_addresses =
            RefCell::new(alloc_addresses::GlobalStateInner::new(config, stack_addr, tcx));

        MiriMachine {
            tcx,
            borrow_tracker,
            data_race,
            alloc_addresses,
            // `env_vars` depends on a full interpreter so we cannot properly initialize it yet.
            env_vars: EnvVars::default(),
            main_fn_ret_place: None,
            argc: None,
            argv: None,
            cmd_line: None,
            current_exe: config.current_exe.clone(),
            tls: TlsData::default(),
            isolated_op: config.isolated_op,
            validation: config.validation,
            fds: shims::FdTable::init(config.mute_stdout_stderr),
            delayed_callbacks: Rc::new(DelayedCallbacks::default()),
            dirs: Default::default(),
            layouts,
            threads,
            thread_cpu_affinity,
            blocking_io,
            static_roots: Vec::new(),
            profiler,
            string_cache: Default::default(),
            exported_symbols_cache: RefCell::new(FxHashMap::default()),
            kmiri_raise_exception: None,
            kmiri_backtrace: None,
            kmiri_cpuid_count: None,
            foreign_symbol_resolution_cache: RefCell::new(FxHashMap::default()),
            foreign_symbol_addr_map: {
                let mut map: FxHashMap<Symbol, u64> = config
                    .kmiri_toml
                    .as_ref()
                    .map(|config| {
                        config
                            .layout_symbols()
                            .map(|(name, addr)| (Symbol::intern(name), addr))
                            .collect()
                    })
                    .unwrap_or_default();
                // KMiri places `.cpu_local` statics in its own CPU-local section
                // (`alloc_addresses`) and lays out the kernel code section, so it plays
                // the linker for the bounds of both.
                for (name, paddr) in
                    mirch::BUILTIN_LAYOUT_SYMBOLS.into_iter().zip(mirch::builtin_layout_symbol_paddrs())
                {
                    map.entry(Symbol::intern(name))
                        .or_insert(mirch::kernel_code_paddr_to_vaddr(paddr) as u64);
                }
                map
            },
            kmiri_toml: config.kmiri_toml.as_ref().map(|val | Box::new( val.clone())),
            devices: config
                .kmiri_toml
                .as_ref()
                .map(|toml| mirch::devices_from_config(toml))
                .unwrap_or_default(),
            // The first basic block brings the devices up to time 0 and finds
            // their first event.
            next_device_event: 0,
            hpet_legacy: false,
            clock: {
                let clint = config.kmiri_toml.as_ref().and_then(|toml| toml.clint());
                // Without a CLINT (x86) a tick is a nanosecond (`clock.rs`).
                mirch::Clock::new(
                    clint.map_or(1, |clint| clint.basic_blocks_per_tick),
                    clint.map_or(1_000_000_000, |clint| clint.timebase_frequency),
                )
            },
            device_acting: None,
            in_dma: false,
            dma_mappings: Default::default(),
            clint: config
                .kmiri_toml
                .as_ref()
                .and_then(|toml| toml.clint())
                .map(|clint| mirch::Clint::new(clint, smp_config.num_cpus())),
            plic: config.kmiri_toml.as_ref().and_then(|toml| toml.plic()).map(mirch::Plic::new),
            ioapic: config.kmiri_toml.as_ref().and_then(|toml| toml.ioapic()).map(mirch::IoApic::new),
            acpi_base: std::cell::Cell::new(None),
            initrd_base: std::cell::Cell::new(None),
            cmdline_base: std::cell::Cell::new(None),
            boot_blobs: Default::default(),
            user_script: Default::default(),
            user_runs: vec![None; smp_config.num_cpus()],
            cpu_regs: Default::default(),
            reachable_function_instances: Default::default(),
            backtrace_style: config.backtrace_style,
            user_relevant_crates,
            extern_statics: FxHashMap::default(),
            extern_statics_imports: FxHashMap::default(),
            extern_static_weak_import_default: None,
            link_section_statics: FxHashMap::default(),
            pending_unsupported_foreign_item: RefCell::new(None),
            rng: RefCell::new(rng),
            allocator: (!config.native_lib.is_empty())
                .then(|| Rc::new(RefCell::new(crate::alloc::isolated_alloc::IsolatedAlloc::new()))),
            tracked_alloc_ids: config.tracked_alloc_ids.clone(),
            track_alloc_accesses: config.track_alloc_accesses,
            check_alignment: config.check_alignment,
            cmpxchg_weak_failure_rate: config.cmpxchg_weak_failure_rate,
            preemption_rate: config.preemption_rate,
            report_progress: config.report_progress,
            basic_block_count: 0,
            step_count: 0,
            irq_config,
            irq_cpus: (0..smp_config.num_cpus())
                .map(|_| CpuIrqState::new(irq_enabled_at_start))
                .collect(),
            irq_active: FxHashMap::default(),
            irq_rng,
            irq_points,
            smp_config,
            smp_rng,
            next_irq_event_id: 0,
            irq_entry: None,
            periodic_tick_phase: 0,
            monotonic_clock: MonotonicClock::new(config.isolated_op == IsolatedOp::Allow),
            semihosting_cmdline: config.args.join(" "),
            #[cfg(all(feature = "native-lib", unix))]
            native_lib: config.native_lib.iter().map(|lib_file_path| {
                let host_triple = rustc_session::config::host_tuple();
                let target_triple = tcx.sess.opts.target_triple.tuple();
                // Check if host target == the session target.
                if host_triple != target_triple {
                    panic!(
                        "calling native C functions in linked .so file requires host and target to be the same: \
                        host={host_triple}, target={target_triple}",
                    );
                }
                // Note: it is the user's responsibility to provide a correct SO file.
                // WATCH OUT: If an invalid/incorrect SO file is specified, this can cause
                // undefined behaviour in Miri itself!
                (
                    unsafe {
                        libloading::Library::new(lib_file_path)
                            .expect("failed to read specified extern shared object file")
                    },
                    lib_file_path.clone(),
                )
            }).collect(),
            #[cfg(all(feature = "native-lib", unix))]
            native_lib_ecx_interchange: Box::leak(Box::new(std::cell::Cell::new(0))),
            #[cfg(not(all(feature = "native-lib", unix)))]
            native_lib: config.native_lib.iter().map(|_| {
                panic!("calling functions from native libraries via FFI is not supported in this build of Miri")
            }).collect(),
            gc_interval: config.gc_interval,
            since_gc: 0,
            num_cpus: config.num_cpus,
            page_size,
            stack_addr,
            stack_size,
            collect_leak_backtraces: config.collect_leak_backtraces,
            allocation_spans: RefCell::new(FxHashMap::default()),
            symbolic_alignment: RefCell::new(FxHashMap::default()),
            union_data_ranges: FxHashMap::default(),
            allocator_shim_symbols: Self::allocator_shim_symbols(tcx),
            mangle_internal_symbol_cache: Default::default(),
            float_nondet: config.float_nondet,
            float_rounding_error: config.float_rounding_error,
            short_fd_operations: config.short_fd_operations,
            cpu_local_alloc_set: RefCell::new(FxHashSet::default()),
            cpu_local_copies: RefCell::new(Vec::new()),
            kernel_threads: FxHashSet::default(),
            stackless_threads: FxHashSet::default(),
            stack_frames: Default::default(),
            ended_thread_local: Default::default(),
            pt_checker: None,
            debugger: None,
            debugger_output: RefCell::new(Vec::new()),
            exit_called: false,
            halt_disabled_noted: false,
        }
    }

    pub(crate) fn push_debugger_output(&self, is_stderr: bool, bytes: &[u8]) {
        if self.debugger.is_none() || bytes.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(bytes).to_string();
        let mut out = self.debugger_output.borrow_mut();
        out.push((is_stderr, text));
        if out.len() > 500 {
            let drain = out.len().saturating_sub(500);
            out.drain(0..drain);
        }
    }

    pub(crate) fn is_page_table_enabled(&self) -> bool {
        self.kmiri_toml
            .as_ref()
            .map(|val| val.page_table_enabled())
            .unwrap_or(DEFAULT_ENABLE_PAGE_TABLE)
    }

    fn allocator_shim_symbols(
        tcx: TyCtxt<'tcx>,
    ) -> FxHashMap<Symbol, Either<Symbol, SpecialAllocatorMethod>> {
        use rustc_codegen_ssa::base::allocator_shim_contents;

        // codegen uses `allocator_kind_for_codegen` here, but that's only needed to deal with
        // dylibs which we do not support.
        let Some(kind) = tcx.allocator_kind(()) else {
            return Default::default();
        };
        let methods = allocator_shim_contents(tcx, kind);
        // println!("allocator_kind={kind:?}");
        let mut symbols = FxHashMap::default();
        for method in methods {
            let from_name = Symbol::intern(&mangle_internal_symbol(
                tcx,
                &allocator::global_fn_name(method.name),
            ));
            let to = match method.special {
                Some(special) => Either::Right(special),
                None =>
                    Either::Left(Symbol::intern(&mangle_internal_symbol(
                        tcx,
                        &allocator::default_fn_name(method.name),
                    ))),
            };
            symbols.try_insert(from_name, to).unwrap();
        }
        // println!("allocator symbols: {symbols:#?}");
        symbols
    }

    /// Retrieve the list of user-relevant crates based on MIRI_LOCAL_CRATES as set by cargo-miri,
    /// and extra crates set in the config.
    fn get_user_relevant_crates(tcx: TyCtxt<'_>, config: &MiriConfig) -> Vec<CrateNum> {
        // Convert the local crate names from the passed-in config into CrateNums so that they can
        // be looked up quickly during execution
        let local_crate_names = std::env::var("MIRI_LOCAL_CRATES")
            .map(|crates| crates.split(',').map(|krate| krate.to_string()).collect::<Vec<_>>())
            .unwrap_or_default();
        let mut local_crates = Vec::new();
        for &crate_num in tcx.crates(()) {
            let name = tcx.crate_name(crate_num);
            let name = name.as_str();
            if local_crate_names
                .iter()
                .chain(&config.user_relevant_crates)
                .any(|local_name| local_name == name)
            {
                local_crates.push(crate_num);
            }
        }
        local_crates
    }

    pub(crate) fn late_init(
        ecx: &mut MiriInterpCx<'tcx>,
        config: &MiriConfig,
        on_main_stack_empty: StackEmptyCallback<'tcx>,
    ) -> InterpResult<'tcx> {
        EnvVars::init(ecx, config)?;
        MiriMachine::init_extern_statics(ecx)?;
        ThreadManager::init(ecx, on_main_stack_empty);
        interp_ok(())
    }

    pub(crate) fn communicate(&self) -> bool {
        self.isolated_op == IsolatedOp::Allow
    }

    /// Check whether the stack frame that this `FrameInfo` refers to is part of a local crate.
    pub(crate) fn is_local(&self, instance: ty::Instance<'tcx>) -> bool {
        let def_id = instance.def_id();
        def_id.is_local() || self.user_relevant_crates.contains(&def_id.krate)
    }

    pub(crate) fn unresolved_foreign_fn_symbol(
        ecx: &MiriInterpCx<'tcx>,
        alloc_id: AllocId,
    ) -> InterpResult<'tcx, Option<Symbol>> {
        use crate::shims::foreign_items::EvalContextExt as _;

        let Some(GlobalAlloc::Function { instance, .. }) = ecx.tcx.try_get_global_alloc(alloc_id)
        else {
            return interp_ok(None);
        };
        if !ecx.tcx.is_foreign_item(instance.def_id()) {
            return interp_ok(None);
        }

        let link_name = Symbol::intern(ecx.tcx.symbol_name(instance).name);
        if ecx.is_dyn_sym(link_name.as_str()) {
            return interp_ok(None);
        }
        if let Some(&resolved) =
            ecx.machine.foreign_symbol_resolution_cache.borrow().get(&link_name)
        {
            return if resolved { interp_ok(None) } else { interp_ok(Some(link_name)) };
        }

        // Rust for Linux symbols:
        if matches!(link_name.as_str(), "rust_helper_krealloc_node_align" | "krealloc_node_align") {
            return interp_ok(None);
        }

        let tcx = ecx.tcx.tcx;
        let mut resolved = false;
        crate::helpers::iter_exported_symbols(tcx, |_cnum, def_id, _used| {
            if tcx.is_foreign_item(def_id) {
                return interp_ok(());
            }

            let attrs = tcx.codegen_fn_attrs(def_id);
            if !(attrs.symbol_name.is_some()
                || attrs.flags.contains(CodegenFnAttrFlags::RUSTC_STD_INTERNAL_SYMBOL))
            {
                return interp_ok(());
            }

            let symbol_name = tcx.symbol_name(Instance::mono(tcx, def_id)).name;
            if symbol_name == link_name.as_str() {
                resolved = true;
            }
            interp_ok(())
        })?;
        ecx.machine.foreign_symbol_resolution_cache.borrow_mut().insert(link_name, resolved);
        if resolved { interp_ok(None) } else { interp_ok(Some(link_name)) }
    }

    /// Called when the interpreter is going to shut down abnormally, such as due to a Ctrl-C.
    pub(crate) fn handle_abnormal_termination(&mut self) {
        // All strings in the profile data are stored in a single string table which is not
        // written to disk until the profiler is dropped. If the interpreter exits without dropping
        // the profiler, it is not possible to interpret the profile data and all measureme tools
        // will panic when given the file.
        drop(self.profiler.take());
    }

    pub(crate) fn page_align(&self) -> Align {
        Align::from_bytes(self.page_size).unwrap()
    }

    pub(crate) fn allocated_span(&self, alloc_id: AllocId) -> Option<Span> {
        self.allocation_spans.borrow().get(&alloc_id).map(|(allocated, _deallocated)| *allocated)
    }

    pub(crate) fn deallocated_span(&self, alloc_id: AllocId) -> Option<Span> {
        self.allocation_spans
            .borrow()
            .get(&alloc_id)
            .and_then(|(_allocated, deallocated)| *deallocated)
    }

    pub fn init_allocation(
        ecx: &MiriInterpCx<'tcx>,
        id: AllocId,
        kind: MemoryKind,
        size: Size,
        align: Align,
    ) -> InterpResult<'tcx, AllocExtra<'tcx>> {
        if ecx.machine.tracked_alloc_ids.contains(&id) {
            ecx.emit_diagnostic(NonHaltingDiagnostic::TrackingAlloc(id, size, align));
        }

        let borrow_tracker = ecx
            .machine
            .borrow_tracker
            .as_ref()
            .map(|bt| bt.borrow_mut().new_allocation(id, size, kind, &ecx.machine));

        let data_race = match &ecx.machine.data_race {
            GlobalDataRaceHandler::None => AllocDataRaceHandler::None,
            GlobalDataRaceHandler::Vclocks(data_race) =>
                AllocDataRaceHandler::Vclocks(
                    data_race::AllocState::new_allocation(
                        data_race,
                        &ecx.machine.threads,
                        size,
                        kind,
                        ecx.machine.current_user_relevant_span(),
                    ),
                    data_race.weak_memory.then(weak_memory::AllocState::new_allocation),
                ),
            GlobalDataRaceHandler::Genmc(_genmc_ctx) => {
                // GenMC learns about new allocations directly from the alloc_addresses module,
                // since it has to be able to control the address at which they are placed.
                AllocDataRaceHandler::Genmc
            }
        };

        // If an allocation is leaked, we want to report a backtrace to indicate where it was
        // allocated. We don't need to record a backtrace for allocations which are allowed to
        // leak.
        let backtrace = if kind.may_leak() || !ecx.machine.collect_leak_backtraces {
            None
        } else {
            Some(ecx.generate_stacktrace())
        };

        if matches!(kind, MemoryKind::Machine(kind) if kind.should_save_allocation_span()) {
            ecx.machine
                .allocation_spans
                .borrow_mut()
                .insert(id, (ecx.machine.current_user_relevant_span(), None));
        }

        interp_ok(AllocExtra {
            borrow_tracker,
            data_race,
            backtrace,
            meta_objs: RangeObjectMap::new(),
        })
    }
}

impl VisitProvenance for MiriMachine<'_> {
    fn visit_provenance(&self, visit: &mut VisitWith<'_>) {
        #[rustfmt::skip]
        let MiriMachine {
            threads,
            thread_cpu_affinity: _,
            tls,
            env_vars,
            main_fn_ret_place,
            argc,
            argv,
            cmd_line,
            current_exe: _,
            extern_statics,
            extern_statics_imports,
            extern_static_weak_import_default,
            link_section_statics,
            dirs,
            borrow_tracker,
            data_race,
            alloc_addresses,
            fds,
            ..
        } = self;

        threads.visit_provenance(visit);
        tls.visit_provenance(visit);
        env_vars.visit_provenance(visit);
        dirs.visit_provenance(visit);
        fds.visit_provenance(visit);
        data_race.visit_provenance(visit);
        borrow_tracker.visit_provenance(visit);
        alloc_addresses.visit_provenance(visit);
        main_fn_ret_place.visit_provenance(visit);
        argc.visit_provenance(visit);
        argv.visit_provenance(visit);
        cmd_line.visit_provenance(visit);
        extern_static_weak_import_default.visit_provenance(visit);
        extern_statics.visit_provenance(visit);
        extern_statics_imports.visit_provenance(visit);
        for ptr in link_section_statics.values() {
            ptr.visit_provenance(visit);
        }
    }
}

/// A rustc InterpCx for Miri.
pub type MiriInterpCx<'tcx> = InterpCx<'tcx, MiriMachine<'tcx>>;

/// A little trait that's useful to be inherited by extension traits.
pub trait MiriInterpCxExt<'tcx> {
    fn eval_context_ref<'a>(&'a self) -> &'a MiriInterpCx<'tcx>;
    fn eval_context_mut<'a>(&'a mut self) -> &'a mut MiriInterpCx<'tcx>;
}
impl<'tcx> MiriInterpCxExt<'tcx> for MiriInterpCx<'tcx> {
    #[inline(always)]
    fn eval_context_ref(&self) -> &MiriInterpCx<'tcx> {
        self
    }
    #[inline(always)]
    fn eval_context_mut(&mut self) -> &mut MiriInterpCx<'tcx> {
        self
    }
}

/// A constant initializer can only produce a pointer to device memory (a `[[kalloc]]` region) from
/// a plain address, which carries no provenance. Device memory is outside every Rust allocation
/// and the provenance of a pointer used to access it is irrelevant (see `core::ptr::read_volatile`),
/// so give every aligned, provenance-free, pointer-sized word that holds such an address wildcard
/// provenance, as an integer-to-pointer cast at run time would. An integer that merely equals a
/// device address is unaffected: reading it as an integer drops the provenance again.
fn give_device_addresses_wildcard_provenance<'tcx>(
    ecx: &InterpCx<'tcx, MiriMachine<'tcx>>,
    alloc: &mut Allocation<Provenance, (), MiriAllocBytes>,
) {
    let Some(toml) = ecx.machine.kmiri_toml.as_ref() else { return };
    // In an allocation aligned below pointer alignment no word is aligned.
    if toml.page_table_enabled() || alloc.align < ecx.tcx.data_layout.pointer_align() {
        return;
    }
    let size = ecx.pointer_size();
    let endian = ecx.tcx.data_layout.endian;
    let mut offset = Size::ZERO;
    while offset + size <= alloc.size() {
        let range = alloc_range(offset, size);
        offset += size;
        if !alloc.provenance().range_empty(range, ecx)
            || alloc.init_mask().is_range_initialized(range).is_err()
        {
            continue;
        }
        let addr = rustc_middle::mir::interpret::read_target_uint(
            endian,
            alloc.get_bytes_unchecked(range),
        )
        .unwrap();
        if addr == 0 || toml.kalloc_containing(addr as usize).is_none() {
            continue;
        }
        let ptr = interpret::Pointer::new(Provenance::Wildcard, Size::from_bytes(addr));
        let mutability = alloc.mutability;
        alloc.mutability = Mutability::Mut;
        alloc.write_scalar(ecx, range, Scalar::from_pointer(ptr, ecx)).unwrap();
        alloc.mutability = mutability;
    }
}

/// Machine hook implementations.
impl<'tcx> Machine<'tcx> for MiriMachine<'tcx> {
    type MemoryKind = MiriMemoryKind;
    type ExtraFnVal = DynSym;

    type FrameExtra = FrameExtra<'tcx>;
    type AllocExtra = AllocExtra<'tcx>;

    type Provenance = Provenance;
    type ProvenanceExtra = ProvenanceExtra;
    type Bytes = MiriAllocBytes;

    type MemoryMap =
        MonoHashMap<AllocId, (MemoryKind, Allocation<Provenance, Self::AllocExtra, Self::Bytes>)>;

    const GLOBAL_KIND: Option<MiriMemoryKind> = Some(MiriMemoryKind::Global);

    const PANIC_ON_ALLOC_FAIL: bool = false;

    #[inline(always)]
    fn enforce_alignment(ecx: &MiriInterpCx<'tcx>) -> bool {
        ecx.machine.check_alignment != AlignmentCheck::None
    }

    #[inline(always)]
    fn alignment_check(
        ecx: &MiriInterpCx<'tcx>,
        alloc_id: AllocId,
        alloc_align: Align,
        alloc_kind: AllocKind,
        offset: Size,
        align: Align,
    ) -> Option<Misalignment> {
        if ecx.machine.check_alignment != AlignmentCheck::Symbolic {
            // Just use the built-in check.
            return None;
        }
        if alloc_kind != AllocKind::LiveData {
            // Can't have any extra info here.
            return None;
        }
        // Let's see which alignment we have been promised for this allocation.
        let (promised_offset, promised_align) = ecx
            .machine
            .symbolic_alignment
            .borrow()
            .get(&alloc_id)
            .copied()
            .unwrap_or((Size::ZERO, alloc_align));
        if promised_align < align {
            // Definitely not enough.
            Some(Misalignment { has: promised_align, required: align })
        } else {
            // What's the offset between us and the promised alignment?
            let distance = offset.bytes().wrapping_sub(promised_offset.bytes());
            // That must also be aligned.
            if distance.is_multiple_of(align.bytes()) {
                // All looking good!
                None
            } else {
                // The biggest power of two through which `distance` is divisible.
                let distance_pow2 = 1 << distance.trailing_zeros();
                Some(Misalignment {
                    has: Align::from_bytes(distance_pow2).unwrap(),
                    required: align,
                })
            }
        }
    }

    #[inline(always)]
    fn enforce_validity(ecx: &MiriInterpCx<'tcx>, _layout: TyAndLayout<'tcx>) -> bool {
        ecx.machine.validation != ValidationMode::No
    }
    #[inline(always)]
    fn enforce_validity_recursively(
        ecx: &InterpCx<'tcx, Self>,
        _layout: TyAndLayout<'tcx>,
    ) -> bool {
        ecx.machine.validation == ValidationMode::Deep
    }

    #[inline(always)]
    fn ignore_optional_overflow_checks(ecx: &MiriInterpCx<'tcx>) -> bool {
        !ecx.tcx.sess.overflow_checks()
    }

    fn check_fn_target_features(
        ecx: &MiriInterpCx<'tcx>,
        instance: ty::Instance<'tcx>,
    ) -> InterpResult<'tcx> {
        let attrs = ecx.tcx.codegen_instance_attrs(instance.def);
        // Besides the features the program is compiled with, the CPU of
        // KMiri's x86 machine has those its CPUID reports.
        let cpu_has = |name: Symbol| {
            ecx.machine.kmiri_toml.is_some()
                && ecx.tcx.sess.target.arch == Arch::X86_64
                && mirch::TARGET_FEATURES.contains(&name.as_str())
        };
        if attrs.target_features.iter().any(|feature| {
            !ecx.tcx.sess.internal_target_features.contains(&feature.name) && !cpu_has(feature.name)
        }) {
            let unavailable = attrs
                .target_features
                .iter()
                .filter(|&feature| {
                    feature.kind != TargetFeatureKind::Implied
                        && !ecx.tcx.sess.internal_target_features.contains(&feature.name)
                        && !cpu_has(feature.name)
                })
                .fold(String::new(), |mut s, feature| {
                    if !s.is_empty() {
                        s.push_str(", ");
                    }
                    s.push_str(feature.name.as_str());
                    s
                });
            let msg = format!(
                "calling a function that requires unavailable target features: {unavailable}"
            );
            // On WASM, this is not UB, but instead gets rejected during validation of the module
            // (see #84988).
            if ecx.tcx.sess.target.is_like_wasm {
                throw_machine_stop!(TerminationInfo::Abort(msg));
            } else {
                throw_ub_format!("{msg}");
            }
        }
        interp_ok(())
    }

    #[inline(always)]
    fn find_mir_or_eval_fn(
        ecx: &mut MiriInterpCx<'tcx>,
        instance: ty::Instance<'tcx>,
        abi: &FnAbi<'tcx, Ty<'tcx>>,
        args: &[FnArg<'tcx>],
        dest: &PlaceTy<'tcx>,
        ret: Option<mir::BasicBlock>,
        unwind: mir::UnwindAction,
    ) -> InterpResult<'tcx, Option<(&'tcx mir::Body<'tcx>, ty::Instance<'tcx>)>> {
        // For foreign items, try to see if we can emulate them.
        if ecx.tcx.is_foreign_item(instance.def_id()) {
            let _trace = enter_trace_span!("emulate_foreign_item");
            // An external function call that does not have a MIR body. We either find MIR elsewhere
            // or emulate its effect.
            // This will be Ok(None) if we're emulating the intrinsic entirely within Miri (no need
            // to run extra MIR), and Ok(Some(body)) if we found MIR to run for the
            // foreign function
            // Any needed call to `goto_block` will be performed by `emulate_foreign_item`.
            let args = MiriInterpCx::copy_fn_args(args); // FIXME: Should `InPlace` arguments be reset to uninit?
            let link_name = Symbol::intern(ecx.tcx.symbol_name(instance).name);
            return ecx.emulate_foreign_item(link_name, abi, &args, dest, ret, unwind);
        }

        // KMiri: the `unwinding` crate's `_Unwind_RaiseException` is a Rust function, but its
        // body is a DWARF unwinder (reads `.eh_frame`, restores registers with inline asm) that
        // cannot run here. Model it instead; see `kmiri_raise_exception`.
        if ecx.machine.kmiri_toml.is_some() && ecx.is_kmiri_raise_exception(instance)? {
            let args = MiriInterpCx::copy_fn_args(args);
            ecx.kmiri_raise_exception(abi, &args, dest, ret, unwind)?;
            return interp_ok(None);
        }

        // KMiri: the `unwinding` crate's `_Unwind_Backtrace` is a DWARF stack walker as well.
        // See `kmiri_backtrace`.
        if ecx.machine.kmiri_toml.is_some() && ecx.is_kmiri_backtrace(instance)? {
            let args = MiriInterpCx::copy_fn_args(args);
            ecx.kmiri_backtrace(abi, &args, dest)?;
            ecx.return_to_block(ret)?;
            return interp_ok(None);
        }

        // KMiri: `core::arch::x86_64::__cpuid_count` is the `cpuid` instruction in inline asm.
        // Answer it from KMiri's CPUID table (`mirch/cpuid.rs`).
        if ecx.machine.kmiri_toml.is_some() && ecx.is_kmiri_cpuid_count(instance) {
            let args = MiriInterpCx::copy_fn_args(args);
            ecx.kmiri_cpuid_count(abi, &args, dest)?;
            ecx.return_to_block(ret)?;
            return interp_ok(None);
        }

        if ecx.machine.data_race.as_genmc_ref().is_some()
            && ecx.genmc_intercept_function(instance, args, dest)?
        {
            ecx.return_to_block(ret)?;
            return interp_ok(None);
        }

        // Otherwise, load the MIR.
        let _trace = enter_trace_span!("load_mir");
        interp_ok(Some((ecx.load_mir(instance.def, None)?, instance)))
    }

    #[inline(always)]
    fn call_extra_fn(
        ecx: &mut MiriInterpCx<'tcx>,
        fn_val: DynSym,
        abi: &FnAbi<'tcx, Ty<'tcx>>,
        args: &[FnArg<'tcx>],
        dest: &PlaceTy<'tcx>,
        ret: Option<mir::BasicBlock>,
        unwind: mir::UnwindAction,
    ) -> InterpResult<'tcx> {
        let args = MiriInterpCx::copy_fn_args(args); // FIXME: Should `InPlace` arguments be reset to uninit?
        ecx.emulate_dyn_sym(fn_val, abi, &args, dest, ret, unwind)
    }

    #[inline(always)]
    fn call_intrinsic(
        ecx: &mut MiriInterpCx<'tcx>,
        instance: ty::Instance<'tcx>,
        args: &[OpTy<'tcx>],
        dest: &PlaceTy<'tcx>,
        ret: Option<mir::BasicBlock>,
        unwind: mir::UnwindAction,
    ) -> InterpResult<'tcx, Option<ty::Instance<'tcx>>> {
        ecx.call_intrinsic(instance, args, dest, ret, unwind)
    }

    #[inline(always)]
    fn call_llvm_intrinsic(
        ecx: &mut MiriInterpCx<'tcx>,
        instance: ty::Instance<'tcx>,
        args: &[OpTy<'tcx>],
        dest: &PlaceTy<'tcx>,
        ret: Option<mir::BasicBlock>,
    ) -> InterpResult<'tcx, ()> {
        ecx.call_llvm_intrinsic(instance, args, dest, ret)
    }

    #[inline(always)]
    fn assert_panic(
        ecx: &mut MiriInterpCx<'tcx>,
        msg: &mir::AssertMessage<'tcx>,
        unwind: mir::UnwindAction,
    ) -> InterpResult<'tcx> {
        ecx.assert_panic(msg, unwind)
    }

    fn panic_nounwind(ecx: &mut InterpCx<'tcx, Self>, msg: &str) -> InterpResult<'tcx> {
        ecx.start_panic_nounwind(msg)
    }

    fn unwind_terminate(
        ecx: &mut InterpCx<'tcx, Self>,
        reason: mir::UnwindTerminateReason,
    ) -> InterpResult<'tcx> {
        // Call the lang item.
        let panic = ecx.tcx.lang_items().get(reason.lang_item()).unwrap();
        let panic = ty::Instance::mono(ecx.tcx.tcx, panic);
        ecx.call_function(
            panic,
            ExternAbi::Rust,
            &[],
            None,
            ReturnContinuation::Goto { ret: None, unwind: mir::UnwindAction::Unreachable },
        )?;
        interp_ok(())
    }

    #[inline(always)]
    fn binary_ptr_op(
        ecx: &MiriInterpCx<'tcx>,
        bin_op: mir::BinOp,
        left: &ImmTy<'tcx>,
        right: &ImmTy<'tcx>,
    ) -> InterpResult<'tcx, ImmTy<'tcx>> {
        ecx.binary_ptr_op(bin_op, left, right)
    }

    fn atomic_load(
        ecx: &MiriInterpCx<'tcx>,
        place: &MPlaceTy<'tcx>,
        ordering: AtomicOrdering,
    ) -> InterpResult<'tcx, Scalar> {
        ecx.read_scalar_atomic(place, AtomicReadOrd::from(ordering))
    }

    fn atomic_store(
        ecx: &mut MiriInterpCx<'tcx>,
        place: &MPlaceTy<'tcx>,
        val: &ImmTy<'tcx>,
        ordering: AtomicOrdering,
    ) -> InterpResult<'tcx> {
        ecx.write_scalar_atomic(val.to_scalar(), place, AtomicWriteOrd::from(ordering))
    }

    fn atomic_rmw(
        ecx: &mut MiriInterpCx<'tcx>,
        place: &MPlaceTy<'tcx>,
        op: AtomicRmwOp,
        operand: &ImmTy<'tcx>,
        ordering: AtomicOrdering,
    ) -> InterpResult<'tcx, Scalar> {
        ecx.atomic_rmw(place, operand, op, AtomicRwOrd::from(ordering))
    }

    fn atomic_compare_exchange(
        ecx: &mut MiriInterpCx<'tcx>,
        place: &MPlaceTy<'tcx>,
        expected_old: &ImmTy<'tcx>,
        new: &ImmTy<'tcx>,
        can_fail_spuriously: bool,
        success_ordering: AtomicOrdering,
        failure_ordering: AtomicOrdering,
    ) -> InterpResult<'tcx, (Scalar, bool)> {
        ecx.atomic_compare_exchange(
            place,
            expected_old,
            new.to_scalar(),
            AtomicRwOrd::from(success_ordering),
            AtomicReadOrd::from(failure_ordering),
            can_fail_spuriously,
        )
    }

    fn atomic_fence(
        ecx: &MiriInterpCx<'tcx>,
        ordering: AtomicOrdering,
        singlethread: bool,
    ) -> InterpResult<'tcx> {
        if singlethread {
            // We don't support signal handlers or interrupts so this is a NOP.
            return interp_ok(());
        }
        ecx.atomic_fence(AtomicFenceOrd::from(ordering))
    }

    #[inline(always)]
    fn generate_nan<F1: Float + FloatConvert<F2>, F2: Float>(
        ecx: &InterpCx<'tcx, Self>,
        inputs: &[F1],
    ) -> F2 {
        ecx.generate_nan(inputs)
    }

    #[inline(always)]
    fn apply_float_nondet(
        ecx: &mut InterpCx<'tcx, Self>,
        val: ImmTy<'tcx>,
    ) -> InterpResult<'tcx, ImmTy<'tcx>> {
        crate::math::apply_random_float_error_to_imm(ecx, val, 4)
    }

    #[inline(always)]
    fn equal_float_min_max<F: Float>(ecx: &MiriInterpCx<'tcx>, a: F, b: F) -> F {
        ecx.equal_float_min_max(a, b)
    }

    #[inline(always)]
    fn float_fuse_mul_add(ecx: &InterpCx<'tcx, Self>) -> bool {
        ecx.machine.float_nondet && ecx.machine.rng.borrow_mut().random()
    }

    #[inline(always)]
    fn runtime_checks(
        ecx: &InterpCx<'tcx, Self>,
        r: mir::RuntimeChecks,
    ) -> InterpResult<'tcx, bool> {
        interp_ok(r.value(ecx.tcx.sess))
    }

    #[inline(always)]
    fn thread_local_static_pointer(
        ecx: &mut MiriInterpCx<'tcx>,
        def_id: DefId,
    ) -> InterpResult<'tcx, StrictPointer> {
        ecx.get_or_create_thread_local_alloc(def_id)
    }

    fn extern_static_pointer(
        ecx: &MiriInterpCx<'tcx>,
        def_id: DefId,
    ) -> InterpResult<'tcx, StrictPointer> {
        let link_name = Symbol::intern(ecx.tcx.symbol_name(Instance::mono(*ecx.tcx, def_id)).name);
        let def_ty = ecx.tcx.type_of(def_id).instantiate_identity().skip_norm_wip();
        let extern_decl_layout =
            ecx.tcx.layout_of(ecx.typing_env().as_query_input(def_ty)).unwrap();

        // Look up the `ptr` in the right map, depending on whether this is an "import"
        // static or a real one.
        let ptr = match ecx.tcx.codegen_fn_attrs(def_id).import_linkage {
            None => ecx.machine.extern_statics.get(&link_name),
            Some(_) => ecx.machine.extern_statics_imports.get(&link_name),
        };
        if let Some(&ptr) = ptr {
            ecx.check_shim_symbol_clash(link_name)?;
            // Various parts of the engine rely on `get_alloc_info` for size and alignment
            // information. That uses the type information of this static.
            // Make sure it matches the Miri allocation for this.
            let Provenance::Concrete { alloc_id, .. } = ptr.provenance else {
                panic!("extern_statics cannot contain wildcards")
            };
            let info = ecx.get_alloc_info(alloc_id);
            if extern_decl_layout.size > info.size || extern_decl_layout.align > info.align {
                throw_ub_format!(
                    "extern static `{link_name}` has been declared as `{krate}::{name}` \
                    with a size of {decl_size} bytes and alignment of {decl_align} bytes, \
                    but Miri emulates it via an extern static shim \
                    with a size of {shim_size} bytes and alignment of {shim_align} bytes",
                    name = ecx.tcx.def_path_str(def_id),
                    krate = ecx.tcx.crate_name(def_id.krate),
                    decl_size = extern_decl_layout.size.bytes(),
                    decl_align = extern_decl_layout.align.bytes(),
                    shim_size = info.size.bytes(),
                    shim_align = info.align.bytes(),
                )
            }
            interp_ok(ptr)
        } else if ecx.tcx.codegen_fn_attrs(def_id).import_linkage == Some(Linkage::ExternalWeak) {
            // Symbols with weak linkage default to null if they are not defined. However we can't
            // create new allocations here. On the plus side we know rustc rejects non-ptr-sized
            // weak statics so we can just use a single global "null" allocation for all of them.
            // The memory we are assigning this address to is anyway somewhat "fake", it's an
            // indirection introduced by how Rust represents external symbols with linkage (see
            // <https://github.com/rust-lang/rust/issues/156468>). So we can just specify that such
            // memory does not have unique addresses, despite being technically a `static`.
            assert_eq!(
                extern_decl_layout.size,
                ecx.tcx.data_layout.pointer_size(),
                "non-pointer-sized weak static"
            );
            interp_ok(
                ecx.machine
                    .extern_static_weak_import_default
                    .expect("`missing_weak_symbol` should have been initialized"),
            )
        } else if let Some(instance) = ecx.lookup_exported_static(link_name)? {
            // A Rust static with this symbol name exists in the crate graph.
            // Evaluate the static to get its allocation.
            let place = ecx.eval_global(instance)?;
            let static_ptr = place.ptr().into_pointer_or_addr().unwrap();
            // Validate the allocation matches the declared size and alignment.
            let alloc_id = static_ptr.provenance.get_alloc_id().unwrap();
            let info = ecx.get_alloc_info(alloc_id);
            if extern_decl_layout.size > info.size || extern_decl_layout.align > info.align {
                throw_ub_format!(
                    "extern static `{link_name}` has been declared as `{krate}::{name}` \
                    with a size of {decl_size} bytes and alignment of {decl_align} bytes, \
                    but the exported static with that name has a size of {shim_size} bytes and \
                    alignment of {shim_align} bytes",
                    name = ecx.tcx.def_path_str(def_id),
                    krate = ecx.tcx.crate_name(def_id.krate),
                    decl_size = extern_decl_layout.size.bytes(),
                    decl_align = extern_decl_layout.align.bytes(),
                    shim_size = info.size.bytes(),
                    shim_align = info.align.bytes(),
                )
            }
            // Check that the mutability of the declared static matches that of the backing.
            // If the backing static can be modified (because it is a `static mut`, or because
            // it is a `static` whose type has interior mutability) while the declaration here
            // is a non-mut `static` with a `Freeze` type, then the compiler's assumption that
            // the value never changes may be violated, so this may cause UB.
            // This is somehow defensive, as the allocation might be mutable but no mutation
            // ever happens, but this is probably the most precise thing we can do.
            // Specially, the second case is very defensive and we may be able to lift it.
            let DefKind::Static { mutability, .. } = ecx.tcx.def_kind(def_id) else {
                unreachable!("`{def_id:?}` is not a static");
            };
            let decl_is_mut =
                !(mutability == Mutability::Not && ecx.type_is_freeze(extern_decl_layout.ty));
            let backing_is_mut = ecx.get_alloc_mutability(alloc_id)? == Mutability::Mut;
            if !decl_is_mut && backing_is_mut {
                throw_ub_format!(
                    "extern static `{krate}::{name}` is declared as an immutable `static`, \
                    but the backing static is mutable",
                    name = ecx.tcx.def_path_str(def_id),
                    krate = ecx.tcx.crate_name(def_id.krate),
                )
            }
            if decl_is_mut && !backing_is_mut {
                throw_ub_format!(
                    "extern static `{krate}::{name}` is declared as an mutable `static`, \
                    but the backing static is immutable",
                    name = ecx.tcx.def_path_str(def_id),
                    krate = ecx.tcx.crate_name(def_id.krate),
                )
            }
            interp_ok(static_ptr)
        } else if let Some(&addr) = ecx.machine.foreign_symbol_addr_map.get(&link_name) {
            // Linker-script symbols (e.g. `_sstack`, `_stext`) are declared as `extern static`
            // in Rust but are never backed by an allocation — their *address* is the value.
            // Return a Wildcard pointer at that address so that `addr_of!(_sstack)` yields the
            // correct physical address while no concrete allocation is required.
            interp_ok(interpret::Pointer::new(Provenance::Wildcard, Size::from_bytes(addr)))
        } else {
            throw_unsup_format!("extern static `{link_name}` is not supported by Miri");
        }
    }

    fn init_local_allocation(
        ecx: &MiriInterpCx<'tcx>,
        id: AllocId,
        kind: MemoryKind,
        size: Size,
        align: Align,
    ) -> InterpResult<'tcx, Self::AllocExtra> {
        assert!(kind != MiriMemoryKind::Global.into());
        MiriMachine::init_allocation(ecx, id, kind, size, align)
    }

    fn adjust_alloc_root_pointer(
        ecx: &MiriInterpCx<'tcx>,
        ptr: interpret::Pointer<CtfeProvenance>,
        kind: Option<MemoryKind>,
    ) -> InterpResult<'tcx, interpret::Pointer<Provenance>> {
        let kind = kind.expect("we set our GLOBAL_KIND so this cannot be None");
        let alloc_id = ptr.provenance.alloc_id();

        if let Some(&elem) = ecx.machine.link_section_statics.get(&alloc_id) {
            return interp_ok(elem.wrapping_offset(ptr.into_raw_parts().1, ecx));
        }

        if kind == MiriMemoryKind::Global.into() {
            if let Some(GlobalAlloc::Static(def_id)) = ecx.tcx.try_get_global_alloc(alloc_id) {
                let attrs = ecx.tcx.codegen_fn_attrs(def_id);
                if let Some(section) = attrs.link_section {
                    if section.as_str() == ".cpu_local" {
                        ecx.machine.cpu_local_alloc_set.borrow_mut().insert(alloc_id);
                    }
                }
            }

            if let Some(link_name) = MiriMachine::unresolved_foreign_fn_symbol(ecx, alloc_id)?
                // A `[layout]` symbol keeps its function allocation: `addr_from_alloc_id` places
                // it at the symbol address, so a cast that checks the input is a function
                // pointer still sees one.
                && !ecx.machine.foreign_symbol_addr_map.contains_key(&link_name)
            {
                let mut pending = ecx.machine.pending_unsupported_foreign_item.borrow_mut();
                if pending.is_none() {
                    *pending = Some(format!(
                        "can't use unknown foreign function symbol `{link_name}` on OS `{os}`",
                        os = ecx.tcx.sess.target.os
                    ));
                }
            }
        }

        if cfg!(debug_assertions) {
            // The machine promises to never call us on thread-local or extern statics.
            match ecx.tcx.try_get_global_alloc(alloc_id) {
                Some(GlobalAlloc::Static(def_id)) if ecx.tcx.is_thread_local_static(def_id) => {
                    panic!("adjust_alloc_root_pointer called on thread-local static")
                }
                Some(GlobalAlloc::Static(def_id)) if ecx.tcx.is_foreign_item(def_id) => {
                    panic!("adjust_alloc_root_pointer called on extern static")
                }
                _ => {}
            }
        }
        // FIXME: can we somehow preserve the immutability of `ptr`?
        let tag = if let Some(borrow_tracker) = &ecx.machine.borrow_tracker {
            borrow_tracker.borrow_mut().root_ptr_tag(alloc_id, &ecx.machine)
        } else {
            // Value does not matter, SB is disabled
            BorTag::default()
        };
        ecx.adjust_alloc_root_pointer(ptr, tag, kind)
    }

    /// Called on `usize as ptr` casts.
    #[inline(always)]
    fn ptr_from_addr_cast(ecx: &MiriInterpCx<'tcx>, addr: u64) -> InterpResult<'tcx, Pointer> {
        ecx.ptr_from_addr_cast(addr)
    }

    /// Called on `ptr as usize` casts.
    /// (Actually computing the resulting `usize` doesn't need machine help,
    /// that's just `Scalar::try_to_int`.)
    #[inline(always)]
    fn expose_provenance(
        ecx: &InterpCx<'tcx, Self>,
        provenance: Self::Provenance,
    ) -> InterpResult<'tcx> {
        // Taking the address of an unknown `extern fn` (e.g. linker `__sinit_array`)
        // must fail here, before the bits are used as integers. Otherwise the program
        // can subtract two fake kernel vaddrs and overflow instead of getting a
        // "unknown foreign function symbol" error (KMiri#76).
        if let Some(msg) = ecx.machine.pending_unsupported_foreign_item.borrow_mut().take() {
            throw_machine_stop!(TerminationInfo::UnsupportedForeignItem(msg));
        }
        ecx.expose_provenance(provenance)
    }

    /// Convert a pointer with provenance into an allocation-offset pair and extra provenance info.
    /// `size` says how many bytes of memory are expected at that pointer. The *sign* of `size` can
    /// be used to disambiguate situations where a wildcard pointer sits right in between two
    /// allocations.
    ///
    /// If `ptr.provenance.get_alloc_id()` is `Some(p)`, the returned `AllocId` must be `p`.
    /// The resulting `AllocId` will just be used for that one step and the forgotten again
    /// (i.e., we'll never turn the data returned here back into a `Pointer` that might be
    /// stored in machine state).
    ///
    /// When this fails, that means the pointer does not point to a live allocation.
    fn ptr_get_alloc(
        ecx: &MiriInterpCx<'tcx>,
        ptr: StrictPointer,
        size: i64,
    ) -> Option<(AllocId, Size, Self::ProvenanceExtra)> {
        // A linker symbol declared as a function (`[layout]`, or a bound of a
        // `[[link_section]]`) is only an address: an access through it reaches
        // the memory at that address, as natively. Also backwards: the distance
        // between two bounds (`offset_from`) is checked from the end bound too.
        if size != 0
            && let Provenance::Concrete { alloc_id, .. } = ptr.provenance
            && ecx.machine.alloc_addresses.borrow().layout_fn_vaddr.contains_key(&alloc_id)
            && let Some((alloc_id, offset)) =
                ecx.ptr_get_alloc(interpret::Pointer::new(Provenance::Wildcard, ptr.into_raw_parts().1), size)
        {
            return Some((alloc_id, offset, ProvenanceExtra::Wildcard));
        }
        let rel = ecx.ptr_get_alloc(ptr, size);

        rel.map(|(alloc_id, size)| {
            let tag = match ptr.provenance {
                Provenance::Concrete { tag, .. } => ProvenanceExtra::Concrete(tag),
                Provenance::Wildcard => ProvenanceExtra::Wildcard,
            };
            (alloc_id, size, tag)
        })
    }

    fn before_access_global(
        tcx: TyCtxtAt<'tcx>,
        machine: &Self,
        alloc_id: AllocId,
        _alloc: ConstAllocation<'tcx>,
        static_def_id: Option<DefId>,
        _is_write: bool,
    ) -> InterpResult<'tcx> {
        let Some(id) = static_def_id else {
            return interp_ok(());
        };
        let attrs = tcx.codegen_fn_attrs(id);
        if let Some(section) = attrs.link_section {
            if section.as_str() == ".cpu_local" {
                machine.cpu_local_alloc_set.borrow_mut().insert(alloc_id);
            }
        }

        interp_ok(())
    }

    /// Called to adjust global allocations to the Provenance and AllocExtra of this machine.
    ///
    /// If `alloc` contains pointers, then they are all pointing to globals.
    ///
    /// This should avoid copying if no work has to be done! If this returns an owned
    /// allocation (because a copy had to be done to adjust things), machine memory will
    /// cache the result. (This relies on `AllocMap::get_or` being able to add the
    /// owned allocation to the map even when the map is shared.)
    fn adjust_global_allocation<'b>(
        ecx: &InterpCx<'tcx, Self>,
        id: AllocId,
        alloc: &'b Allocation,
    ) -> InterpResult<'tcx, Cow<'b, Allocation<Self::Provenance, Self::AllocExtra, Self::Bytes>>>
    {
        let mut origin_alloc = alloc.adjust_from_tcx(
            &ecx.tcx,
            |bytes, align| ecx.get_global_alloc_bytes(id, bytes, align),
            |ptr| ecx.global_root_pointer(ptr),
        )?;
        give_device_addresses_wildcard_provenance(ecx, &mut origin_alloc);
        let kind = MiriMemoryKind::Global.into();
        let extra =
            MiriMachine::init_allocation(ecx, id, kind, origin_alloc.size(), origin_alloc.align)?;
        // interp_ok(Cow::Owned(origin_alloc.with_extra(extra)))

        // Make sure the original allocation has been allocated an address.
        let _original_addr = {
            let this = ecx.eval_context_ref();
            this.addr_from_alloc_id(id, Some(kind)).unwrap()
        };

        let alloc_size_usize = origin_alloc.size().bytes_usize();
        let final_paddr = ecx.machine.alloc_addresses.borrow().get_base_addr(id);

        // Return the corresponding allocation in the pseudo physical memory.
        let final_alloc = if (final_paddr < mirch::kernel_code_end() as u64)
            && (final_paddr >= mirch::kernel_static_start_addr() as u64)
            && alloc_size_usize > 0
        {
            // A thread may already run on a stack inside this static (a boot stack
            // declared as a `static`): its live locals lie in the same physical memory
            // and were written after the static's initial image. Keep their bytes.
            let saved: Vec<(usize, Vec<u8>)> = ecx
                .machine
                .threads
                .live_stack_allocs_in(_original_addr.._original_addr + alloc_size_usize as u64)
                .into_iter()
                .filter_map(|local| {
                    let paddr = *ecx.machine.alloc_addresses.borrow().base_paddr.get(&local)?;
                    let size = ecx.get_alloc_info(local).size.bytes_usize();
                    // SAFETY: the local lies in the static, which lies in physical memory.
                    let bytes = unsafe {
                        std::slice::from_raw_parts(mirch::paddr_to_mem(paddr as usize), size)
                    };
                    Some((paddr as usize, bytes.to_vec()))
                })
                .collect();
            let mut new_allocation = place_allocation_at(ecx, final_paddr as usize, &origin_alloc);
            for (paddr, bytes) in saved {
                // SAFETY: as above.
                unsafe {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), mirch::paddr_to_mem(paddr), bytes.len())
                };
            }

            // The allocation in the pseudo physical memory is created writable. Keep the
            // mutability of the static: a `static` without interior mutability is read-only,
            // and writing to it is undefined behavior no matter how the pointer was obtained.
            new_allocation.mutability = origin_alloc.mutability;

            new_allocation.with_extra(extra)
        } else {
            origin_alloc.with_extra(extra)
        };

        interp_ok(Cow::Owned(final_alloc))
    }

    #[inline(always)]
    fn before_memory_read(
        _tcx: TyCtxtAt<'tcx>,
        machine: &Self,
        alloc_extra: &AllocExtra<'tcx>,
        ptr: Pointer,
        (alloc_id, prov_extra): (AllocId, Self::ProvenanceExtra),
        range: AllocRange,
    ) -> InterpResult<'tcx> {
        mirch::check_stale_tlb_use(machine)?;
        if machine.track_alloc_accesses && machine.tracked_alloc_ids.contains(&alloc_id) {
            machine.emit_diagnostic(NonHaltingDiagnostic::AccessedAlloc(
                alloc_id,
                range,
                borrow_tracker::AccessKind::Read,
            ));
        }
        if machine.alloc_addresses.borrow().device_allocs.contains(&alloc_id) {
            throw_unsup_format!(
                "a non-volatile read of {} bytes at {:#x}, in the register window of a device; KMiri models device registers only for volatile accesses",
                range.size.bytes(),
                ptr.addr().bytes()
            );
        }
        crate::alloc_addresses::kernel_object::check_split_pool_access(
            machine,
            alloc_id,
            ptr.addr().bytes(),
            range.start.bytes(),
            range.size.bytes(),
        )?;
        crate::alloc_addresses::vmap::check_user_view_access(machine, alloc_id, range)?;
        // The order of checks is deliberate, to prefer reporting a data race over a borrow tracker error.
        match &machine.data_race {
            GlobalDataRaceHandler::None => {}
            GlobalDataRaceHandler::Genmc(genmc_ctx) =>
                genmc_ctx.memory_load(machine, ptr.addr(), range.size)?,
            GlobalDataRaceHandler::Vclocks(_data_race) => {
                let _trace = enter_trace_span!(data_race::before_memory_read);
                let AllocDataRaceHandler::Vclocks(data_race, _weak_memory) = &alloc_extra.data_race
                else {
                    unreachable!();
                };
                data_race.read_non_atomic(alloc_id, range, NaReadType::Read, None, machine)?;
            }
        }
        if let Some(borrow_tracker) = &alloc_extra.borrow_tracker {
            borrow_tracker.before_memory_read(alloc_id, prov_extra, range, machine)?;
        }
        // Check if there are any sync objects that would like to prevent reading this memory.
        for obj in alloc_extra.meta_objs.range(range) {
            obj.on_access()?;
        }

        interp_ok(())
    }

    #[inline(always)]
    fn before_memory_write(
        _tcx: TyCtxtAt<'tcx>,
        machine: &mut Self,
        alloc_extra: &mut AllocExtra<'tcx>,
        ptr: Pointer,
        (alloc_id, prov_extra): (AllocId, Self::ProvenanceExtra),
        range: AllocRange,
    ) -> InterpResult<'tcx> {
        mirch::check_stale_tlb_use(machine)?;
        if machine.track_alloc_accesses && machine.tracked_alloc_ids.contains(&alloc_id) {
            machine.emit_diagnostic(NonHaltingDiagnostic::AccessedAlloc(
                alloc_id,
                range,
                borrow_tracker::AccessKind::Write,
            ));
        }
        if machine.alloc_addresses.borrow().device_allocs.contains(&alloc_id) {
            throw_unsup_format!(
                "a non-volatile write of {} bytes at {:#x}, in the register window of a device; KMiri models device registers only for volatile accesses",
                range.size.bytes(),
                ptr.addr().bytes()
            );
        }
        crate::alloc_addresses::kernel_object::check_split_pool_access(
            machine,
            alloc_id,
            ptr.addr().bytes(),
            range.start.bytes(),
            range.size.bytes(),
        )?;
        crate::alloc_addresses::vmap::check_user_view_access(machine, alloc_id, range)?;
        match &machine.data_race {
            GlobalDataRaceHandler::None => {}
            GlobalDataRaceHandler::Genmc(genmc_ctx) =>
                genmc_ctx.memory_store(machine, ptr.addr(), range.size)?,
            GlobalDataRaceHandler::Vclocks(_global_state) => {
                let _trace = enter_trace_span!(data_race::before_memory_write);
                let AllocDataRaceHandler::Vclocks(data_race, weak_memory) =
                    &mut alloc_extra.data_race
                else {
                    unreachable!()
                };
                data_race.write_non_atomic(alloc_id, range, NaWriteType::Write, None, machine)?;
                if let Some(weak_memory) = weak_memory {
                    weak_memory
                        .non_atomic_write(range, machine.data_race.as_vclocks_ref().unwrap());
                }
            }
        }
        if let Some(borrow_tracker) = &mut alloc_extra.borrow_tracker {
            borrow_tracker.before_memory_write(alloc_id, prov_extra, range, machine)?;
        }

        if machine.is_page_table_enabled() {
            // A page-table page is one allocation (see `typed_object_span`), so
            // the written entry is at the base plus the offset of the write. A
            // write that spans several entries records the first one.
            let paddr = {
                let global_state = machine.alloc_addresses.borrow();
                let offset = range.start.bytes();
                match global_state.vmap_objects.get(&alloc_id) {
                    // A vmap object's bytes lie in its frames, page by page.
                    Some(vmap) => {
                        let page = mirch::page_size() as u64;
                        vmap.frames[(offset / page) as usize] + offset % page
                    }
                    None => global_state.get_base_addr(alloc_id) + offset,
                }
            } as usize;
            if let PageState::Typed { page_type } =
                mirch::physical_mem().page_states[paddr / mirch::page_size()]
            {
                if page_type == TypedKind::PageTable {
                    machine.pt_checker = Some(paddr - paddr % mirch::PTE_SIZE);
                }
            }
        }

        // Delete sync objects that don't like writes.
        // Most of the time, we can just skip this.
        if !alloc_extra.meta_objs.is_empty() {
            // First inform them about the access.
            for obj in alloc_extra.meta_objs.range(range) {
                obj.on_access()?;
            }
            // Then remove the opaque objects.
            alloc_extra.meta_objs.remove_range_if(range, |obj| obj.opaque());
        }
        interp_ok(())
    }

    #[inline(always)]
    fn before_memory_deallocation(
        _tcx: TyCtxtAt<'tcx>,
        machine: &mut Self,
        alloc_extra: &mut AllocExtra<'tcx>,
        ptr: Pointer,
        (alloc_id, prove_extra): (AllocId, Self::ProvenanceExtra),
        size: Size,
        align: Align,
        kind: MemoryKind,
    ) -> InterpResult<'tcx> {
        if machine.tracked_alloc_ids.contains(&alloc_id) {
            machine.emit_diagnostic(NonHaltingDiagnostic::FreedAlloc(alloc_id));
        }
        match &machine.data_race {
            GlobalDataRaceHandler::None => {}
            GlobalDataRaceHandler::Genmc(genmc_ctx) =>
                genmc_ctx.handle_dealloc(machine, alloc_id, ptr.addr(), kind)?,
            GlobalDataRaceHandler::Vclocks(_global_state) => {
                let _trace = enter_trace_span!(data_race::before_memory_deallocation);
                let data_race = alloc_extra.data_race.as_vclocks_mut().unwrap();
                data_race.write_non_atomic(
                    alloc_id,
                    alloc_range(Size::ZERO, size),
                    NaWriteType::Deallocate,
                    None,
                    machine,
                )?;
            }
        }
        if let Some(borrow_tracker) = &mut alloc_extra.borrow_tracker {
            borrow_tracker.before_memory_deallocation(alloc_id, prove_extra, size, machine)?;
        }
        // Check if there are any sync objects that would like to prevent freeing this memory.
        for obj in alloc_extra.meta_objs.range(AllocRange { start: Size::ZERO, size }) {
            obj.on_access()?;
        }

        if let Some((_, deallocated_at)) = machine.allocation_spans.borrow_mut().get_mut(&alloc_id)
        {
            *deallocated_at = Some(machine.current_user_relevant_span());
        }
        machine.free_alloc_id(alloc_id, size, align, kind);
        interp_ok(())
    }

    #[inline(always)]
    fn retag_ptr_value(
        ecx: &mut InterpCx<'tcx, Self>,
        val: &ImmTy<'tcx>,
        ty: Ty<'tcx>,
    ) -> InterpResult<'tcx, Option<ImmTy<'tcx>>> {
        if ecx.machine.borrow_tracker.is_some() {
            ecx.retag_ptr_value(val, ty)
        } else {
            interp_ok(None)
        }
    }

    #[inline(always)]
    fn with_retag_mode<T>(
        ecx: &mut InterpCx<'tcx, Self>,
        mode: RetagMode,
        f: impl FnOnce(&mut InterpCx<'tcx, Self>) -> InterpResult<'tcx, T>,
    ) -> InterpResult<'tcx, T> {
        if ecx.machine.borrow_tracker.is_some() { ecx.with_retag_mode(mode, f) } else { f(ecx) }
    }

    fn protect_in_place_function_argument(
        ecx: &mut InterpCx<'tcx, Self>,
        place: &MPlaceTy<'tcx>,
    ) -> InterpResult<'tcx> {
        // If we have a borrow tracker, we also have it set up protection so that all reads *and
        // writes* during this call are insta-UB.
        let protected_place = if ecx.machine.borrow_tracker.is_some() {
            ecx.protect_place(place)?
        } else {
            // No borrow tracker.
            place.clone()
        };
        // We do need to write `uninit` so that even after the call ends, the former contents of
        // this place cannot be observed any more. We do the write after retagging so that for
        // Tree Borrows, this is considered to activate the new tag.
        // Conveniently this also ensures that the place actually points to suitable memory.
        ecx.write_uninit(&protected_place)?;
        // Now we throw away the protected place, ensuring its tag is never used again.
        interp_ok(())
    }

    #[inline(always)]
    fn init_frame(
        ecx: &mut InterpCx<'tcx, Self>,
        frame: Frame<'tcx, Provenance>,
    ) -> InterpResult<'tcx, Frame<'tcx, Provenance, FrameExtra<'tcx>>> {
        // Start recording our event before doing anything else
        let timing = if let Some(profiler) = ecx.machine.profiler.as_ref() {
            let fn_name = frame.instance().to_string();
            let entry = ecx.machine.string_cache.entry(fn_name.clone());
            let name = entry.or_insert_with(|| profiler.alloc_string(&*fn_name));

            Some(profiler.start_recording_interval_event_detached(
                *name,
                measureme::EventId::from_label(*name),
                ecx.active_thread().to_u32(),
            ))
        } else {
            None
        };

        let borrow_tracker = ecx.machine.borrow_tracker.as_ref();

        let extra = FrameExtra {
            borrow_tracker: borrow_tracker.map(|bt| bt.borrow_mut().new_frame()),
            catch_unwind: None,
            timing,
            user_relevance: ecx.machine.user_relevance(&frame),
            data_race: ecx
                .machine
                .data_race
                .as_vclocks_ref()
                .map(|_| data_race::FrameState::default()),
            irq_resume: false,
        };

        // log!("[init_frame] frame={}", kmiri_helper::instance_name(ecx.tcx.tcx, frame.instance()));
        interp_ok(frame.with_extra(extra))
    }

    fn stack<'a>(
        ecx: &'a InterpCx<'tcx, Self>,
    ) -> &'a [Frame<'tcx, Self::Provenance, Self::FrameExtra>] {
        ecx.active_thread_stack()
    }

    fn stack_mut<'a>(
        ecx: &'a mut InterpCx<'tcx, Self>,
    ) -> &'a mut Vec<Frame<'tcx, Self::Provenance, Self::FrameExtra>> {
        ecx.active_thread_stack_mut()
    }

    fn before_terminator(ecx: &mut InterpCx<'tcx, Self>) -> InterpResult<'tcx> {
        if let Some(msg) = ecx.machine.pending_unsupported_foreign_item.borrow_mut().take() {
            throw_machine_stop!(TerminationInfo::UnsupportedForeignItem(msg));
        }

        ecx.machine.basic_block_count += 1u64; // a u64 that is only incremented by 1 will "never" overflow
        mirch::advance_due_devices(ecx)?;
        ecx.machine.wake_user_runs();
        ecx.machine.since_gc += 1;
        // Possibly report our progress. This will point at the terminator we are about to execute.
        if let Some(report_progress) = ecx.machine.report_progress {
            if ecx.machine.basic_block_count.is_multiple_of(u64::from(report_progress)) {
                ecx.emit_diagnostic(NonHaltingDiagnostic::ProgressReport {
                    block_count: ecx.machine.basic_block_count,
                });
            }
        }

        // Search for BorTags to find all live pointers, then remove all other tags from borrow
        // stacks. Also clean up dropped readiness watchers from the global readiness interest
        // table and closed source file descriptions in the blocking I/O manager.
        // When debug assertions are enabled, run the GC as often as possible so that any cases
        // where it mistakenly removes an important tag become visible.
        if ecx.machine.gc_interval > 0 && ecx.machine.since_gc >= ecx.machine.gc_interval {
            ecx.machine.since_gc = 0;
            ecx.run_provenance_gc();
            ecx.machine.blocking_io.run_gc();
        }

        // Timer IRQs are queued here, but scheduler.rs delivers them only after
        // the current MIR terminator has completed. With `unit = "statement"`,
        // scheduler.rs queues them after every step instead.
        if ecx.machine.irq_config.unit() == mirch::IrqUnit::BasicBlock {
            ecx.machine.tick_irq_timers();
            // A local timer that expired early raises its interrupt.
            mirch::advance_due_devices(ecx)?;
        } else {
            for cpu in 0..ecx.machine.threads.num_cpus() {
                // A level that became pending (the CLINT timer passing the CPU's
                // compare value) wakes the CPU.
                if ecx.machine.threads.is_cpu_halted(cpu) && ecx.machine.irq_wakes(cpu) {
                    ecx.machine.threads.set_cpu_halted(cpu, false);
                }
            }
        }

        // These are our preemption points.
        // (This will only take effect after the terminator has been executed.)
        ecx.maybe_preempt_active_thread();
        // Random CPU switches.
        ecx.maybe_switch_cpu();

        // Make sure some time passes.
        ecx.machine.monotonic_clock.tick();

        interp_ok(())
    }

    #[inline(always)]
    fn after_stack_push(ecx: &mut InterpCx<'tcx, Self>) -> InterpResult<'tcx> {
        // Type of return value.
        let ret_ty = ecx.frame().return_place().layout;
        let (size, align) = (ret_ty.layout.size().bytes(), ret_ty.layout.align().bytes());

        // let inst = ecx.frame().instance();
        // let tcx = ecx.tcx.tcx;
        // let indent = " ".repeat(ecx.frame_idx());
        // log!(
        //     "{indent}[push] {} ({}) ret_ty={:?} (size={} align={})",
        //     kmiri_helper::instance_name(tcx, inst),
        //     format!("{:?}", tcx.def_span(inst.def_id()))
        //         .replace("/opt/sysroot/usr/local/lib/rustlib/src/rust/library/", ""),
        //     ret_ty.ty,
        //     ret_ty.layout.size.bytes(),
        //     ret_ty.layout.align.bytes(),
        // );

        if ecx.frame().extra.user_relevance >= ecx.active_thread_ref().current_user_relevance() {
            // We just pushed a frame that's at least as relevant as the so-far most relevant frame.
            // That means we are now the most relevant frame.
            let stack_len = ecx.active_thread_stack().len();
            ecx.active_thread_mut().set_top_user_relevant_frame(stack_len - 1);
        }

        // Pushes the stack pointer.
        let thread = ecx.machine.threads.active_thread_mut();
        let next_stack_addr = &mut *thread.next_stack_vaddr.borrow_mut();
        let record = *next_stack_addr;
        thread.stack_addr_records.push(StackAddrRecord {
            addr: record,
            ret_ty: ret_ty.ty,
            ret_ty_size: ret_ty.layout.size.bytes(),
            ret_ty_align: ret_ty.layout.align.bytes(),
        });
        // The address of return value is reserved before all locals in the frame,
        // and base stack address starts after the return value allocation.
        *next_stack_addr = adjust_stack_addr(size, align, *next_stack_addr);
        // log!("{indent}       sp_record={record:#x} sp_next={next_stack_addr:#x}");

        interp_ok(())
    }

    fn before_stack_pop(ecx: &mut InterpCx<'tcx, Self>) -> InterpResult<'tcx> {
        // let ret_ty = ecx.frame().return_place().layout;
        // let inst = ecx.frame().instance();
        // let tcx = ecx.tcx.tcx;
        // let indent = " ".repeat(ecx.frame_idx());
        // log!(
        //     "{indent}[bpop] {} ({}) ret_ty={:?} (size={} align={})",
        //     kmiri_helper::instance_name(tcx, inst),
        //     format!("{:?}", tcx.def_span(inst.def_id()))
        //         .replace("/opt/sysroot/usr/local/lib/rustlib/src/rust/library/", ""),
        //     ret_ty.ty,
        //     ret_ty.layout.size.bytes(),
        //     ret_ty.layout.align.bytes(),
        // );

        let frame = ecx.frame();
        // We want this *before* the return value copy, because the return place itself is protected
        // until we do `on_stack_pop` here, and we need to un-protect it to copy the return value.
        if ecx.machine.borrow_tracker.is_some() {
            ecx.on_stack_pop(frame)?;
        }
        if ecx
            .active_thread_ref()
            .top_user_relevant_frame()
            .expect("there should always be a most relevant frame for a non-empty stack")
            == ecx.frame_idx()
        {
            // We are popping the most relevant frame. We have no clue what the next relevant frame
            // below that is, so we recompute that.
            // (If this ever becomes a bottleneck, we could have `push` store the previous
            // user-relevant frame and restore that here.)
            // We have to skip the frame that is just being popped.
            ecx.active_thread_mut().recompute_top_user_relevant_frame(/* skip */ 1);
        }
        // tracing-tree can automatically annotate scope changes, but it gets very confused by our
        // concurrency and what it prints is just plain wrong. So we print our own information
        // instead. (Cc https://github.com/rust-lang/miri/issues/2266)
        // log!("Leaving {}", ecx.frame().instance().bright_red());

        // Resumes the stack pointer for return value.
        let thread = ecx.machine.threads.active_thread_mut();
        thread.popping_frame = true;
        if let Some(record) = thread.stack_addr_records.last().cloned() {
            // record.addr is stack_addr_for_ret_value
            *thread.next_stack_vaddr.borrow_mut() = record.addr;
        }

        interp_ok(())
    }

    #[inline(always)]
    fn after_stack_pop(
        ecx: &mut InterpCx<'tcx, Self>,
        frame: Frame<'tcx, Provenance, FrameExtra<'tcx>>,
        unwinding: bool,
    ) -> InterpResult<'tcx, ReturnAction> {
        let ret_ty = frame.return_place().layout;

        // let inst = frame.instance();
        // let tcx = ecx.tcx.tcx;
        // // `ecx.frame_idx()` panics if the stack is empty, so use the len instead.
        // let indent = " ".repeat(ecx.active_thread_stack().len());
        // log!(
        //     "{indent}[pop ] {} ({}) ret_ty={:?} (size={} align={})",
        //     kmiri_helper::instance_name(tcx, inst),
        //     format!("{:?}", tcx.def_span(inst.def_id()))
        //         .replace("/opt/sysroot/usr/local/lib/rustlib/src/rust/library/", ""),
        //     ret_ty.ty,
        //     ret_ty.layout.size.bytes(),
        //     ret_ty.layout.align.bytes(),
        // );

        // Needs to be done after dropping frame to show up on the right nesting level.
        // (Cc https://github.com/rust-lang/miri/issues/2266)
        if !ecx.active_thread_stack().is_empty() {
            info!("Continuing in {}", ecx.frame().instance());
        }

        // Check the reserved space of return value is correct, ensuring the stack address is correct.
        let thread = ecx.machine.threads.active_thread_mut();
        thread.popping_frame = false;
        if let Some(record) = thread.stack_addr_records.pop() {
            let current_sp = *thread.next_stack_vaddr.borrow();

            assert_eq!(ret_ty.ty, record.ret_ty);
            let stack_addr_for_ret_value = record.addr;
            let (size, align) = (record.ret_ty_size, record.ret_ty_align);
            let stack_addr_after_ret_ty = adjust_stack_addr(size, align, stack_addr_for_ret_value);
            // log!(
            //     "{indent}       sp_record={stack_addr_for_ret_value:#x} sp_current={current_sp:#x}"
            // );

            // Return value is allowed not to be allocated at all, meaning current address equals stack_addr_for_ret_value.
            // Or the return value is allocated, meaning current address equals stack_addr_after_ret_ty.
            let panic = |bottom: Option<u64>| {
                panic!(
                    "the current stack address 0x{current_sp:x} must equal \
                    {stack_addr_for_ret_value:#x} or {stack_addr_after_ret_ty:#x}{bot}\n\
                    ret_ty={ret_ty:?}: size={size} align={align}",
                    bot = bottom.map(|addr| format!(", or be above {addr:#x}")).unwrap_or_default(),
                    ret_ty = ret_ty.ty
                );
            };

            // Or a larger local of the caller was made live while the frame was popped,
            // below the frame's locals: it is the lowest live stack allocation.
            let at_lowest_live = thread
                .live_stack_allocs
                .borrow()
                .first_key_value()
                .is_some_and(|(&addr, _)| addr == current_sp);
            if !(current_sp == stack_addr_for_ret_value
                || current_sp == stack_addr_after_ret_ty
                || at_lowest_live)
            {
                if let Some(caller_frame) = ecx.active_thread_stack().last() {
                    let caller_frame_ret_ty = caller_frame.return_place().layout;
                    let size = caller_frame_ret_ty.size.bytes();
                    let align = caller_frame_ret_ty.align.bytes();
                    let stack_addr_after_caller_ret_ty =
                        adjust_stack_addr(size, align, stack_addr_after_ret_ty);
                    if current_sp < stack_addr_after_caller_ret_ty {
                        // The stack pointer is below caller return type,
                        // meaning some unexpected stack allocation happens.
                        panic(Some(stack_addr_after_caller_ret_ty));
                    }
                } else {
                    panic(None);
                }
            }
        }

        // Move `frame` into a sub-scope so we control when it will be dropped.
        let mut frame = frame;
        let timing = frame.extra.timing.take();
        let irq_resume = frame.extra.irq_resume;
        let res = ecx.handle_stack_pop_unwind(frame.extra, unwinding);
        if let Some(profiler) = ecx.machine.profiler.as_ref() {
            profiler.finish_recording_interval_event(timing.unwrap());
        }
        // An interrupt entry returns to the step of the interrupted frame that
        // was next, not to the start of a block.
        let action = res?;
        interp_ok(if irq_resume && !unwinding { ReturnAction::NoJump } else { action })
    }

    fn after_local_read(ecx: &InterpCx<'tcx, Self>, local: mir::Local) -> InterpResult<'tcx> {
        if let Some(data_race) = &ecx.frame().extra.data_race {
            let _trace = enter_trace_span!(data_race::after_local_read);
            data_race.local_read(local, &ecx.machine);
        }
        interp_ok(())
    }

    fn after_local_write(
        ecx: &mut InterpCx<'tcx, Self>,
        local: mir::Local,
        storage_live: bool,
    ) -> InterpResult<'tcx> {
        if let Some(msg) = ecx.machine.pending_unsupported_foreign_item.borrow_mut().take() {
            throw_machine_stop!(TerminationInfo::UnsupportedForeignItem(msg));
        }

        if let Some(data_race) = &ecx.frame().extra.data_race {
            let _trace = enter_trace_span!(data_race::after_local_write);
            data_race.local_write(local, storage_live, &ecx.machine);
        }
        interp_ok(())
    }

    fn after_local_moved_to_memory(
        ecx: &mut InterpCx<'tcx, Self>,
        local: mir::Local,
        mplace: &MPlaceTy<'tcx>,
    ) -> InterpResult<'tcx> {
        if let Some(msg) = ecx.machine.pending_unsupported_foreign_item.borrow_mut().take() {
            throw_machine_stop!(TerminationInfo::UnsupportedForeignItem(msg));
        }

        let Some(Provenance::Concrete { alloc_id, .. }) = mplace.ptr().provenance else {
            panic!("after_local_allocated should only be called on fresh allocations");
        };
        // Record the span where this was allocated: the declaration of the local.
        let local_decl = &ecx.frame().body().local_decls[local];
        let span = local_decl.source_info.span;
        ecx.machine.allocation_spans.borrow_mut().insert(alloc_id, (span, None));
        // The data race system has to fix the clocks used for this write.
        let (alloc_info, machine) = ecx.get_alloc_extra_mut(alloc_id)?;
        if let Some(data_race) =
            &machine.threads.active_thread_stack().last().unwrap().extra.data_race
        {
            let _trace = enter_trace_span!(data_race::after_local_moved_to_memory);
            data_race.local_moved_to_memory(
                local,
                alloc_info.data_race.as_vclocks_mut().unwrap(),
                machine,
            );
        }
        interp_ok(())
    }

    fn get_global_alloc_salt(
        ecx: &InterpCx<'tcx, Self>,
        instance: Option<ty::Instance<'tcx>>,
    ) -> usize {
        let unique = if let Some(instance) = instance {
            // Functions cannot be identified by pointers, as asm-equal functions can get
            // deduplicated by the linker (we set the "unnamed_addr" attribute for LLVM) and
            // functions can be duplicated across crates. We thus generate a new `AllocId` for every
            // mention of a function. This means that `main as fn() == main as fn()` is false, while
            // `let x = main as fn(); x == x` is true. However, as a quality-of-life feature it can
            // be useful to identify certain functions uniquely, e.g. for backtraces. So we identify
            // whether codegen will actually emit duplicate functions. It does that when they have
            // non-lifetime generics, or when they can be inlined. All other functions are given a
            // unique address. This is not a stable guarantee! The `inline` attribute is a hint and
            // cannot be relied upon for anything. But if we don't do this, the
            // `__rust_begin_short_backtrace`/`__rust_end_short_backtrace` logic breaks and panic
            // backtraces look terrible.
            let is_generic = instance
                .args
                .into_iter()
                .any(|arg| !matches!(arg.kind(), ty::GenericArgKind::Lifetime(_)));
            let can_be_inlined = matches!(
                ecx.tcx.sess.opts.unstable_opts.cross_crate_inline_threshold,
                InliningThreshold::Always
            ) || !matches!(
                ecx.tcx.codegen_instance_attrs(instance.def).inline,
                InlineAttr::Never
            );
            !is_generic && !can_be_inlined
        } else {
            // Non-functions are never unique.
            false
        };
        // Always use the same salt if the allocation is unique.
        if unique {
            CTFE_ALLOC_SALT
        } else {
            ecx.machine.rng.borrow_mut().random_range(0..ADDRS_PER_ANON_GLOBAL)
        }
    }

    fn cached_union_data_range<'e>(
        ecx: &'e mut InterpCx<'tcx, Self>,
        ty: Ty<'tcx>,
        compute_range: impl FnOnce() -> RangeSet,
    ) -> Cow<'e, RangeSet> {
        Cow::Borrowed(ecx.machine.union_data_ranges.entry(ty).or_insert_with(compute_range))
    }

    fn get_default_alloc_params(&self) -> <Self::Bytes as AllocBytes>::AllocParams {
        use crate::alloc::MiriAllocParams;

        match &self.allocator {
            Some(alloc) => MiriAllocParams::Isolated(alloc.clone()),
            None => MiriAllocParams::Global,
        }
    }

    fn enter_trace_span(span: impl FnOnce() -> tracing::Span) -> impl EnteredTraceSpan {
        #[cfg(feature = "tracing")]
        {
            span().entered()
        }
        #[cfg(not(feature = "tracing"))]
        #[expect(clippy::unused_unit)]
        {
            let _ = span; // so we avoid the "unused variable" warning
            ()
        }
    }
}

/// Trait for callbacks handling asynchronous machine operations.
pub trait MachineCallback<'tcx, T>: VisitProvenance {
    /// The function to be invoked when the callback is fired.
    fn call(
        self: Box<Self>,
        ecx: &mut InterpCx<'tcx, MiriMachine<'tcx>>,
        arg: T,
    ) -> InterpResult<'tcx>;
}

/// Type alias for boxed machine callbacks with generic argument type.
pub type DynMachineCallback<'tcx, T> = Box<dyn MachineCallback<'tcx, T> + 'tcx>;

/// Creates a `DynMachineCallback`:
///
/// ```rust
/// callback!(
///     @capture<'tcx> {
///         var1: Ty1,
///         var2: Ty2<'tcx>,
///     }
///     |ecx, arg: ArgTy| {
///         // Implement the callback here.
///         todo!()
///     }
/// )
/// ```
///
/// All the argument types must implement `VisitProvenance`.
#[macro_export]
macro_rules! callback {
    (@capture<$tcx:lifetime $(,)? $($lft:lifetime),*>
        { $($name:ident: $type:ty),* $(,)? }
     |$ecx:ident, $arg:ident: $arg_ty:ty| $body:expr $(,)?) => {{
        struct Callback<$tcx, $($lft),*> {
            $($name: $type,)*
            _phantom: std::marker::PhantomData<&$tcx ()>,
        }

        impl<$tcx, $($lft),*> VisitProvenance for Callback<$tcx, $($lft),*> {
            fn visit_provenance(&self, _visit: &mut VisitWith<'_>) {
                $(
                    VisitProvenance::visit_provenance(&self.$name, _visit);
                )*
            }
        }

        impl<$tcx, $($lft),*> MachineCallback<$tcx, $arg_ty> for Callback<$tcx, $($lft),*> {
            fn call(
                self: Box<Self>,
                $ecx: &mut MiriInterpCx<$tcx>,
                $arg: $arg_ty
            ) -> InterpResult<$tcx> {
                #[allow(unused_variables)]
                let Callback { $($name,)* _phantom } = *self;
                $body
            }
        }

        Box::new(Callback {
            $($name,)*
            _phantom: std::marker::PhantomData
        })
    }};
}

/// Places a copy of `origin_alloc` (bytes, initialization, provenance) in the simulated
/// physical memory at `paddr`. The copy is writable.
pub(crate) fn place_allocation_at<'tcx>(
    ecx: &MiriInterpCx<'tcx>,
    paddr: usize,
    origin_alloc: &Allocation<Provenance, (), MiriAllocBytes>,
) -> Allocation<Provenance, (), MiriAllocBytes> {
    let alloc_size_usize = origin_alloc.size().bytes_usize();
    let mut new_allocation = mirch::create_allocation_at(
        paddr,
        Layout::from_size_align(alloc_size_usize, origin_alloc.align.bytes_usize()).unwrap(),
        ecx.machine.get_default_alloc_params(),
    );

    let alloc_range = rustc_middle::mir::interpret::alloc_range(Size::ZERO, origin_alloc.size());
    let init_mask = origin_alloc.init_mask();

    // A fully uninitialized source still has a mask to preserve. The
    // backing bytes cannot turn its unknown value into initialized data.
    let init_copy = init_mask.prepare_copy((0..alloc_size_usize).into());
    new_allocation.init_mask_apply_copy(init_copy, alloc_range, 1);

    if !init_mask
        .is_range_initialized(alloc_range)
        .is_err_and(|range| range.start == alloc_range.start && range.size == alloc_range.size)
    {
        // Copy context
        let src_ptr = origin_alloc.get_bytes_unchecked_raw();
        let dst_ptr = new_allocation.get_bytes_unchecked_raw_mut();
        unsafe {
            core::ptr::copy(src_ptr, dst_ptr, alloc_size_usize);
        }

        // Copy provenance
        // FIXME: not sure if the code here is correct, because provenance API has changed.
        let provenance_copy = origin_alloc.provenance().prepare_copy(alloc_range, &[0], ecx);
        new_allocation.provenance_apply_copy(provenance_copy, alloc_range, 1);
    }

    new_allocation
}
