// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The candidate subgraph and its analysis: php-src's `gc_mark_roots`
//! (trial deletion), `gc_scan_roots` (scan black/white) and
//! `gc_collect_roots` (collect white), restated over `Rc` counts.
//!
//! The graph owns no handle of its nodes (see [`Unowned`]): building and
//! analysing it changes no count, which php-src's in-place marking does
//! not either. The handles the pass itself holds while the graph is built
//! (the roots it upgraded from the buffers, the live objects of a full
//! run) are counted with the edges ([`Graph::held`]). Edges are recorded
//! with multiplicity while each node's contents are enumerated (each owned
//! handle once), giving `internal`: the references coming from candidate
//! nodes and from the pass. `external = strong - internal > 0` makes a
//! node live; liveness then propagates along edges.

use super::traverse::{lookup, GcVisitor};
use crate::object::{self, ObjectData};
use php_runtime::Kind;
use php_runtime::{Obj, ObjWeak, PhpRef, Value, ZArray};
use rustc_hash::FxHashMap;
use std::mem::ManuallyDrop;

/// No node.
pub(super) const NONE: u32 = u32::MAX;
/// Tags an edge to a leaf array that has no node (see [`Graph::leaves`]):
/// the edge holds `LEAF | k` for the `k`-th leaf array reached. No node
/// has an index this large (leaves are elided only while that holds).
const LEAF: u32 = 1 << 31;

/// A handle the graph does not own: a bitwise copy of one the program
/// holds, which never changes the count (no clone when a node is made, no
/// release when the graph is dropped: about 50 instructions a node).
///
/// A graph of them is valid while nothing can release a value: a pass
/// builds and analyses it without running PHP code (traversals may not
/// mutate, see [`super::GcTraverse`]), so every node stays held by what
/// held it when it was found, and the pass takes owned handles of the
/// garbage nodes ([`Handle::own`]) before it runs a destructor.
pub(super) struct Unowned<T>(ManuallyDrop<T>);

impl<T> Unowned<T> {
    /// A copy of `h` that the graph may read while `h`'s target is alive.
    #[inline]
    fn of(h: &T) -> Self {
        // SAFETY: `T` is one of the handle types (`Obj`, `ZArray`,
        // `PhpRef`), each a single pointer to a counted allocation; the
        // copy is never dropped (`ManuallyDrop`), so the count it does
        // not hold is never released, and it is read only while the
        // target is alive (the type's contract above: no value is released
        // while the graph is used).
        Unowned(ManuallyDrop::new(unsafe { std::ptr::read(h) }))
    }
}

impl<T> std::ops::Deref for Unowned<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        &self.0
    }
}

/// The graph's handle on a node.
pub(super) enum Handle {
    /// An object.
    Obj(Unowned<Obj>),
    /// An array table.
    Arr(Unowned<ZArray>),
    /// A PHP reference.
    Ref(Unowned<PhpRef>),
}

impl Handle {
    /// An owned handle of the same node (a count taken), for the free
    /// phase.
    pub fn own(&self) -> Value {
        match self {
            Handle::Obj(o) => Value::Object(Obj::clone(o)),
            Handle::Arr(a) => Value::Array(ZArray::clone(a)),
            Handle::Ref(r) => Value::Reference(PhpRef::clone(r)),
        }
    }

    /// Another copy of this unowned handle (no count: nothing to drop),
    /// read while the node is expanded and the node list grows.
    #[inline]
    fn copy(&self) -> Handle {
        match self {
            Handle::Obj(o) => Handle::Obj(Unowned::of(&**o)),
            Handle::Arr(a) => Handle::Arr(Unowned::of(&**a)),
            Handle::Ref(r) => Handle::Ref(Unowned::of(&**r)),
        }
    }
}

/// A candidate node: its handle and its children. What every edge into
/// it reads or writes (the count of such edges, the marks) is kept beside
/// the node list, in [`Graph::marks`]: four bytes a node, in one block,
/// where the nodes are several times larger, in
/// chunks. Those are the random accesses of a run (one per edge while the
/// graph is built, one per edge while liveness spreads).
pub(super) struct Node {
    pub handle: Handle,
    /// Children: `edges[start..start + len]`.
    start: u32,
    len: u32,
}

/// [`Graph::marks`]: for objects, an edge to the object was seen (objects
/// found only through the object store were not; every reference to them
/// is external).
const REACHED: u32 = 1;
/// [`Graph::marks`]: must be considered live whatever the counts say
/// (contents could not be enumerated).
const PINNED: u32 = 2;
/// [`Graph::marks`]: scanned black.
pub(super) const LIVE: u32 = 4;
/// [`Graph::marks`]: one reference from a candidate node (or the pass);
/// the count of them is the mark word above the three flags.
const EDGE: u32 = 8;

impl Node {
    /// Whether php-src counts this node in `gc_collect_cycles()`'s result
    /// (objects and arrays; "don't count references for compatibility").
    pub fn counted(&self) -> bool {
        !matches!(self.handle, Handle::Ref(_))
    }

    /// The object data, if this is an object.
    pub fn data(&self) -> Option<&ObjectData> {
        match &self.handle {
            Handle::Obj(o) => Some(object::data(o)),
            _ => None,
        }
    }
}

/// A `WeakMap` entry: `value` is reachable only while both the map and
/// the key are (`GC_FROM_WEAKMAP` / `GC_FROM_WEAKMAP_KEY`).
pub(super) struct CondEdge {
    pub map: u32,
    /// The key object's handle, if it is alive (resolved to a node by
    /// `analyze`).
    key_handle: Option<u32>,
    pub key: u32,
    pub value: u32,
}

/// Nodes per [`Nodes`] chunk.
const CHUNK: usize = 4096;

/// The node list, in fixed-size chunks: a graph spanning a large heap
/// grows without the reallocation copies (and the doubled capacity) of a
/// single `Vec`, which would raise the collector's peak memory by up to
/// three times the graph's size (`bug77345_gc_2` under `memory_limit`).
#[derive(Default)]
pub(super) struct Nodes {
    chunks: Vec<Vec<Node>>,
    len: usize,
}

impl Nodes {
    pub fn len(&self) -> usize {
        self.len
    }

    fn push(&mut self, n: Node) {
        match self.chunks.last_mut() {
            Some(c) if c.len() < CHUNK => c.push(n),
            _ => {
                // The first chunk grows like a `Vec` (small graphs stay
                // small); later ones are allocated whole.
                let mut c = if self.chunks.is_empty() {
                    Vec::new()
                } else {
                    Vec::with_capacity(CHUNK)
                };
                c.push(n);
                self.chunks.push(c);
            }
        }
        self.len += 1;
    }

    pub fn iter(&self) -> impl Iterator<Item = &Node> {
        self.chunks.iter().flatten()
    }

    /// The chunks, in order (to release the list while walking it).
    pub fn into_chunks(self) -> Vec<Vec<Node>> {
        self.chunks
    }
}

impl std::ops::Index<usize> for Nodes {
    type Output = Node;

    fn index(&self, i: usize) -> &Node {
        &self.chunks[i / CHUNK][i % CHUNK]
    }
}

impl std::ops::IndexMut<usize> for Nodes {
    fn index_mut(&mut self, i: usize) -> &mut Node {
        &mut self.chunks[i / CHUNK][i % CHUNK]
    }
}

/// The candidate subgraph.
#[derive(Default)]
pub(super) struct Graph {
    pub nodes: Nodes,
    /// Per node: `REACHED`, `PINNED`, `LIVE`, and above them (in units of
    /// `EDGE`) the references from candidate nodes (edges into it) and
    /// from the pass: one word, so making a node is one push and counting
    /// an edge one access.
    marks: Vec<u32>,
    /// Object nodes by object handle (`NONE`: not in the graph). Handles
    /// are dense and cannot be reused while the graph holds the objects;
    /// this costs 4 bytes per handle instead of a hash entry per node.
    obj_index: Vec<u32>,
    /// Array and reference nodes by address (one lookup per edge to an
    /// array or a reference: under `SipHash` it was 4% of a run).
    index: FxHashMap<usize, u32>,
    edges: Vec<u32>,
    pub cond: Vec<CondEdge>,
    /// Nodes before this index have been expanded.
    expanded: usize,
    /// Leaf arrays reached: an array with one handle whose elements are
    /// all scalars and strings, found among a node's contents. It has no
    /// edge and that node is its only holder, so it is live exactly when
    /// the node is and garbage exactly when the node is: it gets no node,
    /// only an edge tagged [`LEAF`] in the holder's list. It is counted in
    /// [`Graph::visited`] and, when the holder is garbage, in
    /// [`Graph::leaves_of`]; the destructor phase sees it as the node
    /// `nodes.len() + k` ([`Graph::ids`], [`Graph::children`]), with no
    /// children, never live, counted, and no object.
    leaves: usize,
    /// The shared empty array (`zend_empty_array`, the only immutable one:
    /// [`ZArray::GC_IMMUTABLE`]) was reached. It is always live and
    /// holds nothing, so it gets no node and no edge, and is counted in
    /// [`Graph::visited`] once, as the one node it was: the default `[]` of
    /// every array property and parameter, so most of the shared arrays a
    /// pass meets, each a hash lookup before.
    immutable_seen: bool,
}

impl Graph {
    /// `GC_G(visited)`: the nodes php-src reaches, leaf arrays included.
    pub fn visited(&self) -> usize {
        self.nodes.len() + self.leaves + usize::from(self.immutable_seen)
    }

    /// The number of node ids: the nodes, then the leaf arrays (see
    /// [`Graph::leaves`]).
    pub fn ids(&self) -> usize {
        self.nodes.len() + self.leaves
    }

    /// Whether php-src counts node or leaf `i` in `gc_collect_cycles()`'s
    /// result ([`Node::counted`]; a leaf array is counted).
    pub fn counted(&self, i: usize) -> bool {
        i >= self.nodes.len() || self.nodes[i].counted()
    }

    /// The leaf arrays node `i` holds (none once the edges are dropped).
    pub fn leaves_of(&self, i: usize) -> usize {
        let n = &self.nodes[i];
        let (s, l) = (n.start as usize, n.len as usize);
        self.edges
            .get(s..s + l)
            .unwrap_or_default()
            .iter()
            .filter(|&&t| t & LEAF != 0)
            .count()
    }

    /// Adds a candidate root, a handle the pass holds while the graph is
    /// used.
    pub fn add_root(&mut self, v: &Value) {
        if let Some(i) = self.intern(v) {
            self.held(i);
        }
    }

    /// [`Graph::add_root`] of an object handle the pass holds.
    pub fn add_root_obj(&mut self, o: &Obj) -> Option<u32> {
        let i = self.intern_obj(o)?;
        self.held(i);
        Some(i)
    }

    /// [`Graph::add_root`] of an array handle the pass holds.
    pub fn add_root_arr(&mut self, a: &ZArray) -> u32 {
        // (A registered self-containing array is never the empty one.)
        let i = self.intern_arr_node(a);
        self.held(i);
        i
    }

    /// Adds a live object from the object store as a candidate root; the
    /// pass holds `o` while the graph is used.
    pub fn add_object(&mut self, o: &Obj) {
        if let Some(i) = self.obj_node(object::data(o).handle.get()) {
            self.held(i);
            return;
        }
        let i = self.push_obj(o, object::data(o).handle.get(), false);
        self.held(i);
    }

    /// The pass holds one handle of node `i`: counted like an edge, so
    /// that only the program's other handles are external.
    fn held(&mut self, i: u32) {
        self.count_edge(i);
    }

    /// The node of the object with handle `h` (unique among live objects).
    fn obj_node(&self, h: u32) -> Option<u32> {
        obj_node_in(&self.obj_index, h)
    }

    /// Adds the node of object `o`, whose handle is `h`, and indexes it.
    fn push_obj(&mut self, o: &Obj, h: u32, reached: bool) -> u32 {
        let i = self.push_node(Handle::Obj(Unowned::of(o)), reached);
        let h = h as usize;
        if self.obj_index.len() <= h {
            self.obj_index.resize(h + 1, NONE);
        }
        self.obj_index[h] = i;
        i
    }

    fn push_node(&mut self, handle: Handle, reached: bool) -> u32 {
        let i = u32::try_from(self.nodes.len()).unwrap_or(NONE - 1);
        self.nodes.push(Node {
            handle,
            start: 0,
            len: 0,
        });
        self.marks.push(if reached { REACHED } else { 0 });
        i
    }

    fn push(&mut self, key: usize, handle: Handle) -> u32 {
        let i = self.push_node(handle, true);
        self.index.insert(key, i);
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

    pub(super) fn intern_obj(&mut self, o: &Obj) -> Option<u32> {
        // Objects of other `PhpObject` implementations hold nothing the
        // collector knows about: leaves.
        let d = o.downcast_ref::<ObjectData>()?;
        if let Some(i) = self.obj_node(d.handle.get()) {
            if let Some(m) = self.marks.get_mut(i as usize) {
                *m |= REACHED;
            }
            return Some(i);
        }
        Some(self.push_obj(o, d.handle.get(), true))
    }

    /// The node of an array table. A table with one handle (the array a
    /// property or an element holds for itself: most of a heap's arrays)
    /// is reached through that handle and no other, so it is neither
    /// looked up nor indexed: the node is made at once. (The graph holds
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
        if a.refcount() == 1 {
            return self.push_node(Handle::Arr(Unowned::of(a)), true);
        }
        match self.index.get(&a.addr()) {
            Some(&i) => i,
            None => self.push(a.addr(), Handle::Arr(Unowned::of(a))),
        }
    }

    /// The node of a reference; one with a single handle is not indexed
    /// ([`Graph::intern_arr`]).
    pub(super) fn intern_ref(&mut self, r: &PhpRef) -> u32 {
        if r.refcount() == 1 {
            return self.push_node(Handle::Ref(Unowned::of(r)), true);
        }
        match self.index.get(&r.addr()) {
            Some(&i) => i,
            None => self.push(r.addr(), Handle::Ref(Unowned::of(r))),
        }
    }

    /// Records an edge from the node being expanded to `v`. Inline: the
    /// tag test is all a scalar or a string costs.
    #[inline(always)]
    #[allow(clippy::inline_always)] // every value of every node expanded
    pub(super) fn edge(&mut self, v: &Value) {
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

    /// Hands the marks over (the free phase reads them while it empties
    /// the node list); every node then reads as not live.
    pub fn take_marks(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.marks)
    }

    /// The object handle of node `i`, if it is an object reached through
    /// an edge.
    pub fn obj(&self, i: usize) -> Option<&Obj> {
        if i >= self.nodes.len() {
            // A leaf array.
            return None;
        }
        match &self.nodes[i].handle {
            Handle::Obj(o) if self.marks.get(i).is_some_and(|m| m & REACHED != 0) => Some(&**o),
            _ => None,
        }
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
        while self.expanded < self.nodes.len() {
            let i = self.expanded;
            self.expanded += 1;
            self.expand(i);
        }
    }

    fn expand(&mut self, i: usize) {
        let handle = self.nodes[i].handle.copy();
        let start = self.edges.len();
        let me = u32::try_from(i).unwrap_or(NONE - 1);
        match &handle {
            Handle::Obj(o) => self.expand_object(me, object::data(o)),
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
        let n = &mut self.nodes[i];
        n.start = u32::try_from(start).unwrap_or(0);
        n.len = u32::try_from(self.edges.len() - start).unwrap_or(0);
    }

    fn expand_object(&mut self, me: u32, d: &ObjectData) {
        match d.slots.try_borrow() {
            Ok(slots) => {
                for v in slots.iter().filter(|v| v.is_def()) {
                    self.edge(v);
                }
            }
            Err(_) => self.pin(me),
        }
        match d.dynamic.try_borrow() {
            Ok(dynamic) => {
                if let Some(t) = dynamic.as_ref() {
                    if t.refcount() == 1 {
                        // The object's own table: its values are the
                        // object's edges.
                        for v in t.values() {
                            self.edge(v);
                        }
                    } else if let Some(n) = self.intern_arr(t) {
                        // A table shared with arrays (`get_object_vars()`,
                        // `clone`, `(object) $array`) is a node of its own,
                        // as C's `get_gc` hands `zobj->properties` over: a
                        // holder outside the graph keeps it, and what it
                        // holds, alive.
                        self.link(n);
                    }
                }
            }
            Err(_) => self.pin(me),
        }
        if !crate::object::visit_inline_native(d, &mut |any| {
            if let Some(f) = lookup(any.type_id()) {
                let mut v = GcVisitor::new(self, me);
                f(any, &mut v);
            }
        }) {
            self.pin(me);
        }
        if let Some(extra) = d.extra() {
            match extra.internal.try_borrow() {
                Ok(state) => {
                    if let Some(state) = state.as_ref() {
                        let any: &dyn std::any::Any = &**state;
                        if let Some(f) = lookup(any.type_id()) {
                            let mut v = GcVisitor::new(self, me);
                            f(any, &mut v);
                        }
                    }
                }
                // Native code is working on the state right now.
                Err(_) => self.pin(me),
            }
        }
        if d.flags.get() & object::oflags::WEAKLY_REF != 0 {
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
            c.key = c
                .key_handle
                .and_then(|h| obj_node_in(&self.obj_index, h))
                .unwrap_or(NONE);
        }
        let mut work: Vec<u32> = Vec::new();
        // Counted as they are marked: no pass over the nodes for the sum.
        let mut live_nodes = 0usize;
        let mut i: u32 = 0;
        for (node, mark) in self.nodes.iter().zip(self.marks.iter_mut()) {
            if *mark & PINNED != 0 || external_refs(node, *mark) != Some(0) {
                *mark |= LIVE;
                live_nodes += 1;
                work.push(i);
            }
            i = i.wrapping_add(1);
        }
        loop {
            while let Some(i) = work.pop() {
                let node = &self.nodes[i as usize];
                let (start, len) = (node.start as usize, node.len as usize);
                for &t in self.edges.get(start..start + len).unwrap_or_default() {
                    let Some(mark) = self.marks.get_mut(t as usize) else {
                        continue;
                    };
                    if *mark & LIVE == 0 {
                        *mark |= LIVE;
                        live_nodes += 1;
                        work.push(t);
                    }
                }
            }
            // A `WeakMap` value is live when both its map and its key are.
            for c in &self.cond {
                let key_live = c.key == NONE || self.live(c.key as usize);
                if key_live && self.live(c.map as usize) && !self.live(c.value as usize) {
                    if let Some(mark) = self.marks.get_mut(c.value as usize) {
                        *mark |= LIVE;
                    }
                    live_nodes += 1;
                    work.push(c.value);
                }
            }
            if work.is_empty() {
                break;
            }
        }
        self.nodes.len() - live_nodes
    }

    /// Releases the edges and indexes once the analysis and the nested-data
    /// removal are done ([`Graph::children`] is empty afterwards: a node's
    /// range is then outside the edge list). The marks stay.
    pub fn drop_edges(&mut self) {
        self.edges = Vec::new();
        self.cond = Vec::new();
        self.obj_index = Vec::new();
        self.index = FxHashMap::default();
    }

    /// Children of `i` (edges plus the `WeakMap` values it holds or keys).
    pub fn children(&self, i: u32) -> impl Iterator<Item = u32> + '_ {
        // A leaf array (an id past the nodes) has none.
        let own = match self.nodes.len().checked_sub(1) {
            Some(last) if i as usize <= last => {
                let n = &self.nodes[i as usize];
                let (s, l) = (n.start as usize, n.len as usize);
                self.edges.get(s..s + l).unwrap_or_default()
            }
            _ => &[],
        };
        let base = u32::try_from(self.nodes.len()).unwrap_or(LEAF);
        own.iter()
            .map(move |&t| if t & LEAF != 0 { base + (t & !LEAF) } else { t })
            .chain(
                self.cond
                    .iter()
                    .filter(move |c| c.map == i || c.key == i)
                    .map(|c| c.value),
            )
    }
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

/// [`Graph::obj_node`] over the index alone (while `cond` is borrowed).
fn obj_node_in(obj_index: &[u32], h: u32) -> Option<u32> {
    obj_index.get(h as usize).copied().filter(|&i| i != NONE)
}

/// References to `n` from outside the candidate subgraph, or `None` when
/// they cannot be determined (the node is then live).
fn external_refs(n: &Node, mark: u32) -> Option<usize> {
    let strong = match &n.handle {
        // Reached through no edge: every reference to it is external.
        Handle::Obj(_) if mark & REACHED == 0 => return None,
        Handle::Obj(o) => o.refcount(),
        Handle::Arr(a) => a.refcount(),
        Handle::Ref(r) => r.refcount(),
    };
    // The handles the pass holds are counted in `internal`; a negative
    // remainder would mean an edge was enumerated twice — treat as live.
    let internal = (mark / EDGE) as usize;
    (strong as usize).checked_sub(internal).or(Some(1))
}
