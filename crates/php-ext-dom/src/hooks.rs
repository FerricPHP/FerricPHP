// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Object handlers of the DOM classes (`dom_object_handlers` and the
//! collection handlers of `php_dom.c`).

use std::borrow::Cow;

use php_dom::classes::{find_class, is_subclass, PropInfo};
use php_dom::dispatch::{self, DomObject, PropRead};
use php_dom::lists::Offset;
use php_dom::{DomResult, DomValue, Node};
use php_runtime::{ArrayKey, HashTable, Obj, PropertyPurpose, Value, ZArray, ZStr};
use php_runtime::{Kind, Owned};
use php_vm::ext::{ClassHooks, DimensionCtx, DirectRead, NativeIterator, PropCtx, VmResult};
use php_vm::func::flags;
use php_vm::object::{
    class_of, data, display_name, internal, native_state_holds_values, set_internal,
};
use php_vm::Vm;

use crate::errors::{check, Ctx};
use crate::run;
use crate::state::{
    bind_node_object, dom_object, item_value, node_object, to_dom, to_value, DomIter, DomState,
};

thread_local! {
    /// Class (by address) → built-in DOM class it derives from. A class
    /// lives for its request only, so the map is emptied at every request
    /// startup ([`reset_builtin_cache`]): the next request of a
    /// long-running worker may reuse the address for another class. It
    /// has room for a typical request's classes from the start, so the
    /// first DOM object of a script does not allocate it.
    static BUILTIN: std::cell::RefCell<rustc_hash::FxHashMap<usize, Option<&'static str>>> =
        std::cell::RefCell::new(rustc_hash::FxHashMap::with_capacity_and_hasher(
            64,
            rustc_hash::FxBuildHasher,
        ));
}

/// Empties [`builtin_of_class`]'s cache for a new request.
pub(crate) fn reset_builtin_cache() {
    BUILTIN.with(|m| m.borrow_mut().clear());
}

/// The built-in DOM class a class derives from.
pub(crate) fn builtin_of_class(cls: &std::rc::Rc<php_vm::class::Class>) -> Option<&'static str> {
    let key = std::rc::Rc::as_ptr(cls) as usize;
    if let Some(b) = BUILTIN.with(|m| m.borrow().get(&key).copied()) {
        return b;
    }
    let mut found = None;
    let mut c = Some(cls.clone());
    while let Some(cl) = c.take() {
        let name = display_name(&cl.name).to_string_lossy();
        if let Some(ci) = find_class(&name) {
            if ci.kind == php_dom::classes::ClassKind::Class {
                found = Some(ci.name);
                break;
            }
        }
        c.clone_from(&cl.parent);
    }
    BUILTIN.with(|m| m.borrow_mut().insert(key, found));
    found
}

/// The built-in DOM class an object's class derives from.
pub(crate) fn builtin_of(o: &Obj) -> Option<&'static str> {
    builtin_of_class(class_of(o))
}

/// Whether a built-in class is a node class.
pub(crate) fn is_node_class(b: &str) -> bool {
    b == "DOMNameSpaceNode" || is_subclass(b, "DOMNode") || is_subclass(b, "Dom\\Node")
}

/// The context for errors raised on `o`.
pub(crate) fn obj_ctx(o: &Obj) -> Ctx {
    Ctx {
        class: display_name(&class_of(o).name).to_string_lossy(),
        ..Ctx::default()
    }
}

/// [`check`] for an operation on `o`.
fn check_on<T>(vm: &mut Vm, r: DomResult<T>, o: &Obj) -> VmResult<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) => check(vm, Err(e), Some(&obj_ctx(o))),
    }
}

#[allow(clippy::unnecessary_wraps)] // signature fixed by `ClassHooks::create`
fn create(_vm: &mut Vm, o: &Obj) -> VmResult<()> {
    if crate::state::wrapping() {
        return Ok(());
    }
    let Some(b) = builtin_of(o) else {
        return Ok(());
    };
    let obj = if is_node_class(b) {
        let n = Node::new_unbound(display_name(&class_of(o).name).to_string_lossy(), b);
        bind_node_object(&n, o);
        Some(DomObject::Node(n))
    } else {
        dispatch::instantiate(b)
    };
    set_internal(
        o,
        DomState {
            obj,
            keep: Vec::new(),
        },
    );
    Ok(())
}

fn clone(vm: &mut Vm, old: &Obj, new: &Obj) -> VmResult<()> {
    let Some(d) = dom_object(old) else {
        set_internal(new, DomState::default());
        return Ok(());
    };
    let ctx = obj_ctx(old);
    let r = run::direct(vm, || dispatch::clone_object(&d))?;
    let Some(c) = check(vm, r, Some(&ctx))? else {
        return Ok(());
    };
    let mut keep = Vec::new();
    if let DomObject::Node(n) = &c {
        n.set_class_name(display_name(&class_of(new).name).to_string_lossy());
        bind_node_object(n, new);
        // `dom_object_namespace_node_clone_obj`: the clone also holds the
        // element's object (`GC_ADDREF(parent_intern)`).
        if let Some(p) = n.namespace_parent() {
            keep.push(Value::Object(crate::state::node_object(vm, &p)?));
        }
    }
    set_internal(new, DomState { obj: Some(c), keep });
    Ok(())
}

fn name_str(name: &ZStr) -> Cow<'_, str> {
    String::from_utf8_lossy(name.as_bytes())
}

/// Whether a built-in class is `DOMXPath` / `Dom\XPath`.
pub(crate) fn is_xpath_class(b: &str) -> bool {
    b == "DOMXPath" || b == "Dom\\XPath"
}

/// `DOMException(Invalid State Error)` for an unconstructed object.
pub(crate) fn invalid_state(vm: &mut Vm) -> php_vm::ext::Throw {
    crate::errors::throw(
        vm,
        php_dom::DomError::dom(php_dom::DomExceptionCode::InvalidState),
        None,
    )
    .unwrap_or_else(|| vm.throw("Error", "Invalid State Error"))
}

/// A property of a node whose read cannot fail or report anything
/// ([`Node::read_property_fast`], which says what it checks), or the length
/// of a list or map: the library read alone, without the object's class
/// name for an error and the diagnostics' queue. No PHP code runs in it,
/// so the object's state may stay borrowed.
#[inline]
fn read_fast(o: &Obj, name: &[u8]) -> Option<DomValue> {
    internal::<DomState, _>(o, |s| match s.obj.as_ref()? {
        DomObject::Node(n) => n.read_property_fast(name),
        DomObject::NodeList(l) if name == b"length" => Some(DomValue::Int(l.length())),
        DomObject::NamedNodeMap(m) if name == b"length" => Some(DomValue::Int(m.length())),
        _ => None,
    })
    .flatten()
}

/// The properties [`read_direct`] reads.
const DIRECT_NAMES: [&[u8]; 22] = [
    b"nodeType",
    b"nodeName",
    b"nodeValue",
    b"textContent",
    b"tagName",
    b"data",
    b"value",
    b"name",
    b"localName",
    b"namespaceURI",
    b"parentNode",
    b"parentElement",
    b"firstChild",
    b"lastChild",
    b"previousSibling",
    b"nextSibling",
    b"previousElementSibling",
    b"nextElementSibling",
    b"firstElementChild",
    b"ownerDocument",
    b"documentElement",
    b"length",
];

/// Whether [`Node::read_node_fast`] reads the property `name`.
const fn is_node(name: &[u8]) -> bool {
    matches!(
        name,
        b"parentNode"
            | b"parentElement"
            | b"firstChild"
            | b"lastChild"
            | b"previousSibling"
            | b"nextSibling"
            | b"previousElementSibling"
            | b"nextElementSibling"
            | b"firstElementChild"
            | b"ownerDocument"
    )
}

/// [`read_property`] of the property `DIRECT_NAMES[P]` alone, where that is
/// [`read_fast`]'s.
fn read_direct<const P: usize>(vm: &mut Vm, o: &Obj) -> VmResult<Option<Value>> {
    if const { is_node(DIRECT_NAMES[P]) } {
        let found = internal::<DomState, _>(o, |s| match s.obj.as_ref()? {
            DomObject::Node(n) => n.read_node_fast(const { DIRECT_NAMES[P] }),
            _ => None,
        });
        if let Some(found) = found.flatten() {
            let node = found.map(|n| node_object(vm, &n)).transpose()?;
            return Ok(Some(node.map_or(Value::Null, Value::Object)));
        }
    }
    match read_fast(o, const { DIRECT_NAMES[P] }) {
        Some(v) => to_value(vm, v).map(Some),
        None => Ok(None),
    }
}

/// [`read_direct`] of each name.
const DIRECT_READS: &[(&[u8], DirectRead)] = &[
    (DIRECT_NAMES[0], read_direct::<0>),
    (DIRECT_NAMES[1], read_direct::<1>),
    (DIRECT_NAMES[2], read_direct::<2>),
    (DIRECT_NAMES[3], read_direct::<3>),
    (DIRECT_NAMES[4], read_direct::<4>),
    (DIRECT_NAMES[5], read_direct::<5>),
    (DIRECT_NAMES[6], read_direct::<6>),
    (DIRECT_NAMES[7], read_direct::<7>),
    (DIRECT_NAMES[8], read_direct::<8>),
    (DIRECT_NAMES[9], read_direct::<9>),
    (DIRECT_NAMES[10], read_direct::<10>),
    (DIRECT_NAMES[11], read_direct::<11>),
    (DIRECT_NAMES[12], read_direct::<12>),
    (DIRECT_NAMES[13], read_direct::<13>),
    (DIRECT_NAMES[14], read_direct::<14>),
    (DIRECT_NAMES[15], read_direct::<15>),
    (DIRECT_NAMES[16], read_direct::<16>),
    (DIRECT_NAMES[17], read_direct::<17>),
    (DIRECT_NAMES[18], read_direct::<18>),
    (DIRECT_NAMES[19], read_direct::<19>),
    (DIRECT_NAMES[20], read_direct::<20>),
    (DIRECT_NAMES[21], read_direct::<21>),
];

fn read_property(vm: &mut Vm, o: &Obj, name: &ZStr) -> VmResult<Option<Value>> {
    if let Some(v) = read_fast(o, name.as_bytes()) {
        return to_value(vm, v).map(Some);
    }
    let Some(d) = dom_object(o) else {
        if builtin_of(o).is_some_and(is_xpath_class) {
            match name.as_bytes() {
                b"registerNodeNamespaces" => return Ok(Some(Value::Bool(true))),
                b"document" => return Err(invalid_state(vm)),
                _ => {}
            }
        }
        return Ok(None);
    };
    let n = name_str(name);
    let r = run::direct(vm, || dispatch::read_property(&d, &n))?;
    match check_on(vm, r, o)? {
        Some(PropRead::Value(v)) => property_value(vm, o, &n, v).map(Some),
        Some(PropRead::Uninit) | None => Ok(Some(Value::Null)),
        Some(PropRead::NotHandled) => Ok(None),
    }
}

/// The value `v` of the property `name` of `o`. A document's
/// `Dom\Implementation`, `children` and `classList` are made once and cached in
/// a property slot (`dom_modern_document_implementation_read`,
/// `dom_parent_node_children_read`, `dom_element_class_list_read`): the object
/// keeps them alive (and releases them before its own handle).
fn property_value(vm: &mut Vm, o: &Obj, name: &str, v: DomValue) -> VmResult<Value> {
    let children = matches!(&v, DomValue::NodeList(_)) && name == "children";
    let cached = children
        || matches!(&v, DomValue::TokenList(_))
        || matches!(&v, DomValue::Implementation(i) if i.modern);
    let v = to_value(vm, v)?;
    // "Handle cycles for potential TMPVARs": the collection holds `o`, which
    // may be a temporary. (C asks the reference count of `o` first; the VM's
    // own handles count here, so each new collection is a possible root.)
    if cached && keep_cached(o, &v) && children {
        php_vm::gc::possible_root(&v);
    }
    Ok(v)
}

/// Keeps `v` with `o`; whether it was not yet.
fn keep_cached(o: &Obj, v: &Value) -> bool {
    let Kind::Object(io) = v.kind() else {
        return false;
    };
    internal::<DomState, _>(o, |s| {
        let held = s
            .keep
            .iter()
            .any(|k| matches!(k.kind(), Kind::Object(x) if Obj::ptr_eq(x, io)));
        if !held {
            s.keep.push(v.clone());
            native_state_holds_values(o);
        }
        !held
    })
    .unwrap_or(false)
}

/// The declaration of a DOM property (searching the built-in ancestors).
fn find_prop(class: &str, name: &str) -> Option<(&'static str, &'static PropInfo)> {
    let mut cur = find_class(class);
    while let Some(c) = cur {
        if let Some(p) = c.properties.iter().find(|p| p.name == name) {
            return Some((c.name, p));
        }
        cur = c.parent.and_then(find_class);
    }
    None
}

/// `zend_zval_type_name`-style name for messages.
fn type_name(v: &Value) -> String {
    match v.kind() {
        Kind::Undef | Kind::Null => "null".into(),
        Kind::Bool(_) => "bool".into(),
        Kind::Int(_) => "int".into(),
        Kind::Float(_) => "float".into(),
        Kind::Str(_) => "string".into(),
        Kind::Array(_) => "array".into(),
        Kind::Object(o) => display_name(&class_of(o).name).to_string_lossy(),
        Kind::Resource(_) => "resource".into(),
        Kind::Reference(r) => type_name(&r.get()),
    }
}

/// `zend_verify_property_type` for the DOM property types.
fn coerce(vm: &mut Vm, v: &Value, ty: &str, decl: &str, name: &str) -> VmResult<Value> {
    let v = v.deref();
    let nullable = ty.starts_with('?') || ty.contains("null") || ty == "mixed";
    let base = ty.trim_start_matches('?');
    let fail = |vm: &mut Vm, v: &Value| {
        vm.throw(
            "TypeError",
            &format!(
                "Cannot assign {} to property {decl}::${name} of type {ty}",
                type_name(v)
            ),
        )
    };
    if v.is_null() {
        return if nullable {
            Ok(Value::Null)
        } else {
            Err(fail(vm, &v))
        };
    }
    match base {
        "mixed" => Ok(v),
        "string" => match v.kind() {
            Kind::Array(_) | Kind::Resource(_) => Err(fail(vm, &v)),
            Kind::Object(o) => {
                if class_of(o).magic.to_string.is_some() {
                    Ok(Value::Str(vm.value_to_string(&v)?))
                } else {
                    Err(fail(vm, &v))
                }
            }
            _ => Ok(Value::Str(vm.value_to_string(&v)?)),
        },
        "bool" => match v.kind() {
            Kind::Array(_) | Kind::Object(_) | Kind::Resource(_) => Err(fail(vm, &v)),
            _ => Ok(Value::Bool(vm.value_to_bool(&v)?)),
        },
        "int" => match v.kind() {
            Kind::Int(_) => Ok(v),
            Kind::Bool(b) => Ok(Value::Int(i64::from(*b))),
            Kind::Float(_) | Kind::Str(_) => match vm.parse_long_weak(&v)? {
                Some(i) => Ok(Value::Int(i)),
                None => Err(fail(vm, &v)),
            },
            _ => Err(fail(vm, &v)),
        },
        cls => match v.kind() {
            Kind::Object(o) => {
                let ok = vm
                    .find_class(cls.as_bytes())
                    .is_some_and(|c| class_of(o).is_subclass_of(&c));
                if ok {
                    Ok(v)
                } else {
                    Err(fail(vm, &v))
                }
            }
            _ => Err(fail(vm, &v)),
        },
    }
}

fn write_property(vm: &mut Vm, o: &Obj, name: &ZStr, v: &Value) -> VmResult<bool> {
    let Some(d) = dom_object(o) else {
        return Ok(false);
    };
    let n = name_str(name);
    if !dispatch::is_handled_property(&d, &n) {
        return Ok(false);
    }
    let builtin = d.builtin_class();
    let value = match find_prop(builtin, &n) {
        Some((_, p)) if p.set_visibility.is_some() || p.readonly => {
            // `private(set)`: the VM raises the visibility error, but in a
            // scope that may write it (`ReflectionProperty::setRawValue()`).
            let pi = class_of(o).prop_map.get(name).cloned();
            if pi.is_some_and(|pi| vm.has_set_access(&pi)) {
                let class = display_name(&class_of(o).name).to_string_lossy();
                return Err(vm.throw(
                    "Error",
                    &format!("Cannot modify readonly property {class}::${n}"),
                ));
            }
            return Ok(false);
        }
        Some((decl, p)) => coerce(vm, v, p.ty.unwrap_or("mixed"), decl, &n)?,
        None => v.deref(),
    };
    let dv = to_dom(vm, &value);
    // innerHTML/outerHTML setters parse markup (entities may load files).
    let r = if matches!(&*n, "innerHTML" | "outerHTML") {
        run::lib(vm, || dispatch::write_property(&d, &n, &dv))?
    } else {
        run::direct(vm, || dispatch::write_property(&d, &n, &dv))?
    };
    check_on(vm, r, o)?;
    Ok(true)
}

fn has_property(vm: &mut Vm, o: &Obj, name: &ZStr, check_empty: bool) -> VmResult<Option<bool>> {
    let Some(d) = dom_object(o) else {
        return Ok(None);
    };
    let n = name_str(name);
    if !dispatch::is_handled_property(&d, &n) {
        return Ok(None);
    }
    if vm.property_context() == PropCtx::Exists {
        return Ok(Some(true));
    }
    let r = run::direct(vm, || dispatch::read_property(&d, &n))?;
    let v = match check_on(vm, r, o)? {
        Some(PropRead::Value(v)) => property_value(vm, o, &n, v)?,
        Some(PropRead::NotHandled) => return Ok(None),
        _ => return Ok(Some(false)),
    };
    // The hook answers "set" (isset) or "not empty" (empty()).
    if check_empty {
        Ok(Some(vm.value_to_bool(&v)?))
    } else {
        Ok(Some(!v.is_null()))
    }
}

fn unset_property(vm: &mut Vm, o: &Obj, name: &ZStr) -> VmResult<bool> {
    let Some(d) = dom_object(o) else {
        return Ok(false);
    };
    let n = name_str(name);
    if !dispatch::is_handled_property(&d, &n) {
        return Ok(false);
    }
    Err(vm.throw(
        "Error",
        &format!(
            "Cannot unset {}::${n}",
            display_name(&class_of(o).name).to_string_lossy()
        ),
    ))
}

/// `"\0Class\0name"` / `"\0*\0name"` / `"name"`.
fn mangle(fl: u32, class: &ZStr, name: &ZStr) -> ZStr {
    let mut v = Vec::new();
    if fl & flags::PRIVATE != 0 {
        v.push(0);
        v.extend_from_slice(class.as_bytes());
        v.push(0);
    } else if fl & flags::PROTECTED != 0 {
        v.extend_from_slice(b"\0*\0");
    } else {
        return name.clone();
    }
    v.extend_from_slice(name.as_bytes());
    ZStr::from(v)
}

/// `zend_std_get_properties`: initialized declared properties followed by
/// dynamic ones.
fn std_properties(o: &Obj) -> HashTable {
    let cls = class_of(o).clone();
    let d = data(o);
    let mut t = HashTable::new();
    {
        let slots = d.slots.borrow();
        for pi in &cls.props {
            if pi.flags & flags::STATIC != 0 || pi.is_virtual() {
                continue;
            }
            if let Some(v) = slots.get(pi.slot as usize).and_then(Value::as_opt) {
                t.insert(
                    ArrayKey::Str(mangle(pi.flags, &pi.class, &pi.name)),
                    v.clone(),
                );
            }
        }
    }
    if let Some(dynp) = d.dynamic.borrow().as_deref() {
        for (k, v) in dynp {
            t.insert(k.clone(), v.clone());
        }
    }
    t
}

/// `dom_get_debug_info`.
fn properties_for(vm: &mut Vm, o: &Obj, purpose: PropertyPurpose) -> VmResult<Option<ZArray>> {
    if purpose != PropertyPurpose::Debug || class_of(o).magic.debug_info.is_some() {
        return Ok(None);
    }
    let Some(d) = dom_object(o) else {
        if builtin_of(o).is_some_and(is_xpath_class) {
            let mut t = std_properties(o);
            t.insert(
                ArrayKey::Str(ZStr::from("registerNodeNamespaces")),
                Value::Bool(true),
            );
            // Reading `document` failed: the dump throws afterwards.
            let e = invalid_state(vm);
            php_vm::ext::defer_handler_throw(e);
            return Ok(Some(ZArray::from_table(t)));
        }
        return Ok(None);
    };
    let mut t = std_properties(o);
    let (items, pending) = run::direct(vm, || dispatch::debug_info_checked(&d))?;
    // (The length of a list read there may have been the end of an item.)
    vm.run_released_destructors()?;
    for (name, v) in items {
        let v = property_value(vm, o, name, v)?;
        t.insert(ArrayKey::Str(ZStr::from(name)), v);
    }
    if let Some(e) = pending {
        let ctx = obj_ctx(o);
        if let Some(t) = crate::errors::throw(vm, e, Some(&ctx)) {
            php_vm::ext::defer_handler_throw(t);
        }
    }
    Ok(Some(ZArray::from_table(t)))
}

/// `E_WARNING`.
const E_WARNING: i64 = 2;

fn to_offset(vm: &mut Vm, v: &Value) -> VmResult<Offset> {
    Ok(match v.deref().into_owned() {
        Owned::Resource(r) => {
            let id = r.handle();
            vm.raise(
                E_WARNING,
                &format!("Resource ID#{id} used as offset, casting to integer ({id})"),
            )?;
            Offset::Int(id)
        }
        Owned::Int(i) => Offset::Int(i),
        Owned::Float(f) => Offset::Float(f),
        Owned::Str(s) => Offset::Str(s.as_bytes().to_vec()),
        Owned::Undef | Owned::Null => Offset::Null,
        Owned::Bool(b) => Offset::Bool(b),
        Owned::Array(a) => Offset::Array(!a.is_empty()),
        other => Offset::Other(type_name(&Value::from(other))),
    })
}

fn read_dimension(vm: &mut Vm, o: &Obj, k: &Value) -> VmResult<Option<Value>> {
    let Some(d) = dom_object(o) else {
        return Ok(None);
    };
    if matches!(
        vm.dimension_context(),
        DimensionCtx::Append | DimensionCtx::AppendRw
    ) {
        let class = display_name(&class_of(o).name).to_string_lossy();
        let msg = if d.builtin_class().starts_with("Dom\\") {
            format!("Cannot append to {class}")
        } else {
            format!("Cannot access {class} without offset")
        };
        return Err(vm.throw("Error", &msg));
    }
    let off = to_offset(vm, k)?;
    let r = run::direct(vm, || dispatch::offset_get(&d, &off))?;
    match check_on(vm, r, o)? {
        Some(v) => Ok(Some(item_value(vm, &d, v)?)),
        None => Ok(Some(Value::Null)),
    }
}

fn has_dimension(vm: &mut Vm, o: &Obj, k: &Value, check_empty: bool) -> VmResult<Option<bool>> {
    let Some(d) = dom_object(o) else {
        return Ok(None);
    };
    let off = to_offset(vm, k)?;
    if check_empty
        && matches!(d, DomObject::TokenList(_))
        && !matches!(off, Offset::Other(_) | Offset::Array(_))
    {
        // Tokens are strings ("0" is empty): perform an actual read.
        let r = run::direct(vm, || dispatch::offset_get(&d, &off))?;
        let v = check_on(vm, r, o)?.unwrap_or(DomValue::Null);
        let v = to_value(vm, v)?;
        return Ok(Some(vm.value_to_bool(&v)?));
    }
    let r = run::direct(vm, || dispatch::offset_exists(&d, &off))?;
    Ok(Some(check_on(vm, r, o)?.unwrap_or(false)))
}

#[allow(clippy::unnecessary_wraps)] // signature fixed by `ClassHooks::count`
fn count(_vm: &mut Vm, o: &Obj) -> VmResult<Option<i64>> {
    Ok(dom_object(o).and_then(|d| dispatch::count(&d)))
}

fn get_iterator(vm: &mut Vm, o: &Obj, by_ref: bool) -> VmResult<Box<dyn NativeIterator>> {
    if by_ref {
        return Err(vm.throw(
            "Error",
            "An iterator cannot be used with foreach by reference",
        ));
    }
    let mut it = new_iter(dom_object(o), Some(o.clone()));
    it.ensure(vm)?;
    Ok(Box::new(it))
}

/// An iterator over a collection object (`php_dom_get_iterator`, or
/// `dom_token_list_get_iterator` for a token list); `owner` is the
/// collection's PHP object, which the iterator keeps alive.
pub(crate) fn new_iter(d: Option<DomObject>, owner: Option<Obj>) -> DomIter {
    let tokens = matches!(d, Some(DomObject::TokenList(_)));
    DomIter {
        _owner: owner,
        source: d,
        handle: None,
        cur: None,
        started: false,
        moved: false,
        tokens,
    }
}

/// Handlers of every DOM class.
pub(crate) fn object_hooks() -> ClassHooks {
    ClassHooks {
        create: Some(create),
        clone: Some(clone),
        properties_for: Some(properties_for),
        read_property: Some(read_property),
        direct_reads: Some(DIRECT_READS),
        write_property: Some(write_property),
        has_property: Some(has_property),
        unset_property: Some(unset_property),
        ..ClassHooks::default()
    }
}

/// Handlers of the collection classes (node lists, maps, token lists).
pub(crate) fn collection_hooks() -> ClassHooks {
    ClassHooks {
        read_dimension: Some(read_dimension),
        has_dimension: Some(has_dimension),
        count: Some(count),
        get_iterator: Some(get_iterator),
        ..object_hooks()
    }
}
