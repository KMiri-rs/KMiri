//! Native user images. The kernel supplies empty mappings and binds a build ID
//! on its own thread before user_step. Neither the PC nor a CPU identifies a
//! program. Code lives in the root's TyCtxt for the entire run.
use std::cell::RefCell;
use std::rc::Rc;

use object::{Object, ObjectSegment, ObjectSymbol, SegmentFlags, SymbolKind};
use rustc_data_structures::fx::FxHashMap;
use rustc_hir::def_id::{CrateNum, DefId};
use rustc_span::Symbol;

use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ImageId(Vec<u8>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AddressSpaceId(usize);

#[derive(Debug)]
struct Segment {
    start: u64,
    size: u64,
    writable: bool,
    data: Vec<u8>,
}

/// The guest descriptor supplies the entry and ID. Complete its tables from
/// the companion ELF and rustc's export metadata, without running a linker
/// over any two user programs together.
#[derive(Debug)]
pub(crate) struct KmiriImageDescriptor {
    id: ImageId,
    crates: FxHashSet<CrateNum>,
    entry: u64,
    start: Pointer,
    segments: Vec<Segment>,
    functions: FxHashMap<String, u64>,
    statics: FxHashMap<String, (u64, u64)>,
    tls_offsets: FxHashMap<String, (u64, u64)>,
    exported_statics: Vec<DefId>,
    pub(crate) exports: FxHashMap<Symbol, DefId>,
}

#[derive(Debug)]
pub(super) struct LoadedInstance {
    image: Rc<KmiriImageDescriptor>,
    space: AddressSpaceId,
    load_bias: u64,
    // The process leader's flow index never gets reused, even after exec.
    owner: usize,
    owned: RefCell<FxHashSet<AllocId>>,
    functions: RefCell<FxHashSet<AllocId>>,
    promoted: RefCell<FxHashMap<AllocId, AllocId>>,
    globals: RefCell<FxHashMap<DefId, StrictPointer>>,
}

#[derive(Default, Debug)]
pub(super) struct Images {
    descriptors: FxHashMap<ImageId, Rc<KmiriImageDescriptor>>,
    pending: FxHashMap<u64, (ImageId, u64)>,
    pub(super) live: FxHashMap<usize, LoadedInstance>,
    initializing: Option<usize>,
}

impl VisitProvenance for Images {
    fn visit_provenance(&self, visit: &mut VisitWith<'_>) {
        for image in self.descriptors.values() {
            image.start.visit_provenance(visit);
        }
        for instance in self.live.values() {
            instance.promoted.visit_provenance(visit);
            for id in &*instance.functions.borrow() {
                id.visit_provenance(visit);
            }
            for ptr in instance.globals.borrow().values() {
                ptr.visit_provenance(visit);
            }
        }
    }
}

impl Images {
    pub(super) fn enabled(&self) -> bool {
        !self.descriptors.is_empty()
    }

    pub(super) fn clear_pending(&mut self, ctx: u64) {
        self.pending.remove(&ctx);
    }

    pub(super) fn owns(&self, owner: usize, id: AllocId) -> bool {
        self.live.get(&owner).is_some_and(|instance| instance.owned.borrow().contains(&id))
    }

    pub(super) fn check_space<'tcx>(&self, owner: usize) -> InterpResult<'tcx> {
        if let Some(instance) = self.live.get(&owner)
            && address_space()? != instance.space
        {
            throw_unsup_format!("wrong page table for user image {:?}", instance.image.id);
        }
        interp_ok(())
    }
}

fn address_space<'tcx>() -> InterpResult<'tcx, AddressSpaceId> {
    let Some(pt) = mirch::physical_mem().page_table() else {
        throw_unsup_format!("user image requires an active page table");
    };
    interp_ok(AddressSpaceId(pt.root_paddr()))
}

fn active<'a>(machine: &'a MiriMachine<'_>) -> Option<&'a LoadedInstance> {
    let flows = &machine.user_flows;
    if let Some(owner) = flows.images.initializing {
        return flows.images.live.get(&owner);
    }
    if flows.images.live.is_empty() {
        return None;
    }
    let k = flows.running(machine.threads.active_cpu, machine.threads.active_thread())?;
    flows.images.live.get(&flows.flows[k].process)
}

pub(crate) fn descriptor<'a>(machine: &'a MiriMachine<'_>) -> Option<&'a KmiriImageDescriptor> {
    active(machine).map(|i| &*i.image)
}

/// OS-independent C memory shims that `core` (e.g. `CStr::from_ptr`) may call
/// when no C library export provides them.
pub(crate) fn is_freestanding_c_shim(name: &str) -> bool {
    matches!(name, "memcpy" | "memset" | "memcmp" | "memchr" | "strlen" | "strnlen")
}

/// The kernel linker must ignore image exports even before registration.
pub(crate) fn is_image_crate(ecx: &MiriInterpCx<'_>, krate: CrateNum) -> bool {
    let crate_name = ecx.tcx.crate_name(krate);
    let crate_name = crate_name.as_str();
    ecx.machine.kmiri_toml.as_ref().and_then(|c| c.user()).is_some_and(|user| {
        user.binary
            .iter()
            .any(|b| b.rlib_crate == crate_name || b.rlib_deps.iter().any(|d| d == crate_name))
    })
}

pub(crate) fn register<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    bytes: Vec<u8>,
    start: Pointer,
) -> InterpResult<'tcx> {
    let id = ImageId(bytes);
    let tcx = ecx.tcx.tcx;
    let entry = ecx.get_ptr_fn(start)?.as_instance()?;
    let krate = entry.def_id().krate;
    let name = tcx.crate_name(krate);
    let Some(config) = ecx
        .machine
        .kmiri_toml
        .as_ref()
        .and_then(|c| c.user())
        .and_then(|u| u.binary.iter().find(|b| b.rlib_crate == name.as_str()))
    else {
        throw_unsup_format!("unconfigured image crate {name}");
    };
    // Verified when reading the configuration. The backing bytes cannot change.
    let elf = object::read::elf::ElfFile64::<object::LittleEndian>::parse(&*config.elf).unwrap();
    if elf.build_id().unwrap() != Some(&id.0)
        || ecx.machine.user_flows.images.descriptors.contains_key(&id)
    {
        throw_unsup_format!("duplicate or mismatched rlib build ID for {name}");
    }
    let mut segments = Vec::new();
    let mut executable = false;
    for seg in elf.segments() {
        let Ok(data) = seg.data() else { throw_unsup_format!("invalid PT_LOAD in {name}") };
        let Some(end) = seg.address().checked_add(seg.size()) else {
            throw_unsup_format!("overflowing PT_LOAD in {name}");
        };
        if data.len() as u64 > seg.size() || seg.size() > mirch::total_mem_size() as u64 {
            throw_unsup_format!("invalid PT_LOAD size in {name}");
        }
        let SegmentFlags::Elf { p_flags, .. } = seg.flags() else { unreachable!() };
        executable |=
            (seg.address()..end).contains(&elf.entry()) && p_flags.contains(object::elf::PF_X);
        segments.push(Segment {
            start: seg.address(),
            size: seg.size(),
            writable: p_flags.contains(object::elf::PF_W),
            data: data.to_vec(),
        });
    }
    if !executable
        || elf
            .symbol_by_name(tcx.symbol_name(entry).name)
            .is_none_or(|s| s.address() != elf.entry())
    {
        throw_unsup_format!("ELF entry does not match MIR entry for {name}");
    }
    let mut functions = FxHashMap::default();
    let mut statics = FxHashMap::default();
    let mut tls_offsets = FxHashMap::default();
    for sym in elf.symbols().filter(|sym| !sym.is_undefined()) {
        let table = match sym.kind() {
            SymbolKind::Text => {
                if let Ok(name) = sym.name() {
                    functions.insert(name.to_owned(), sym.address());
                }
                continue;
            }
            SymbolKind::Data => &mut statics,
            SymbolKind::Tls => &mut tls_offsets,
            _ => continue,
        };
        if let Ok(name) = sym.name() {
            table.insert(name.to_owned(), (sym.address(), sym.size()));
        }
    }
    let mut crates = FxHashSet::default();
    crates.insert(krate);
    for dep in &config.rlib_deps {
        let Some(&dep_cnum) = tcx.crates(()).iter().find(|&&c| tcx.crate_name(c).as_str() == dep)
        else {
            throw_unsup_format!("missing dependency crate {dep} for image {name}");
        };
        crates.insert(dep_cnum);
    }
    let prefix = format!("__kmiri_img_{name}_");
    let mut exports = FxHashMap::default();
    let mut exported_statics = Vec::new();
    crate::helpers::iter_exported_symbols(tcx, |cnum, def, _| {
        if !crates.contains(&cnum) {
            return interp_ok(());
        }
        if tcx.is_static(def) && !tcx.is_thread_local_static(def) {
            let symbol = tcx.symbol_name(ty::Instance::mono(tcx, def)).name;
            if statics.contains_key(symbol) {
                exported_statics.push(def);
            }
        }
        if tcx.codegen_fn_attrs(def).symbol_name.is_some() {
            let symbol = tcx.symbol_name(ty::Instance::mono(tcx, def)).name;
            // For shared dependency crates, only bind symbols linked into this ELF.
            if cnum != krate && !functions.contains_key(symbol) && !statics.contains_key(symbol) {
                return interp_ok(());
            }
            let local = Symbol::intern(symbol.strip_prefix(&prefix).unwrap_or(symbol));
            if exports.insert(local, def).is_some() {
                throw_unsup_format!("duplicate image symbol {local} in {name}");
            }
        }
        interp_ok(())
    })?;
    for &cnum in &crates {
        if !ecx.machine.user_relevant_crates.contains(&cnum) {
            ecx.machine.user_relevant_crates.push(cnum);
        }
    }
    let image = KmiriImageDescriptor {
        id: id.clone(),
        crates,
        start,
        entry: elf.entry(),
        segments,
        functions,
        statics,
        tls_offsets,
        exported_statics,
        exports,
    };
    ecx.machine.user_flows.images.descriptors.insert(id, Rc::new(image));
    interp_ok(())
}

pub(crate) fn bind<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    ctx: u64,
    bytes: Vec<u8>,
    bias: u64,
) -> InterpResult<'tcx> {
    if ecx.in_user_flow() {
        throw_machine_stop!(TerminationInfo::UserProgram(
            "exec binding requires kernel mode".into()
        ));
    }
    let id = ImageId(bytes);
    let images = &mut ecx.machine.user_flows.images;
    if !images.descriptors.contains_key(&id) || images.pending.contains_key(&ctx) {
        throw_unsup_format!("unknown or already pending user image binding");
    }
    images.pending.insert(ctx, (id, bias));
    interp_ok(())
}

pub(super) fn start<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    ctx: u64,
    pc: u64,
    pos: Pointer,
    why: Pointer,
) -> InterpResult<'tcx, bool> {
    let images = &mut ecx.machine.user_flows.images;
    let Some((id, load_bias)) = images.pending.remove(&ctx) else {
        return interp_ok(false);
    };
    let image = images.descriptors[&id].clone();
    if image.entry.checked_add(load_bias) != Some(pc) || (LABEL_BASE..LABEL_END).contains(&pc) {
        throw_unsup_format!("wrong user entry PC {pc:#x} for image {:?}", id);
    }
    let space = address_space()?;
    if let Some(over) = ecx.machine.user_flows.contexts.get(&ctx) {
        let old_owners: FxHashSet<usize> =
            over.iter().map(|&k| ecx.machine.user_flows.flows[k].process).collect();
        let sibling_ctxs: Vec<u64> = ecx
            .machine
            .user_flows
            .contexts
            .iter()
            .filter_map(|(&sctx, flows)| {
                flows
                    .iter()
                    .any(|&k| old_owners.contains(&ecx.machine.user_flows.flows[k].process))
                    .then_some(sctx)
            })
            .collect();
        ecx.machine.user_flows.threads.retain(|&(child, _), owner| {
            !old_owners.contains(owner) && !sibling_ctxs.contains(&child)
        });
        for sctx in sibling_ctxs {
            ecx.user_context_end(sctx)?;
        }
    }
    if ecx.machine.user_flows.images.live.values().any(|inst| inst.space == space) {
        throw_unsup_format!("user address space already has a loaded image");
    }
    let page = mirch::page_size();
    let mut buf = vec![0; page];
    for segment in &image.segments {
        let Some(base) = segment
            .start
            .checked_add(load_bias)
            .filter(|b| b.checked_add(segment.size).is_some_and(|end| end <= 1 << 47))
        else {
            throw_unsup_format!("invalid user load bias")
        };
        let mut offset = 0;
        while offset < segment.size as usize {
            let addr = base as usize + offset;
            let len = (page - addr % page).min(segment.size as usize - offset);
            let Ok(pa) =
                mirch::physical_mem().page_table().unwrap().user_walk(addr, segment.writable)
            else {
                throw_unsup_format!("missing user mapping for PT_LOAD at {addr:#x}")
            };
            if mirch::untyped_paddr(ecx, addr, len, true)? != pa {
                throw_unsup_format!("inconsistent user mapping at {addr:#x}");
            }

            let file = segment.data.len().saturating_sub(offset).min(len);
            if file != 0 {
                buf[..file].copy_from_slice(&segment.data[offset..offset + file]);
            }
            buf[file..len].fill(0);
            mirch::physical_write_bytes(pa, &buf[..len], ecx)?;
            offset += len;
        }
    }
    let func = image.start;
    let exported_statics = image.exported_statics.clone();
    let owner = ecx.machine.user_flows.flows.len();
    ecx.machine.user_flows.images.live.insert(
        owner,
        LoadedInstance {
            image,
            space,
            load_bias,
            owner,
            owned: Default::default(),
            functions: Default::default(),
            promoted: Default::default(),
            globals: Default::default(),
        },
    );
    ecx.machine.user_flows.images.initializing = Some(owner);
    let init_res = (|| -> InterpResult<'tcx> {
        for def in exported_statics {
            static_ptr(ecx, def)?;
        }
        interp_ok(())
    })();
    ecx.machine.user_flows.images.initializing = None;
    init_res?;
    ecx.user_flow_start(ctx, UserStart::Image(func), None, pos, why)?;
    interp_ok(true)
}

/// Relocations in anonymous promoted constants must not cache the first
/// process's pointers. Plain literals can keep their shared rustc allocation.
pub(crate) fn relocate<'tcx>(
    ecx: &MiriInterpCx<'tcx>,
    original: AllocId,
) -> InterpResult<'tcx, Option<StrictPointer>> {
    let Some(instance) = active(&ecx.machine) else { return interp_ok(None) };
    match ecx.tcx.try_get_global_alloc(original) {
        Some(GlobalAlloc::Static(def)) => static_ptr(ecx, def),
        Some(GlobalAlloc::Memory(mem))
            if mem.inner().provenance().provenances().next().is_some() =>
        {
            let id = *instance
                .promoted
                .borrow_mut()
                .entry(original)
                .or_insert_with(|| ecx.tcx.reserve_and_set_memory_alloc(mem));
            let ptr = ecx.adjust_alloc_root_pointer(
                interpret::Pointer::from(id),
                ecx.object_root_tag(id),
                MiriMemoryKind::Global.into(),
            )?;
            interp_ok(Some(ptr))
        }
        Some(GlobalAlloc::Function { instance: function })
            if instance.image.crates.contains(&function.def_id().krate) =>
        {
            let symbol = ecx.tcx.symbol_name(function).name;
            let Some(&offset) = instance.image.functions.get(symbol) else {
                return interp_ok(None);
            };
            let Some(addr) = instance.load_bias.checked_add(offset) else { return interp_ok(None) };
            // Keep the MIR instance, but give this load its own address even
            // if another process has the same function at a different bias.
            let id = ecx.tcx.reserve_and_set_fn_alloc(function, usize::MAX - instance.owner);
            ecx.machine.alloc_addresses.borrow_mut().layout_fn_vaddr.insert(id, addr);
            instance.functions.borrow_mut().insert(id);
            let prov = Provenance::Concrete { alloc_id: id, tag: ecx.object_root_tag(id) };
            interp_ok(Some(StrictPointer::new(prov, Size::from_bytes(addr))))
        }
        _ => interp_ok(None),
    }
}

/// rustc passes the same DefId to the machine for every process. Never put
/// the relocated initializer in the machine-wide global allocation cache.
pub(crate) fn static_ptr<'tcx>(
    ecx: &MiriInterpCx<'tcx>,
    def: DefId,
) -> InterpResult<'tcx, Option<StrictPointer>> {
    let Some(instance) = active(&ecx.machine) else { return interp_ok(None) };
    if !instance.image.crates.contains(&def.krate) {
        if ecx.machine.user_flows.images.descriptors.values().any(|d| d.crates.contains(&def.krate))
        {
            throw_unsup_format!("static from a different user image");
        }
        return interp_ok(None);
    }
    let tls = ecx.tcx.is_thread_local_static(def);
    if !tls && let Some(&ptr) = instance.globals.borrow().get(&def) {
        return interp_ok(Some(ptr));
    }
    let symbol = ecx.tcx.symbol_name(ty::Instance::mono(*ecx.tcx, def)).name;
    let image = &instance.image;
    let (table, base) = if tls {
        let e = &ecx.machine.user_flows.entered[&ecx.machine.threads.active_cpu];
        (&image.tls_offsets, e.tls)
    } else {
        (&image.statics, instance.load_bias)
    };
    let Some(&(offset, len)) = table.get(symbol) else {
        throw_unsup_format!("missing ELF static {symbol}");
    };
    let template = ecx.ctfe_query(|tcx| tcx.eval_static_initializer(def))?;
    let alloc = template.inner();
    let Some(addr) =
        base.checked_add(offset).filter(|a| a.checked_add(len).is_some_and(|end| end <= 1 << 47))
    else {
        throw_unsup_format!("invalid address for {symbol}")
    };
    let containing_seg = if !tls {
        let Some(seg) = image.segments.iter().find(|seg| {
            offset >= seg.start
                && offset + len <= seg.start + seg.size
                && (alloc.mutability.is_not() || seg.writable)
        }) else {
            throw_unsup_format!("static {symbol} outside its PT_LOAD");
        };
        Some(seg)
    } else {
        None
    };
    if alloc.size().bytes() != len || !addr.is_multiple_of(alloc.align.bytes()) {
        throw_unsup_format!("ELF layout mismatch for {symbol}");
    }
    let page = mirch::page_size();
    let writable = tls || alloc.mutability == rustc_ast::Mutability::Mut;
    let pa = if len == 0 {
        mirch::physical_mem()
            .page_table()
            .unwrap()
            .user_walk(addr as usize, false)
            .unwrap_or(addr as usize)
    } else {
        let mut pa = 0;
        let mut done = 0;
        while done < len as usize {
            let va = addr as usize + done;
            let Ok(p) = mirch::physical_mem().page_table().unwrap().user_walk(va, writable) else {
                throw_unsup_format!("missing user page for {symbol} at {va:#x}")
            };
            if done == 0 {
                pa = p;
            }
            if p != pa + done
                || mirch::physical_mem().page_states.get(p / page)
                    != Some(&mirch::PageState::Untyped)
            {
                throw_unsup_format!("user static {symbol} needs contiguous allocated frames");
            }
            done += page - va % page;
        }
        pa
    };
    let id = ecx.tcx.reserve_alloc_id();
    let tag = ecx.object_root_tag(id);
    let ptr =
        StrictPointer::new(Provenance::Concrete { alloc_id: id, tag }, Size::from_bytes(addr));
    if !tls {
        // Publish the address before adjusting the initializer (cyclic statics).
        instance.globals.borrow_mut().insert(def, ptr);
        instance.owned.borrow_mut().insert(id);
    }
    let params = ecx.machine.get_default_alloc_params();
    let adjusted = alloc.adjust_from_tcx(
        &ecx.tcx,
        |bytes, align| {
            interp_ok(MiriAllocBytes::from_bytes(std::borrow::Cow::Borrowed(bytes), align, params))
        },
        |ptr| ecx.global_root_pointer(ptr),
    )?;
    if (len > 0 && mirch::overlapping_allocation(ecx, pa, len as usize).is_some())
        || !pa.is_multiple_of(alloc.align.bytes_usize())
    {
        throw_unsup_format!("overlapping or misaligned image static {symbol}");
    }
    let mut modified = Vec::new();
    if let Some(seg) = containing_seg
        && len > 0
    {
        let seg_off = (offset - seg.start) as usize;
        let live = unsafe { std::slice::from_raw_parts(mirch::paddr_to_mem(pa), len as usize) };
        for i in 0..len as usize {
            let expected = seg.data.get(seg_off + i).copied().unwrap_or(0);
            if live[i] != expected {
                modified.push((i, live[i]));
            }
        }
    }
    let mut placed = crate::machine::place_allocation_at(ecx, pa, &adjusted);
    for (i, byte) in modified {
        placed
            .write_scalar(
                &ecx.tcx,
                rustc_middle::mir::interpret::alloc_range(
                    Size::from_bytes(i as u64),
                    Size::from_bytes(1),
                ),
                Scalar::from_u8(byte),
            )
            .unwrap();
    }
    let kind = if tls {
        // TLS allocations are deallocated via `deallocate_ptr` when the thread exits,
        // matching `concurrency/thread.rs`.
        placed.mutability = rustc_ast::Mutability::Mut;
        MiriMemoryKind::Tls.into()
    } else {
        placed.mutability = alloc.mutability;
        MiriMemoryKind::Kernel.into()
    };
    let extra = MiriMachine::init_allocation(ecx, id, kind, alloc.size(), alloc.align)?;
    ecx.memory.alloc_map().insert(id, (kind, placed.with_extra(extra)));
    ecx.machine.alloc_addresses.borrow_mut().set_exposed_kernel_padd(id, pa);
    crate::alloc_addresses::expose_tag(pa, id, ecx);
    interp_ok(Some(ptr))
}

pub(super) fn free_placed_alloc<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    ptr: StrictPointer,
    kind: MemoryKind,
) -> InterpResult<'tcx> {
    let id = ptr.provenance.get_alloc_id().unwrap();
    if !ecx.is_alloc_live(id) {
        return interp_ok(());
    }
    if ecx.memory.alloc_map().get(id).is_some_and(|(_, a)| a.mutability.is_not()) {
        let info = ecx.get_alloc_info(id);
        ecx.machine.free_alloc_id(id, info.size, info.align, kind);
        ecx.memory.alloc_map().remove(&id);
        return interp_ok(());
    }
    ecx.machine.ended_thread_local.set(Some(id));
    let freed = ecx.deallocate_ptr(ptr.into(), None, kind);
    ecx.machine.ended_thread_local.set(None);
    freed
}

pub(super) fn unload<'tcx>(ecx: &mut MiriInterpCx<'tcx>, owner: usize) -> InterpResult<'tcx> {
    let Some(instance) = ecx.machine.user_flows.images.live.remove(&owner) else {
        return interp_ok(());
    };
    for id in instance.functions.into_inner() {
        ecx.machine.alloc_addresses.borrow_mut().layout_fn_vaddr.remove(&id);
    }
    // Discard even immutable backing without deallocating kernel-owned frames
    // or requiring the old address space to still be active.
    for ptr in instance.globals.into_inner().into_values() {
        free_placed_alloc(ecx, ptr, MiriMemoryKind::Kernel.into())?;
    }
    interp_ok(())
}
