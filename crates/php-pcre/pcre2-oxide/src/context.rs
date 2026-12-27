//! Compile, match and convert contexts. After pcre2_context.c.
//!
//! A context collects the settings that are too rare to be arguments of the
//! compile and match functions. The setters return 0, or a negative error
//! code for a value that they can recognize as invalid, like the functions
//! of the original.

use crate::code_unit::CodeUnit;
use crate::config::{
    BSR_DEFAULT, HEAP_LIMIT, MATCH_LIMIT, MATCH_LIMIT_DEPTH, MAX_VARLOOKBEHIND, NEWLINE_DEFAULT,
    PARENS_NEST_LIMIT,
};
use crate::consts::{
    PCRE2_AUTO_POSSESS, PCRE2_BSR_ANYCRLF, PCRE2_BSR_UNICODE, PCRE2_ERROR_BADDATA,
    PCRE2_ERROR_BADOPTION, PCRE2_NEWLINE_ANY, PCRE2_NEWLINE_ANYCRLF, PCRE2_NEWLINE_CR,
    PCRE2_NEWLINE_CRLF, PCRE2_NEWLINE_LF, PCRE2_NEWLINE_NUL, PCRE2_OPTIMIZATION_FULL,
    PCRE2_OPTIMIZATION_NONE, PCRE2_START_OPTIMIZE_OFF, PCRE2_UNSET,
};
use crate::internal::{DEFAULT_TABLES, PCRE2_OPTIMIZATION_ALL, TABLES_LENGTH};

use crate::r#match::callout::{Callout, CalloutFn};
use crate::r#match::failures::FailureMemory;
use crate::r#match::work::{Interrupt, InterruptFn};
use crate::substitute::{
    CaseCalloutFn, SubstituteCallout, SubstituteCalloutFn, SubstituteCaseCallout,
};
use crate::tables::Tables;
use std::fmt;
use std::sync::Arc;

/// A function that the compiler calls at the start of each group with the
/// depth of its nesting. It returns true to stop the compilation, which
/// then fails with error 133. Whatever the function captures stands for the
/// data of the original.
pub type StackGuard = Arc<GuardFn>;

/// The function of a `StackGuard`.
pub type GuardFn = dyn Fn(u32) -> bool + Send + Sync;

/// The parts of a compile context that a compilation borrows, the
/// character tables and the stack guard. `CompileContext::parts` gives the
/// ones of a context. The C interface makes them on the stack for each
/// call, as the original takes no memory for them.
#[derive(Clone, Copy)]
pub struct CompileParts<'a> {
    /// The character tables.
    pub tables: &'a [u8; TABLES_LENGTH],
    /// The function that `pcre2_set_compile_recursion_guard()` set.
    pub stack_guard: Option<&'a GuardFn>,
}

/// The settings for the compilation of a pattern.
#[derive(Clone)]
pub struct CompileContext {
    max_pattern_length: usize,
    max_pattern_compiled_length: usize,
    bsr_convention: u32,
    newline_convention: u32,
    parens_nest_limit: u32,
    extra_options: u32,
    max_varlookbehind: u32,
    optimization_flags: u32,
    stack_guard: Option<StackGuard>,
    tables: Option<Tables>,
}

impl fmt::Debug for CompileContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompileContext")
            .field("max_pattern_length", &self.max_pattern_length)
            .field(
                "max_pattern_compiled_length",
                &self.max_pattern_compiled_length,
            )
            .field("bsr_convention", &self.bsr_convention)
            .field("newline_convention", &self.newline_convention)
            .field("parens_nest_limit", &self.parens_nest_limit)
            .field("extra_options", &self.extra_options)
            .field("max_varlookbehind", &self.max_varlookbehind)
            .field("optimization_flags", &self.optimization_flags)
            .field("stack_guard", &self.stack_guard.is_some())
            .field("tables", &self.tables.is_some())
            .finish()
    }
}

impl Default for CompileContext {
    /// `PRIV(default_compile_context)` of the original.
    fn default() -> Self {
        CompileContext {
            max_pattern_length: PCRE2_UNSET,
            max_pattern_compiled_length: PCRE2_UNSET,
            bsr_convention: BSR_DEFAULT,
            newline_convention: NEWLINE_DEFAULT,
            parens_nest_limit: PARENS_NEST_LIMIT,
            extra_options: 0,
            max_varlookbehind: MAX_VARLOOKBEHIND,
            optimization_flags: PCRE2_OPTIMIZATION_ALL,
            stack_guard: None,
            tables: None,
        }
    }
}

impl CompileContext {
    /// A context with the default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// The greatest length of a pattern, or `PCRE2_UNSET` for no limit.
    pub fn max_pattern_length(&self) -> usize {
        self.max_pattern_length
    }

    /// `pcre2_set_max_pattern_length()`.
    pub fn set_max_pattern_length(&mut self, length: usize) -> i32 {
        self.max_pattern_length = length;
        0
    }

    /// The greatest length of a compiled pattern, or `PCRE2_UNSET` for no
    /// limit.
    pub fn max_pattern_compiled_length(&self) -> usize {
        self.max_pattern_compiled_length
    }

    /// `pcre2_set_max_pattern_compiled_length()`.
    pub fn set_max_pattern_compiled_length(&mut self, length: usize) -> i32 {
        self.max_pattern_compiled_length = length;
        0
    }

    /// What `\R` matches, `PCRE2_BSR_UNICODE` or `PCRE2_BSR_ANYCRLF`.
    pub fn bsr(&self) -> u32 {
        self.bsr_convention
    }

    /// `pcre2_set_bsr()`.
    pub fn set_bsr(&mut self, value: u32) -> i32 {
        match value {
            PCRE2_BSR_ANYCRLF | PCRE2_BSR_UNICODE => {
                self.bsr_convention = value;
                0
            }
            _ => PCRE2_ERROR_BADDATA,
        }
    }

    /// The newline convention, one of the `PCRE2_NEWLINE_` values.
    pub fn newline(&self) -> u32 {
        self.newline_convention
    }

    /// `pcre2_set_newline()`.
    pub fn set_newline(&mut self, newline: u32) -> i32 {
        match newline {
            PCRE2_NEWLINE_CR
            | PCRE2_NEWLINE_LF
            | PCRE2_NEWLINE_CRLF
            | PCRE2_NEWLINE_ANY
            | PCRE2_NEWLINE_ANYCRLF
            | PCRE2_NEWLINE_NUL => {
                self.newline_convention = newline;
                0
            }
            _ => PCRE2_ERROR_BADDATA,
        }
    }

    /// The limit on the length of a variable-length lookbehind.
    pub fn max_varlookbehind(&self) -> u32 {
        self.max_varlookbehind
    }

    /// `pcre2_set_max_varlookbehind()`.
    pub fn set_max_varlookbehind(&mut self, limit: u32) -> i32 {
        self.max_varlookbehind = limit;
        0
    }

    /// The limit on the nesting of parentheses.
    pub fn parens_nest_limit(&self) -> u32 {
        self.parens_nest_limit
    }

    /// `pcre2_set_parens_nest_limit()`.
    pub fn set_parens_nest_limit(&mut self, limit: u32) -> i32 {
        self.parens_nest_limit = limit;
        0
    }

    /// `pcre2_set_character_tables()`. `None` selects the tables that are
    /// built in, the ones of the C locale.
    pub fn set_character_tables(&mut self, tables: Option<Tables>) -> i32 {
        self.tables = tables;
        0
    }

    /// The character tables for a pattern.
    pub(crate) fn character_tables(&self) -> Tables {
        self.tables
            .clone()
            .unwrap_or(Tables::Static(&DEFAULT_TABLES))
    }

    /// `pcre2_set_compile_recursion_guard()`. `None` removes the guard.
    pub fn set_compile_recursion_guard(&mut self, guard: Option<StackGuard>) -> i32 {
        self.stack_guard = guard;
        0
    }

    /// The character tables and the stack guard of the context.
    #[doc(hidden)]
    pub fn parts(&self) -> CompileParts<'_> {
        CompileParts {
            tables: self.tables.as_deref().unwrap_or(&DEFAULT_TABLES),
            stack_guard: self.stack_guard.as_deref(),
        }
    }

    /// The `PCRE2_EXTRA_` option bits.
    pub fn compile_extra_options(&self) -> u32 {
        self.extra_options
    }

    /// `pcre2_set_compile_extra_options()`.
    pub fn set_compile_extra_options(&mut self, options: u32) -> i32 {
        self.extra_options = options;
        0
    }

    /// `pcre2_set_optimize()`. The directive switches all optimizations, or
    /// one of them, on or off.
    pub fn set_optimize(&mut self, directive: u32) -> i32 {
        match directive {
            PCRE2_OPTIMIZATION_NONE => self.optimization_flags = 0,
            PCRE2_OPTIMIZATION_FULL => self.optimization_flags = PCRE2_OPTIMIZATION_ALL,
            PCRE2_AUTO_POSSESS..=PCRE2_START_OPTIMIZE_OFF => {
                // Even directives from 64 switch a bit on, the odd ones
                // after them switch the same bit off.
                let bit = 1 << ((directive >> 1) - 32);
                if directive & 1 != 0 {
                    self.optimization_flags &= !bit;
                } else {
                    self.optimization_flags |= bit;
                }
            }
            _ => return PCRE2_ERROR_BADOPTION,
        }
        0
    }

    /// The enabled optimizations as `PCRE2_OPTIM_` bits of the `internal`
    /// module. The test driver shows them.
    #[doc(hidden)]
    pub fn optimization_flags(&self) -> u32 {
        self.optimization_flags
    }

    /// Sets the flags of `set_optimize()` at once, for a context of the C
    /// interface that keeps them as a number.
    #[doc(hidden)]
    pub fn set_optimization_flags(&mut self, flags: u32) {
        self.optimization_flags = flags & PCRE2_OPTIMIZATION_ALL;
    }
}

/// The settings for a match, of a pattern and subject of 8-bit code units
/// unless `U` says otherwise.
#[derive(Clone)]
pub struct MatchContext<U: CodeUnit = u8> {
    offset_limit: usize,
    heap_limit: u32,
    match_limit: u32,
    depth_limit: u32,
    work_limit: u64,
    failure_memory: FailureMemory,
    interrupt: Option<Interrupt>,
    callout: Option<Callout<U>>,
    substitute_callout: Option<SubstituteCallout<U>>,
    substitute_case_callout: Option<SubstituteCaseCallout<U>>,
}

impl<U: CodeUnit> fmt::Debug for MatchContext<U> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MatchContext")
            .field("offset_limit", &self.offset_limit)
            .field("heap_limit", &self.heap_limit)
            .field("match_limit", &self.match_limit)
            .field("depth_limit", &self.depth_limit)
            .field("work_limit", &self.work_limit)
            .field("failure_memory", &self.failure_memory.kibibytes)
            .field("interrupt", &self.interrupt.is_some())
            .field("callout", &self.callout.is_some())
            .field("substitute_callout", &self.substitute_callout.is_some())
            .field(
                "substitute_case_callout",
                &self.substitute_case_callout.is_some(),
            )
            .finish()
    }
}

impl<U: CodeUnit> Default for MatchContext<U> {
    /// `PRIV(default_match_context)` of the original.
    fn default() -> Self {
        MatchContext {
            offset_limit: PCRE2_UNSET,
            heap_limit: HEAP_LIMIT,
            match_limit: MATCH_LIMIT,
            depth_limit: MATCH_LIMIT_DEPTH,
            work_limit: u64::MAX,
            failure_memory: FailureMemory::NONE,
            interrupt: None,
            callout: None,
            substitute_callout: None,
            substitute_case_callout: None,
        }
    }
}

impl MatchContext {
    /// A context with the default settings, for 8-bit code units.
    pub fn new() -> Self {
        Self::default()
    }
}

impl<U: CodeUnit> MatchContext<U> {
    /// `pcre2_set_callout()`. `None` removes the function. Whatever the
    /// function captures stands for the callout data of the original.
    pub fn set_callout(&mut self, callout: Option<Callout<U>>) -> i32 {
        self.callout = callout;
        0
    }

    /// `pcre2_set_substitute_callout()`. `None` removes the function,
    /// which is called after each substitution and can cancel it.
    pub fn set_substitute_callout(&mut self, callout: Option<SubstituteCallout<U>>) -> i32 {
        self.substitute_callout = callout;
        0
    }

    /// `pcre2_set_substitute_case_callout()`. `None` removes the function,
    /// which changes the case of a text in a replacement.
    pub fn set_substitute_case_callout(
        &mut self,
        callout: Option<SubstituteCaseCallout<U>>,
    ) -> i32 {
        self.substitute_case_callout = callout;
        0
    }

    /// The settings of the context with its functions, for a match.
    #[doc(hidden)]
    pub fn settings(&self) -> MatchSettings<'_, U> {
        MatchSettings {
            offset_limit: self.offset_limit,
            heap_limit: self.heap_limit,
            match_limit: self.match_limit,
            depth_limit: self.depth_limit,
            work_limit: self.work_limit,
            failure_memory: self.failure_memory,
            interrupt: self.interrupt.as_deref(),
            callout: self.callout.as_deref(),
            substitute_callout: self.substitute_callout.as_deref(),
            substitute_case_callout: self.substitute_case_callout.as_deref(),
        }
    }

    /// The greatest offset at which a match may start, or `PCRE2_UNSET`.
    pub fn offset_limit(&self) -> usize {
        self.offset_limit
    }

    /// `pcre2_set_offset_limit()`.
    pub fn set_offset_limit(&mut self, limit: usize) -> i32 {
        self.offset_limit = limit;
        0
    }

    /// The limit on the heap memory of a match, in kibibytes.
    pub fn heap_limit(&self) -> u32 {
        self.heap_limit
    }

    /// `pcre2_set_heap_limit()`.
    pub fn set_heap_limit(&mut self, limit: u32) -> i32 {
        self.heap_limit = limit;
        0
    }

    /// The limit on the number of calls of the internal match function.
    pub fn match_limit(&self) -> u32 {
        self.match_limit
    }

    /// `pcre2_set_match_limit()`.
    pub fn set_match_limit(&mut self, limit: u32) -> i32 {
        self.match_limit = limit;
        0
    }

    /// The limit on the depth of nested backtracking.
    pub fn depth_limit(&self) -> u32 {
        self.depth_limit
    }

    /// `pcre2_set_depth_limit()`.
    pub fn set_depth_limit(&mut self, limit: u32) -> i32 {
        self.depth_limit = limit;
        0
    }

    /// The limit on the work of a match, or `u64::MAX` for none.
    pub fn work_limit(&self) -> u64 {
        self.work_limit
    }

    /// Sets a limit on the work of a whole match, which the original does
    /// not have. The match limit counts anew at each start position, and
    /// this limit counts over all of them. A match that needs more fails
    /// with `PCRE2_ERROR_WORKLIMIT`. The matches of one substitution share
    /// the limit.
    ///
    /// A match takes the same work each time, on any machine. The unit is
    /// about the time of one step of backtracking, and other versions of
    /// the port may count in another way.
    pub fn set_work_limit(&mut self, limit: u64) -> i32 {
        self.work_limit = limit;
        0
    }

    /// The limit on the memory of failures of a match, in kibibytes, or 0
    /// for none.
    pub fn failure_memory(&self) -> u32 {
        self.failure_memory.kibibytes
    }

    /// Lets a match remember the places from which the rest of the pattern
    /// failed, in up to `limit` kibibytes, which the original does not have.
    /// A match that comes to such a place again goes back at once. Its
    /// result stays the same, and a match that would need more than its
    /// match limit can come to its end. 0 turns the memory off, and so does
    /// a limit below four bytes for each unit of the code and a few
    /// kibibytes more.
    /// [`MatchData::leftchar()`](crate::raw::MatchData::leftchar) and
    /// [`MatchData::rightchar()`](crate::raw::MatchData::rightchar) tell the
    /// characters that the match looked at, which can be fewer.
    ///
    /// The memory has no effect on a partial match, on the DFA matcher and
    /// on a pattern with a back reference, a call of a group, a condition, a
    /// verb, a callout, a script run, `\K`, a lookaround that is not atomic
    /// or a lookbehind of varying length.
    pub fn set_failure_memory(&mut self, limit: u32) -> i32 {
        self.failure_memory.kibibytes = limit;
        0
    }

    /// Sets the count of frames at one start position after which a match
    /// uses its memory of failures. The tests set it to a low one.
    #[doc(hidden)]
    pub fn set_failure_memory_start(&mut self, frames: u32) -> i32 {
        self.failure_memory.first = frames;
        0
    }

    /// Sets a function that can stop a match while it runs, which the
    /// original does not have. `None` removes the function. A substitution
    /// calls it as one long match does.
    pub fn set_interrupt(&mut self, interrupt: Option<Interrupt>) -> i32 {
        self.interrupt = interrupt;
        0
    }

    /// `pcre2_set_recursion_limit()`, an obsolete synonym of
    /// `set_depth_limit`.
    pub fn set_recursion_limit(&mut self, limit: u32) -> i32 {
        self.set_depth_limit(limit)
    }
}

/// The settings of a match context with its functions borrowed, which a
/// match reads. `MatchContext::settings` gives the ones of a context. The
/// C interface makes them on the stack for each call, as the original
/// takes no memory for them.
#[derive(Clone, Copy)]
pub struct MatchSettings<'a, U: CodeUnit = u8> {
    /// `pcre2_set_offset_limit()`.
    pub offset_limit: usize,
    /// `pcre2_set_heap_limit()`, in kibibytes.
    pub heap_limit: u32,
    /// `pcre2_set_match_limit()`.
    pub match_limit: u32,
    /// `pcre2_set_depth_limit()`.
    pub depth_limit: u32,
    /// The limit on the work of a match, `u64::MAX` for none.
    pub work_limit: u64,
    /// The memory of failures.
    pub failure_memory: FailureMemory,
    /// The function that can stop a match.
    pub interrupt: Option<&'a InterruptFn<'a>>,
    /// The function of `pcre2_set_callout()`.
    pub callout: Option<&'a CalloutFn<U>>,
    /// The function of `pcre2_set_substitute_callout()`.
    pub substitute_callout: Option<&'a SubstituteCalloutFn<U>>,
    /// The function of `pcre2_set_substitute_case_callout()`.
    pub substitute_case_callout: Option<&'a CaseCalloutFn<U>>,
}

impl<U: CodeUnit> Default for MatchSettings<'_, U> {
    /// The settings of a default context.
    #[inline]
    fn default() -> Self {
        MatchSettings {
            offset_limit: PCRE2_UNSET,
            heap_limit: HEAP_LIMIT,
            match_limit: MATCH_LIMIT,
            depth_limit: MATCH_LIMIT_DEPTH,
            work_limit: u64::MAX,
            failure_memory: FailureMemory::NONE,
            interrupt: None,
            callout: None,
            substitute_callout: None,
            substitute_case_callout: None,
        }
    }
}

/// The settings for the conversion of a glob or a POSIX pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConvertContext {
    glob_separator: u32,
    glob_escape: u32,
}

impl Default for ConvertContext {
    /// The separator of paths and the escape character of the system, like
    /// `default_convert_context` of the original.
    fn default() -> Self {
        if cfg!(windows) {
            ConvertContext {
                glob_separator: u32::from(b'\\'),
                glob_escape: u32::from(b'`'),
            }
        } else {
            ConvertContext {
                glob_separator: u32::from(b'/'),
                glob_escape: u32::from(b'\\'),
            }
        }
    }
}

impl ConvertContext {
    /// `pcre2_convert_context_create()`.
    pub fn new() -> Self {
        Self::default()
    }

    /// The separator of path parts in a glob.
    pub fn glob_separator(&self) -> u32 {
        self.glob_separator
    }

    /// `pcre2_set_glob_separator()`. The separator is `/`, `\` or `.`.
    pub fn set_glob_separator(&mut self, separator: u32) -> i32 {
        if !u8::try_from(separator).is_ok_and(|separator| b"/\\.".contains(&separator)) {
            return PCRE2_ERROR_BADDATA;
        }
        self.glob_separator = separator;
        0
    }

    /// The escape character of globs, or zero for none.
    pub fn glob_escape(&self) -> u32 {
        self.glob_escape
    }

    /// `pcre2_set_glob_escape()`. The escape is an ASCII punctuation
    /// character, or zero for none. The characters of glob syntax cannot be
    /// escapes, pcre2_context.c, `globpunct`.
    pub fn set_glob_escape(&mut self, escape: u32) -> i32 {
        let punctuation = u8::try_from(escape)
            .is_ok_and(|escape| escape.is_ascii_punctuation() && !b"!*-:?[]^".contains(&escape));
        if escape != 0 && !punctuation {
            return PCRE2_ERROR_BADDATA;
        }
        self.glob_escape = escape;
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::*;
    use crate::internal::*;

    #[test]
    fn compile_context_defaults_are_those_of_the_original() {
        let context = CompileContext::new();
        assert_eq!(context.max_pattern_length(), usize::MAX);
        assert_eq!(context.max_pattern_compiled_length(), usize::MAX);
        assert_eq!(context.bsr(), PCRE2_BSR_UNICODE);
        assert_eq!(context.newline(), PCRE2_NEWLINE_LF);
        assert_eq!(context.parens_nest_limit(), 250);
        assert_eq!(context.compile_extra_options(), 0);
        assert_eq!(context.max_varlookbehind(), 255);
        assert_eq!(context.optimization_flags(), 7);
    }

    #[test]
    fn match_context_defaults_are_those_of_the_original() {
        let context = MatchContext::new();
        assert_eq!(context.offset_limit(), usize::MAX);
        assert_eq!(context.heap_limit(), 20_000_000);
        assert_eq!(context.match_limit(), 10_000_000);
        assert_eq!(context.depth_limit(), 10_000_000);
    }

    #[test]
    fn bsr_accepts_the_two_conventions_only() {
        let mut context = CompileContext::new();
        assert_eq!(context.set_bsr(PCRE2_BSR_ANYCRLF), 0);
        assert_eq!(context.bsr(), PCRE2_BSR_ANYCRLF);
        assert_eq!(context.set_bsr(0), PCRE2_ERROR_BADDATA);
        assert_eq!(context.set_bsr(3), PCRE2_ERROR_BADDATA);
        assert_eq!(context.bsr(), PCRE2_BSR_ANYCRLF);
        assert_eq!(context.set_bsr(PCRE2_BSR_UNICODE), 0);
        assert_eq!(context.bsr(), PCRE2_BSR_UNICODE);
    }

    #[test]
    fn newline_accepts_the_six_conventions_only() {
        let mut context = CompileContext::new();
        for newline in PCRE2_NEWLINE_CR..=PCRE2_NEWLINE_NUL {
            assert_eq!(context.set_newline(newline), 0);
            assert_eq!(context.newline(), newline);
        }
        assert_eq!(context.set_newline(0), PCRE2_ERROR_BADDATA);
        assert_eq!(context.set_newline(7), PCRE2_ERROR_BADDATA);
        assert_eq!(context.newline(), PCRE2_NEWLINE_NUL);
    }

    #[test]
    fn plain_setters_store_any_value() {
        let mut compile = CompileContext::new();
        assert_eq!(compile.set_max_pattern_length(10), 0);
        assert_eq!(compile.set_max_pattern_compiled_length(20), 0);
        assert_eq!(compile.set_max_varlookbehind(30), 0);
        assert_eq!(compile.set_parens_nest_limit(40), 0);
        assert_eq!(compile.set_compile_extra_options(u32::MAX), 0);
        assert_eq!(compile.max_pattern_length(), 10);
        assert_eq!(compile.max_pattern_compiled_length(), 20);
        assert_eq!(compile.max_varlookbehind(), 30);
        assert_eq!(compile.parens_nest_limit(), 40);
        assert_eq!(compile.compile_extra_options(), u32::MAX);

        let mut matching = MatchContext::new();
        assert_eq!(matching.set_offset_limit(1), 0);
        assert_eq!(matching.set_heap_limit(2), 0);
        assert_eq!(matching.set_match_limit(3), 0);
        assert_eq!(matching.set_depth_limit(4), 0);
        assert_eq!(matching.offset_limit(), 1);
        assert_eq!(matching.heap_limit(), 2);
        assert_eq!(matching.match_limit(), 3);
        assert_eq!(matching.depth_limit(), 4);
    }

    #[test]
    fn optimize_directives_switch_single_bits() {
        let mut context = CompileContext::new();
        assert_eq!(context.set_optimize(PCRE2_OPTIMIZATION_NONE), 0);
        assert_eq!(context.optimization_flags(), 0);

        assert_eq!(context.set_optimize(PCRE2_AUTO_POSSESS), 0);
        assert_eq!(context.optimization_flags(), PCRE2_OPTIM_AUTO_POSSESS);
        assert_eq!(context.set_optimize(PCRE2_START_OPTIMIZE), 0);
        assert_eq!(
            context.optimization_flags(),
            PCRE2_OPTIM_AUTO_POSSESS | PCRE2_OPTIM_START_OPTIMIZE
        );
        assert_eq!(context.set_optimize(PCRE2_AUTO_POSSESS_OFF), 0);
        assert_eq!(context.optimization_flags(), PCRE2_OPTIM_START_OPTIMIZE);

        assert_eq!(context.set_optimize(PCRE2_OPTIMIZATION_FULL), 0);
        assert_eq!(context.optimization_flags(), PCRE2_OPTIMIZATION_ALL);
        assert_eq!(context.set_optimize(PCRE2_DOTSTAR_ANCHOR_OFF), 0);
        assert_eq!(
            context.optimization_flags(),
            PCRE2_OPTIM_AUTO_POSSESS | PCRE2_OPTIM_START_OPTIMIZE
        );
        assert_eq!(context.set_optimize(PCRE2_DOTSTAR_ANCHOR), 0);
        assert_eq!(context.set_optimize(PCRE2_START_OPTIMIZE_OFF), 0);
        assert_eq!(
            context.optimization_flags(),
            PCRE2_OPTIM_AUTO_POSSESS | PCRE2_OPTIM_DOTSTAR_ANCHOR
        );
    }

    #[test]
    fn optimize_directives_set_and_clear_instead_of_toggling() {
        let mut context = CompileContext::new();
        assert_eq!(context.set_optimize(PCRE2_AUTO_POSSESS), 0);
        assert_eq!(context.optimization_flags(), PCRE2_OPTIMIZATION_ALL);
        assert_eq!(context.set_optimize(PCRE2_OPTIMIZATION_NONE), 0);
        assert_eq!(context.set_optimize(PCRE2_AUTO_POSSESS_OFF), 0);
        assert_eq!(context.optimization_flags(), 0);
    }

    #[test]
    fn recursion_limit_is_the_depth_limit() {
        let mut context = MatchContext::new();
        assert_eq!(context.set_recursion_limit(5), 0);
        assert_eq!(context.depth_limit(), 5);
    }

    #[test]
    fn unknown_optimize_directives_are_rejected() {
        let mut context = CompileContext::new();
        for directive in [2, 63, 70, u32::MAX] {
            assert_eq!(context.set_optimize(directive), PCRE2_ERROR_BADOPTION);
        }
        assert_eq!(context.optimization_flags(), PCRE2_OPTIMIZATION_ALL);
    }
}
