// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ext/xml`: the `XMLParser` class and the `xml_*()` functions over
//! `php_libxml::xml`.
//!
//! Handlers are resolved when they are set, like the C extension's
//! `zend_fcall_info_cache`s: a PHP callable in the scope that sets it, or a
//! method name on the object given to the deprecated `xml_set_object()`,
//! which follows the object when it is swapped (the C extension's
//! `calling_scope == NULL` trick).

use php_runtime::{Kind, KindMut, Owned};
use std::cell::RefCell;
use std::mem::ManuallyDrop;
use std::ptr::NonNull;
use std::rc::Rc;

use php_libxml::xml::{
    error_string, Attributes, HandlerKind, OptionValue, StructEntry, StructSink, StructValue,
    XmlError, XmlHandlers, XmlOption, XmlParser, ERROR_CONSTANTS, OPTION_CONSTANTS, XML_SAX_IMPL,
};
use php_runtime::{ArrayKey, HashTable, Lent, Obj, PhpRef, Value, ZArray, ZStr};
use php_vm::ext::{acc, class_flags, Args, ClassBuilder, ClassHooks, ModuleBuilder, VmResult};
use php_vm::func::Method;
use php_vm::gc::GcVisitor;
use php_vm::vm::{PendingCall, PlainClosure};
use php_vm::{object, Throw, Vm};

/// Handler kinds in `xml_parser` field order (the order `xml_set_object()`
/// re-resolves them in).
const KINDS: [HandlerKind; 10] = [
    HandlerKind::StartElement,
    HandlerKind::EndElement,
    HandlerKind::CharacterData,
    HandlerKind::ProcessingInstruction,
    HandlerKind::Default,
    HandlerKind::UnparsedEntityDecl,
    HandlerKind::NotationDecl,
    HandlerKind::ExternalEntityRef,
    HandlerKind::StartNamespaceDecl,
    HandlerKind::EndNamespaceDecl,
];

fn slot(kind: HandlerKind) -> usize {
    KINDS.iter().position(|k| *k == kind).unwrap_or(0)
}

/// A registered handler: a `zend_fcall_info_cache`, resolved when the
/// handler is set and called as it is for every event.
struct Handler {
    call: Call,
    /// The objects [`Call::Plain`] holds, for the cycle collector.
    held: Vec<Held>,
    /// Set for a method named by a string (`xml_set_object()`).
    method: Option<ObjectMethod>,
}

/// What a [`Handler`] calls.
enum Call {
    /// A closure, plain user function or method.
    Plain(PlainClosure),
    /// Anything else that resolves.
    Prepared(Box<PendingCall>),
    /// A callable resolved by each call.
    Dynamic(Value),
}

/// A method looked up on the parser's object by its name.
struct ObjectMethod {
    /// The object, by its address: the call holds it.
    object: NonNull<()>,
    /// The object where the call does not hold it (a static method).
    keep: Option<Obj>,
    /// The method's declared name.
    name: ZStr,
}

/// An object the [`PlainClosure`] beside it holds a handle of; this is not
/// another one, so `debug_zval_dump()` counts what php-src's cache holds.
struct Held(ManuallyDrop<Obj>);

impl Held {
    fn of(object: &Obj) -> Self {
        // SAFETY: the copy is never dropped or handed out, and is only looked
        // at while the closure that owns a counted handle lives (`Handler`
        // keeps both, neither changed after it is made).
        Self(ManuallyDrop::new(unsafe { std::ptr::read(object) }))
    }
}

impl Handler {
    /// `Z_PARAM_FUNC` of a value already found callable.
    fn callable(vm: &mut Vm, v: &Value) -> VmResult<Self> {
        Ok(match vm.prepare_call_value(v)? {
            Some(call) => Self::settle(vm, call, Some(v)),
            None => Self {
                call: Call::Dynamic(v.clone()),
                held: Vec::new(),
                method: None,
            },
        })
    }

    /// The handler for a resolved call, of `callable` if there is one.
    fn settle(vm: &Vm, call: PendingCall, callable: Option<&Value>) -> Self {
        let objects = [call.this.as_ref(), call.closure.as_ref()];
        let counts = objects.map(|o| o.map_or(0, Obj::refcount));
        let plain = callable
            .filter(|v| matches!(v.kind(), Kind::Object(_)))
            .and_then(|v| vm.prepare_plain_closure(v))
            .or_else(|| vm.plain_call_of(&call));
        let Some(plain) = plain else {
            return Self {
                call: Call::Prepared(Box::new(call)),
                held: Vec::new(),
                method: None,
            };
        };
        // Only what the closure took a handle of may be reported as its own.
        let held = objects
            .into_iter()
            .zip(counts)
            .filter_map(|(o, before)| o.filter(|o| o.refcount() > before))
            .map(Held::of)
            .collect();
        Self {
            call: Call::Plain(plain),
            held,
            method: None,
        }
    }

    /// `php_xml_check_string_method_arg()`'s cache: `m` of `object`,
    /// whatever its visibility.
    fn method(vm: &Vm, object: &Obj, m: &Method) -> Self {
        let is_static = m.is_static();
        let call = PendingCall {
            this: (!is_static).then(|| object.clone()),
            scope: Some(m.scope()),
            called: Some(object::class_of(object).clone()),
            ..PendingCall::new(m.func.clone())
        };
        let mut h = Self::settle(vm, call, None);
        h.method = Some(ObjectMethod {
            object: object.as_raw(),
            keep: is_static.then(|| object.clone()),
            name: m.name.clone(),
        });
        h
    }

    /// `zend_get_gc_buffer_add_fcc()`.
    fn gc(&self, v: &mut GcVisitor<'_>) {
        match &self.call {
            Call::Plain(_) => {
                for o in &self.held {
                    v.obj(&o.0);
                }
            }
            Call::Prepared(call) => v.pending_call(call),
            Call::Dynamic(callable) => v.value(callable),
        }
        if let Some(o) = self.method.as_ref().and_then(|m| m.keep.as_ref()) {
            v.obj(o);
        }
    }
}

/// The native state of an `XMLParser` object.
struct ParserState {
    parser: XmlParser,
    /// `parser->object` (`xml_set_object()`).
    object: RefCell<Option<Obj>>,
    handlers: RefCell<[Option<Rc<Handler>>; 10]>,
    /// `parser->data` (`$values` of `xml_parse_into_struct()`).
    data: RefCell<Option<PhpRef>>,
    /// `parser->info` (`$index`).
    info: RefCell<Option<PhpRef>>,
}

impl ParserState {
    fn new(parser: XmlParser) -> Self {
        Self {
            parser,
            object: RefCell::new(None),
            handlers: RefCell::new(Default::default()),
            data: RefCell::new(None),
            info: RefCell::new(None),
        }
    }

    fn handler(&self, kind: HandlerKind) -> Option<Rc<Handler>> {
        self.handlers.borrow()[slot(kind)].clone()
    }

    fn set(&self, kind: HandlerKind, h: Option<Rc<Handler>>) -> Result<(), XmlError> {
        self.parser.set_handler(kind, h.is_some())?;
        self.handlers.borrow_mut()[slot(kind)] = h;
        Ok(())
    }
}

type State = Rc<ParserState>;

/// `xml_parser_get_gc()`. A parser that is running is held from outside,
/// and so is everything its state holds.
fn parser_gc(st: &State, v: &mut GcVisitor<'_>) {
    if Rc::strong_count(st) != 1 {
        return;
    }
    let (Ok(object), Ok(handlers), Ok(data), Ok(info)) = (
        st.object.try_borrow(),
        st.handlers.try_borrow(),
        st.data.try_borrow(),
        st.info.try_borrow(),
    ) else {
        v.opaque();
        return;
    };
    if let Some(o) = &*object {
        v.obj(o);
    }
    for h in handlers.iter().flatten() {
        if Rc::strong_count(h) == 1 {
            h.gc(v);
        }
    }
    for r in [&*data, &*info].into_iter().flatten() {
        v.reference(r);
    }
}

/// The parser state of argument 0 (typed `XMLParser` by the signature).
fn state_of(vm: &mut Vm, a: &Args) -> VmResult<(Obj, State)> {
    if let Owned::Object(o) = a.at(0).into_owned() {
        if let Some(s) = object::internal::<State, _>(&o, |s| Rc::clone(s)) {
            return Ok((o, s));
        }
    }
    Err(vm.throw("Error", "Invalid or uninitialized XMLParser object"))
}

fn bytes(s: &[u8]) -> Value {
    Value::Str(ZStr::from(s))
}

fn opt_bytes(s: Option<&[u8]>) -> Value {
    s.map_or(Value::Bool(false), bytes)
}

// ---------------------------------------------------------------------
// Handlers bridge
// ---------------------------------------------------------------------

/// Delivers parser events to the PHP handlers of one parser.
struct VmHandlers<'a> {
    vm: &'a mut Vm,
    state: &'a ParserState,
    /// The parser object.
    this: &'a Obj,
    pending: Option<Throw>,
    budget: Rc<Budget>,
}

impl VmHandlers<'_> {
    /// Calls the handler of `kind` with `args`, whose first is the parser's
    /// place. The others stay held during the call, as the C handlers'
    /// `args[]` holds them: `debug_zval_dump()` counts them, and a handler
    /// that writes to its `$attributes` separates them.
    fn call<const N: usize>(&mut self, kind: HandlerKind, mut args: [Value; N]) -> Option<Value> {
        if self.pending.is_some() {
            return None;
        }
        let h = self.state.handler(kind)?;
        let _held = args.clone();
        if let Some(parser) = args.first_mut() {
            *parser = Value::Object(self.this.clone());
        }
        let r = match &h.call {
            Call::Plain(call) => self.vm.call_plain(call, &mut args),
            Call::Prepared(call) => self.vm.call_prepared(call, &mut args),
            Call::Dynamic(callable) => self.vm.call_value(callable, Vec::from(args)),
        };
        match r {
            Ok(v) => Some(v),
            Err(t) => {
                self.pending = Some(t);
                None
            }
        }
    }

    /// The tag name a handler gets, and the whole name (`tag_name`), which
    /// is the same string while `XML_OPTION_SKIP_TAGSTART` skips nothing.
    fn tag(&self, name: &[u8]) -> (Value, Option<Value>) {
        let name = bytes(name);
        let skipping = self.state.parser.get_option(XmlOption::SkipTagstart);
        let whole = (skipping == OptionValue::Int(0)).then(|| name.clone());
        (name, whole)
    }
}

impl XmlHandlers for VmHandlers<'_> {
    /// `xml_handler_aborted()`: `EG(exception)` or `ZEND_HAS_OOM()` (the
    /// soft memory limit was crossed; the VM raises the fatal error once
    /// `xml_parse()` returns).
    fn aborted(&self) -> bool {
        self.pending.is_some()
            || self.budget.exhausted.get().is_some()
            || php_memlimit::is_pending()
    }

    fn start_element(&mut self, name: &[u8], attributes: Attributes<'_>) {
        let mut attrs = ZArray::init();
        let table = attrs.make_mut();
        let all = attributes.each(|k, v| {
            table.insert(ArrayKey::from_bytes(k), bytes(v));
            !php_memlimit::is_pending()
        });
        if !all {
            return;
        }
        let (name, _whole) = self.tag(name);
        self.call(
            HandlerKind::StartElement,
            [Value::Null, name, Value::Array(attrs)],
        );
    }

    fn end_element(&mut self, name: &[u8]) {
        let (name, _whole) = self.tag(name);
        self.call(HandlerKind::EndElement, [Value::Null, name]);
    }

    fn character_data(&mut self, data: &[u8]) {
        self.call(HandlerKind::CharacterData, [Value::Null, bytes(data)]);
    }

    fn processing_instruction(&mut self, target: Option<&[u8]>, data: Option<&[u8]>) {
        self.call(
            HandlerKind::ProcessingInstruction,
            [Value::Null, opt_bytes(target), opt_bytes(data)],
        );
    }

    fn default_handler(&mut self, data: &[u8]) {
        self.call(HandlerKind::Default, [Value::Null, bytes(data)]);
    }

    fn unparsed_entity_decl(
        &mut self,
        entity_name: Option<&[u8]>,
        base: Option<&[u8]>,
        system_id: Option<&[u8]>,
        public_id: Option<&[u8]>,
        notation_name: Option<&[u8]>,
    ) {
        self.call(
            HandlerKind::UnparsedEntityDecl,
            [
                Value::Null,
                opt_bytes(entity_name),
                opt_bytes(base),
                opt_bytes(system_id),
                opt_bytes(public_id),
                opt_bytes(notation_name),
            ],
        );
    }

    fn notation_decl(
        &mut self,
        notation_name: Option<&[u8]>,
        base: Option<&[u8]>,
        system_id: Option<&[u8]>,
        public_id: Option<&[u8]>,
    ) {
        self.call(
            HandlerKind::NotationDecl,
            [
                Value::Null,
                opt_bytes(notation_name),
                opt_bytes(base),
                opt_bytes(system_id),
                opt_bytes(public_id),
            ],
        );
    }

    fn external_entity_ref(
        &mut self,
        open_entity_names: Option<&[u8]>,
        base: Option<&[u8]>,
        system_id: Option<&[u8]>,
        public_id: Option<&[u8]>,
    ) -> i64 {
        let Some(v) = self.call(
            HandlerKind::ExternalEntityRef,
            [
                Value::Null,
                opt_bytes(open_entity_names),
                opt_bytes(base),
                opt_bytes(system_id),
                opt_bytes(public_id),
            ],
        ) else {
            return 0;
        };
        match self.vm.value_to_int(&v.deref()) {
            Ok(i) => i,
            Err(t) => {
                self.pending = Some(t);
                0
            }
        }
    }

    fn start_namespace_decl(&mut self, prefix: Option<&[u8]>, uri: Option<&[u8]>) {
        self.call(
            HandlerKind::StartNamespaceDecl,
            [Value::Null, opt_bytes(prefix), opt_bytes(uri)],
        );
    }

    fn end_namespace_decl(&mut self, prefix: Option<&[u8]>) {
        self.call(
            HandlerKind::EndNamespaceDecl,
            [Value::Null, opt_bytes(prefix)],
        );
    }

    fn warning(&mut self, message: &str) {
        if self.pending.is_some() {
            return;
        }
        if let Err(t) = self.vm.php_warning(message) {
            self.pending = Some(t);
        }
    }
}

// ---------------------------------------------------------------------
// xml_parse_into_struct() sink over the live PHP arrays
// ---------------------------------------------------------------------

/// Runs `f` on the array held by `r` (looking through a nested reference);
/// `None` when it is not an array.
fn with_array<R>(r: &PhpRef, f: impl FnOnce(&mut HashTable) -> R) -> Option<R> {
    let mut v = r.try_borrow_mut()?;
    let inner = if let Kind::Reference(inner) = v.kind() {
        inner.clone()
    } else {
        let out = match v.kind_mut() {
            KindMut::Array(mut a) => Some(f(a.make_mut())),
            _ => None,
        };
        return out;
    };
    drop(v);
    with_array(&inner, f)
}

/// Runs `f` on the array element `v` (looking through a reference).
fn with_elem<R>(v: &mut php_runtime::Slot, f: impl FnOnce(&mut HashTable) -> R) -> Option<R> {
    if let Kind::Reference(r) = v.kind() {
        let r = r.clone();
        return with_array(&r, f);
    }
    v.as_array_mut().map(f)
}

fn entry_value(entry: StructEntry) -> Value {
    let mut out = ZArray::new();
    for (k, v) in entry.fields {
        let v = match v {
            StructValue::Str(s) => bytes(&s),
            StructValue::Int(i) => Value::Int(i),
            StructValue::Attributes(attrs) => {
                let mut a = ZArray::new();
                for (k, v) in attrs {
                    a.make_mut().insert(ArrayKey::from_bytes(&k), bytes(&v));
                }
                Value::Array(a)
            }
        };
        out.make_mut().insert(k, v);
    }
    Value::Array(out)
}

/// [`StructSink`] over the `$values` / `$index` references, which the
/// parser's state holds meanwhile.
struct RefSink {
    data: Lent<PhpRef>,
    info: Option<Lent<PhpRef>>,
    budget: Rc<Budget>,
}

/// An approximation of the Zend memory manager's `memory_limit` check for
/// the arrays `xml_parse_into_struct()` builds (the VM does not account
/// memory): every entry is charged what PHP would allocate for it.
struct Budget {
    limit: Option<u64>,
    used: std::cell::Cell<u64>,
    /// Size of the allocation that crossed the limit.
    exhausted: std::cell::Cell<Option<u64>>,
}

impl Budget {
    fn new(vm: &Vm, base: u64) -> Self {
        let limit = u64::try_from(vm.ini_long("memory_limit"))
            .ok()
            .filter(|l| *l > 0);
        Self {
            limit,
            used: std::cell::Cell::new(base),
            exhausted: std::cell::Cell::new(None),
        }
    }

    /// Charges `bytes`; returns false once the limit is exceeded.
    fn charge(&self, bytes: u64) -> bool {
        if self.exhausted.get().is_some() {
            return false;
        }
        let used = self.used.get().saturating_add(bytes);
        self.used.set(used);
        match self.limit {
            Some(l) if used > l => {
                self.exhausted.set(Some(bytes));
                false
            }
            _ => true,
        }
    }
}

/// Bytes PHP allocates for a string of `len` bytes (0/1-byte strings are
/// interned).
fn string_cost(len: usize) -> u64 {
    if len <= 1 {
        0
    } else {
        (24 + len as u64 + 1 + 7) & !7
    }
}

/// Bytes PHP allocates for one `$values` entry (a small hash table plus
/// its slot in the packed outer array and its strings).
fn entry_cost(entry: &StructEntry) -> u64 {
    let mut total = 56 + 320 + 16;
    for (_, v) in &entry.fields {
        total += match v {
            StructValue::Str(s) => string_cost(s.len()),
            StructValue::Int(_) => 0,
            StructValue::Attributes(attrs) => {
                let n = attrs.len() as u64;
                56 + n * 32
                    + n.next_power_of_two() * 4
                    + attrs
                        .iter()
                        .map(|(k, v)| string_cost(k.len()) + string_cost(v.len()))
                        .sum::<u64>()
            }
        };
    }
    total
}

impl StructSink for RefSink {
    fn push(&mut self, entry: StructEntry) -> Option<i64> {
        if !self.budget.charge(entry_cost(&entry)) {
            return None;
        }
        let v = entry_value(entry);
        with_array(&self.data, |a| {
            let i = a.next_index();
            a.push(v).ok().map(|()| i)
        })
        .flatten()
    }

    fn mark_complete(&mut self, index: i64) {
        with_array(&self.data, |a| {
            if let Some(e) = a.get_mut(&ArrayKey::Int(index)) {
                with_elem(e, |e| e.insert("type", Value::from("complete")));
            }
        });
    }

    fn append_value(&mut self, index: i64, text: &[u8]) -> Option<bool> {
        with_array(&self.data, |a| {
            let e = a.get_mut(&ArrayKey::Int(index))?;
            with_elem(e, |e| {
                match e.get_mut(&ArrayKey::from("value")).map(|v| v.kind_mut()) {
                    Some(KindMut::Str(mut s)) => {
                        s.append(text);
                        true
                    }
                    _ => false,
                }
            })
        })
        .flatten()
    }

    fn set_value(&mut self, index: i64, text: &[u8]) {
        with_array(&self.data, |a| {
            if let Some(e) = a.get_mut(&ArrayKey::Int(index)) {
                with_elem(e, |e| e.insert("value", bytes(text)));
            }
        });
    }

    fn values_is_array(&mut self) -> bool {
        with_array(&self.data, |_| ()).is_some()
    }

    fn append_to_last_cdata(&mut self, text: &[u8]) -> bool {
        with_array(&self.data, |a| {
            let pos = a.last().map(|(k, _)| k.clone())?;
            let e = a.get_mut(&pos)?;
            with_elem(e, |e| {
                let is_cdata = matches!(
                    e.get(&ArrayKey::from("type")).map(Value::deref).map(Value::into_owned),
                    Some(Owned::Str(t)) if t.as_bytes() == b"cdata"
                );
                if !is_cdata {
                    return false;
                }
                let out = match e.get_mut(&ArrayKey::from("value")).map(|v| v.kind_mut()) {
                    Some(KindMut::Str(mut s)) => {
                        s.append(text);
                        true
                    }
                    _ => false,
                };
                out
            })
        })
        .flatten()
        .unwrap_or(false)
    }

    fn add_index(&mut self, tag: &[u8], position: i64) -> bool {
        let Some(info) = &self.info else {
            return false;
        };
        if !self.budget.charge(16) {
            return false;
        }
        with_array(info, |a| {
            let key = ArrayKey::from_bytes(tag);
            if let Some(e) = a.get_mut(&key) {
                with_elem(e, |e| e.push(Value::Int(position)).ok());
            } else {
                let mut list = ZArray::new();
                let _ = list.make_mut().push(Value::Int(position));
                a.insert(key, Value::Array(list));
            }
        })
        .is_some()
    }
}

// ---------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------

fn throw_xml_error(vm: &mut Vm, a: &Args, e: &XmlError) -> Throw {
    match e {
        XmlError::UnsupportedSourceEncoding => {
            a.value_error(vm, 1, "is not a supported source encoding")
        }
        XmlError::UnsupportedTargetEncoding => {
            a.value_error(vm, 3, "is not a supported target encoding")
        }
        other => vm.throw("Error", &other.to_string()),
    }
}

fn run_parse(
    vm: &mut Vm,
    obj: &Obj,
    st: &ParserState,
    data_len: usize,
    f: impl FnOnce(&XmlParser, &mut VmHandlers<'_>, Option<&mut RefSink>) -> Result<i64, XmlError>,
) -> VmResult<Result<i64, XmlError>> {
    let budget = Rc::new(Budget::new(vm, string_cost(data_len)));
    let mut sink = st.data.borrow().clone().map(|data| RefSink {
        data: Lent::new(data),
        info: st.info.borrow().clone().map(Lent::new),
        budget: Rc::clone(&budget),
    });
    let mut h = VmHandlers {
        vm,
        state: st,
        this: obj,
        pending: None,
        budget: Rc::clone(&budget),
    };
    let r = f(&st.parser, &mut h, sink.as_mut());
    // libxml diagnostics are not displayed for ext/xml parsers; drop any.
    let _ = php_libxml::error::take_diagnostics();
    if let Some(t) = h.pending {
        return Err(t);
    }
    if let (Some(bytes), Some(limit)) = (budget.exhausted.get(), budget.limit) {
        vm.raise(
            E_ERROR,
            &format!(
                "Allowed memory size of {limit} bytes exhausted (tried to allocate {bytes} bytes)"
            ),
        )?;
    }
    Ok(r)
}

/// `E_ERROR`.
const E_ERROR: i64 = 1;

fn xml_parse(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (obj, st) = state_of(vm, a)?;
    if st.parser.is_parsing() {
        return Err(vm.throw("Error", "Parser must not be called recursively"));
    }
    let data = a.str(1);
    let is_final = a.bool(2);
    let r = run_parse(vm, &obj, &st, data.len(), |p, h, sink| {
        p.parse(
            data.as_bytes(),
            is_final,
            h,
            sink.map(|s| s as &mut dyn StructSink),
        )
    })?;
    match r {
        Ok(v) => Ok(Value::Int(v)),
        Err(e) => Err(throw_xml_error(vm, a, &e)),
    }
}

/// `zend_try_array_init()` on a by-reference argument.
fn init_array_ref(a: &Args, n: usize) -> Option<PhpRef> {
    let r = a.reference(n)?;
    r.set(Value::Array(ZArray::init()));
    Some(r)
}

fn xml_parse_into_struct(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (obj, st) = state_of(vm, a)?;
    if st.parser.is_parsing() {
        vm.php_warning("Parser must not be called recursively")?;
        return Ok(Value::Bool(false));
    }
    if a.has(3) {
        let info = init_array_ref(a, 3);
        *st.info.borrow_mut() = info;
    }
    let data_ref = init_array_ref(a, 2);
    if let Some(d) = data_ref {
        *st.data.borrow_mut() = Some(d);
    }
    let data = a.str(1);
    let r = run_parse(vm, &obj, &st, data.len(), |p, h, sink| match sink {
        Some(s) => p.parse_into_struct(data.as_bytes(), h, s),
        None => p.parse(data.as_bytes(), true, h, None),
    })?;
    match r {
        Ok(v) => Ok(Value::Int(v)),
        Err(XmlError::Recursive) => {
            vm.php_warning("Parser must not be called recursively")?;
            Ok(Value::Bool(false))
        }
        Err(e) => Err(throw_xml_error(vm, a, &e)),
    }
}

// ---------------------------------------------------------------------
// Creation, options, queries
// ---------------------------------------------------------------------

fn create(vm: &mut Vm, a: &Args, ns: bool) -> VmResult<Value> {
    let encoding = a.opt(0).map(|v| match v.into_owned() {
        Owned::Str(s) => s.as_bytes().to_vec(),
        _ => Vec::new(),
    });
    let parser = if ns {
        let sep = a.str(1);
        XmlParser::new_ns(encoding.as_deref(), sep.as_bytes())
    } else {
        XmlParser::new(encoding.as_deref())
    };
    let parser = parser.map_err(|e| throw_xml_error(vm, a, &e))?;
    let class = vm
        .find_class(b"XMLParser")
        .ok_or_else(|| vm.throw("Error", "Class \"XMLParser\" not found"))?;
    let obj = vm.new_object(&class)?;
    object::set_internal::<State>(&obj, Rc::new(ParserState::new(parser)));
    Ok(Value::Object(obj))
}

fn xml_parser_create(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    create(vm, a, false)
}

fn xml_parser_create_ns(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    create(vm, a, true)
}

fn xml_get_error_code(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, st) = state_of(vm, a)?;
    Ok(Value::Int(st.parser.error_code()))
}

fn xml_error_string_fn(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let code = a.int(0);
    // Upstream GH-25843: libxml2 error codes 1..=4 map to Internal error, No memory,
    // Invalid document start, Empty document (codes >= 5 unchanged).
    #[allow(clippy::cast_possible_truncation)]
    let msg = match code as i32 {
        1 => "Internal error",
        2 => "No memory",
        3 => "Invalid document start",
        4 => "Empty document",
        _ => error_string(code),
    };
    Ok(Value::from(msg))
}

fn xml_get_current_line_number(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, st) = state_of(vm, a)?;
    Ok(Value::Int(st.parser.current_line_number()))
}

fn xml_get_current_column_number(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, st) = state_of(vm, a)?;
    Ok(Value::Int(st.parser.current_column_number()))
}

fn xml_get_current_byte_index(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, st) = state_of(vm, a)?;
    Ok(Value::Int(st.parser.current_byte_index()))
}

fn xml_parser_free(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, st) = state_of(vm, a)?;
    if st.parser.is_parsing() {
        vm.php_warning("Parser cannot be freed while it is parsing")?;
        return Ok(Value::Bool(false));
    }
    Ok(Value::Bool(true))
}

fn xml_parser_set_option(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, st) = state_of(vm, a)?;
    let opt = a.int(1);
    let value = a.at(2);
    if !matches!(value.kind(), Kind::Bool(_) | Kind::Int(_) | Kind::Str(_)) {
        vm.php_warning(&format!(
            "Argument #3 ($value) must be of type string|int|bool, {} given",
            value.type_name()
        ))?;
    }
    let Some(option) = XmlOption::from_i64(opt) else {
        return Err(a.value_error(vm, 2, "must be a XML_OPTION_* constant"));
    };
    match option {
        XmlOption::CaseFolding => {
            let b = vm.value_to_bool(&value)?;
            st.parser.set_case_folding(b);
        }
        XmlOption::SkipWhite => {
            let b = vm.value_to_bool(&value)?;
            st.parser.set_skip_white(b);
        }
        XmlOption::ParseHuge => {
            let b = vm.value_to_bool(&value)?;
            st.parser
                .set_parse_huge(b)
                .map_err(|e| throw_xml_error(vm, a, &e))?;
        }
        XmlOption::SkipTagstart => {
            let i = vm.value_to_int(&value)?;
            if let Err(e) = st.parser.set_skip_tagstart(i) {
                vm.php_warning(&e.to_string())?;
                return Ok(Value::Bool(false));
            }
        }
        XmlOption::TargetEncoding => {
            let s = vm.value_to_string(&value)?;
            st.parser
                .set_target_encoding(s.as_bytes())
                .map_err(|e| throw_xml_error(vm, a, &e))?;
        }
    }
    Ok(Value::Bool(true))
}

fn xml_parser_get_option(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, st) = state_of(vm, a)?;
    let Some(option) = XmlOption::from_i64(a.int(1)) else {
        return Err(a.value_error(vm, 2, "must be a XML_OPTION_* constant"));
    };
    Ok(match st.parser.get_option(option) {
        OptionValue::Bool(b) => Value::Bool(b),
        OptionValue::Int(i) => Value::Int(i),
        OptionValue::Str(s) => Value::from(s),
    })
}

// ---------------------------------------------------------------------
// Handler registration
// ---------------------------------------------------------------------

/// How a `callable|string|null` handler argument parses.
enum HandlerArg {
    /// `null` (`F!` with null).
    Null,
    /// A callable (`F`), and what it resolves to.
    Callable(Value, Rc<Handler>),
    /// A non-callable string (`S`).
    Name(ZStr),
    /// Anything else.
    Invalid,
}

fn classify(vm: &mut Vm, v: Value) -> VmResult<HandlerArg> {
    if v.is_null() {
        return Ok(HandlerArg::Null);
    }
    if vm.is_callable(&v) {
        let handler = Handler::callable(vm, &v)?;
        return Ok(HandlerArg::Callable(v, Rc::new(handler)));
    }
    Ok(match v.try_into_str() {
        Ok(s) => HandlerArg::Name(s),
        Err(_) => HandlerArg::Invalid,
    })
}

/// The string a `S` parameter would accept (callable strings included).
fn as_string(arg: &HandlerArg) -> Option<ZStr> {
    match arg {
        HandlerArg::Name(s) => Some(s.clone()),
        HandlerArg::Callable(v, _) => v.as_str().cloned(),
        HandlerArg::Null | HandlerArg::Invalid => None,
    }
}

/// What `F!` would parse: `Ok(handler)` (with `None` for `null`), or
/// `Err(())` when the argument is neither callable nor `null`.
fn fcc(arg: &HandlerArg) -> Result<Option<Rc<Handler>>, ()> {
    match arg {
        HandlerArg::Null => Ok(None),
        HandlerArg::Callable(_, h) => Ok(Some(Rc::clone(h))),
        _ => Err(()),
    }
}

/// `php_xml_check_string_method_arg()`.
fn method_handler(
    vm: &mut Vm,
    a: &Args,
    st: &ParserState,
    arg_num: usize,
    name: &ZStr,
) -> VmResult<Option<Rc<Handler>>> {
    if name.as_bytes().is_empty() {
        return Ok(None);
    }
    let Some(obj) = st.object.borrow().clone() else {
        return Err(a.value_error(
            vm,
            arg_num,
            "an object must be set via xml_set_object() to be able to lookup method",
        ));
    };
    let class = object::class_of(&obj).clone();
    match class.find_method(name.as_bytes()) {
        Some(m) => Ok(Some(Rc::new(Handler::method(vm, &obj, m)))),
        None => Err(a.value_error(
            vm,
            arg_num,
            &format!(
                "method {}::{}() does not exist",
                class.name.to_string_lossy(),
                name.to_string_lossy()
            ),
        )),
    }
}

fn deprecate_strings(vm: &mut Vm) -> VmResult<()> {
    vm.php_deprecated("Passing non-callable strings is deprecated since 8.4")
}

fn set_handlers(
    vm: &mut Vm,
    a: &Args,
    st: &ParserState,
    list: &[(HandlerKind, Option<Rc<Handler>>)],
) -> VmResult<Value> {
    if st.parser.is_parsing() {
        return Err(vm.throw("Error", "Cannot change handlers while parsing"));
    }
    for (kind, h) in list {
        st.set(*kind, h.clone())
            .map_err(|e| throw_xml_error(vm, a, &e))?;
    }
    Ok(Value::Bool(true))
}

fn set_single(vm: &mut Vm, a: &Args, kind: HandlerKind) -> VmResult<Value> {
    let (_, st) = state_of(vm, a)?;
    let arg = classify(vm, a.at(1))?;
    let h = match &arg {
        HandlerArg::Null | HandlerArg::Callable(..) => fcc(&arg).ok().flatten(),
        HandlerArg::Name(name) => {
            deprecate_strings(vm)?;
            method_handler(vm, a, &st, 2, name)?
        }
        HandlerArg::Invalid => {
            return Err(a.type_error(vm, 2, "must be of type callable|string|null"));
        }
    };
    set_handlers(vm, a, &st, &[(kind, h)])
}

fn xml_set_element_handler(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, st) = state_of(vm, a)?;
    let start = classify(vm, a.at(1))?;
    let end = classify(vm, a.at(2))?;
    let (s, e) = match (fcc(&start).ok(), fcc(&end).ok()) {
        (Some(s), Some(e)) => (s, e),
        (Some(s), None) if as_string(&end).is_some() => {
            deprecate_strings(vm)?;
            let name = as_string(&end).unwrap_or_default();
            let e = method_handler(vm, a, &st, 3, &name)?;
            (s, e)
        }
        _ => match (as_string(&start), fcc(&end).ok(), as_string(&end)) {
            (Some(sn), Some(e), _) => {
                deprecate_strings(vm)?;
                let s = method_handler(vm, a, &st, 2, &sn)?;
                (s, e)
            }
            (Some(sn), None, Some(en)) => {
                deprecate_strings(vm)?;
                let s = method_handler(vm, a, &st, 2, &sn)?;
                let e = method_handler(vm, a, &st, 3, &en)?;
                (s, e)
            }
            _ => {
                let n = if matches!(start, HandlerArg::Invalid) {
                    2
                } else {
                    3
                };
                return Err(a.type_error(vm, n, "must be of type callable|string|null"));
            }
        },
    };
    set_handlers(
        vm,
        a,
        &st,
        &[(HandlerKind::StartElement, s), (HandlerKind::EndElement, e)],
    )
}

macro_rules! single_setter {
    ($($fn:ident => $kind:ident),* $(,)?) => {
        $(fn $fn(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
            set_single(vm, a, HandlerKind::$kind)
        })*
    };
}

single_setter! {
    xml_set_character_data_handler => CharacterData,
    xml_set_processing_instruction_handler => ProcessingInstruction,
    xml_set_default_handler => Default,
    xml_set_unparsed_entity_decl_handler => UnparsedEntityDecl,
    xml_set_notation_decl_handler => NotationDecl,
    xml_set_external_entity_ref_handler => ExternalEntityRef,
    xml_set_start_namespace_decl_handler => StartNamespaceDecl,
    xml_set_end_namespace_decl_handler => EndNamespaceDecl,
}

fn xml_set_object(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, st) = state_of(vm, a)?;
    let Owned::Object(new_this) = a.at(1).into_owned() else {
        return Ok(Value::Bool(true));
    };
    let old = st.object.borrow().clone();
    if let Some(old) = old {
        let new_class = object::class_of(&new_this).clone();
        for kind in KINDS {
            let Some(h) = st.handler(kind) else {
                continue;
            };
            let Some(ObjectMethod { object, name, .. }) = &h.method else {
                continue;
            };
            if *object != old.as_raw() {
                continue;
            }
            let Some(m) = new_class.find_method(name.as_bytes()) else {
                st.handlers.borrow_mut()[slot(kind)] = None;
                return Err(a.value_error(
                    vm,
                    2,
                    &format!(
                        "cannot safely swap to object of class {} as method \"{}\" does not exist, which was set via {}",
                        new_class.name.to_string_lossy(),
                        name.to_string_lossy(),
                        kind.setter_name()
                    ),
                ));
            };
            let swapped = Handler::method(vm, &new_this, m);
            st.handlers.borrow_mut()[slot(kind)] = Some(Rc::new(swapped));
        }
    }
    *st.object.borrow_mut() = Some(new_this);
    Ok(Value::Bool(true))
}

/// `zend_objects_not_comparable`.
fn not_comparable(_vm: &mut Vm, l: &Value, r: &Value) -> VmResult<Option<i32>> {
    if let (Kind::Object(a), Kind::Object(b)) = (l.kind(), r.kind()) {
        if Obj::ptr_eq(a, b) {
            return Ok(Some(0));
        }
    }
    Ok(Some(1))
}

/// `xml_parser_get_constructor`: `XMLParser` cannot be instantiated
/// directly.
fn xml_parser_construct(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Err(vm.throw(
        "Error",
        "Cannot directly construct XMLParser, use xml_parser_create() or xml_parser_create_ns() instead",
    ))
}

/// Registers the `xml` module.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    php_vm::gc::register_traverse_with::<State>(parser_gc);
    for (name, v) in ERROR_CONSTANTS.iter().chain(OPTION_CONSTANTS.iter()) {
        m.constant(name, Value::Int(*v));
    }
    m.constant("XML_SAX_IMPL", Value::from(XML_SAX_IMPL));
    ClassBuilder::new("XMLParser")
        .flags(class_flags::FINAL | class_flags::NOT_SERIALIZABLE | class_flags::NO_CLONE)
        .hooks(ClassHooks {
            compare: Some(not_comparable),
            ..Default::default()
        })
        .method("__construct()", acc::PUBLIC, xml_parser_construct)
        .register(m.vm());
    m.function_static(
        "xml_parser_create(?string $encoding = null): XMLParser",
        xml_parser_create,
    )
    .function_static(
        "xml_parser_create_ns(?string $encoding = null, string $separator = \":\"): XMLParser",
        xml_parser_create_ns,
    )
    .function_static(
        "xml_set_object(XMLParser $parser, object $object): true",
        xml_set_object,
    )
    .deprecated(
        "8.4",
        "provide a proper method callable to xml_set_*_handler() functions",
    )
    .function_static(ELEMENT_HANDLER_SIG, xml_set_element_handler);
    let singles: [(&str, php_vm::ext::NativeFn); 8] = [
        (
            "xml_set_character_data_handler",
            xml_set_character_data_handler,
        ),
        (
            "xml_set_processing_instruction_handler",
            xml_set_processing_instruction_handler,
        ),
        ("xml_set_default_handler", xml_set_default_handler),
        (
            "xml_set_unparsed_entity_decl_handler",
            xml_set_unparsed_entity_decl_handler,
        ),
        (
            "xml_set_notation_decl_handler",
            xml_set_notation_decl_handler,
        ),
        (
            "xml_set_external_entity_ref_handler",
            xml_set_external_entity_ref_handler,
        ),
        (
            "xml_set_start_namespace_decl_handler",
            xml_set_start_namespace_decl_handler,
        ),
        (
            "xml_set_end_namespace_decl_handler",
            xml_set_end_namespace_decl_handler,
        ),
    ];
    for (name, f) in singles {
        m.function(&handler_sig(name), f);
    }
    m.function_static(
        "xml_parse(XMLParser $parser, string $data, bool $is_final = false): int",
        xml_parse,
    )
    .function_static(
        "xml_parse_into_struct(XMLParser $parser, string $data, &$values, &$index = null): int|false",
        xml_parse_into_struct,
    )
    .function_static("xml_get_error_code(XMLParser $parser): int", xml_get_error_code)
    .function_static("xml_error_string(int $error_code): ?string", xml_error_string_fn)
    .function_static(
        "xml_get_current_line_number(XMLParser $parser): int",
        xml_get_current_line_number,
    )
    .function_static(
        "xml_get_current_column_number(XMLParser $parser): int",
        xml_get_current_column_number,
    )
    .function_static(
        "xml_get_current_byte_index(XMLParser $parser): int",
        xml_get_current_byte_index,
    )
    .function_static("xml_parser_free(XMLParser $parser): bool", xml_parser_free)
    .deprecated("8.5", "as it has no effect since PHP 8.0")
    .function_static(
        "xml_parser_set_option(XMLParser $parser, int $option, $value): bool",
        xml_parser_set_option,
    )
    .function_static(
        "xml_parser_get_option(XMLParser $parser, int $option): string|int|bool",
        xml_parser_get_option,
    );
}

/// The stub of `xml_set_element_handler()`. xml.stub.php types the
/// handlers `callable|string|null`; the functions check them themselves (a
/// string may name a method of the parser's object), so the type is
/// reflected but not checked.
const ELEMENT_HANDLER_SIG: &str = "xml_set_element_handler(XMLParser $parser, @unchecked callable|string|null $start_handler, @unchecked callable|string|null $end_handler): true";

/// The stub of a single-handler `xml_set_*_handler()` (see
/// [`ELEMENT_HANDLER_SIG`]).
fn handler_sig(name: &str) -> String {
    format!("{name}(XMLParser $parser, @unchecked callable|string|null $handler): true")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};

    #[test]
    fn handler_parameters_reflect_the_stub_type() {
        for sig in [
            handler_sig("xml_set_default_handler"),
            ELEMENT_HANDLER_SIG.to_string(),
        ] {
            let s = php_vm::ext::parse_signature(&sig);
            for p in &s.params[1..] {
                assert_eq!(
                    p.ty.as_ref()
                        .map(php_vm::types::TypeDecl::to_php_string)
                        .as_deref(),
                    Some("callable|string|null"),
                    "{sig}"
                );
            }
        }
    }

    #[test]
    fn budget_trips_once_over_limit() {
        let b = Budget {
            limit: Some(1000),
            used: std::cell::Cell::new(0),
            exhausted: std::cell::Cell::new(None),
        };
        assert!(b.charge(600));
        assert!(!b.charge(600));
        assert_eq!(b.exhausted.get(), Some(600));
        assert!(!b.charge(1));
        assert_eq!(string_cost(1), 0);
        assert_eq!(string_cost(8), 40);
    }

    #[test]
    fn slots_are_distinct() {
        let mut seen: Vec<usize> = KINDS.iter().map(|k| slot(*k)).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), KINDS.len());
    }

    #[test]
    fn entry_conversion_keeps_order() {
        let mut e = StructEntry::default();
        e.set("tag", StructValue::Str(b"A".to_vec()));
        e.set("type", StructValue::Str(b"open".to_vec()));
        e.set("level", StructValue::Int(1));
        let Owned::Array(a) = entry_value(e).into_owned() else {
            panic!("not an array")
        };
        let keys: Vec<String> = a
            .keys()
            .map(|k| match k.kind() {
                KeyRef::Str(s) => s.to_string_lossy(),
                KeyRef::Int(i) => i.to_string(),
            })
            .collect();
        assert_eq!(keys, ["tag", "type", "level"]);
    }

    #[test]
    fn ref_sink_builds_arrays() {
        let data = PhpRef::new(Value::Array(ZArray::new()));
        let info = PhpRef::new(Value::Array(ZArray::new()));
        let mut sink = RefSink {
            data: Lent::new(data.clone()),
            info: Some(Lent::new(info.clone())),
            budget: Rc::new(Budget {
                limit: None,
                used: std::cell::Cell::new(0),
                exhausted: std::cell::Cell::new(None),
            }),
        };
        let mut e = StructEntry::default();
        e.set("tag", StructValue::Str(b"A".to_vec()));
        e.set("value", StructValue::Str(b"x".to_vec()));
        assert_eq!(sink.push(e), Some(0));
        assert_eq!(sink.append_value(0, b"y"), Some(true));
        sink.mark_complete(0);
        assert!(sink.add_index(b"A", 0));
        assert!(sink.add_index(b"A", 1));
        let Owned::Array(d) = data.get().into_owned() else {
            panic!()
        };
        let Some(Owned::Array(first)) = d.get_int(0).cloned().map(Value::into_owned) else {
            panic!()
        };
        assert!(
            matches!(first.get_str(b"value").map(Value::kind), Some(Kind::Str(s)) if s.as_bytes() == b"xy")
        );
        assert!(
            matches!(first.get_str(b"type").map(Value::kind), Some(Kind::Str(s)) if s.as_bytes() == b"complete")
        );
        let Owned::Array(i) = info.get().into_owned() else {
            panic!()
        };
        assert!(matches!(i.get_str(b"A").map(Value::kind), Some(Kind::Array(l)) if l.len() == 2));
    }
}
