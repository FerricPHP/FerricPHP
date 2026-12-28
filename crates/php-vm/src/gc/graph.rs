// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The candidate subgraph and its analysis: php-src's `gc_mark_roots`
//! (trial deletion), `gc_scan_roots` (scan black/white) and
//! `gc_collect_roots` (collect white), restated over `Rc` counts.
//!
//! The graph owns no handle of its nodes (see [`Node`]): building and
//! analysing it changes no count, which php-src's in-place marking does
//! not either. The handles the pass itself holds while the graph is built
//! (the roots it took from the buffers) are counted with the edges
//! ([`Graph::held`]). Edges are recorded with multiplicity while each
//! node's contents are enumerated (each owned handle once), giving
//! `internal`: the references coming from candidate nodes and from the
//! pass. `external = strong - internal > 0` makes a node live; liveness
//! then propagates along edges.

use super::traverse::{traverse, GcVisitor};
use crate::object::{self, oflags, ObjectData};
use php_runtime::ref_roots::GC_NODE;
use php_runtime::Kind;
use php_runtime::{Obj, ObjWeak, PhpRef, Value, ZArray};
use rustc_hash::FxHashMap;
use std::mem::ManuallyDrop;
use std::ptr::NonNull;

/// No node.
pub(super) const NONE: u32 = u32::MAX;
/// Tags an edge to a leaf array that has no node (see [`Graph::leaves`]):
/// the edge holds `LEAF | k` for the `k`-th leaf array reached. No node
/// has an index this large (leaves are elided only while that holds).
const LEAF: u32 = 1 << 31;

/// A candidate node: the address of its block, the kind of the block in
/// the two low bits (blocks are aligned to four bytes at least).
///
/// It is a handle the graph does not own: it never changes the count (no
/// clone when a node is made, no release when the graph is dropped). A
/// graph of them is valid while nothing can release a value: a pass builds
/// and analyses it without running PHP code (traversals may not mutate,
/// see [`super::GcTraverse`]), so every node stays held by what held it
/// when it was found, and the pass takes handles of its own of the garbage
/// nodes before it drops the graph and runs a destructor.
#[derive(Clone, Copy)]
struct Node(NonNull<()>);

/// [`Node`]'s kinds.
const OBJ: usize = 0;
const ARR: usize = 1;
const REF: usize = 2;
const KIND: usize = 3;

/// A node's block, by its kind.
pub(super) enum Handle {
    /// An object.
    Obj(ManuallyDrop<Obj>),
    /// An array table.
    Arr(ManuallyDrop<ZArray>),
    /// A PHP reference.
    Ref(ManuallyDrop<PhpRef>),
}

impl Node {
    /// The node of the block `p` of the kind `kind`.
    #[inline]
    fn new(p: NonNull<()>, kind: usize) -> Node {
        Node(p.map_addr(|a| a | kind))
    }

    /// The node's block, to be read while the graph is valid.
    #[inline]
    fn handle(self) -> Handle {
        let kind = self.0.addr().get() & KIND;
        // SAFETY: the address without its kind is that of the block the
        // node was made of (`Obj::as_raw` and the like), so not null, and a
        // handle of that kind is this one pointer (`repr(transparent)`).
        // The copy is never dropped (`ManuallyDrop`), so the count it does
        // not hold is never released, and it is used only while the block
        // is alive (the type's contract).
        unsafe {
            let p = self.0.as_ptr().map_addr(|a| a & !KIND);
            let p = NonNull::new_unchecked(p);
            match kind {
                OBJ => Handle::Obj(std::mem::transmute::<NonNull<()>, ManuallyDrop<Obj>>(p)),
                ARR => Handle::Arr(std::mem::transmute::<NonNull<()>, ManuallyDrop<ZArray>>(p)),
                _ => Handle::Ref(std::mem::transmute::<NonNull<()>, ManuallyDrop<PhpRef>>(p)),
            }
        }
    }

    /// `GC_REFCOUNT`.
    #[inline]
    fn refcount(self) -> u32 {
        match self.handle() {
            Handle::Obj(o) => o.refcount(),
            Handle::Arr(a) => a.refcount(),
            Handle::Ref(r) => r.refcount(),
        }
    }

    /// Whether this is an object.
    #[inline]
    fn is_obj(self) -> bool {
        self.0.addr().get() & KIND == OBJ
    }

    /// Whether this is a reference.
    #[inline]
    fn is_ref(self) -> bool {
        self.0.addr().get() & KIND == REF
    }
}

/// [`Graph::marks`]: must be considered live whatever the counts say
/// (contents could not be enumerated).
const PINNED: u32 = 2;
/// [`Graph::marks`] of garbage, once the graph is analysed: visited by
/// [`Graph::white_order`].
const SEEN: u32 = 1;
/// [`Graph::marks`] of garbage, once the graph is analysed: a root in the
/// buffer (a pinned node is live).
const ROOT: u32 = PINNED;
/// [`Graph::marks`]: scanned black.
const LIVE: u32 = 4;
/// [`Graph::marks`]: one reference from a candidate node (or the pass);
/// the count of them is the mark word above the three flags.
const EDGE: u32 = 8;

/// A `WeakMap` entry: `value` is reachable only while both the map and
/// the key are (`GC_FROM_WEAKMAP` / `GC_FROM_WEAKMAP_KEY`).
struct CondEdge {
    map: u32,
    /// The key object's handle, if it is alive (resolved to a node by
    /// `analyze`).
    key_handle: Option<u32>,
    key: u32,
    value: u32,
}

/// The candidate subgraph: about 16 bytes a node, one word an edge.
///
/// What an edge into a node reads or writes (the count of such edges, the
/// marks) is kept beside the node list: four bytes a node, the random
/// accesses of a run (one per edge while the graph is built, one per edge
/// while liveness spreads).
#[derive(Default)]
pub(super) struct Graph {
    nodes: Vec<Node>,
    /// Per node: `PINNED`, `LIVE`, and above them (in units of `EDGE`) the
    /// references from candidate nodes (edges into it) and from the pass:
    /// one word, so making a node is one push and counting an edge one
    /// access.
    marks: Vec<u32>,
    /// Where each node's children begin in `edges`: they end where the
    /// next node's begin (nodes are expanded in order), so there is one
    /// entry more than nodes once the graph is built.
    starts: Vec<u32>,
    edges: Vec<u32>,
    /// The number + 1 of the object node with each handle (0: not in the
    /// graph). Handles are dense and cannot be reused while the graph is
    /// used; this costs 4 bytes a handle of the part of the store that the
    /// graph reaches (zeroed memory takes no page before it is written).
    obj_index: Vec<u32>,
    /// The array and reference nodes whose number is in their block's
    /// `GC_INFO` ([`GC_NODE`]), which is cleared with the graph: those with
    /// more than one handle, one load per edge to them.
    numbered: Vec<u32>,
    /// The other ones by address: arrays and references in a root buffer
    /// already (buffered after this run became due), whose `GC_INFO` says
    /// where.
    index: FxHashMap<usize, u32>,
    cond: Vec<CondEdge>,
    /// `(node, value)` of each [`CondEdge`], under its map and under its
    /// key, sorted by the node, once the graph is analysed.
    cond_values: Vec<(u32, u32)>,
    /// Leaf arrays reached: an array with one handle whose elements are
    /// all scalars and strings, found among a node's contents. It has no
    /// edge and that node is its only holder, so it is live exactly when
    /// the node is and garbage exactly when the node is: it gets no node,
    /// only an edge tagged [`LEAF`] in the holder's list. It is counted in
    /// [`Graph::visited`] and, when the holder is garbage, in
    /// [`Graph::leaves_of`]; the destructor phase sees it as the node
    /// `len() + k` ([`Graph::ids`], [`Graph::children`]), with no
    /// children, never live, counted, and no object.
    leaves: usize,
    /// The shared empty array (`zend_empty_array`, the only immutable one:
    /// [`ZArray::GC_IMMUTABLE`]) was reached. It is always live and
    /// holds nothing, so it gets no node and no edge, and is counted in
    /// [`Graph::visited`] once, as the one node it was: the default `[]` of
    /// every array property and parameter, so most of the shared arrays a
    /// pass meets.
    immutable_seen: bool,
}

/// A handle of a node's block of its own (one word, where a `Value` is
/// two).
pub(super) struct Owned(Node);

impl Owned {
    fn new(n: Node) -> Owned {
        match n.handle() {
            Handle::Obj(o) => std::mem::forget(Obj::clone(&o)),
            Handle::Arr(a) => std::mem::forget(ZArray::clone(&a)),
            Handle::Ref(r) => std::mem::forget(PhpRef::clone(&r)),
        }
        Owned(n)
    }

    /// The block, by its kind.
    #[inline]
    pub fn handle(&self) -> Handle {
        self.0.handle()
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // The count taken in `new`.
        match self.0.handle() {
            Handle::Obj(o) => drop(ManuallyDrop::into_inner(o)),
            Handle::Arr(a) => drop(ManuallyDrop::into_inner(a)),
            Handle::Ref(r) => drop(ManuallyDrop::into_inner(r)),
        }
    }
}

impl Drop for Graph {
    /// The graph goes before anything it is made of does.
    fn drop(&mut self) {
        self.clear_numbers();
    }
}

impl Graph {
    /// Gives the nodes' `GC_INFO` back.
    fn clear_numbers(&mut self) {
        for i in std::mem::take(&mut self.numbered) {
            match self.nodes[i as usize].handle() {
                Handle::Arr(a) => a.set_gc_info(0),
                Handle::Ref(r) => r.set_gc_info(0),
                Handle::Obj(_) => {}
            }
        }
    }
}

impl Graph {
    /// The empty graph of a pass over a store of `objects` handles. It has
    /// room for that many nodes and some more: a vector that grows is
    /// copied, pages that stay untouched cost nothing.
    pub fn new(objects: usize) -> Graph {
        let room = objects + objects / 8;
        let mut g = Graph::default();
        g.nodes.reserve_exact(room);
        g.marks.reserve_exact(room);
        g.starts.reserve_exact(room + 1);
        g.edges.reserve_exact(room);
        g.obj_index = vec![0; objects + 1];
        g
    }

    /// The number of nodes.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// `GC_G(visited)`: the nodes php-src reaches, leaf arrays included.
    pub fn visited(&self) -> usize {
        self.nodes.len() + self.leaves + usize::from(self.immutable_seen)
    }

    /// The number of node ids: the nodes, then the leaf arrays (see
    /// [`Graph::leaves`]).
    pub fn ids(&self) -> usize {
        self.nodes.len() + self.leaves
    }

    /// The block of node `i`.
    #[inline]
    pub fn handle(&self, i: usize) -> Handle {
        self.nodes[i].handle()
    }

    /// The object of node `i`, if it is one (a leaf array's id is none).
    #[inline]
    pub fn obj(&self, i: usize) -> Option<ManuallyDrop<Obj>> {
        match self.nodes.get(i)?.handle() {
            Handle::Obj(o) => Some(o),
            _ => None,
        }
    }

    /// Whether php-src counts node or leaf `i` in `gc_collect_cycles()`'s
    /// result (objects and arrays; "don't count references for
    /// compatibility"; a leaf array is counted).
    #[inline]
    pub fn counted(&self, i: usize) -> bool {
        self.nodes.get(i).is_none_or(|n| !n.is_ref())
    }

    /// The edges of node `i` (none once they are dropped).
    #[inline]
    fn edges_of(&self, i: usize) -> &[u32] {
        edges_in(&self.starts, &self.edges, i)
    }

    /// The leaf arrays node `i` holds (none once the edges are dropped).
    #[inline]
    pub fn leaves_of(&self, i: usize) -> usize {
        if self.leaves == 0 {
            return 0;
        }
        self.edges_of(i).iter().filter(|&&t| t & LEAF != 0).count()
    }

    /// Adds a candidate root, a handle the pass holds while the graph is
    /// used; its node (none for a value that holds nothing collectable).
    pub fn add_root(&mut self, v: &Value) -> Option<u32> {
        let i = self.intern(v)?;
        self.held(i);
        Some(i)
    }

    /// Adds the object roots, given by their blocks and handles in slot
    /// order, to the empty graph: the root in slot `i` is node `i`. The
    /// buffer holds them weakly and the pass takes no handle of them, so
    /// all their references are the program's.
    ///
    /// # Safety
    /// The blocks are those of live objects of the VM's, each given once.
    pub unsafe fn add_root_objs(&mut self, roots: impl Iterator<Item = (NonNull<()>, u32)>) {
        for (p, h) in roots {
            self.push_obj(p, h);
        }
    }

    /// [`Graph::add_root`] of an array handle the pass holds.
    pub fn add_root_arr(&mut self, a: &ZArray) -> u32 {
        // (A registered self-containing array is never the empty one.)
        let i = self.intern_arr_node(a);
        self.held(i);
        i
    }

    /// The pass holds one handle of node `i`: counted like an edge, so
    /// that only the program's other handles are external.
    fn held(&mut self, i: u32) {
        self.count_edge(i);
    }

    /// Adds the node of the object at `p`, whose handle is `h`, and indexes
    /// it.
    #[inline]
    fn push_obj(&mut self, p: NonNull<()>, h: u32) -> u32 {
        let i = self.push_node(Node::new(p, OBJ));
        let h = h as usize;
        if self.obj_index.len() <= h {
            self.grow_index(h);
        }
        self.obj_index[h] = i + 1;
        i
    }

    /// Makes room in the object index for handle `h` (past the end of the
    /// store: an object that an aborted shutdown left behind).
    #[cold]
    #[inline(never)]
    fn grow_index(&mut self, h: usize) {
        self.obj_index.resize(h + 1, 0);
    }

    #[inline]
    fn push_node(&mut self, n: Node) -> u32 {
        let i = u32::try_from(self.nodes.len()).unwrap_or(NONE - 1);
        self.nodes.push(n);
        self.marks.push(0);
        i
    }

    /// The node for a collectable value (creating it), or `None` for
    /// scalars, strings and resources.
    fn intern(&mut self, v: &Value) -> Option<u32> {
        match v.kind() {
            Kind::Object(o) => self.intern_obj(o),
            Kind::Array(a) => self.intern_arr(a),
            Kind::Reference(r) => Some(self.intern_ref(r)),
            _ => None,
        }
    }

    #[inline]
    pub(super) fn intern_obj(&mut self, o: &Obj) -> Option<u32> {
        // Objects of other `PhpObject` implementations hold nothing the
        // collector knows about: leaves.
        let h = o.downcast_ref::<ObjectData>()?.handle.get();
        match self.obj_index.get(h as usize) {
            Some(&i) if i != 0 => Some(i - 1),
            _ => Some(self.push_obj(o.as_raw(), h)),
        }
    }

    /// The node of an array table. A table with one handle (the array a
    /// property or an element holds for itself: most of a heap's arrays)
    /// is reached through that handle and no other, so it is neither
    /// looked up nor numbered: the node is made at once. (The graph holds
    /// no handle, and nothing makes one while it is built; a root the pass
    /// holds has a second.) `None` for the immutable empty array.
    pub(super) fn intern_arr(&mut self, a: &ZArray) -> Option<u32> {
        if a.gc_root_mark() == ZArray::GC_IMMUTABLE {
            // No node (see `immutable_seen`).
            self.immutable_seen = true;
            return None;
        }
        Some(self.intern_arr_node(a))
    }

    /// [`Graph::intern_arr`] of an array that is not the immutable one.
    fn intern_arr_node(&mut self, a: &ZArray) -> u32 {
        let n = Node::new(a.as_raw(), ARR);
        if a.refcount() == 1 {
            return self.push_node(n);
        }
        let info = a.gc_root_mark();
        self.numbered_node(info, a.addr())
            .unwrap_or_else(|| self.push_shared(n, info, a.addr()))
    }

    /// The node of a reference; one with a single handle is not numbered
    /// ([`Graph::intern_arr`]).
    pub(super) fn intern_ref(&mut self, r: &PhpRef) -> u32 {
        let n = Node::new(r.as_raw(), REF);
        if r.refcount() == 1 {
            return self.push_node(n);
        }
        let info = r.gc_mark();
        self.numbered_node(info, r.addr())
            .unwrap_or_else(|| self.push_shared(n, info, r.addr()))
    }

    /// The node of the array or reference at `addr` whose `GC_INFO` is
    /// `info`, if it has one.
    #[inline]
    fn numbered_node(&self, info: u32, addr: usize) -> Option<u32> {
        if info & GC_NODE != 0 {
            Some(info & !GC_NODE)
        } else if info == 0 {
            None
        } else {
            self.index.get(&addr).copied()
        }
    }

    /// Adds node `n`, an array or a reference at `addr` with several
    /// handles, whose `GC_INFO` is `info`: its number goes there.
    fn push_shared(&mut self, n: Node, info: u32, addr: usize) -> u32 {
        let i = self.push_node(n);
        if info != 0 || i >= GC_NODE {
            self.index.insert(addr, i);
            return i;
        }
        match n.handle() {
            Handle::Arr(a) => a.set_gc_info(GC_NODE | i),
            Handle::Ref(r) => r.set_gc_info(GC_NODE | i),
            Handle::Obj(_) => {}
        }
        self.numbered.push(i);
        i
    }

    /// Records an edge from the node being expanded to `v`. Inline: the
    /// tag test is all a scalar or a string costs.
    #[inline(always)]
    #[allow(clippy::inline_always)] // every value of every node expanded
    pub(super) fn edge(&mut self, v: &Value) {
        if v.ty_in(
            php_runtime::tymask::ARRAY
                | php_runtime::tymask::OBJECT
                | php_runtime::tymask::REFERENCE,
        ) {
            self.edge_to(v);
        }
    }

    /// [`Graph::edge`] of an array, an object or a reference.
    #[inline]
    fn edge_to(&mut self, v: &Value) {
        let t = match v.kind() {
            Kind::Object(o) => match self.intern_obj(o) {
                Some(t) => t,
                None => return,
            },
            Kind::Array(a) => {
                if a.refcount() == 1 && self.nodes.len() < LEAF as usize && is_leaf(a) {
                    if let Ok(k) = u32::try_from(self.leaves) {
                        if k < LEAF {
                            self.leaves += 1;
                            self.edges.push(LEAF | k);
                            return;
                        }
                    }
                }
                match self.intern_arr(a) {
                    Some(t) => t,
                    None => return,
                }
            }
            Kind::Reference(r) => self.intern_ref(r),
            _ => return,
        };
        self.link(t);
    }

    #[inline]
    pub(super) fn link(&mut self, t: u32) {
        self.edges.push(t);
        self.count_edge(t);
    }

    /// One more edge into node `t`.
    #[inline]
    fn count_edge(&mut self, t: u32) {
        if let Some(m) = self.marks.get_mut(t as usize) {
            // Saturating: a count that cannot grow keeps the node live.
            *m = m.saturating_add(EDGE);
        }
    }

    /// Whether node `i` was scanned black (after [`Graph::analyze`]). A
    /// leaf array's id reads as not live: it is only reached from its
    /// holder, in walks over garbage.
    #[inline]
    pub fn live(&self, i: usize) -> bool {
        self.marks.get(i).is_some_and(|m| m & LIVE != 0)
    }

    /// Records a `WeakMap` entry of the map being expanded.
    pub(super) fn cond_edge(&mut self, map: u32, key: &ObjWeak, v: &Value) {
        if let Some(t) = self.intern(v) {
            self.count_edge(t);
            self.cond.push(CondEdge {
                map,
                key_handle: key.upgrade().map(|o| object::data(&o).handle.get()),
                key: NONE,
                value: t,
            });
        }
    }

    /// Marks the node being expanded as live.
    pub(super) fn pin(&mut self, i: u32) {
        if let Some(m) = self.marks.get_mut(i as usize) {
            *m |= PINNED;
        }
    }

    /// Enumerates the contents of every node reachable from the roots.
    pub fn build(&mut self) {
        let mut i = 0;
        while i < self.nodes.len() {
            self.start_node();
            self.expand(i);
            i += 1;
        }
        self.start_node();
    }

    /// The next node's edges begin here.
    #[inline]
    fn start_node(&mut self) {
        // (That many edges are 64 GB of values.)
        self.starts
            .push(u32::try_from(self.edges.len()).unwrap_or(u32::MAX));
    }

    #[inline]
    fn expand(&mut self, i: usize) {
        let me = u32::try_from(i).unwrap_or(NONE - 1);
        match self.nodes[i].handle() {
            Handle::Obj(o) => self.expand_object(me, object::data(&o)),
            Handle::Arr(a) => {
                for v in a.values() {
                    self.edge(v);
                }
            }
            Handle::Ref(r) => match r.try_borrow() {
                Some(v) => self.edge(&v),
                None => self.pin(me),
            },
        }
    }

    #[inline]
    fn expand_object(&mut self, me: u32, d: &ObjectData) {
        /// What an object may hold beside its properties.
        const STATE: u32 =
            oflags::INLINE_NATIVE | oflags::TAIL_STATE | oflags::EXTRA | oflags::WEAKLY_REF;
        match d.slots.try_borrow() {
            Ok(slots) => {
                for v in slots.iter() {
                    self.edge(v);
                }
            }
            Err(_) => self.pin(me),
        }
        match d.dynamic.try_borrow() {
            Ok(dynamic) => {
                if let Some(t) = dynamic.as_ref() {
                    self.expand_dynamic(t);
                }
            }
            Err(_) => self.pin(me),
        }
        if d.flags.get() & STATE != 0 {
            self.expand_state(me, d);
        }
    }

    /// [`Graph::expand_object`]'s part of the dynamic property table.
    #[inline(never)]
    fn expand_dynamic(&mut self, t: &ZArray) {
        if t.refcount() == 1 {
            // The object's own table: its values are the object's edges.
            for v in t.values() {
                self.edge(v);
            }
        } else if let Some(n) = self.intern_arr(t) {
            // A table shared with arrays (`get_object_vars()`, `clone`,
            // `(object) $array`) is a node of its own, as C's `get_gc`
            // hands `zobj->properties` over: a holder outside the graph
            // keeps it, and what it holds, alive.
            self.link(n);
        }
    }

    /// [`Graph::expand_object`]'s part of what is not a property: native
    /// state, and the `WeakMap`s the object is a key of.
    #[inline(never)]
    fn expand_state(&mut self, me: u32, d: &ObjectData) {
        if !object::visit_inline_native(d, &mut |state| {
            traverse(state, &mut GcVisitor::new(self, me));
        }) {
            self.pin(me);
        }
        if let Some(cell) = d.state_cell() {
            match cell.try_borrow() {
                Ok(state) => {
                    if let Some(state) = state.as_ref() {
                        traverse(&**state, &mut GcVisitor::new(self, me));
                    }
                }
                // Native code is working on the state right now.
                Err(_) => self.pin(me),
            }
        }
        if d.flags.get() & oflags::WEAKLY_REF != 0 {
            // `zend_weakmap_get_object_key_entry_gc`: the maps holding an
            // entry keyed by this object join the graph (no edge: the key
            // holds no count of its map), and their expansion records the
            // entries, each value counted once.
            for m in crate::weakref::maps_keyed_by(d.handle.get()) {
                let _ = self.intern_obj(&m);
            }
        }
    }

    /// Scan: decides which nodes are live. Returns the number of garbage
    /// nodes.
    pub fn analyze(&mut self) -> usize {
        for c in &mut self.cond {
            let node = |h| self.obj_index.get(h as usize)?.checked_sub(1);
            c.key = c.key_handle.and_then(node).unwrap_or(NONE);
        }
        // Nodes behind the sweep found live: what they hold is still to be
        // marked. A node's first holder comes before it (nodes are expanded
        // in order), so most marks go ahead, where the sweep meets them.
        let mut work: Vec<u32> = Vec::new();
        let mut live_nodes = 0;
        for i in 0..self.nodes.len() {
            let mark = self.marks[i];
            if mark & LIVE == 0 {
                // All its references are edges, and nothing pins it (a flag
                // in the word). More edges than references would mean that
                // one was enumerated twice: live too.
                if u64::from(mark) == u64::from(self.nodes[i].refcount()) * u64::from(EDGE) {
                    continue;
                }
                self.marks[i] = mark | LIVE;
            }
            live_nodes += 1;
            self.spread(i, i, &mut work);
            live_nodes += self.spread_all(i, &mut work);
        }
        let end = self.nodes.len();
        // A `WeakMap` value is live when both its map and its key are.
        while !self.cond.is_empty() {
            for c in &self.cond {
                let key_live = c.key == NONE || self.live(c.key as usize);
                if key_live && self.live(c.map as usize) && !self.live(c.value as usize) {
                    if let Some(mark) = self.marks.get_mut(c.value as usize) {
                        *mark |= LIVE;
                    }
                    work.push(c.value);
                }
            }
            if work.is_empty() {
                break;
            }
            live_nodes += self.spread_all(end, &mut work);
        }
        for c in &self.cond {
            self.cond_values.push((c.map, c.value));
            if c.key != NONE && c.key != c.map {
                self.cond_values.push((c.key, c.value));
            }
        }
        // (Stable: a node's values stay in the entries' order.)
        self.cond_values.sort_by_key(|&(node, _)| node);
        self.nodes.len() - live_nodes
    }

    /// Scans black what the live node `i` holds: a node before `at` goes to
    /// `work`, the sweep comes to the others.
    #[inline]
    fn spread(&mut self, i: usize, at: usize, work: &mut Vec<u32>) {
        for &t in edges_in(&self.starts, &self.edges, i) {
            // (A leaf's number is past every node.)
            let Some(mark) = self.marks.get_mut(t as usize) else {
                continue;
            };
            if *mark & LIVE == 0 {
                *mark |= LIVE;
                if (t as usize) < at {
                    work.push(t);
                }
            }
        }
    }

    /// [`Graph::spread`] of the nodes of `work`, until it is empty; how many
    /// they were.
    #[inline]
    fn spread_all(&mut self, at: usize, work: &mut Vec<u32>) -> usize {
        let mut n = 0;
        while let Some(i) = work.pop() {
            n += 1;
            self.spread(i as usize, at, work);
        }
        n
    }

    /// Appends handles of the garbage nodes that `keep` names to `out`, in
    /// node order.
    pub fn own(&self, keep: impl Fn(usize, &Handle) -> bool, out: &mut Vec<Owned>) {
        for (i, &n) in self.nodes.iter().enumerate() {
            if !self.live(i) && keep(i, &n.handle()) {
                out.push(Owned::new(n));
            }
        }
    }

    /// Releases the edges and the object index once the analysis and the
    /// nested-data removal are done ([`Graph::children`] is empty
    /// afterwards), so that what the free phase needs takes no more than
    /// they did. The nodes and the marks stay.
    pub fn drop_edges(&mut self) {
        self.edges = Vec::new();
        self.starts = Vec::new();
        self.cond = Vec::new();
        self.cond_values = Vec::new();
        self.obj_index = Vec::new();
        self.index = FxHashMap::default();
    }

    /// Children of `i` (edges plus the `WeakMap` values it holds or keys);
    /// a leaf array (an id past the nodes) has none.
    pub fn children(&self, i: u32) -> impl Iterator<Item = u32> + '_ {
        let base = u32::try_from(self.nodes.len()).unwrap_or(LEAF);
        self.edges_of(i as usize)
            .iter()
            .map(move |&t| if t & LEAF != 0 { base + (t & !LEAF) } else { t })
            .chain(values_in(&self.cond_values, i).iter().map(|&(_, v)| v))
    }

    /// The order in which `gc_collect_white` adds garbage to the root
    /// buffer after the garbage roots (`roots`, in slot order): walking
    /// from each root in turn, a node is added when visited, its first
    /// unvisited garbage child is visited next and the others are stacked
    /// (popped last first); references take no slot. Garbage no object root
    /// reaches (held by a root array or reference) follows, walked the same
    /// way.
    ///
    /// Only the objects of it unless `all`: the arrays' places matter to
    /// the destructor phase alone.
    pub fn white_order<R>(&mut self, roots: impl Fn() -> R, all: bool) -> Vec<u32>
    where
        R: Iterator<Item = u32>,
    {
        let nodes = u32::try_from(self.nodes.len()).unwrap_or(LEAF);
        for r in roots() {
            self.marks[r as usize] |= ROOT;
        }
        let mut added = Vec::new();
        let mut stack: Vec<u32> = Vec::new();
        for start in roots().chain(0..nodes) {
            let mark = &mut self.marks[start as usize];
            if *mark & (LIVE | SEEN) != 0 {
                continue;
            }
            *mark |= SEEN;
            let mut x = start;
            loop {
                let i = x as usize;
                let adds = match self.nodes.get(i) {
                    Some(_) if self.marks[i] & ROOT != 0 => false,
                    Some(n) if all => !n.is_ref(),
                    Some(n) => n.is_obj(),
                    None => true,
                };
                if adds {
                    added.push(x);
                }
                let (mut next, mut first) = (None, true);
                let values = values_in(&self.cond_values, x).iter().map(|&(_, v)| v);
                let edges = edges_in(&self.starts, &self.edges, i).iter().copied();
                for t in edges.chain(values) {
                    let child = if t & LEAF == 0 {
                        let mark = &mut self.marks[t as usize];
                        if *mark & (LIVE | SEEN) != 0 {
                            continue;
                        }
                        *mark |= SEEN;
                        t
                    } else if all {
                        nodes + (t & !LEAF)
                    } else {
                        // Visited next if it is the first (the others are
                        // stacked then), it leads nowhere.
                        first = false;
                        continue;
                    };
                    if first {
                        next = Some(child);
                        first = false;
                    } else {
                        stack.push(child);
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
}

/// The edges of node `i` ([`Graph::starts`]): none for a leaf's id, or once
/// they are dropped.
#[inline]
fn edges_in<'a>(starts: &[u32], edges: &'a [u32], i: usize) -> &'a [u32] {
    let range = match (starts.get(i), starts.get(i + 1)) {
        (Some(&start), Some(&end)) => start as usize..end as usize,
        _ => 0..0,
    };
    edges.get(range).unwrap_or_default()
}

/// The entries of node `i` in [`Graph::cond_values`]: the `WeakMap` values
/// it holds or keys.
#[inline]
fn values_in(cond_values: &[(u32, u32)], i: u32) -> &[(u32, u32)] {
    if cond_values.is_empty() {
        return &[];
    }
    let from = cond_values.partition_point(|&(node, _)| node < i);
    let past = cond_values.partition_point(|&(node, _)| node <= i);
    &cond_values[from..past]
}

/// Whether `a`'s elements are all scalars and strings (see
/// [`Graph::leaves`]). Stops at the first that is not.
fn is_leaf(a: &ZArray) -> bool {
    a.values().all(|v| {
        !v.ty_in(
            php_runtime::tymask::ARRAY
                | php_runtime::tymask::OBJECT
                | php_runtime::tymask::REFERENCE,
        )
    })
}
