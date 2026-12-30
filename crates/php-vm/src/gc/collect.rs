// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A collection run (`zend_gc_collect_cycles`): analysis, the destructor
//! protocol, freeing, and the single re-run after destructors.

use super::graph::{Graph, Handle, Owned, NONE};
use super::traverse::is_traversed;
use super::{take_self_arrays, with_state, RootProvider};
use crate::object::{self, oflags, ObjectData};
use crate::vm::{Throw, Vm, VmResult};
use php_runtime::{Obj, Value, ZArray};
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
fn dtor_first(g: &Graph, i: usize) -> bool {
    !g.live(i) && g.obj(i).is_some_and(|o| has_pending_dtor(object::data(&o)))
}

/// What a running frame holds ([`Vm::live_temporaries`]).
enum LiveTemp<'a> {
    Value(&'a Value),
    Object(&'a Obj),
    Array(&'a ZArray),
    Reference(&'a php_runtime::PhpRef),
}

/// The handles a pass takes itself (see `graph::Node`): they are counted in
/// the graph as the pass's own. The object roots stay in their buffer,
/// which holds them weakly: nothing is released while the graph is used.
struct Held {
    /// The roots of the providers (arrays).
    refs: Vec<Value>,
    /// The positions of `refs` in the single buffer, if known.
    ref_pos: Vec<u32>,
    /// The zombies of the previous pass.
    extra: Vec<Value>,
    /// The registered self-containing arrays.
    self_arrays: Vec<ZArray>,
}

impl Held {
    /// Builds the graph from the buffered objects (the one in slot `i` is
    /// node `i`) and these roots; returns it with the nodes of the arrays
    /// and of the self-containing arrays.
    /// (`NONE`: one without a node).
    fn graph(&self) -> (Graph, Vec<u32>, Vec<u32>) {
        let mut g = Graph::new(object::store_len(), self.refs.len());
        with_state(|s| {
            // SAFETY: the pass dropped the dead roots from the buffer when
            // it compacted it, and has released nothing since; an object
            // is buffered once, and only the VM's own are.
            unsafe { g.add_root_objs(s.roots.blocks()) };
        });
        let node = |r| g.add_root(r).unwrap_or(NONE);
        let ref_nodes: Vec<u32> = self.refs.iter().map(node).collect();
        for r in &self.extra {
            let _ = g.add_root(r);
        }
        let self_nodes: Vec<u32> = self.self_arrays.iter().map(|a| g.add_root_arr(a)).collect();
        g.build();
        (g, ref_nodes, self_nodes)
    }
}

/// The nodes of the garbage roots by their slots in the compacted buffer.
#[derive(Default)]
struct White {
    /// How many they are.
    len: u32,
    /// The slots they had, which number their nodes; `None` while each is
    /// where it was, as those past the ones given are.
    from: Option<Vec<u32>>,
}

impl White {
    /// The nodes in slot order.
    fn nodes(&self) -> impl Iterator<Item = u32> + '_ {
        let from = self.from.as_deref().unwrap_or_default();
        let at = |slot| from.get(slot as usize).copied().unwrap_or(slot);
        (0..self.len).map(at)
    }

    /// The nodes of the garbage roots of all kinds in the buffer's order:
    /// with the arrays', whose positions in it and nodes are `arrays`, by
    /// position. (The objects have the other positions.)
    fn with_arrays<'a>(&'a self, arrays: &'a [(u32, u32)]) -> impl Iterator<Item = u32> + 'a {
        const NONE_LEFT: (u32, u32) = (u32::MAX, NONE);
        let mut objects = self.nodes();
        let mut arrays = arrays.iter().copied();
        let mut array = arrays.next().unwrap_or(NONE_LEFT);
        (0..).map_while(move |at| {
            if at < array.0 {
                if let Some(x) = objects.next() {
                    return Some(x);
                }
            }
            let next = arrays.next().unwrap_or(NONE_LEFT);
            let (_, x) = std::mem::replace(&mut array, next);
            (x != NONE).then_some(x)
        })
    }
}

/// What `gc_collect_white` learns of the garbage as it adds it to the
/// buffer.
#[derive(Default)]
struct Tally {
    /// Objects and arrays (leaf arrays without a node included): the
    /// result, before the destructors' data is left for the re-run.
    count: usize,
    /// The entries it takes in `GC_G(buf)`: every garbage object, array,
    /// and object's materialized or dynamic property table
    /// (`obj->properties`).
    slots: usize,
    /// Objects.
    objects: usize,
    /// References.
    refs: usize,
    /// Some destructor has to run first.
    dtors: bool,
}

impl Tally {
    /// Marks the garbage among the first `roots` nodes, the object roots
    /// ([`oflags::GC_GARBAGE`]), as it counts. (Other garbage may be buffered
    /// in the free phase, in the slot of a root already freed: its turn is
    /// after the roots.)
    fn of(g: &Graph, roots: usize) -> Tally {
        let mut t = Tally::default();
        for i in 0..g.len() {
            if g.live(i) {
                continue;
            }
            match g.handle(i) {
                Handle::Obj(o) => {
                    let d = object::data(&o);
                    if i < roots {
                        d.flags.set(d.flags.get() | oflags::GC_GARBAGE);
                    }
                    t.count += 1;
                    t.objects += 1;
                    if d.flags.get() & oflags::PROPS_TABLE != 0
                        || d.dynamic.try_borrow().is_ok_and(|t| t.is_some())
                    {
                        t.slots += 1;
                    }
                    t.dtors |= has_pending_dtor(d);
                }
                Handle::Arr(_) => t.count += 1,
                Handle::Ref(_) => t.refs += 1,
            }
            t.count += g.leaves_of(i);
        }
        t.slots += t.count;
        t
    }

    /// Takes the marks back: destructors run first.
    #[cold]
    fn unmark(g: &Graph) {
        for o in (0..g.len()).filter_map(|i| g.obj(i)) {
            let flags = &object::data(&o).flags;
            flags.set(flags.get() & !oflags::GC_GARBAGE);
        }
    }
}

/// What the destructor phase of a pass needs, and leaves to the re-run.
#[derive(Default)]
struct Destructors {
    /// By node: removed from this pass (empty without destructors).
    removed: Vec<bool>,
    /// How many of those are counted in the pass's result.
    count: i64,
    /// The objects to destruct, in buffer order.
    objects: Vec<php_runtime::ObjWeak>,
    /// Slots taken for garbage that is no root (`gc_add_garbage`).
    placeholders: Vec<usize>,
}

impl Destructors {
    /// `white` are the garbage roots by slot and `added` what
    /// `gc_collect_white` appends to them: objects with destructors stay
    /// buffered as roots of the re-run (`GC_DTOR_GARBAGE`), the rest only
    /// holds its slot.
    fn prepare(g: &Graph, white: &White, added: &[u32]) -> Destructors {
        // Nodes and leaf arrays.
        let n = g.ids();
        let mut in_d: Vec<bool> = (0..g.len()).map(|i| dtor_first(g, i)).collect();
        in_d.resize(n, false);
        let mut d = Destructors {
            removed: vec![false; n],
            ..Destructors::default()
        };
        let mut slot_of = vec![u32::MAX; n];
        for (slot, x) in (0..).zip(white.nodes()) {
            slot_of[x as usize] = slot;
        }
        with_state(|s| {
            for &x in added {
                let xi = x as usize;
                let slot = match g.obj(xi) {
                    Some(o) if in_d[xi] => super::buffer_obj(s, &o),
                    _ => {
                        let i = s.roots.push_garbage();
                        d.placeholders.push(i);
                        Some(i)
                    }
                };
                if let Some(i) = slot {
                    slot_of[xi] = u32::try_from(i).unwrap_or(u32::MAX);
                }
            }
        });
        // `gc_remove_nested_data_from_buffer`, for each destructor object
        // in buffer order: data reachable from it may be resurrected by it;
        // it is left for the re-run. The destructors are called in the same
        // (buffer) order.
        let mut nested: Vec<u32> = Vec::new();
        for x in white.nodes().chain(added.iter().copied()) {
            if !in_d[x as usize] {
                continue;
            }
            d.count += remove_nested(g, x, &in_d, &mut d.removed, &mut nested);
            if let Some(o) = g.obj(x as usize) {
                d.objects.push(o.downgrade());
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
        d
    }

    /// Whether node `i` is left for the re-run.
    #[inline]
    fn removed(&self, i: usize) -> bool {
        self.removed.get(i).copied().unwrap_or(false)
    }
}

/// A list of the free phase, which grows with the garbage: php-src has it in
/// the root buffer, allocated outside the Zend heap (`pemalloc`), so it does
/// not show in `memory_get_usage()`.
struct Uncounted<T>(Vec<T>);

impl<T> Uncounted<T> {
    /// An empty list with room for `n` entries, all it will get.
    fn with_capacity(n: usize) -> Self {
        Uncounted(php_memlimit::persistent(|| Vec::with_capacity(n)))
    }
}

impl<T> Drop for Uncounted<T> {
    fn drop(&mut self) {
        // The entries go first, as ordinary memory.
        self.0.clear();
        let list = std::mem::take(&mut self.0);
        php_memlimit::persistent(|| drop(list));
    }
}

/// What [`scan`] leaves to the later phases of a pass that found garbage.
struct Found {
    /// The zombies of the previous pass and the registered self-containing
    /// arrays: the pass may have their last handles.
    held: (Vec<Value>, Vec<ZArray>),
    /// Some destructor has to run first.
    dtors: bool,
    /// What the destructor phase needs.
    first: Destructors,
    /// The pass's result.
    count: i64,
    /// The garbage roots are in the first slots of the buffer, so many (0
    /// if destructors run first: `order` has them then).
    roots: usize,
    /// The garbage objects, in the buffer's order (the roots in slot order,
    /// then what `gc_collect_white` added), held weakly: the free phase
    /// destroys them in that order, and one whose last holder is destroyed
    /// before its turn is freed there and then (`zend_objects_store_del`
    /// inside the holder's `free_obj`).
    order: Uncounted<php_runtime::ObjWeak>,
    /// Handles of the garbage references, and of the garbage arrays that
    /// contain themselves, in node order.
    to_free: Uncounted<Owned>,
}

/// The mark, scan and collect phases of a pass, with the zombies `extra` of
/// the previous one: whether there was anything to look at, and what is to
/// be freed, if anything is. Nothing is released here.
#[allow(clippy::too_many_lines)] // the phases of zend_gc_collect_cycles
fn scan(providers: &[RootProvider], extra: Vec<Value>) -> (bool, Option<Found>) {
    // `gc_mark_roots`: the buffer is compacted, then walked in slot order.
    // The roots stay buffered during the pass.
    let mut refs: Vec<Value> = Vec::new();
    for p in providers {
        let mut taken = (p.take)();
        if refs.is_empty() {
            refs = taken;
        } else {
            refs.append(&mut taken);
        }
    }
    let mut ref_pos = php_runtime::ref_roots::taken_positions();
    if ref_pos.len() != refs.len() {
        ref_pos.clear();
    }
    let (roots, self_arrays) = with_state(|s| {
        s.roots.drop_dead();
        // `gc_compact` over the single buffer: the objects' order, and the
        // arrays' positions, follow.
        s.roots.compact_by_position(&mut ref_pos);
        s.ref_pending = 0;
        (s.roots.num_roots, take_self_arrays(s))
    })
    .unwrap_or_default();
    let had_roots = roots != 0 || !refs.is_empty() || !extra.is_empty();
    // `GC_G(gc_runs)++` as a pass with roots starts: a destructor it calls
    // sees the run counted in `gc_status()`.
    if had_roots {
        with_state(|s| s.runs += 1);
    }
    let held = Held {
        refs,
        ref_pos,
        extra,
        self_arrays,
    };
    let (mut g, ref_nodes, self_nodes) = held.graph();
    let garbage = g.analyze();
    // The arrays left are garbage too (one without a node holds nothing
    // collectable: never garbage).
    let (mut ref_left, white_refs): (Vec<u32>, Vec<u32>) = held
        .ref_pos
        .iter()
        .zip(&ref_nodes)
        .filter(|&(_, &n)| n != NONE && !g.live(n as usize))
        .unzip();
    // `gc_collect_roots`: the live (black) roots leave the buffer, which is
    // compacted (its last roots move into the holes); the garbage roots, in
    // their new slot order, come first in the buffer order.
    let white = with_state(|s| {
        // `GC_G(visited)`: the nodes `gc_mark_grey` reached in this pass.
        s.visited = g.visited();
        if garbage == 0 {
            s.roots.release_all();
            return White::default();
        }
        let from = if garbage == g.len() && ref_left.len() == held.ref_pos.len() {
            // Every root is garbage, and compacted already.
            None
        } else {
            s.roots.release_live(|i| g.live(i));
            s.roots.compact_by_position(&mut ref_left)
        };
        White {
            len: u32::try_from(s.roots.num_roots).unwrap_or(0),
            from,
        }
    })
    .unwrap_or_default();
    if garbage == 0 {
        drop(g);
        drop(held);
        return (had_roots, None);
    }
    let tally = Tally::of(&g, roots);
    with_state(|s| super::grow_buffer_to(s, super::FIRST_ROOT + tally.slots));
    // What the garbage roots reach, unless they are all there is.
    let added = if tally.dtors || tally.objects > white.len as usize {
        let mut arrays: Vec<(u32, u32)> = ref_left.into_iter().zip(white_refs).collect();
        arrays.sort_unstable();
        g.white_order(white.nodes(), white.with_arrays(&arrays), tally.dtors)
    } else {
        Vec::new()
    };
    let (first, roots) = if tally.dtors {
        Tally::unmark(&g);
        (Destructors::prepare(&g, &white, &added), 0)
    } else {
        (Destructors::default(), white.len as usize)
    };
    let alone = if tally.refs == 0 {
        Vec::new()
    } else {
        g.without_objects()
    };
    // What is left to do needs the nodes alone, and less room than this.
    g.drop_edges();
    let mut order = Uncounted::with_capacity(white.len as usize - roots + added.len());
    order.0.extend(
        white
            .nodes()
            .skip(roots)
            .chain(added.iter().copied())
            .filter(|&x| !first.removed(x as usize))
            .filter_map(|x| g.obj(x as usize).map(|o| o.downgrade())),
    );
    drop(added);
    drop(white);
    // Garbage arrays that contain themselves are emptied in the free phase
    // (nothing else breaks a cycle of arrays alone).
    let self_garbage: HashSet<usize> = self_nodes
        .iter()
        .map(|&x| x as usize)
        .filter(|&x| !g.live(x) && !first.removed(x))
        .collect();
    // Handles of the references and of those arrays, before the handles the
    // pass held are released and before a destructor runs (nothing here can
    // reach a zero count: every garbage node is still held by its cycle).
    let room = alone.iter().filter(|&&a| a).count() + self_garbage.len();
    let mut to_free = Uncounted::with_capacity(room);
    if room != 0 {
        let keep = |i, h: &Handle| match h {
            Handle::Ref(_) => alone[i] && !first.removed(i),
            // An array is freed by its last holder, as it is outside the
            // collector, and so is a reference; only what contains itself
            // without an object between needs the collector to empty it.
            Handle::Arr(_) => self_garbage.contains(&i),
            Handle::Obj(_) => false,
        };
        g.own(keep, &mut to_free.0);
    }
    drop(g);
    // (The buffered arrays are held by the program too.)
    drop(held.refs);
    let found = Found {
        held: (held.extra, held.self_arrays),
        dtors: tally.dtors,
        count: i64::try_from(tally.count).unwrap_or(0) - first.count,
        first,
        roots,
        order,
        to_free,
    };
    (had_roots, Some(found))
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
        self.live_temporaries(&mut |t| match t {
            LiveTemp::Value(v) => super::unroot_live_value(v),
            LiveTemp::Object(o) => super::unroot_live_obj(o),
            LiveTemp::Array(a) => php_runtime::ref_roots::unroot_array(a),
            LiveTemp::Reference(_) => {}
        });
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
        self.live_temporaries(&mut |t| match t {
            LiveTemp::Value(v) => super::root_live_value(v),
            LiveTemp::Object(o) => super::root_live_obj(o),
            LiveTemp::Array(a) => super::root_live_array(a),
            LiveTemp::Reference(r) => php_runtime::ref_roots::check_possible_root(r),
        });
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

    /// Calls `f` for what the running frames' temporaries and `foreach` loops
    /// hold: it leaves the root buffer before a run
    /// (`zend_gc_remove_root_tmpvars`) and is rooted again after it
    /// (`zend_gc_check_root_tmpvars`, see [`super::root_live_value`]).
    fn live_temporaries(&self, f: &mut dyn FnMut(LiveTemp)) {
        use crate::vm::ForeachIter;
        crate::zend_execute::zend_gc_root_tmpvars(self, &mut |v| f(LiveTemp::Value(v)));
        for frame in &self.frames {
            for v in frame.slots.tmps() {
                f(LiveTemp::Value(v));
            }
            for it in frame.iters().iter().flatten() {
                match it {
                    ForeachIter::ArrayRef { r, .. } => f(LiveTemp::Reference(r)),
                    ForeachIter::Props { subject, .. } => f(LiveTemp::Value(subject)),
                    ForeachIter::Iterator { obj, .. } | ForeachIter::Generator { obj, .. } => {
                        f(LiveTemp::Object(obj));
                    }
                    ForeachIter::PropsTable(walk) | ForeachIter::PropsSlots(walk) => {
                        f(LiveTemp::Object(&walk.obj));
                    }
                    ForeachIter::Array { arr, .. } => f(LiveTemp::Array(arr)),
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
        // The graph is the collector's own bookkeeping, which php-src keeps
        // in the nodes' headers: built and freed outside the memory limit
        // and the peak (`php_memlimit::scratch`).
        let (had_roots, found) = php_memlimit::scratch(|| scan(providers, extra));
        let mut res = PassResult {
            ran: had_roots || found.is_some(),
            counted: had_roots,
            ..PassResult::default()
        };
        let Some(Found {
            held,
            dtors,
            first,
            count,
            roots,
            mut order,
            to_free,
        }) = found
        else {
            return Ok(res);
        };
        res.had_dtors = dtors;
        drop(held);
        drop(quiet);

        // Destructor phase.
        if !first.objects.is_empty() {
            let t = Instant::now();
            let r = self.gc_call_destructors(&first.objects, err, &mut res.zombies);
            with_state(|s| s.dtor_time += t.elapsed());
            r?;
        }

        // Free phase: break the cycles, then let `Rc` free the nodes (a
        // freed root leaves the buffer through `forget_root`).
        let t = Instant::now();
        let quiet = Quiet::new(providers);
        let mut trash: Vec<Value> = Vec::new();
        // "Destroying zvals": each garbage object still there, in buffer
        // order, under a count of the collector's (`GC_ADDREF` around
        // `free_obj`): what it holds is released in `free_obj`'s order,
        // which frees every object that was its last holder's, then its
        // handle goes on the free list (`ZEND_OBJECTS_STORE_ADD_TO_FREE_LIST`),
        // whoever still points at the emptied object.
        for slot in 0..roots {
            // (A slot whose object was freed may have another root by now.)
            if let Some(o) = super::garbage_in_slot(slot) {
                clear_object(object::data(&o), &mut trash);
                object::gc_retire(&o);
            }
        }
        for w in order.0.drain(..) {
            if let Some(o) = w.upgrade() {
                // (The block goes with the object's last handle then.)
                drop(w);
                clear_object(object::data(&o), &mut trash);
                object::gc_retire(&o);
            }
        }
        drop(order);
        for v in &to_free.0 {
            match v.handle() {
                Handle::Ref(r) => {
                    if let Some(mut v) = r.try_borrow_mut() {
                        trash.push(std::mem::take(&mut *v));
                    }
                }
                Handle::Arr(a) => {
                    // SAFETY: the analysis found every handle of this table
                    // owned by garbage (nothing outside the collector can
                    // reach it), and no PHP code runs in this phase: the
                    // nodes, `trash` and `states` hold handles only, no
                    // borrow into the table.
                    let t = unsafe { a.gc_take_contents() };
                    trash.push(Value::Array(php_runtime::ZArray::from_table(t)));
                }
                Handle::Obj(_) => {}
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
        drop(trash);
        drop(quiet);
        // The garbage slots are released and the buffer compacted (the
        // destructor objects and the roots buffered meanwhile move into
        // the holes): the re-run's order.
        with_state(|s| {
            for &i in &first.placeholders {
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

/// `free_obj` for a garbage object: releases its properties and traversed
/// native state and drops the `WeakMap` entries keyed by it (which may hold
/// the object itself). All of it is taken out before any of it is released
/// (`trash`, empty before and after, is the room for the values).
fn clear_object(d: &ObjectData, trash: &mut Vec<Value>) {
    /// What needs more than the release of the declared slots.
    const MORE: u32 =
        oflags::INLINE_NATIVE | oflags::TAIL_STATE | oflags::EXTRA | oflags::WEAKLY_REF;
    if d.flags.get() & MORE == 0 && d.dynamic.try_borrow().is_ok_and(|t| t.is_none()) {
        // Mostly one slot holds something: only others need the room.
        let mut first = None;
        if let Ok(mut slots) = d.slots.try_borrow_mut() {
            for v in slots.iter_mut().filter(|v| v.is_refcounted()) {
                if first.is_none() {
                    first = v.take();
                } else {
                    trash.extend(v.take());
                }
            }
        }
        if let Some(v) = first {
            v.release();
        }
        for v in trash.drain(..) {
            v.release();
        }
        return;
    }
    // `zend_object_std_dtor`: the dynamic property table, then the
    // declared slots in order. What owns nothing can stay: nobody reads
    // the object any more.
    if let Ok(mut dynamic) = d.dynamic.try_borrow_mut() {
        if let Some(t) = dynamic.take() {
            trash.push(Value::Array(t));
        }
    }
    if let Ok(mut slots) = d.slots.try_borrow_mut() {
        for v in slots.iter_mut().filter(|v| v.is_refcounted()) {
            trash.extend(v.take());
        }
    }
    let mut state: Option<Box<dyn Any>> = d.state_cell().and_then(|cell| {
        let mut state = cell.try_borrow_mut().ok()?;
        state.take_if(|s| is_traversed(&**s))
    });
    object::clear_inline_native(d, &mut || {
        if d.flags.get() & oflags::WEAKLY_REF != 0 {
            crate::weakref::object_freed(d.handle.get());
        }
        for v in trash.drain(..) {
            v.release();
        }
        drop(state.take());
    });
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
