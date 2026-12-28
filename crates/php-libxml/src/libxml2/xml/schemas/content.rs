// Derived from libxml2 2.15.3 xmlschemas.c and xmlregexp.c.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! Which child elements a type allows in which order.
//!
//! The automaton is the one that libxml2 makes of a content model (`xmlSchemaBuildAContentModel`,
//! `xmlFAEliminateEpsilonTransitions`) and runs (`xmlRegExecPushStringInternal`): what it lets
//! through beyond the specification passes here too, and the names in the messages, "Expected is
//! one of ( ... )", are those that come out of it, in its order.

use std::cell::OnceCell;
use std::num::NonZeroU32;

use super::model::{Model, Namespaces, Particle, Process, Term};
use super::node::{display, Node};
use super::symbols::{Name, Reader, Symbol};

/// The children aren't checked against a model with more elements and wildcards than this.
const MAX_SITES: usize = 10_000;
const MAX_DEPTH: usize = 200;

#[derive(Debug)]
pub(super) enum Program {
    Automaton(Automaton),
    All(All),
}

/// How far the children of an element have come.
#[derive(Debug, Default)]
pub(super) struct At<'d> {
    run: Run<'d>,
    saved: Vec<Run<'d>>,
    /// The elements of `xs:all` that were there.
    seen: Vec<usize>,
}

/// Where a run of the automaton is, or where it can go back to.
#[derive(Clone, Debug, Default)]
struct Run<'d> {
    state: usize,
    /// The moves before this one were tried.
    branch: usize,
    /// The child to go on by; `None` after the last one.
    input: Option<Node<'d>>,
    counts: Vec<i64>,
}

/// What a child element is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Found {
    Element(usize),
    Any(Process),
}

/// The names that would have been right.
pub(super) type Expected = Vec<String>;

/// A particle with its groups in their places.
#[derive(Clone, Debug)]
struct Part {
    min: u32,
    max: Option<u32>,
    node: PartNode,
}

#[derive(Clone, Debug)]
enum PartNode {
    Site(usize),
    Sequence(Vec<Part>),
    Choice(Vec<Part>),
}

/// `xs:all`: every element at most once, in any order.
#[derive(Debug)]
pub(super) struct All {
    elements: Vec<usize>,
    required: Vec<bool>,
    /// The group as a whole may be left out.
    optional: bool,
}

/// Puts the groups in the places of the references to them.
fn resolve(
    model: &Model,
    particle: &Particle,
    sites: &mut Vec<Term>,
    depth: usize,
) -> Option<Part> {
    if depth > MAX_DEPTH || sites.len() > MAX_SITES {
        return None;
    }
    let mut parts = |parts: &[Particle]| -> Option<Vec<Part>> {
        parts
            .iter()
            .map(|part| resolve(model, part, sites, depth + 1))
            .collect()
    };
    let node = match &particle.term {
        Term::Sequence(list) => PartNode::Sequence(parts(list)?),
        Term::Choice(list) => PartNode::Choice(parts(list)?),
        Term::Group(id) => resolve(model, model.groups[*id].as_ref()?, sites, depth + 1)?.node,
        // Nothing can be there, and libxml2 doesn't miss it.
        Term::Element(id)
            if model.elements[*id].is_abstract && model.elements[*id].members.is_empty() =>
        {
            PartNode::Sequence(Vec::new())
        }
        Term::Element(_) | Term::Any(_) => {
            sites.push(particle.term.clone());
            PartNode::Site(sites.len() - 1)
        }
        Term::All(_) | Term::Unknown => return None,
    };
    Some(Part {
        min: particle.min,
        max: particle.max,
        node,
    })
}

/// The `xs:all` that a particle consists of, and whether it may be left out.
fn find_all<'m>(model: &'m Model, particle: &'m Particle) -> Option<(&'m [Particle], bool)> {
    let (mut particle, mut optional) = (particle, false);
    for _ in 0..MAX_DEPTH {
        optional |= particle.min == 0;
        particle = match &particle.term {
            Term::All(parts) => return Some((parts, optional)),
            Term::Group(id) => model.groups[*id].as_ref()?,
            Term::Sequence(parts) if parts.len() == 1 => &parts[0],
            _ => return None,
        };
    }
    None
}

fn element_name(model: &Model, id: usize) -> String {
    let name = &model.elements[id].name;
    display(name.0.as_deref(), &name.1)
}

impl Program {
    /// `None` for what isn't known, or isn't allowed (an `xs:all` among others).
    pub(super) fn new(model: &Model, particle: &Particle) -> Option<Self> {
        if let Some((parts, optional)) = find_all(model, particle) {
            let element = |part: &Particle| match part.term {
                Term::Element(id) => Some(id),
                _ => None,
            };
            let parts = || parts.iter().filter(|part| part.max != Some(0));
            return Some(Self::All(All {
                elements: parts().map(element).collect::<Option<_>>()?,
                required: parts().map(|part| part.min > 0).collect(),
                optional,
            }));
        }
        let mut sites = Vec::new();
        let part = resolve(model, particle, &mut sites, 0)?;
        let mut automaton = Automaton::default();
        automaton.state();
        automaton.build(model, &part, &sites);
        automaton.eliminate(automaton.at);
        Some(Self::Automaton(automaton))
    }

    /// Goes on by a child element.
    pub(super) fn step<'d>(
        &self,
        model: &Model,
        at: &mut At<'d>,
        node: Node<'d>,
        names: &mut Reader<'_, 'd>,
    ) -> Result<Found, Expected> {
        match self {
            Self::Automaton(automaton) => match automaton.advance(at, Some(node), names) {
                Ok(Some(found)) => Ok(found),
                Ok(None) => Err(Vec::new()),
                Err(stuck) => Err(automaton.expected(&stuck)),
            },
            Self::All(all) => all.step(model, at, names.element(node)),
        }
    }

    /// Whether there may be no more children.
    pub(super) fn finish<'d>(
        &self,
        model: &Model,
        at: &mut At<'d>,
        names: &mut Reader<'_, 'd>,
    ) -> Result<(), Expected> {
        match self {
            Self::Automaton(automaton) if automaton.states[at.run.state].is_last => Ok(()),
            Self::Automaton(automaton) => {
                // Asked before the end is tried, as `xmlSchemaValidatorPopElem` does.
                let run = at.run.clone();
                automaton
                    .advance(at, None, names)
                    .map(|_| ())
                    .map_err(|_| automaton.expected(&run))
            }
            Self::All(all) if all.is_complete(at) => Ok(()),
            Self::All(all) => Err(all.expected(model, at)),
        }
    }
}

impl All {
    fn step(&self, model: &Model, at: &mut At<'_>, name: Name) -> Result<Found, Expected> {
        for (i, &head) in self.elements.iter().enumerate() {
            let fits = |id: &usize| model.elements[*id].symbol == name;
            let mut ids = std::iter::once(head).chain(model.elements[head].members.iter().copied());
            if let Some(id) = ids.find(fits).filter(|_| !at.seen.contains(&i)) {
                at.seen.push(i);
                return Ok(Found::Element(id));
            }
        }
        // libxml2 is behind the group then, where nothing is expected.
        let done = self
            .required
            .iter()
            .enumerate()
            .all(|(i, needed)| !needed || at.seen.contains(&i));
        Err(if done {
            Vec::new()
        } else {
            self.expected(model, at)
        })
    }

    fn is_complete(&self, at: &At<'_>) -> bool {
        let has_all = |(i, needed): (usize, &bool)| !needed || at.seen.contains(&i);
        // A group of nothing but elements that may not occur has no end in libxml2.
        self.optional && at.seen.is_empty()
            || !self.required.is_empty() && self.required.iter().enumerate().all(has_all)
    }

    fn expected(&self, model: &Model, at: &At<'_>) -> Expected {
        let (mut single, mut groups) = (Vec::new(), Vec::new());
        for (_, id) in self
            .elements
            .iter()
            .enumerate()
            .filter(|(i, _)| !at.seen.contains(i))
        {
            let members = &model.elements[*id].members;
            let list = if members.is_empty() {
                &mut single
            } else {
                &mut groups
            };
            list.extend(std::iter::once(*id).chain(members.iter().copied()));
        }
        single.extend(groups);
        single
            .into_iter()
            .take(10)
            .map(|id| element_name(model, id))
            .collect()
    }
}

#[derive(Debug, Default)]
pub(super) struct Automaton {
    states: Vec<State>,
    atoms: Vec<Atom>,
    /// The bounds of the counters, one less than what the schema says.
    counters: Vec<(i64, i64)>,
    negated: bool,
    at: usize,
}

#[derive(Debug)]
struct Atom {
    name: String,
    test: Test,
}

#[derive(Debug)]
enum Test {
    Element(usize, Name),
    Any(Namespaces, Process),
}

#[derive(Debug, Default)]
struct State {
    moves: Vec<Move>,
    from: Vec<usize>,
    is_last: bool,
    /// Made when a run comes here first; `None` where a name may have more than one move.
    direct: OnceCell<Option<Box<[Direct]>>>,
}

/// The only move by an element of this name.
#[derive(Clone, Copy, Debug)]
struct Direct {
    name: Name,
    element: usize,
    to: usize,
}

/// The place of an atom, a state or a counter in its list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Id(NonZeroU32);

impl Id {
    fn new(index: usize) -> Self {
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        Self(NonZeroU32::MIN.saturating_add(index))
    }

    const fn get(self) -> usize {
        self.0.get() as usize - 1
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Move {
    atom: Option<Id>,
    to: Option<Id>,
    /// The counter that goes up by one.
    counter: Option<Id>,
    /// The counter that has to be within its bounds, and is set back.
    within: Option<Id>,
}

impl Automaton {
    fn matches(&self, atom: usize, name: Name) -> Option<Found> {
        match &self.atoms[atom].test {
            Test::Element(id, own) => (*own == name).then_some(Found::Element(*id)),
            Test::Any(namespaces, process) => {
                namespaces.has(name.ns).then_some(Found::Any(*process))
            }
        }
    }

    /// `xmlRegExecErrInfo` and `xmlRegExecNextValues`
    fn expected(&self, run: &Run<'_>) -> Expected {
        let count = |counter: usize| run.counts.get(counter).copied().unwrap_or(0);
        let mut atoms: Vec<usize> = self.states[run.state]
            .moves
            .iter()
            .filter(|step| step.to.is_some())
            .filter(|step| {
                step.counter
                    .is_none_or(|c| count(c.get()) < self.counters[c.get()].1)
            })
            .filter_map(|step| step.atom.map(Id::get))
            .collect();
        if self.counters.is_empty() && !self.negated {
            // libxml2 has a table then, whose columns are in the order of the atoms.
            let first = |atom: usize| {
                self.atoms
                    .iter()
                    .position(|a| a.name == self.atoms[atom].name)
            };
            atoms.sort_by_key(|&atom| first(atom));
            atoms.dedup_by_key(|atom| first(*atom));
        }
        atoms
            .into_iter()
            .take(10)
            .map(|atom| self.atoms[atom].name.clone())
            .collect()
    }

    fn direct(&self, state: usize) -> Option<&[Direct]> {
        let state = &self.states[state];
        let table = state.direct.get_or_init(|| {
            let mut table: Vec<Direct> = Vec::with_capacity(state.moves.len());
            for step in &state.moves {
                let Move {
                    atom: Some(atom),
                    to: Some(to),
                    counter: None,
                    within: None,
                } = *step
                else {
                    return None;
                };
                let Test::Element(element, name) = self.atoms[atom.get()].test else {
                    return None;
                };
                if table.iter().any(|other| other.name == name) {
                    return None;
                }
                table.push(Direct {
                    name,
                    element,
                    to: to.get(),
                });
            }
            Some(table.into())
        });
        table.as_deref()
    }

    /// Goes on by the child `target`, or to the end. The error is the place where it got stuck
    /// first.
    fn advance<'d>(
        &self,
        at: &mut At<'d>,
        target: Option<Node<'d>>,
        names: &mut Reader<'_, 'd>,
    ) -> Result<Option<Found>, Run<'d>> {
        // `MAX_PUSH`
        const MAX_STEPS: usize = 10_000_000;
        let At { run, saved, .. } = at;
        if let (Some(node), Some(table)) = (target, self.direct(run.state)) {
            let name = names.element(node);
            if let Some(step) = table.iter().find(|step| step.name == name) {
                run.state = step.to;
                return Ok(Some(Found::Element(step.element)));
            }
        }
        run.counts.resize(self.counters.len(), 0);
        run.input = target;
        let mut stuck: Option<Run<'d>> = None;
        let mut found = None;
        let mut progress = true;
        // Moves since the last child: more than there are states is a circle.
        let mut idle = 0;
        for _ in 0..MAX_STEPS {
            let state = &self.states[run.state];
            if run.input.is_none() && (target.is_some() || state.is_last) {
                return Ok(found);
            }
            let name = run.input.map(|node| names.element(node));
            let possible = |step: &Move| {
                step.to?;
                if let Some(counter) = step.within.map(Id::get) {
                    let (min, max) = self.counters[counter];
                    return ((min..=max).contains(&run.counts[counter])
                        && idle <= self.states.len())
                    .then_some(None);
                }
                if step
                    .counter
                    .is_some_and(|c| run.counts[c.get()] >= self.counters[c.get()].1)
                {
                    return None;
                }
                self.matches(step.atom?.get(), name?).map(Some)
            };
            // The first move that can be made, and where the next one is. libxml2 comes back for
            // every other move; those that can't be made now are left out.
            let (mut next, mut other) = (None, None);
            let mut i = run.branch;
            while let Some(step) = state.moves.get(i) {
                if let Some(what) = possible(step) {
                    if next.is_some() {
                        other = Some(i);
                        break;
                    }
                    next = Some((*step, what));
                }
                i += 1;
            }
            let Some((step, what)) = next else {
                if std::mem::replace(&mut progress, false) {
                    stuck = Some(run.clone());
                }
                match saved.pop() {
                    Some(earlier) => *run = earlier,
                    None => return Err(stuck.unwrap_or_default()),
                }
                idle = 0;
                continue;
            };
            if let Some(branch) = other {
                saved.push(Run {
                    branch,
                    ..run.clone()
                });
            }
            if let Some(counter) = step.counter {
                run.counts[counter.get()] += 1;
            }
            if let Some(counter) = step.within {
                run.counts[counter.get()] = 0;
            }
            idle += 1;
            if what.is_some() {
                found = what;
                idle = 0;
                let last = run.input == target;
                run.input = run.input.filter(|_| !last).and_then(Node::next_element);
            }
            run.state = step.to.map_or(0, Id::get);
            run.branch = 0;
            progress = true;
        }
        Err(stuck.unwrap_or_default())
    }

    fn state(&mut self) -> usize {
        self.states.push(State::default());
        self.states.len() - 1
    }

    fn add(&mut self, from: usize, to: usize, step: Move) {
        let step = Move {
            to: Some(Id::new(to)),
            ..step
        };
        if !self.states[from].moves.contains(&step) {
            self.states[from].moves.push(step);
            self.states[to].from.push(from);
        }
    }

    fn plain(&mut self, from: usize, to: usize) {
        self.add(from, to, Move::default());
    }

    fn next_state(&mut self, from: usize) -> usize {
        let to = self.state();
        self.plain(from, to);
        to
    }

    fn atom(&mut self, from: usize, to: usize, name: String, test: Test) {
        self.atoms.push(Atom { name, test });
        let atom = Some(Id::new(self.atoms.len() - 1));
        self.add(
            from,
            to,
            Move {
                atom,
                ..Move::default()
            },
        );
    }

    fn element_atom(&mut self, model: &Model, from: usize, to: usize, id: usize) {
        let test = Test::Element(id, model.elements[id].symbol);
        self.atom(from, to, element_name(model, id), test);
    }

    fn element(&mut self, model: &Model, from: usize, id: usize) -> usize {
        let to = self.state();
        self.element_atom(model, from, to, id);
        to
    }

    /// From `hop` back to `start`, or on to `end` when that was often enough.
    fn repeat(&mut self, part: &Part, hop: usize, start: usize, end: usize) {
        let min = i64::from(part.min) - 1;
        self.counters
            .push((min, part.max.map_or(i64::MAX, |max| i64::from(max) - 1)));
        let counter = Some(Id::new(self.counters.len() - 1));
        self.add(
            hop,
            start,
            Move {
                counter,
                ..Move::default()
            },
        );
        self.add(
            hop,
            end,
            Move {
                within: counter,
                ..Move::default()
            },
        );
    }

    /// Returns whether nothing may be there.
    fn build(&mut self, model: &Model, part: &Part, sites: &[Term]) -> bool {
        let start = self.at;
        let once = part.max == Some(1);
        match &part.node {
            PartNode::Site(site) => {
                self.build_site(model, part, &sites[*site], start, once);
                part.min == 0
            }
            PartNode::Sequence(parts) => {
                let mut empty = true;
                if once && part.min == 1 {
                    for part in parts {
                        empty &= self.build(model, part, sites);
                    }
                    return empty;
                }
                let base = if once { start } else { self.next_state(start) };
                self.at = base;
                for part in parts {
                    empty &= self.build(model, part, sites);
                }
                let last = self.at;
                if !once && (part.max.is_some() || part.min > 1) {
                    self.at = self.state();
                    self.repeat(part, last, base, self.at);
                    empty |= part.min == 0;
                } else {
                    if !once {
                        self.plain(last, base);
                    }
                    self.at = self.next_state(last);
                    empty = part.min == 0;
                }
                if empty {
                    self.plain(base, self.at);
                }
                empty
            }
            PartNode::Choice(parts) => {
                let end = self.state();
                let mut empty = false;
                let (hop, base) = if once {
                    (end, start)
                } else {
                    (self.state(), self.state())
                };
                for part in parts {
                    self.at = base;
                    empty |= self.build(model, part, sites);
                    self.plain(self.at, hop);
                }
                if !once {
                    self.plain(start, base);
                    self.repeat(part, hop, base, end);
                    if empty {
                        self.plain(base, end);
                    }
                }
                if part.min == 0 {
                    self.plain(start, end);
                }
                self.at = end;
                empty || part.min == 0
            }
        }
    }

    fn build_site(
        &mut self,
        model: &Model,
        part: &Part,
        site: &Term,
        mut start: usize,
        once: bool,
    ) {
        let members = match site {
            Term::Element(id) => &model.elements[*id].members[..],
            _ => &[],
        };
        match site {
            Term::Element(id) if members.is_empty() => {
                if !once && (part.max.is_some() || part.min > 1) {
                    start = self.next_state(start);
                }
                let after = self.element(model, start, *id);
                self.at = after;
                if !once {
                    if part.max.is_none() && part.min < 2 {
                        self.element_atom(model, after, after, *id);
                    } else {
                        self.at = self.state();
                        self.repeat(part, after, start, self.at);
                    }
                }
            }
            _ => {
                self.at = self.state();
                let hop = if once { self.at } else { self.state() };
                match site {
                    Term::Element(id) => {
                        for &id in std::iter::once(id).chain(members) {
                            let after = self.element(model, start, id);
                            self.plain(after, hop);
                        }
                    }
                    Term::Any(wildcard) => {
                        let ways = match &wildcard.namespaces {
                            Namespaces::Any => {
                                vec![
                                    Namespaces::Not(Symbol::NONE),
                                    Namespaces::Set(vec![Symbol::NONE]),
                                ]
                            }
                            Namespaces::Set(set) => {
                                set.iter().map(|ns| Namespaces::Set(vec![*ns])).collect()
                            }
                            Namespaces::Not(ns) => {
                                self.negated = true;
                                let name =
                                    format!("##other{}", display(model.symbols.text(*ns), "*"));
                                let test = Test::Any(wildcard.namespaces.clone(), wildcard.process);
                                self.atom(start, hop, name, test);
                                Vec::new()
                            }
                        };
                        for way in ways {
                            let after = self.state();
                            let name = match &way {
                                Namespaces::Set(set) => display(model.symbols.text(set[0]), "*"),
                                _ => "{*}*".to_string(),
                            };
                            self.atom(start, after, name, Test::Any(way, wildcard.process));
                            self.plain(after, hop);
                        }
                    }
                    _ => {}
                }
                if !once {
                    self.repeat(part, hop, start, self.at);
                }
            }
        }
        if part.min == 0 {
            self.plain(start, self.at);
        }
    }

    /// `xmlFAEliminateEpsilonTransitions`
    fn eliminate(&mut self, last: usize) {
        self.states[last].is_last = true;
        for state in 1..self.states.len() {
            let [Move {
                atom: None,
                to: Some(to),
                counter: None,
                within: None,
            }] = self.states[state].moves[..]
            else {
                continue;
            };
            let to = to.get();
            if state == last || to == state {
                continue;
            }
            for from in self.states[state].from.clone() {
                let mut i = 0;
                while let Some(&step) = self.states[from].moves.get(i) {
                    if step.to == Some(Id::new(state)) {
                        self.states[from].moves[i].to = None;
                        self.add(from, to, step);
                    }
                    i += 1;
                }
            }
            self.states[state].moves.clear();
        }
        for state in (0..self.states.len()).rev() {
            let mut i = 0;
            while let Some(&step) = self.states[state].moves.get(i) {
                if let Move {
                    atom: None,
                    to: Some(to),
                    counter,
                    within: None,
                } = step
                {
                    self.states[state].moves[i].to = None;
                    if to.get() != state {
                        self.reduce(state, to.get(), counter);
                    }
                }
                i += 1;
            }
        }
        // `xmlFAComputesDeterminism` drops the first of two equal ways to a state.
        for state in &mut self.states {
            for i in 1..state.moves.len() {
                let (earlier, later) = state.moves.split_at_mut(i);
                let Move {
                    atom: Some(atom),
                    to: Some(to),
                    counter,
                    ..
                } = later[0]
                else {
                    continue;
                };
                for step in earlier {
                    let same = step.to == Some(to) && step.counter == counter;
                    let atoms = &self.atoms;
                    if same
                        && step
                            .atom
                            .is_some_and(|a| atoms[a.get()].name == atoms[atom.get()].name)
                    {
                        step.to = None;
                    }
                }
            }
            state.moves.retain(|step| step.to.is_some());
        }
    }

    /// `xmlFAReduceEpsilonTransitions`: gives `from` the moves of `to`, in the order in which the
    /// recursion of libxml2 comes upon them.
    fn reduce(&mut self, from: usize, to: usize, counter: Option<Id>) {
        let mut seen = vec![false; self.states.len()];
        seen[from] = true;
        seen[to] = true;
        self.states[from].is_last |= self.states[to].is_last;
        let mut stack = vec![(to, 0, counter)];
        while let Some((state, i, counter)) = stack.pop() {
            let Some(&step) = self.states[state].moves.get(i) else {
                continue;
            };
            stack.push((state, i + 1, counter));
            let Some(to) = step.to.map(Id::get) else {
                continue;
            };
            let counter = step.counter.or(counter);
            if step.atom.is_some() {
                self.add(
                    from,
                    to,
                    Move {
                        counter,
                        within: None,
                        ..step
                    },
                );
            } else if to != from {
                if step.within.is_some() {
                    self.add(
                        from,
                        to,
                        Move {
                            counter: None,
                            ..step
                        },
                    );
                } else if !std::mem::replace(&mut seen[to], true) {
                    self.states[from].is_last |= self.states[to].is_last;
                    stack.push((to, 0, counter));
                }
            }
        }
    }
}
