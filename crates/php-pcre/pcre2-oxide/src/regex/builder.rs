//! Compiling a pattern with options.

use std::fmt;
use std::panic::{RefUnwindSafe, UnwindSafe};
use std::sync::Arc;
use std::time::Duration;

use super::{Error, ErrorKind, Limits, Regex};
use crate::compile::compile;
use crate::consts::*;
use crate::context::{CompileContext, MatchContext};
use crate::r#match::callout::{Callout, CalloutBlock};

/// Compiles a pattern with options. All of them are off at first, as in
/// `pcre2_compile()` with no options.
#[derive(Clone, Debug, Default)]
pub struct RegexBuilder {
    options: u32,
    extra_options: u32,
    newline: Option<u32>,
    match_limit: Option<u32>,
    depth_limit: Option<u32>,
    heap_limit: Option<u32>,
    work_limit: Option<u64>,
    failure_memory: u32,
    timeout: Option<Duration>,
    callout: Option<CalloutHook>,
}

/// The callout function of a builder. A closure has no `Debug` of its own.
#[derive(Clone)]
struct CalloutHook(Callout);

// A panic in the callout unwinds through the search as in `Regex`, which
// keeps the same function. The state of the function is the business of the
// caller.
impl UnwindSafe for CalloutHook {}
impl RefUnwindSafe for CalloutHook {}

impl fmt::Debug for CalloutHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Callout")
    }
}

impl RegexBuilder {
    /// A builder with all options off.
    pub fn new() -> RegexBuilder {
        RegexBuilder::default()
    }

    /// Compiles `pattern` with the options of the builder. A pattern that
    /// PCRE2 rejects, or an option it does not know, gives an error of kind
    /// `Compile` with the number and offset of the original.
    pub fn build(&self, pattern: &str) -> Result<Regex, Error> {
        self.build_bytes(pattern.as_bytes())
    }

    /// Compiles a pattern of bytes, as [`build`](RegexBuilder::build) does
    /// for a string. With [`utf`](RegexBuilder::utf) the bytes must be valid
    /// UTF-8.
    pub fn build_bytes(&self, pattern: &[u8]) -> Result<Regex, Error> {
        let mut context = CompileContext::new();
        if let Some(newline) = self.newline {
            let rc = context.set_newline(newline);
            if rc < 0 {
                return Err(Error::new(ErrorKind::Compile, rc, None));
            }
        }
        context.set_compile_extra_options(self.extra_options);
        let code = compile(pattern, self.options, Some(&context))?;
        let limits = [self.match_limit, self.depth_limit, self.heap_limit];
        let custom = limits.iter().any(Option::is_some)
            || self.work_limit.is_some()
            || self.failure_memory != 0
            || self.timeout.is_some()
            || self.callout.is_some();
        let limits = custom.then(|| {
            let mut context = MatchContext::new();
            if let Some(limit) = self.match_limit {
                context.set_match_limit(limit);
            }
            if let Some(limit) = self.depth_limit {
                context.set_depth_limit(limit);
            }
            if let Some(limit) = self.heap_limit {
                context.set_heap_limit(limit);
            }
            if let Some(limit) = self.work_limit {
                context.set_work_limit(limit);
            }
            context.set_failure_memory(self.failure_memory);
            if let Some(CalloutHook(callout)) = &self.callout {
                context.set_callout(Some(Arc::clone(callout)));
            }
            Arc::new(Limits {
                context,
                timeout: self.timeout,
            })
        });
        Ok(Regex::from_parts(pattern, code, limits))
    }

    fn flag(&mut self, option: u32, yes: bool) -> &mut RegexBuilder {
        if yes {
            self.options |= option;
        } else {
            self.options &= !option;
        }
        self
    }

    /// Letters match without regard to case, `PCRE2_CASELESS`. With `utf`
    /// this applies to all of Unicode.
    pub fn caseless(&mut self, yes: bool) -> &mut RegexBuilder {
        self.flag(PCRE2_CASELESS, yes)
    }

    /// `.` matches a newline too, `PCRE2_DOTALL`.
    pub fn dotall(&mut self, yes: bool) -> &mut RegexBuilder {
        self.flag(PCRE2_DOTALL, yes)
    }

    /// White space and `#` comments in the pattern are ignored,
    /// `PCRE2_EXTENDED`.
    pub fn extended(&mut self, yes: bool) -> &mut RegexBuilder {
        self.flag(PCRE2_EXTENDED, yes)
    }

    /// `^` and `$` match at the start and end of each line,
    /// `PCRE2_MULTILINE`.
    pub fn multi_line(&mut self, yes: bool) -> &mut RegexBuilder {
        self.flag(PCRE2_MULTILINE, yes)
    }

    /// The pattern and the subject are UTF-8, `PCRE2_UTF`. A subject with
    /// invalid UTF-8 gives an error of kind `Match` with the offset of the
    /// bad character.
    pub fn utf(&mut self, yes: bool) -> &mut RegexBuilder {
        self.flag(PCRE2_UTF, yes)
    }

    /// Classes such as `\w` and `\d` follow the Unicode properties,
    /// `PCRE2_UCP`. Without `utf` they apply to the 256 values of a byte.
    pub fn ucp(&mut self, yes: bool) -> &mut RegexBuilder {
        self.flag(PCRE2_UCP, yes)
    }

    /// A line ends at `\r`, `\n` or `\r\n`, `PCRE2_NEWLINE_ANYCRLF`.
    /// Otherwise it ends at `\n`, the default of PCRE2. It replaces the
    /// choice of [`newline`](RegexBuilder::newline).
    pub fn crlf(&mut self, yes: bool) -> &mut RegexBuilder {
        self.newline = yes.then_some(PCRE2_NEWLINE_ANYCRLF);
        self
    }

    /// The characters that end a line, one of the `PCRE2_NEWLINE_` values of
    /// [`raw`](crate::raw), as in `pcre2_set_newline()`. Any other value
    /// makes `build` fail with `PCRE2_ERROR_BADDATA`.
    pub fn newline(&mut self, newline: u32) -> &mut RegexBuilder {
        self.newline = Some(newline);
        self
    }

    /// Sets the compile options to `bits`, any of the `PCRE2_` options of
    /// `pcre2_compile()` in [`raw`](crate::raw). It replaces the options set
    /// before, those of the methods by name too.
    pub fn options(&mut self, bits: u32) -> &mut RegexBuilder {
        self.options = bits;
        self
    }

    /// Sets the extra options to `bits`, the `PCRE2_EXTRA_` options of
    /// [`raw`](crate::raw), as `pcre2_set_compile_extra_options()` does. It
    /// replaces the extra options set before.
    pub fn extra_options(&mut self, bits: u32) -> &mut RegexBuilder {
        self.extra_options = bits;
        self
    }

    /// The largest number of calls of the internal match function at one
    /// start position, `pcre2_set_match_limit()`. A search that needs more
    /// fails with `PCRE2_ERROR_MATCHLIMIT`. The count starts again at each
    /// position, so a search of a long subject can make many times as many
    /// calls. [`work_limit`](RegexBuilder::work_limit) counts over all of
    /// them.
    pub fn match_limit(&mut self, limit: u32) -> &mut RegexBuilder {
        self.match_limit = Some(limit);
        self
    }

    /// The deepest nesting of backtracking at one start position,
    /// `pcre2_set_depth_limit()`. A search that goes deeper fails with
    /// `PCRE2_ERROR_DEPTHLIMIT`.
    pub fn depth_limit(&mut self, limit: u32) -> &mut RegexBuilder {
        self.depth_limit = Some(limit);
        self
    }

    /// The most memory for backtracking in one search, in kibibytes,
    /// `pcre2_set_heap_limit()`. A search that needs more fails with
    /// `PCRE2_ERROR_HEAPLIMIT`.
    pub fn heap_limit(&mut self, limit: u32) -> &mut RegexBuilder {
        self.heap_limit = Some(limit);
        self
    }

    /// The most work in one search, over all its start positions. A search
    /// that needs more fails with an error for which
    /// [`Error::is_work_limit`] is true. PCRE2 has no such limit.
    ///
    /// A step of backtracking is one unit of work, and a longer pass over
    /// the subject counts by its length. A search takes the same work each
    /// time and on any machine, while a [`timeout`](RegexBuilder::timeout)
    /// depends on the load. Another version of this crate may count in
    /// another way.
    ///
    /// Each search of an iterator has the whole limit, and
    /// [`replace_all`](Regex::replace_all) is one search.
    ///
    /// ```
    /// use pcre2_oxide::RegexBuilder;
    ///
    /// let slow = RegexBuilder::new().work_limit(100_000).build("(?:a|a)+b").unwrap();
    /// assert!(slow.is_match(b"aaab").unwrap());
    /// let subject = [&b"a".repeat(60)[..], b"-b"].concat();
    /// assert!(slow.is_match(&subject).unwrap_err().is_work_limit());
    /// ```
    pub fn work_limit(&mut self, limit: u64) -> &mut RegexBuilder {
        self.work_limit = Some(limit);
        self
    }

    /// Lets a search remember the places from which the rest of the pattern
    /// failed, in up to `limit` kibibytes. A pattern such as `(?:a|a)+b` then
    /// takes at most time that grows with the square of the subject, where
    /// PCRE2 takes time that doubles with each character and ends at its
    /// match limit. The result of a search stays the same. 0 turns the
    /// memory off, which is the default.
    ///
    /// A search uses the memory after some thousands of steps of
    /// backtracking at one start position, so others do not pay for it. The
    /// memory needs four bytes for each unit of the compiled pattern and a
    /// few kibibytes more, and a smaller limit turns it off. When it is full,
    /// it starts again empty a few times and then keeps what it has, so the
    /// search goes on as a plain one.
    ///
    /// The memory has no effect on a pattern with a back reference, a call
    /// of a group, a condition, a verb, a callout, a script run, `\K`, a
    /// lookaround that is not atomic or a lookbehind of varying length. A
    /// [`timeout`](RegexBuilder::timeout) stops those.
    ///
    /// ```
    /// use pcre2_oxide::RegexBuilder;
    ///
    /// let regex = RegexBuilder::new().failure_memory(1024).build("(?:a|a)+b").unwrap();
    /// let subject = [&b"a".repeat(5_000)[..], b"-b"].concat();
    /// assert!(!regex.is_match(&subject).unwrap());
    /// ```
    pub fn failure_memory(&mut self, limit: u32) -> &mut RegexBuilder {
        self.failure_memory = limit;
        self
    }

    /// The most time for one search. A search that takes longer fails with
    /// an error for which [`Error::is_timeout`] is true. PCRE2 has no such
    /// limit.
    ///
    /// A search reads the clock again and again while it runs and ends
    /// shortly after its time. A short search can end with its result
    /// before it reads the clock at all. The time of
    /// [`build`](RegexBuilder::build) has no limit. Each search of an iterator has the whole
    /// time, and [`replace_all`](Regex::replace_all) is one search. A
    /// [`Stop`](crate::Stop) gives one time to many searches together.
    ///
    /// On `wasm32-unknown-unknown`, which has no clock, a search with a
    /// timeout panics.
    ///
    /// ```
    /// use pcre2_oxide::RegexBuilder;
    /// use std::time::Duration;
    ///
    /// let slow = RegexBuilder::new()
    ///     .timeout(Duration::from_millis(20))
    ///     .build("(?:a|a)+b")
    ///     .unwrap();
    /// let subject = [&b"a".repeat(60)[..], b"-b"].concat();
    /// assert!(slow.is_match(&subject).unwrap_err().is_timeout());
    /// ```
    pub fn timeout(&mut self, time: Duration) -> &mut RegexBuilder {
        self.timeout = Some(time);
        self
    }

    /// A function that the search calls at each callout of the pattern,
    /// `(?C1)` or `(?C"text")`, as `pcre2_set_callout()` does. With
    /// `PCRE2_AUTO_CALLOUT` in [`options`](RegexBuilder::options) it is
    /// called before each item too.
    ///
    /// The function sees the position in the subject, the groups set so far
    /// and the number or text of the callout. A result of 0 lets the match
    /// go on. A positive result fails it at this point, so the search
    /// backtracks as after any other failed item. A negative result ends
    /// the search. `PCRE2_ERROR_NOMATCH` ends it with no match. A number
    /// from `PCRE2_ERROR_CALLOUT_MAX` down gives an error of kind `Match`
    /// with this number, for the errors of the application. The other
    /// negative numbers belong to the library and give the error
    /// `PCRE2_ERROR_CALLOUT`.
    /// A search with [`replace`](Regex::replace) or
    /// [`substitute`](Regex::substitute) calls it too.
    ///
    /// So a callout can test a condition that the syntax of PCRE2 has no
    /// item for, as `(?{ code })` of Perl does. Here a number matches only
    /// up to 255.
    ///
    /// ```
    /// use pcre2_oxide::RegexBuilder;
    ///
    /// let byte = RegexBuilder::new()
    ///     .callout(|block| {
    ///         let (start, end) = (block.offset_vector.get(2), block.offset_vector.get(3));
    ///         let digits = &block.subject[start.unwrap()..end.unwrap()];
    ///         let value = std::str::from_utf8(digits).unwrap().parse::<u32>();
    ///         value.map_or(1, |value| i32::from(value > 255))
    ///     })
    ///     .build(r"\b(\d+)(?C1)\b")
    ///     .unwrap();
    /// assert_eq!(byte.find(b"300 42").unwrap().unwrap().range(), 4..6);
    /// ```
    ///
    /// The function runs on the thread of the search and may run in many
    /// searches at once, so state that it changes needs a `Mutex` or an
    /// atomic. A `Regex` built with a callout keeps it for all its searches.
    pub fn callout<F>(&mut self, callout: F) -> &mut RegexBuilder
    where
        F: Fn(&CalloutBlock) -> i32 + Send + Sync + 'static,
    {
        self.callout = Some(CalloutHook(Arc::new(callout)));
        self
    }
}
