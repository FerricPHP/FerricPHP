// Derived from php-src ext/standard/var_unserializer.re. Similarity metric to original: 8%
//   Copyright © The PHP Group and Contributors. Author: Sascha Schumann <sascha@schumann.cx>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `unserialize()` of a text nothing has to be said about: its values are
//! built where they stay, without a `var_hash`.
//!
//! php-src's `var_hash` can be seen by user code that runs meanwhile without
//! the serialize lock (an error handler, `Serializable::unserialize()`):
//! an `unserialize()` there joins it. So this parser reports nothing and
//! runs no such code. Where php-src would (a deprecation, a type error, a
//! malformed text, any warning), it gives up instead: [`Direct::parse`]
//! frees what it made and [`Unserializer`](super::Unserializer) reads the
//! text again from its start. Nobody can tell:
//!
//! - The objects made are freed in the reverse order, without destructors, so
//!   that the second reading gets the same handles in the same order.
//! - What ran under the lock (autoloaders, the expressions of an enum's
//!   cases) does not run again: a class that was loaded is found, and what
//!   else came of asking is handed on ([`Answers`]).

use super::{
    has_custom_unserializer, locked, mark_destructed, not_serializable, stays_below_limit,
    valid_class_name, without_root_recording, Cursor, Dtor, Place, Unserializer, INCOMPLETE_CLASS,
    MAGIC_MEMBER,
};
use crate::class::{cflags, Class, PropInfo};
use crate::func::flags;
use crate::object;
use crate::types::TypeDecl;
use crate::vm::{Throw, Vm};
use php_runtime::numeric::{handle_numeric_str, strtod};
use php_runtime::{ArrayKey, HashTable, Kind, Obj, PhpRef, Value, ZArray, ZStr};
use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

/// What came of asking for a class (or an enum's case) that is not simply
/// there.
pub(super) enum Answer {
    /// No loader has it.
    Missing,
    /// [`Answer::Missing`], and no `unserialize_callback_func` was set then.
    Incomplete,
    /// The exception thrown meanwhile.
    Threw(Throw),
}

/// The answers by the offset of the class's name, in the order of the text.
pub(super) type Answers = Vec<(usize, Answer)>;

/// The deepest nesting taken.
const MAX_DEPTH: usize = 256;
/// How many classes are remembered by the place of their name.
const MAX_KNOWN: usize = 32;

/// Reads the scalars of a serialized text in their usual, in-range forms:
/// `None` for anything else.
pub(super) struct Scalars<'a> {
    pub(super) data: &'a [u8],
    pub(super) pos: usize,
}

impl<'a> Scalars<'a> {
    #[inline]
    fn at(&self, i: usize) -> u8 {
        self.data.get(i).copied().unwrap_or(0)
    }

    /// `[+-]? [0-9]+ ";"` of at most 18 digits.
    pub(super) fn int(&mut self) -> Option<i64> {
        let mut j = self.pos;
        let neg = self.at(j) == b'-';
        if matches!(self.at(j), b'+' | b'-') {
            j += 1;
        }
        let start = j;
        let mut v: i64 = 0;
        loop {
            let d = self.at(j).wrapping_sub(b'0');
            if d > 9 {
                break;
            }
            if j - start == 18 {
                return None;
            }
            v = v * 10 + i64::from(d);
            j += 1;
        }
        if j == start || self.at(j) != b';' {
            return None;
        }
        self.pos = j + 1;
        Some(if neg { -v } else { v })
    }

    /// `uiv` of at most nine digits.
    #[inline]
    fn number(&mut self) -> Option<usize> {
        let (start, mut j, mut n) = (self.pos, self.pos, 0);
        loop {
            let d = self.at(j).wrapping_sub(b'0');
            if d > 9 {
                break;
            }
            if j - start == 9 {
                return None;
            }
            n = n * 10 + usize::from(d);
            j += 1;
        }
        self.pos = j;
        (j > start).then_some(n)
    }

    /// `uiv ":" ["]`, that many bytes, `["]`, then `end`: where the bytes are.
    #[inline]
    fn quoted(&mut self, end: u8) -> Option<Range<usize>> {
        let n = self.number()?;
        if self.at(self.pos) != b':' || self.at(self.pos + 1) != b'"' {
            return None;
        }
        let body = self.pos + 2;
        let close = body + n;
        if self.at(close) != b'"' || self.at(close + 1) != end {
            return None;
        }
        self.pos = close + 2;
        Some(body..close)
    }

    /// The payload of an `s:` entry.
    #[inline]
    pub(super) fn string(&mut self) -> Option<&'a [u8]> {
        let at = self.quoted(b';')?;
        self.data.get(at)
    }

    /// `uiv ":" "{"`: how many elements follow, no more than fit.
    fn count(&mut self) -> Option<usize> {
        let n = self.number()?;
        if self.at(self.pos) != b':' || self.at(self.pos + 1) != b'{' {
            return None;
        }
        self.pos += 2;
        (n <= self.data.len().saturating_sub(self.pos) / 2).then_some(n)
    }

    /// The `"}"` after the last element.
    #[inline]
    fn close(&mut self) -> Option<()> {
        if self.at(self.pos) != b'}' {
            return None;
        }
        self.pos += 1;
        Some(())
    }

    fn key(&mut self) -> Option<ArrayKey> {
        if self.at(self.pos + 1) != b':' {
            return None;
        }
        let tag = self.at(self.pos);
        self.pos += 2;
        match tag {
            b'i' => self.int().map(ArrayKey::Int),
            b's' => {
                let b = self.string()?;
                Some(match handle_numeric_str(b) {
                    Some(i) => ArrayKey::Int(i),
                    None => ArrayKey::Str(ZStr::from(b)),
                })
            }
            _ => None,
        }
    }

    /// The name of a property (`convert_to_string()` of an integer).
    fn name(&mut self) -> Option<Cow<'a, [u8]>> {
        if self.at(self.pos + 1) != b':' {
            return None;
        }
        let tag = self.at(self.pos);
        self.pos += 2;
        match tag {
            b's' => self.string().map(Cow::Borrowed),
            b'i' => Some(Cow::Owned(self.int()?.to_string().into_bytes())),
            _ => None,
        }
    }

    /// `N;`, `b:`, `i:`, `d:` and `s:`.
    #[inline]
    pub(super) fn scalar(&mut self) -> Option<Value> {
        let start = self.pos;
        let tag = self.at(start);
        if tag == b'N' {
            if self.at(start + 1) != b';' {
                return None;
            }
            self.pos = start + 2;
            return Some(Value::Null);
        }
        if self.at(start + 1) != b':' {
            return None;
        }
        self.pos = start + 2;
        match tag {
            b'i' => self.int().map(Value::Int),
            b'b' => {
                let c = self.at(start + 2);
                if !matches!(c, b'0' | b'1') || self.at(start + 3) != b';' {
                    return None;
                }
                self.pos = start + 4;
                Some(Value::Bool(c == b'1'))
            }
            b'd' => {
                let cur = Cursor {
                    data: self.data,
                    pos: 0,
                };
                let end = cur.float_end(start + 2)?;
                if self.at(end) != b';' {
                    return None;
                }
                self.pos = end + 1;
                Some(Value::Float(strtod(&self.data[start + 2..end]).0))
            }
            b's' => {
                let b = self.string()?;
                Some(Value::Str(match b {
                    [] => ZStr::empty(),
                    [c] => ZStr::from_byte(*c),
                    _ => ZStr::from(b),
                }))
            }
            _ => None,
        }
    }

    /// The numbers the `R:` entries of the text ask for, in ascending order;
    /// `None` when it has other entries than [`Direct`] reads.
    fn references(data: &'a [u8]) -> Option<Vec<u32>> {
        let mut found = Vec::new();
        if php_stdstr::search::memnstr(data, b"R:").is_none() {
            return Some(found);
        }
        let mut t = Scalars { data, pos: 0 };
        while t.pos < data.len() {
            let tag = data[t.pos];
            if tag == b'}' {
                t.pos += 1;
                continue;
            }
            t.pos += 2;
            match tag {
                b'N' => {}
                b's' | b'E' => {
                    t.quoted(b';')?;
                }
                b'a' => {
                    t.count()?;
                }
                b'O' => {
                    t.quoted(b':')?;
                    t.count()?;
                }
                b'i' | b'b' | b'd' | b'r' => {
                    t.pos += data.get(t.pos..)?.iter().position(|&c| c == b';')? + 1;
                }
                b'R' => {
                    let n = u32::try_from(t.number()?).ok()?;
                    if found.last() != Some(&n) {
                        found.push(n);
                    }
                    t.pos += 1;
                }
                _ => return None,
            }
        }
        found.sort_unstable();
        found.dedup();
        Some(found)
    }
}

/// How the objects of a class are filled.
#[derive(Clone, Copy, PartialEq)]
enum Fill {
    /// `__unserialize()` gets the elements.
    Method,
    /// `stdClass`: every property is dynamic.
    Std,
    /// The properties are set, then `__wakeup()` runs if there is one.
    Props { wakeup: bool },
    /// `__PHP_Incomplete_Class`.
    Incomplete,
}

pub(super) struct Direct<'a, 'o> {
    text: Scalars<'a>,
    /// The allowed classes in lower case (`None`: all).
    allowed: Option<&'o HashSet<Vec<u8>>>,
    /// How much deeper the values may nest.
    left: usize,
    /// How many values the `var_hash` would have.
    values: u32,
    /// The numbers `R:` asks for, and the references made for the first of
    /// them, whose values have been met.
    wanted: Vec<u32>,
    cells: Vec<PhpRef>,
    /// The number after those (0: none).
    next_cell: u32,
    /// The reference for the value about to be read: a container sets it
    /// before its elements are read, since they may ask for it.
    open: Option<PhpRef>,
    /// The objects made, with their numbers, in order.
    made: Vec<(u32, Obj)>,
    /// The cases of enums likewise.
    cases: Vec<(u32, Obj)>,
    /// Classes met, with a place where the text names each.
    known: Vec<(Range<usize>, Rc<Class>, Fill)>,
    delayed: Vec<Dtor>,
    /// Values that had no place any more when the parser gave up.
    wreck: Vec<Value>,
    answers: Answers,
}

impl<'a, 'o> Direct<'a, 'o> {
    /// The value of the whole of `data` and the calls that are due, or, when
    /// [`Unserializer`] has to read it, the answers it needs for that.
    /// Outside of any `unserialize()` whose `var_hash` this one would share.
    pub(super) fn parse(
        vm: &mut Vm,
        data: &'a [u8],
        allowed: Option<&'o HashSet<Vec<u8>>>,
        max_depth: i64,
    ) -> Result<(Value, Vec<Dtor>), Answers> {
        let Some(wanted) = Scalars::references(data) else {
            return Err(Answers::new());
        };
        let left = match usize::try_from(max_depth) {
            Ok(n) if n > 0 => n.min(MAX_DEPTH),
            _ => MAX_DEPTH,
        };
        let mut d = Direct {
            text: Scalars { data, pos: 0 },
            allowed,
            left,
            values: 0,
            next_cell: wanted.first().copied().unwrap_or(0),
            wanted,
            cells: Vec::new(),
            open: None,
            made: Vec::new(),
            cases: Vec::new(),
            known: Vec::new(),
            delayed: Vec::new(),
            wreck: Vec::new(),
            answers: Answers::new(),
        };
        match d.value(vm) {
            Some(v) if d.text.pos == data.len() && !php_memlimit::is_pending() => {
                if !d.cells.is_empty() {
                    // (The parser's own handles: no roots.)
                    without_root_recording(|| d.cells.clear());
                }
                Ok((v, std::mem::take(&mut d.delayed)))
            }
            v => {
                d.wreck.extend(v);
                Err(d.give_up())
            }
        }
    }

    /// Frees everything, the objects last and the newest first: the next
    /// ones get their handles in the order they had them.
    #[cold]
    #[inline(never)]
    fn give_up(self) -> Answers {
        let Direct {
            mut made,
            cells,
            open,
            delayed,
            wreck,
            answers,
            ..
        } = self;
        without_root_recording(|| {
            for (_, o) in &made {
                mark_destructed(o);
            }
            for c in &cells {
                c.set(Value::Null);
            }
            drop((cells, open, delayed, wreck));
            for (_, o) in &made {
                let d = object::data(o);
                for v in d.slots.borrow_mut().iter_mut() {
                    *v = Value::UNDEF;
                }
                let dynamic = d.dynamic.borrow_mut().take();
                drop(dynamic);
            }
            while let Some(o) = made.pop() {
                drop(o);
            }
        });
        answers
    }

    #[inline]
    fn value(&mut self, vm: &mut Vm) -> Option<Value> {
        let tag = self.text.at(self.text.pos);
        if tag == b'R' {
            return self.reference();
        }
        self.values += 1;
        if self.values == self.next_cell {
            return self.in_cell(vm, tag);
        }
        self.tagged(vm, tag)
    }

    #[inline]
    fn tagged(&mut self, vm: &mut Vm, tag: u8) -> Option<Value> {
        match tag {
            b'a' => self.array(vm),
            b'O' => self.object(vm),
            b'E' => self.case(vm),
            b'r' => self.same_object(),
            _ => self.text.scalar(),
        }
    }

    /// The value an `R:` asks for, in the reference both will hold.
    #[inline(never)]
    fn in_cell(&mut self, vm: &mut Vm, tag: u8) -> Option<Value> {
        let cell = PhpRef::new(Value::Null);
        self.cells.push(cell.clone());
        self.next_cell = self.wanted.get(self.cells.len()).copied().unwrap_or(0);
        self.open = Some(cell.clone());
        let v = self.tagged(vm, tag)?;
        self.open = None;
        cell.set(v);
        Some(Value::Reference(cell))
    }

    /// `"R:" uiv ";"`, which has no number of its own.
    #[inline(never)]
    fn reference(&mut self) -> Option<Value> {
        self.text.pos += 1;
        let n = self.back_number()?;
        // Mostly the last one made.
        let last = self.cells.len().checked_sub(1)?;
        let i = if self.wanted[last] == n {
            last
        } else {
            self.wanted.binary_search(&n).ok()?
        };
        self.cells.get(i).cloned().map(Value::Reference)
    }

    /// `"r:" uiv ";"`. (One that asks for another `r:` is not found: php-src
    /// writes the object's own number.)
    #[inline(never)]
    fn same_object(&mut self) -> Option<Value> {
        self.text.pos += 1;
        let n = self.back_number()?;
        [&self.made, &self.cases].into_iter().find_map(|list| {
            let i = list.binary_search_by_key(&n, |(n, _)| *n).ok()?;
            Some(Value::Object(list[i].1.clone()))
        })
    }

    /// `":" uiv ";"` of `R:` and `r:`.
    fn back_number(&mut self) -> Option<u32> {
        if self.text.at(self.text.pos) != b':' {
            return None;
        }
        self.text.pos += 1;
        let n = self.text.number()?;
        if self.text.at(self.text.pos) != b';' {
            return None;
        }
        self.text.pos += 1;
        u32::try_from(n).ok()
    }

    #[inline(never)]
    fn array(&mut self, vm: &mut Vm) -> Option<Value> {
        let cell = self.open.take();
        if self.text.at(self.text.pos + 1) != b':' {
            return None;
        }
        self.text.pos += 2;
        let n = self.text.count()?;
        if n == 0 {
            self.text.close()?;
            return Some(Value::Array(ZArray::new()));
        }
        if let Some(c) = cell {
            c.set(Value::Array(ZArray::new()));
            // (The parser's own handle: no root.)
            Value::Reference(c).drop_nogc();
        }
        self.elements(vm, n)
            .map(|t| Value::Array(ZArray::from_table(t)))
    }

    /// `process_nested_array_data()`.
    #[inline]
    fn elements(&mut self, vm: &mut Vm, n: usize) -> Option<HashTable> {
        self.left = self.left.checked_sub(1)?;
        let mut t = HashTable::with_capacity_mixed(n);
        if self.fill(vm, &mut t, n).is_none() {
            self.wreck.push(Value::Array(ZArray::from_table(t)));
            return None;
        }
        self.left += 1;
        Some(t)
    }

    #[inline]
    fn fill(&mut self, vm: &mut Vm, t: &mut HashTable, n: usize) -> Option<()> {
        for _ in 0..n {
            let key = self.text.key()?;
            let v = self.value(vm)?;
            if let Some(old) = t.insert(key, v) {
                self.wreck.push(old);
                return None;
            }
            // Over `memory_limit`: the fatal error is reported where
            // php-src does.
            if php_memlimit::is_pending() {
                return None;
            }
        }
        self.text.close()
    }

    /// `object ":" uiv ":" ["]` and `object_common()`.
    #[inline(never)]
    fn object(&mut self, vm: &mut Vm) -> Option<Value> {
        let number = self.values;
        let cell = self.open.take();
        if self.text.at(self.text.pos + 1) != b':' {
            return None;
        }
        self.text.pos += 2;
        let name = self.text.quoted(b':')?;
        let (cls, fill) = self.class(vm, name.clone())?;
        let n = self.text.count()?;
        let o = vm.instantiate(&cls).ok()?;
        self.made.push((number, o.clone()));
        if let Some(c) = cell {
            c.set(Value::Object(o.clone()));
            // (The parser's own handle: no root.)
            Value::Reference(c).drop_nogc();
        }
        if !matches!(fill, Fill::Method) {
            object::note_property_table(object::data(&o));
        }
        match fill {
            Fill::Method => {
                let data = self.elements(vm, n)?;
                let data = Value::Array(ZArray::from_table(data));
                self.delayed.push(Dtor::Unserialize(o.clone(), data));
            }
            Fill::Std if n > 0 => self.std_props(vm, &o, n)?,
            Fill::Std => self.text.close()?,
            Fill::Props { .. } | Fill::Incomplete => {
                if fill == Fill::Incomplete {
                    let name = Value::Str(ZStr::from(&self.text.data[name]));
                    vm.write_dynamic_prop(&o, ZStr::from(MAGIC_MEMBER), name);
                }
                self.left = self.left.checked_sub(1)?;
                self.props(vm, &o, &cls, n)?;
                self.left += 1;
                self.text.close()?;
                if fill == (Fill::Props { wakeup: true }) {
                    self.delayed.push(Dtor::Wakeup(o.clone()));
                }
            }
        }
        Some(Value::Object(o))
    }

    /// The class the text names at `at`, if its objects can be made without
    /// a word.
    fn class(&mut self, vm: &mut Vm, at: Range<usize>) -> Option<(Rc<Class>, Fill)> {
        let name = &self.text.data[at.clone()];
        if let Some((_, c, fill)) = self
            .known
            .iter()
            .find(|(k, ..)| self.text.data[k.clone()] == *name)
        {
            return Some((c.clone(), *fill));
        }
        if matches!(name.first(), None | Some(0 | b'\\')) || !valid_class_name(name) {
            return None;
        }
        let lower = name.to_ascii_lowercase();
        let found = if self.allowed.is_some_and(|a| !a.contains(&lower)) {
            None
        } else {
            match vm
                .find_class(&lower)
                .filter(|c| c.flags & cflags::ANON == 0)
            {
                Some(c) => Some(c),
                None => self.ask(vm, at.start, &ZStr::from(name), true)?,
            }
        };
        let Some(cls) = found else {
            let c = vm.find_class(INCOMPLETE_CLASS.as_bytes())?;
            return Some((c, Fill::Incomplete));
        };
        let method = cls.magic.unserialize.is_some();
        if cls.flags & crate::props::NOT_INSTANTIABLE != 0
            || cls.awaits_update()
            || not_serializable(&cls)
            || (!method && has_custom_unserializer(&cls))
        {
            return None;
        }
        let fill = if method {
            Fill::Method
        } else if cls.lc_name.as_bytes() == b"stdclass" {
            Fill::Std
        } else {
            Fill::Props {
                wakeup: cls.magic.wakeup.is_some(),
            }
        };
        if self.known.len() < MAX_KNOWN {
            self.known.push((at, cls.clone(), fill));
        }
        Some((cls, fill))
    }

    /// Asks the class loaders for `name`, which the text has at `at`:
    /// `Some(None)` for an object that will be incomplete.
    #[cold]
    #[inline(never)]
    #[allow(clippy::option_option)] // the outer one gives up, as everywhere here
    fn ask(
        &mut self,
        vm: &mut Vm,
        at: usize,
        name: &ZStr,
        object: bool,
    ) -> Option<Option<Rc<Class>>> {
        let answer = match locked(|| vm.lookup_class(name)) {
            // (What the loader left in memory counts.)
            Ok(Some(c)) => return stays_below_limit(self.text.data.len()).then_some(Some(c)),
            Ok(None) => {
                let callback = vm.ini_string("unserialize_callback_func");
                if object && callback.is_none_or(|f| f.is_empty()) {
                    self.answers.push((at, Answer::Incomplete));
                    return Some(None);
                }
                Answer::Missing
            }
            Err(t) => Answer::Threw(t),
        };
        self.answers.push((at, answer));
        None
    }

    /// `"E:" uiv ":" ["]`.
    #[inline(never)]
    fn case(&mut self, vm: &mut Vm) -> Option<Value> {
        if self.text.at(self.text.pos + 1) != b':' {
            return None;
        }
        self.text.pos += 2;
        let at = self.text.quoted(b';')?;
        let text = &self.text.data[at.clone()];
        let colon = text.iter().position(|&c| c == b':')?;
        let (name, case) = (&text[..colon], ZStr::from(&text[colon + 1..]));
        if !valid_class_name(name) {
            return None;
        }
        let cls = match vm.find_class(&name.to_ascii_lowercase()) {
            Some(c) if !name.starts_with(b"\\") => c,
            _ => self.ask(vm, at.start, &ZStr::from(name), false)??,
        };
        let c = cls
            .find_const(&case)
            .filter(|c| c.is_case && cls.is_enum())?;
        match locked(|| vm.enum_case_alone(&cls, c)) {
            Ok(v) => {
                if let Kind::Object(o) = v.kind() {
                    self.cases.push((self.values, o.clone()));
                }
                Some(v)
            }
            Err(t) => {
                self.answers.push((at.start, Answer::Threw(t)));
                None
            }
        }
    }

    /// The properties of a `stdClass` object.
    fn std_props(&mut self, vm: &mut Vm, o: &Obj, n: usize) -> Option<()> {
        self.left = self.left.checked_sub(1)?;
        let mut t = HashTable::with_capacity_mixed(n);
        let done = self.fill_std(vm, &mut t, n);
        *object::data(o).dynamic.borrow_mut() = Some(ZArray::from_table(t));
        done?;
        self.left += 1;
        self.text.close()
    }

    #[inline]
    fn fill_std(&mut self, vm: &mut Vm, t: &mut HashTable, n: usize) -> Option<()> {
        for _ in 0..n {
            let key = ZStr::from(&*self.text.name()?);
            let v = self.value(vm)?;
            if let Some(old) = t.insert_str_raw(key, v) {
                self.wreck.push(old);
                return None;
            }
            if php_memlimit::is_pending() {
                return None;
            }
        }
        Some(())
    }

    /// `process_nested_object_data()`.
    #[allow(clippy::many_single_char_names)] // named as in the general parser
    fn props(&mut self, vm: &mut Vm, o: &Obj, cls: &Rc<Class>, n: usize) -> Option<()> {
        let d = object::data(o);
        // The declared properties met (one given twice is not for here).
        let mut met: u128 = 0;
        for i in 0..n {
            let key = self.text.name()?;
            // They mostly come in the order they are declared in.
            let next = cls
                .props
                .get(i)
                .filter(|p| p.flags & flags::STATIC == 0 && !p.is_virtual() && is_mangled(p, &key));
            let in_order = next.is_some();
            let place = match next {
                Some(p) => Place::Declared(p),
                None => Unserializer::place(cls, &key),
            };
            match place {
                Place::Declared(p) => {
                    let slot = p.slot as usize;
                    let bit = u32::try_from(slot)
                        .ok()
                        .and_then(|s| 1u128.checked_shl(s))
                        .unwrap_or(0);
                    if met & bit != 0 || (bit == 0 && !in_order) {
                        return None;
                    }
                    met |= bit;
                    let mut v = self.value(vm)?;
                    if let Some(ty) = &p.ty {
                        if !accepts_at_once(ty, &v) && !Self::fits(vm, cls, p, ty, &mut v) {
                            self.wreck.push(v);
                            return None;
                        }
                    }
                    let cell = match v.kind() {
                        Kind::Reference(c) => Some(c.clone()),
                        _ => None,
                    };
                    // (A default array that goes stays the class's: a possible
                    // root, which is the general parser's to make.)
                    let roots = match d.slots.borrow().get(slot).map(Value::kind) {
                        Some(Kind::Array(a)) => a.gc_root_mark() == 0,
                        _ => false,
                    };
                    if roots {
                        self.wreck.push(v);
                        return None;
                    }
                    if let Some(s) = d.slots.borrow_mut().get_mut(slot) {
                        *s = v;
                    }
                    d.set_slot_unset(slot, true);
                    if let Some(c) = cell {
                        vm.add_slot_type_source(o, slot, &c);
                        Value::Reference(c).drop_nogc();
                    }
                }
                Place::Dynamic => {
                    let v = self.value(vm)?;
                    let old = d
                        .dynamic
                        .borrow_mut()
                        .get_or_insert_with(ZArray::init)
                        .make_mut()
                        .insert_str_raw(ZStr::from(&*key), v);
                    if let Some(old) = old {
                        self.wreck.push(old);
                        return None;
                    }
                }
                Place::Broken(_)
                | Place::Virtual(_)
                | Place::Static(_)
                | Place::Deprecated
                | Place::Forbidden => return None,
            }
            if php_memlimit::is_pending() {
                return None;
            }
        }
        Some(())
    }

    /// Whether property `p` takes `v` (an integer becomes a float there).
    fn fits(vm: &mut Vm, cls: &Rc<Class>, p: &Rc<PropInfo>, ty: &TypeDecl, v: &mut Value) -> bool {
        let Kind::Reference(cell) = v.kind() else {
            return matches!(Unserializer::check_type(vm, cls, p, ty, v), Ok(true));
        };
        if crate::typed_refs::has_type_sources(cell) {
            let mut checked = v.clone();
            return vm
                .verify_prop_assignable_by_ref_strict(p, &mut checked)
                .is_ok();
        }
        let mut inner = cell.get();
        let was_int = inner.ty_in(php_runtime::tymask::LONG);
        if !matches!(
            Unserializer::check_type(vm, cls, p, ty, &mut inner),
            Ok(true)
        ) {
            return false;
        }
        if was_int && inner.ty_in(php_runtime::tymask::DOUBLE) {
            cell.set(inner);
        }
        true
    }
}

/// Whether the mangled name of `p` is `key`.
#[inline]
fn is_mangled(p: &PropInfo, key: &[u8]) -> bool {
    let name = p.name.as_bytes();
    let class: &[u8] = match p.visibility() {
        flags::PROTECTED => b"*",
        flags::PRIVATE => p.class.as_bytes(),
        _ => return key == name,
    };
    key.len() == class.len() + name.len() + 2
        && key[0] == 0
        && key[class.len() + 1] == 0
        && key[1..=class.len()] == *class
        && key.ends_with(name)
}

/// Whether `ty` takes `v` as it is, by the bits of the builtin types alone.
#[inline]
fn accepts_at_once(ty: &TypeDecl, v: &Value) -> bool {
    use crate::types::mask;
    let bit = match v.kind() {
        Kind::Null => mask::NULL,
        Kind::Bool(false) => mask::FALSE,
        Kind::Bool(true) => mask::TRUE,
        Kind::Int(_) => mask::LONG,
        Kind::Float(_) => mask::DOUBLE,
        Kind::Str(_) if ty.mask & mask::CALLABLE == 0 => mask::STRING,
        Kind::Array(_) if ty.mask & mask::CALLABLE == 0 => mask::ARRAY,
        _ => return false,
    };
    ty.mask & bit != 0
}
