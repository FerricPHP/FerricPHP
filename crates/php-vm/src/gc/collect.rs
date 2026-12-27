// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A collection run (`zend_gc_collect_cycles`): analysis, the destructor
//! protocol, freeing, and the single re-run after destructors.

use super::graph::{Graph, Handle, Node, LIVE};
use super::traverse::is_traversed;
use super::{take_self_arrays, with_state, RootProvider};
use crate::object::{self, oflags, ObjectData};
use crate::vm::{Throw, Vm, VmResult};
use php_runtime::Kind;
use php_runtime::{Obj, Value};
use std::any::Any;
use std::collections::HashSet;
use std::time::Instant;

/// Values emptied out of garbage nodes are released this many at a time.
const TRASH_BATCH: usize = 4096;

/// Disables root recording in every provider while alive.
struct Quiet {
    providers: Vec<(RootProvider, bool)>,
}

impl Quiet {
    fn new(providers: &[RootProvider]) -> Self {
        Quiet {
            providers: providers
                .iter()
                .map(|p| (*p, (p.set_recording)(false)))
                .collect(),
        }
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        for (p, old) in self.providers.drain(..).rev() {
            (p.set_recording)(old);
        }
    }
}

/// Clears `active` even when a destructor bails out.
struct ActiveGuard;

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        with_state(|s| s.active = false);
    }
}

/// What a single pass leaves for the next one.
#[derive(Default)]
struct PassResult {
    /// Freed objects and arrays.
    count: i64,
    /// Destructors were called (a re-run is due).
    had_dtors: bool,
    /// Objects only the collector still holds after their destructor
    /// (`GC_DELREF` to zero without freeing): freed by the re-run.
    zombies: Vec<Obj>,
    /// Whether the pass had anything to look at (`num_roots != 0`).
    ran: bool,
    /// Whether the pass counted itself in `runs` as it started.
    counted: bool,
}

fn has_pending_dtor(d: &ObjectData) -> bool {
    d.flags.get() & oflags::DESTRUCTED == 0 && d.class.magic.destruct.is_some()
}

/// Whether node `i` is a garbage object whose destructor has to run first.
fn dtor_first(g: &Graph, i: usize, n: &Node) -> bool {
    !g.live(i) && n.data().is_some_and(has_pending_dtor) && g.obj(i).is_some()
}

/// The node of each object root (by slot), if it got one.
type RootNodes = Vec<(usize, Option<u32>)>;

/// The handles a pass takes itself (see `graph::Unowned`): they keep the
/// roots alive while the graph is used, and are counted in it as the
/// pass's own.
struct Held {
    /// The object roots in slot order, with their slots.
    roots: Vec<(usize, Obj)>,
    /// The roots of the providers (references and arrays).
    refs: Vec<Value>,
    /// The positions of `refs` in the single buffer, if known.
    ref_pos: Vec<u32>,
    /// The zombies of the previous pass.
    extra: Vec<Value>,
    /// The registered self-containing arrays.
    self_arrays: Vec<php_runtime::ZArray>,
}

impl Held {
    /// Builds the graph from the roots; returns it with the root objects'
    /// nodes (by slot) and the self-containing arrays' nodes.
    fn graph(&self) -> (Graph, RootNodes, Vec<u32>, Vec<Option<u32>>) {
        let mut g = Graph::default();
        let mut root_nodes: RootNodes = Vec::with_capacity(self.roots.len());
        for (slot, o) in &self.roots {
            root_nodes.push((*slot, g.add_root_obj(o)));
        }
        let ref_nodes: Vec<Option<u32>> = self.refs.iter().map(|r| g.add_root_node(r)).collect();
        for r in &self.extra {
            g.add_root(r);
        }
        let self_nodes: Vec<u32> = self.self_arrays.iter().map(|a| g.add_root_arr(a)).collect();
        g.build();
        (g, root_nodes, self_nodes, ref_nodes)
    }
}

impl Vm {
    /// Runs a collection; returns the number of freed objects and arrays.
    pub(super) fn gc_run(&mut self) -> VmResult<i64> {
        let start = Instant::now();
        let Some(providers) = with_state(|s| {
            if s.active || s.protected {
                return None;
            }
            s.active = true;
            Some(s.providers.clone())
        })
        .flatten() else {
            return Ok(0);
        };
        let guard = ActiveGuard;
        let mut extra: Vec<Value> = Vec::new();
        let mut total = 0;
        let mut err: Option<Throw> = None;
        let mut rerun = false;
        loop {
            let pass = self.gc_pass(&providers, std::mem::take(&mut extra), &mut err);
            let pass = match pass {
                Ok(p) => p,
                Err(e) => {
                    drop(guard);
                    with_state(|s| s.collector_time += start.elapsed());
                    return Err(e);
                }
            };
            total += pass.count;
            with_state(|s| {
                // The re-run after destructors always finds the destructor
                // objects buffered as roots in php-src.
                if (pass.ran || rerun) && !pass.counted {
                    s.runs += 1;
                }
                s.collected += u64::try_from(pass.count).unwrap_or(0);
            });
            if !pass.had_dtors || rerun {
                // No third pass: zombies are released (their destructor
                // has run, so this simply frees them).
                drop(pass.zombies);
                break;
            }
            // Objects with destructors were removed from this pass: run
            // again right away to free them (once). They stayed in the
            // root buffer (`GC_DTOR_GARBAGE` becomes a root again); the
            // zombies are handed over strongly.
            rerun = true;
            extra.extend(pass.zombies.into_iter().map(Value::Object));
        }
        php_memlimit::scratch(|| with_state(super::renumber_positions));
        // `zend_gc_check_root_tmpvars` with `gc_active` still set: the
        // live temporaries buffered again cannot make a run due before the
        // threshold is adjusted for this one.
        self.root_live_temporaries();
        drop(guard);
        with_state(|s| s.collector_time += start.elapsed());
        // Values released by freeing (e.g. `WeakMap` entries) may have
        // queued destructors of ordinary objects.
        let r = self.run_pending_destructors();
        match err {
            Some(e) => Err(e),
            None => r.map(|()| total),
        }
    }

    /// `zend_gc_check_root_tmpvars`: the values the running frames'
    /// temporaries and `foreach` loops hold are rooted again after a run
    /// (see [`super::root_live_value`]).
    fn root_live_temporaries(&self) {
        use crate::vm::ForeachIter;
        crate::zend_execute::zend_gc_check_root_tmpvars(self);
        for f in &self.frames {
            for v in f.slots.tmps() {
                super::root_live_value(v);
            }
            for it in f.iters().iter().flatten() {
                match it {
                    ForeachIter::ArrayRef { r, .. } => {
                        php_runtime::ref_roots::check_possible_root(r);
                    }
                    ForeachIter::Props { subject, .. } => super::root_live_value(subject),
                    ForeachIter::Iterator { obj, .. } | ForeachIter::Generator { obj, .. } => {
                        super::root_live_obj(obj);
                    }
                    ForeachIter::PropsTable(walk) | ForeachIter::PropsSlots(walk) => {
                        super::root_live_obj(&walk.obj);
                    }
                    ForeachIter::Array { arr, .. } => super::root_live_array(arr),
                    ForeachIter::Native(..) | ForeachIter::Empty => {}
                }
            }
        }
    }

    /// One mark/scan/collect pass (`rerun_gc:` of `zend_gc_collect_cycles`)
    /// over the root buffer in slot order. Destructor exceptions are
    /// accumulated in `err` (chained like `zend_objects_destroy_object`);
    /// other unwinds abort the pass.
    #[allow(clippy::too_many_lines)] // the phases of zend_gc_collect_cycles
    fn gc_pass(
        &mut self,
        providers: &[RootProvider],
        extra: Vec<Value>,
        err: &mut Option<Throw>,
    ) -> VmResult<PassResult> {
        let quiet = Quiet::new(providers);
        // `gc_mark_roots`: the buffer is compacted, then walked in slot
        // order. The roots stay buffered during the pass.
        let mut refs: Vec<Value> = Vec::new();
        for p in providers {
            refs.extend((p.take)());
        }
        let mut ref_pos = php_runtime::ref_roots::taken_positions();
        if ref_pos.len() != refs.len() {
            ref_pos.clear();
        }
        // The position tables are the collector's bookkeeping too (see
        // below): outside the memory limit and the peak.
        let (roots, self_arrays, ref_pos) = php_memlimit::scratch(|| {
            with_state(|s| {
                s.roots.drop_dead();
                // `gc_compact` over the single buffer: the objects' order,
                // and the references' and arrays' positions, follow.
                let mut used: Vec<u32> = s.roots.root_positions().iter().map(|&(_, p)| p).collect();
                used.extend(&ref_pos);
                let map = super::compact_positions(used);
                let at = |p: u32| map.get(&p).copied().unwrap_or(p);
                s.roots.reorder(&at);
                let ref_pos: Vec<u32> = ref_pos.iter().map(|&p| at(p)).collect();
                s.ref_pending = 0;
                (s.roots.roots(), take_self_arrays(s), ref_pos)
            })
        })
        .unwrap_or_default();
        let had_roots = !roots.is_empty() || !refs.is_empty() || !extra.is_empty();
        // `GC_G(gc_runs)++` as a pass with roots starts: a destructor it
        // calls sees the run counted in `gc_status()`.
        if had_roots {
            with_state(|s| s.runs += 1);
        }
        // The graph owns no handle: the handles taken here keep the roots
        // alive while it is used (see `graph::Unowned`), and are counted
        // in it as the pass's own.
        // The graph is the collector's own
        // bookkeeping, which php-src keeps in the nodes' headers: built and,
        // when nothing is garbage, freed outside the memory limit and the
        // peak (`php_memlimit::scratch`).
        let scanned = php_memlimit::scratch(|| {
            let held = Held {
                roots,
                refs,
                ref_pos,
                extra,
                self_arrays,
            };
            let (mut g, root_nodes, self_nodes, ref_nodes) = held.graph();
            let garbage = g.analyze();
            // `GC_G(visited)`: the nodes `gc_mark_grey` reached in this pass.
            let visited = g.visited();
            with_state(|s| s.visited = visited);
            // `gc_collect_roots`: the live (black) roots leave the buffer,
            // which is compacted (its last roots move into the holes); the
            // garbage roots, in their new slot order, come first in the
            // buffer order.
            // The references and arrays left are garbage too (one without
            // a node holds nothing collectable: never garbage).
            let ref_left: Vec<u32> = held
                .ref_pos
                .iter()
                .zip(&ref_nodes)
                .filter(|(_, n)| n.is_some_and(|n| !g.live(n as usize)))
                .map(|(&p, _)| p)
                .collect();
            let white_objs = with_state(|s| {
                for &(slot, node) in &root_nodes {
                    if node.is_none_or(|n| g.live(n as usize)) {
                        s.roots.release(slot);
                    }
                }
                let mut used: Vec<u32> = s.roots.root_positions().iter().map(|&(_, p)| p).collect();
                used.extend(&ref_left);
                let map = super::compact_positions(used);
                s.roots.reorder(&|p| map.get(&p).copied().unwrap_or(p));
                s.roots.roots()
            })
            .unwrap_or_default();
            drop(root_nodes);
            if garbage == 0 {
                drop(g);
                drop(held);
                return (None, garbage);
            }
            let white: Vec<(usize, u32)> = white_objs
                .iter()
                .filter_map(|(slot, o)| g.intern_obj(o).map(|x| (*slot, x)))
                .collect();
            (Some((held, g, self_nodes, white)), garbage)
        });
        let mut res = PassResult {
            ran: had_roots || scanned.1 > 0,
            counted: had_roots,
            ..PassResult::default()
        };
        let (Some((held, mut g, self_nodes, white)), _) = scanned else {
            return Ok(res);
        };
        // Nodes and leaf arrays: the ids of the destructor phase's tables.
        let n = g.ids();
        // One pass for the count (leaf arrays without a node included)
        // and for whether any destructor is due; the per-node tables of
        // the destructor phase are made only then (most runs free garbage
        // that has none).
        let mut count: i64 = 0;
        let mut any_dtor = false;
        // `gc_collect_roots` + `gc_collect_white` store every garbage object,
        // garbage array, and garbage object's materialized/dynamic property
        // table (`obj->properties`) in `GC_G(buf)`, growing `buf_size` when
        // `first_unused` reaches `buf_size`.
        let mut garbage_slots: usize = 0;
        for (i, node) in g.nodes.iter().enumerate() {
            if !g.live(i) {
                let counted = usize::from(node.counted());
                let leaves = g.leaves_of(i);
                count += i64::try_from(counted + leaves).unwrap_or(0);
                garbage_slots += counted + leaves;
                if let Some(d) = node.data() {
                    if d.flags.get() & oflags::PROPS_TABLE != 0
                        || d.dynamic.try_borrow().is_ok_and(|t| t.is_some())
                    {
                        garbage_slots += 1;
                    }
                }
                any_dtor = any_dtor || dtor_first(&g, i, node);
            }
        }
        with_state(|s| super::grow_buffer_to(s, super::FIRST_ROOT + garbage_slots));
        let in_d: Vec<bool> = if any_dtor {
            let mut v: Vec<bool> = g
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| dtor_first(&g, i, n))
                .collect();
            v.resize(n, false);
            v
        } else {
            Vec::new()
        };
        // Empty without destructors: nothing is removed from the pass.
        let mut removed = if any_dtor { vec![false; n] } else { Vec::new() };
        let mut dtors: Vec<php_runtime::ObjWeak> = Vec::new();
        // Slots taken for garbage that is no root (`gc_add_garbage`).
        let mut placeholders: Vec<usize> = Vec::new();
        // `gc_collect_white` appends the garbage it reaches from the
        // roots: objects with destructors stay buffered as roots of the
        // re-run (`GC_DTOR_GARBAGE`), the rest only holds its slot.
        let white_nodes: Vec<u32> = white.iter().map(|&(_, x)| x).collect();
        let added = white_order(&g, &white_nodes);
        if any_dtor {
            res.had_dtors = true;
            let mut slot_of = vec![u32::MAX; n];
            for &(slot, x) in &white {
                slot_of[x as usize] = u32::try_from(slot).unwrap_or(u32::MAX);
            }
            with_state(|s| {
                for &x in &added {
                    let xi = x as usize;
                    let slot = match g.obj(xi) {
                        Some(o) if in_d[xi] => super::buffer_obj(s, o),
                        _ => {
                            let i = s.roots.push_garbage();
                            placeholders.push(i);
                            Some(i)
                        }
                    };
                    if let Some(i) = slot {
                        slot_of[xi] = u32::try_from(i).unwrap_or(u32::MAX);
                    }
                }
            });
            // `gc_remove_nested_data_from_buffer`, for each destructor
            // object in buffer order: data reachable from it may be
            // resurrected by it; it is left for the re-run. The destructors
            // are called in the same (buffer) order.
            let mut nested: Vec<u32> = Vec::new();
            for &x in white_nodes.iter().chain(&added) {
                if !in_d[x as usize] {
                    continue;
                }
                count -= remove_nested(&g, x, &in_d, &mut removed, &mut nested);
                if let Some(o) = g.obj(x as usize) {
                    dtors.push(o.downgrade());
                }
            }
            // `GC_REMOVE_FROM_BUFFER` of the nested data, in removal order:
            // roots released by the destructors reuse these slots first.
            with_state(|s| {
                for &x in &nested {
                    let xi = x as usize;
                    if !in_d[xi] && slot_of[xi] != u32::MAX {
                        s.roots.release(slot_of[xi] as usize);
                        slot_of[xi] = u32::MAX;
                    }
                }
            });
        }
        // Garbage arrays that contain themselves are emptied in the free
        // phase (nothing else breaks a cycle of arrays alone).
        let self_garbage: HashSet<usize> = self_nodes
            .iter()
            .map(|&x| x as usize)
            .filter(|&x| !g.live(x) && !removed.get(x).copied().unwrap_or(false))
            .filter_map(|x| match &g.nodes[x].handle {
                Handle::Arr(a) => Some(a.addr()),
                _ => None,
            })
            .collect();
        // Own the handles of the nodes to free, in node order, before the
        // handles the pass held are released and before a destructor runs
        // (nothing here can reach a zero count: every garbage node is
        // still held by its cycle). The edges and indexes are done with;
        // the node list is released a chunk at a time as it is walked, so
        // the peak stays that of the graph on large heaps.
        // The garbage objects are held weakly, in the buffer's order (the
        // roots in slot order, then what `gc_collect_white` added): the
        // free phase destroys them in that order, and one whose last
        // holder is destroyed before its turn is freed there and then
        // (`zend_objects_store_del` inside the holder's `free_obj`).
        let obj_order: Vec<php_runtime::ObjWeak> = white_nodes
            .iter()
            .chain(&added)
            .filter(|&&x| !removed.get(x as usize).copied().unwrap_or(false))
            .filter_map(|&x| g.obj(x as usize).map(Obj::downgrade))
            .collect();
        drop(added);
        drop(white_nodes);
        g.drop_edges();
        let marks = g.take_marks();
        let mut to_free: Vec<Value> = Vec::new();
        let mut at = 0;
        for chunk in std::mem::take(&mut g.nodes).into_chunks() {
            for node in &chunk {
                if marks.get(at).is_some_and(|f| f & LIVE == 0)
                    && !removed.get(at).copied().unwrap_or(false)
                    && match &node.handle {
                        // Freed in the buffer's order (above).
                        Handle::Obj(_) => false,
                        // An array is freed by its last holder, as it is
                        // outside the collector; only one that contains
                        // itself needs the collector to empty it.
                        Handle::Arr(a) => self_garbage.contains(&a.addr()),
                        Handle::Ref(_) => true,
                    }
                {
                    to_free.push(node.handle.own());
                }
                at += 1;
            }
        }
        drop(marks);
        drop(held);
        drop(quiet);

        // Destructor phase.
        if !dtors.is_empty() {
            let t = Instant::now();
            let r = self.gc_call_destructors(&dtors, err, &mut res.zombies);
            with_state(|s| s.dtor_time += t.elapsed());
            r?;
        }

        // Free phase: break the cycles, then let `Rc` free the nodes (a
        // freed root leaves the buffer through `forget_root`).
        let t = Instant::now();
        let quiet = Quiet::new(providers);
        let mut trash: Vec<Value> = Vec::new();
        let mut states: Vec<Box<dyn Any>> = Vec::new();
        // "Destroying zvals": each garbage object still there, in buffer
        // order, under a count of the collector's (`GC_ADDREF` around
        // `free_obj`): what it holds is released in `free_obj`'s order,
        // which frees every object that was its last holder's, then its
        // handle goes on the free list (`ZEND_OBJECTS_STORE_ADD_TO_FREE_LIST`),
        // whoever still points at the emptied object.
        for w in &obj_order {
            let Some(o) = w.upgrade() else {
                continue;
            };
            clear_object(object::data(&o), &mut trash, &mut states);
            drop(std::mem::take(&mut trash));
            drop(std::mem::take(&mut states));
            object::gc_retire(&o);
        }
        drop(obj_order);
        for v in &to_free {
            match v.kind() {
                Kind::Reference(r) => {
                    if let Some(mut v) = r.try_borrow_mut() {
                        trash.push(std::mem::take(&mut *v));
                    }
                }
                Kind::Array(a) if self_garbage.contains(&a.addr()) => {
                    // SAFETY: the analysis found every handle of this table
                    // owned by garbage (nothing outside the collector can
                    // reach it), and no PHP code runs in this phase: the
                    // nodes, `trash` and `states` hold handles only, no
                    // borrow into the table.
                    let t = unsafe { a.gc_take_contents() };
                    trash.push(Value::Array(php_runtime::ZArray::from_table(t)));
                }
                _ => {}
            }
            // Released in batches (bounded memory on large heaps):
            // `to_free` still holds every node being freed, so this only
            // releases values outside it; graphs below the batch size keep
            // the single release after the loop (and its free order).
            if trash.len() >= TRASH_BATCH {
                drop(std::mem::take(&mut trash));
            }
        }
        drop(to_free);
        drop(states);
        drop(trash);
        drop(quiet);
        // The garbage slots are released and the buffer compacted (the
        // destructor objects and the roots buffered meanwhile move into
        // the holes): the re-run's order.
        with_state(|s| {
            for &i in &placeholders {
                s.roots.release_dead(i);
            }
            s.roots.compact();
        });
        with_state(|s| s.free_time += t.elapsed());
        res.count = count.max(0);
        Ok(res)
    }

    /// Calls the destructors of garbage objects in buffer order
    /// (`gc_call_destructors`), skipping objects freed or destructed in the
    /// meantime. Inside a fiber they run in a dedicated fiber
    /// (`gc_call_destructors_in_fiber`).
    fn gc_call_destructors(
        &mut self,
        dtors: &[php_runtime::ObjWeak],
        err: &mut Option<Throw>,
        zombies: &mut Vec<Obj>,
    ) -> VmResult<()> {
        if !self.fibers.is_empty() {
            return self.gc_call_destructors_in_fiber(dtors, err, zombies);
        }
        for w in dtors {
            if let Some(z) = self.gc_destruct_one(w, err)? {
                zombies.push(z);
            }
        }
        Ok(())
    }

    /// Runs one garbage object's destructor. Exceptions are chained into
    /// `err` (`zend_objects_destroy_object`); returns the object if only the
    /// collector holds it afterwards (`GC_DELREF` to zero without freeing:
    /// the re-run frees it).
    pub(super) fn gc_destruct_one(
        &mut self,
        w: &php_runtime::ObjWeak,
        err: &mut Option<Throw>,
    ) -> VmResult<Option<Obj>> {
        let Some(rc) = w.upgrade() else {
            return Ok(None);
        };
        let o = rc;
        let d = object::data(&o);
        if d.flags.get() & oflags::DESTRUCTED != 0 {
            return Ok(None);
        }
        d.flags.set(d.flags.get() | oflags::DESTRUCTED);
        let r = self
            .call_destructor(&o)
            .and_then(|()| self.run_pending_destructors());
        if let Err(e) = r {
            match e {
                Throw::Exception(new) => {
                    if let Some(Throw::Exception(old)) = err.take() {
                        crate::exceptions::chain_previous(&new, &old);
                    }
                    *err = Some(Throw::Exception(new));
                }
                other => return Err(other),
            }
        }
        Ok((o.refcount() == 1).then_some(o))
    }
}

/// `free_obj` for a garbage object: empties its properties and traversed
/// native state into `trash`, and drops the `WeakMap` entries keyed by it
/// (which may hold the object itself).
fn clear_object(d: &ObjectData, trash: &mut Vec<Value>, states: &mut Vec<Box<dyn Any>>) {
    // `zend_object_std_dtor`: the dynamic property table, then the
    // declared slots in order.
    if let Ok(mut dynamic) = d.dynamic.try_borrow_mut() {
        if let Some(t) = dynamic.take() {
            trash.push(Value::Array(t));
        }
    }
    if let Ok(mut slots) = d.slots.try_borrow_mut() {
        trash.extend(slots.iter_mut().filter_map(Value::take));
    }
    if let Some(cell) = d.state_cell() {
        if let Ok(mut state) = cell.try_borrow_mut() {
            if state.as_ref().is_some_and(|s| is_traversed(&**s)) {
                states.extend(state.take());
            }
        }
    }
    crate::object::clear_inline_native(d, states);
    crate::weakref::object_freed(d.handle.get());
}

/// `gc_remove_nested_data_from_buffer`: removes the garbage reachable from
/// destructor object `start` from this pass (stopping at other destructor
/// objects and at data already removed); returns how many counted nodes
/// were removed (`start` included). The removed nodes are appended to
/// `out` in php-src's visiting order (the first child is visited next,
/// the others are stacked).
fn remove_nested(
    g: &Graph,
    start: u32,
    in_d: &[bool],
    removed: &mut [bool],
    out: &mut Vec<u32>,
) -> i64 {
    let mut count = 0;
    let mut stack: Vec<u32> = Vec::new();
    let mut x = start;
    loop {
        let xi = x as usize;
        if !removed[xi] && !g.live(xi) && (x == start || !in_d[xi]) {
            removed[xi] = true;
            if g.counted(xi) {
                count += 1;
            }
            out.push(x);
            let mut children = g.children(x);
            if let Some(first) = children.next() {
                stack.extend(children);
                x = first;
                continue;
            }
        }
        match stack.pop() {
            Some(c) => x = c,
            None => break,
        }
    }
    count
}

/// The order in which `gc_collect_white` adds garbage to the root buffer
/// after the garbage roots (`roots`, in slot order): walking from each root
/// in turn, a node is added when visited, its first unvisited garbage child
/// is visited next and the others are stacked (popped last first);
/// references take no slot. Garbage no root reaches (found by the
/// object-store scan of `gc_collect_cycles()`) follows, walked the same way.
fn white_order(g: &Graph, roots: &[u32]) -> Vec<u32> {
    let n = g.ids();
    let mut seen = vec![false; n];
    let mut buffered = vec![false; n];
    for &r in roots {
        buffered[r as usize] = true;
    }
    let mut added = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    // Nodes only: a leaf array is reached from its holder (it reads as
    // not live whatever its holder is).
    let rest = (0..g.nodes.len())
        .filter(|&i| !g.live(i))
        .filter_map(|i| u32::try_from(i).ok());
    for start in roots.iter().copied().chain(rest) {
        if seen[start as usize] {
            continue;
        }
        seen[start as usize] = true;
        let mut x = start;
        loop {
            let xi = x as usize;
            if !buffered[xi] && g.counted(xi) {
                buffered[xi] = true;
                added.push(x);
            }
            let mut next = None;
            for c in g.children(x) {
                let ci = c as usize;
                if g.live(ci) || seen[ci] {
                    continue;
                }
                seen[ci] = true;
                if next.is_none() {
                    next = Some(c);
                } else {
                    stack.push(c);
                }
            }
            match next.or_else(|| stack.pop()) {
                Some(c) => x = c,
                None => break,
            }
        }
    }
    added
}
