//! Copy one suspended syscall continuation. Only the kernel associates a new
//! context with it. The return registers still come from the kernel.
use rustc_data_structures::fx::FxHashMap;
use rustc_middle::mir::interpret::alloc_range;

use super::*;
use crate::borrow_tracker::AllocState;
use crate::concurrency::{AllocDataRaceHandler, GlobalDataRaceHandler};

pub(super) fn snapshot<'tcx>(
    ecx: &mut MiriInterpCx<'tcx>,
    parent: u64,
    child: u64,
) -> InterpResult<'tcx> {
    let flows = &ecx.machine.user_flows;
    let Some(&[k]) = flows.contexts.get(&parent).map(Vec::as_slice) else {
        throw_unsup_format!("fork requires one suspended user flow");
    };
    if flows.contexts.contains_key(&child) {
        throw_unsup_format!("fork destination already exists");
    }
    let source = &flows.flows[k];
    let Stop::Call { nr, args, ret, again: None } = source.stop else {
        throw_unsup_format!("fork outside a stopped syscall");
    };
    let label = source.label;
    let from = source.thread;
    let stack_size = source.stack.end - source.stack.start;
    let old_top = source.stack.end;
    let mut private: Vec<_> = ecx
        .machine
        .threads
        .thread_ref(from)
        .live_stack_allocs
        .borrow()
        .iter()
        .rev()
        .map(|(&addr, &id)| (id, MemoryKind::Stack, addr))
        .collect();
    let process = &flows.flows[source.process];
    let globals = process.process_globals.clone();
    let mut tls = ecx.machine.threads.fork_tls(from);
    if process.thread != from {
        tls.extend(ecx.machine.threads.fork_tls(process.thread).into_iter().filter(|(_, p)| {
            globals.contains(&p.provenance.get_alloc_id().unwrap())
        }));
    }
    for &id in &process.heap {
        private.push((id, MiriMemoryKind::Rust.into(), 0));
    }
    for (_, ptr) in &tls {
        private.push((ptr.provenance.get_alloc_id().unwrap(), MiriMemoryKind::Tls.into(), 0));
    }
    for &(id, _, _) in &private {
        let a = ecx.get_alloc_raw(id)?;
        if !a.extra.meta_objs.is_empty() {
            throw_unsup_format!("cannot fork a private interpreter synchronization object");
        }
        if matches!(a.extra.borrow_tracker, Some(AllocState::StackedBorrows(_))) {
            throw_unsup_format!("fork snapshots currently require Tree Borrows");
        }
        if a.provenance()
            .get_range(alloc_range(Size::ZERO, a.size()), ecx)
            .any(|(r, _)| r.size != ecx.pointer_size())
        {
            throw_unsup_format!("fork of a fragmented pointer");
        }
    }
    let stack: Pointer = if let Some(stack) = ecx.machine.user_flows.free_stacks.pop() {
        stack
    } else {
        ecx.allocate_ptr(
            Size::from_bytes(stack_size),
            Align::from_bytes(4096).unwrap(),
            MiriMemoryKind::Machine.into(),
            AllocInit::Uninit,
        )?
        .into()
    };
    let start = stack.addr().bytes();
    let end = start + stack_size;
    let thread =
        ecx.machine.threads.fork_thread(Stack::Range { start: start as usize, end: end as usize });
    let span = ecx.machine.debugger_current_span();
    match &mut ecx.machine.data_race {
        GlobalDataRaceHandler::None => (),
        GlobalDataRaceHandler::Vclocks(race) =>
            race.thread_created(&ecx.machine.threads, thread, span),
        GlobalDataRaceHandler::Genmc(_) => throw_unsup_format!("fork with GenMC"),
    }
    let kernel = ecx.machine.threads.set_active_thread(thread);
    let mut ids = FxHashMap::default();
    let mut tags = FxHashMap::default();
    let mut heap = FxHashSet::default();
    // Reserve every identity before translating any edge (including cycles).
    for &(id, kind, addr) in &private {
        let base = ecx.addr_from_alloc_id(id, None)?;
        let info = ecx.get_alloc_info(id);
        if kind == MemoryKind::Stack {
            *ecx.machine.threads.active_thread_mut().next_stack_vaddr.get_mut() =
                end - (old_top - addr) + info.size.bytes().max(1);
        }
        let copy = ecx.allocate_ptr(info.size, info.align, kind, AllocInit::Uninit)?;
        let target = copy.provenance.get_alloc_id().unwrap();
        assert!(ids.insert(id, target).is_none());
        ecx.machine.user_flows.inherited.insert(target, base);
        if kind == MiriMemoryKind::Rust.into() {
            heap.insert(target);
        }
        if let Some(AllocState::TreeBorrows(tree)) = &ecx.get_alloc_raw(id)?.extra.borrow_tracker {
            let mut tree = tree.clone();
            ecx.machine.borrow_tracker.as_mut().unwrap().get_mut().fork_tree(
                tree.get_mut(),
                id,
                target,
                &mut tags,
            );
            ecx.get_alloc_raw_mut(target)?.0.extra.borrow_tracker =
                Some(AllocState::TreeBorrows(tree));
        }
        let mut addresses = ecx.machine.alloc_addresses.borrow_mut();
        if addresses.exposed.contains(&id) {
            addresses.exposed.insert(target);
        }
    }
    let map = |prov: Provenance| {
        match prov {
            Provenance::Concrete { alloc_id, tag } if ids.contains_key(&alloc_id) =>
                Provenance::Concrete {
                    alloc_id: ids[&alloc_id],
                    tag: tags.get(&tag).copied().unwrap_or(tag),
                },
            other => other,
        }
    };
    let tcx = ecx.tcx;
    for (&id, &target) in &ids {
        let old = ecx.get_alloc_raw(id)?;
        let range = alloc_range(Size::ZERO, old.size());
        let len = old.size().bytes_usize();
        if len == 0 {
            continue;
        }
        let init = old.init_mask().prepare_copy((0..len).into());
        let src = old.get_bytes_unchecked_raw();
        let mut clocks = old.extra.data_race.clone();
        if let AllocDataRaceHandler::Vclocks(_, Some(buf)) = &mut clocks {
            buf.fork_pointers(map);
        }
        let mut pointers = Vec::new();
        for (r, _) in old.provenance().get_range(range, ecx) {
            let mut value = old.read_scalar(ecx, r, true).unwrap();
            if let Scalar::Ptr(ptr, _) = &mut value {
                *ptr = ptr.map_provenance(map);
            }
            pointers.push((r, value));
        }
        let (dst, _) = ecx.get_alloc_raw_mut(target)?;
        dst.extra.data_race = clocks;
        // SAFETY: the source stays live. The newly allocated backing region
        // has the same layout and is disjoint, even at identical guest addresses.
        unsafe {
            std::ptr::copy_nonoverlapping(src, dst.get_bytes_unchecked_raw_mut(), len);
        }
        dst.init_mask_apply_copy(init, range, 1);
        for (r, value) in pointers {
            dst.write_scalar(&tcx, r, value).unwrap();
        }
    }
    if let Err(reason) = ecx.machine.threads.install_fork_stack(from, thread, tls, map) {
        throw_unsup_format!("{reason}");
    }
    if let Some(global) = &mut ecx.machine.borrow_tracker {
        for frame in ecx.machine.threads.active_thread_stack_mut() {
            if let Some(state) = &mut frame.extra.borrow_tracker {
                global.get_mut().fork_protectors(state, &ids, &tags);
            }
        }
    }
    let depth = ecx.machine.threads.active_thread_stack().len();
    let idx = ecx.machine.user_flows.flows.len();
    ecx.machine.threads.set_thread_name(thread, format!("user flow {idx}").into_bytes());
    ecx.block_thread(
        BlockReason::Pause,
        None,
        callback!(
            @capture<'tcx> {}
            |_this, _unblock: UnblockKind| interp_ok(())
        ),
    );
    ecx.machine.threads.set_active_thread(kernel);
    let ret = ret.map_provenance(|p| p.map(map));
    ecx.machine.user_flows.flows.push(Flow {
        thread,
        stack_ptr: stack,
        stack: start..end,
        heap,
        process: idx,
        process_globals: globals.iter().map(|id| ids[id]).collect(),
        label,
        stop: Stop::Call { nr, args, ret, again: None },
        arrives: true,
        child: None,
    });
    ecx.machine.user_flows.contexts.insert(child, vec![idx]);
    eprintln!(
        "[kmiri snapshot] fork {parent} -> {child}: {depth} frames, {} allocations",
        ids.len()
    );
    interp_ok(())
}

impl UserFlows {
    pub(crate) fn inherited_at(
        &self,
        ecx: &MiriInterpCx<'_>,
        addr: u64,
        size: i64,
    ) -> Option<(AllocId, u64)> {
        if self.inherited.is_empty() {
            return None;
        }
        let threads = &ecx.machine.threads;
        let tid = threads.active_thread();
        let flow = &self.flows[self.running(threads.active_cpu, tid)?];
        self.inherited.iter().find_map(|(&id, &base)| {
            if !(self.flows[flow.process].heap.contains(&id)
                || self.flows[flow.process].process_globals.contains(&id)
                || threads.active_thread_ref().live_stack_vaddrs.borrow().contains_key(&id)
                || threads.tls_owner(id) == Some(tid))
            {
                return None;
            }
            let offset = addr.checked_sub(base)?;
            let len = ecx.get_alloc_info(id).size.bytes();
            if offset > len || (size > 0 && offset == len) || (size < 0 && offset == 0) {
                return None;
            }
            let addresses = ecx.machine.alloc_addresses.borrow();
            (addresses.exposed.contains(&id)
                || addresses.provenance_mode == ProvenanceMode::Permissive)
                .then_some((id, offset))
        })
    }
}
