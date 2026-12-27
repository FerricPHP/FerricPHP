//! The error of the Rust interface, with the number, the offset and the
//! message of the original.

use std::fmt;

use crate::compile::CompileError;
use crate::consts::{PCRE2_ERROR_CANCELLED, PCRE2_ERROR_TIMEOUT, PCRE2_ERROR_WORKLIMIT};
use crate::convert::ConvertError;
use crate::error::error_message;

/// What failed.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// Compiling a pattern.
    Compile,
    /// Matching a subject.
    Match,
    /// Substituting a replacement.
    Substitute,
    /// Converting a glob or POSIX pattern with
    /// [`raw::pattern_convert`](crate::raw::pattern_convert).
    Convert,
}

/// An error of PCRE2.
///
/// The number is the one of the original. A compile error has a positive
/// number from 101 and the offset in the pattern at which it was found. A
/// pattern that is no valid UTF has a negative `PCRE2_ERROR_UTF` number
/// instead. The other errors have the negative `PCRE2_ERROR_` numbers of
/// `raw`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    kind: ErrorKind,
    code: i32,
    offset: Option<usize>,
}

impl Error {
    pub(crate) fn new(kind: ErrorKind, code: i32, offset: Option<usize>) -> Error {
        Error { kind, code, offset }
    }

    /// What failed.
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// The number of the error, one of the `PCRE2_ERROR_` values of `raw`.
    pub fn code(&self) -> i32 {
        self.code
    }

    /// The offset of the error. For a compile error it is the offset in the
    /// pattern, for a substitution the offset in the replacement, and for a
    /// subject that is no valid UTF string the offset of the bad character.
    pub fn offset(&self) -> Option<usize> {
        self.offset
    }

    /// Whether the search took longer than the time of
    /// [`RegexBuilder::timeout`](crate::RegexBuilder::timeout) or
    /// [`Stop::after`](crate::Stop::after).
    pub fn is_timeout(&self) -> bool {
        self.code == PCRE2_ERROR_TIMEOUT
    }

    /// Whether [`Stop::cancel`](crate::Stop::cancel) ended the search.
    pub fn is_cancelled(&self) -> bool {
        self.code == PCRE2_ERROR_CANCELLED
    }

    /// Whether the search needed more work than
    /// [`RegexBuilder::work_limit`](crate::RegexBuilder::work_limit) allows.
    pub fn is_work_limit(&self) -> bool {
        self.code == PCRE2_ERROR_WORKLIMIT
    }

    /// The message of the original for the number, the text that
    /// `pcre2_get_error_message()` gives. The errors of a timeout, a stop
    /// and a work limit are additions of this crate with texts of its own.
    pub fn message(&self) -> &'static str {
        error_message(self.code).unwrap_or("unknown error")
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            ErrorKind::Compile => "pattern error",
            ErrorKind::Match => "match error",
            ErrorKind::Substitute => "replacement error",
            ErrorKind::Convert => "conversion error",
        };
        match self.offset {
            Some(offset) => write!(f, "{what} at offset {offset}: {}", self.message()),
            None => write!(f, "{what}: {}", self.message()),
        }
    }
}

impl std::error::Error for Error {}

impl From<CompileError> for Error {
    fn from(error: CompileError) -> Error {
        Error::new(ErrorKind::Compile, error.code, Some(error.offset))
    }
}

impl From<ConvertError> for Error {
    fn from(error: ConvertError) -> Error {
        Error::new(ErrorKind::Convert, error.code, Some(error.offset))
    }
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Error::from(*self).fmt(f)
    }
}

impl std::error::Error for CompileError {}

impl fmt::Display for ConvertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Error::from(*self).fmt(f)
    }
}

impl std::error::Error for ConvertError {}

// An error can go to another thread and into `Box<dyn Error + Send + Sync>`.
const _: () = {
    const fn shared<T: Send + Sync + 'static>() {}
    shared::<Error>();
    shared::<CompileError>();
    shared::<ConvertError>();
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::*;
    use crate::raw::compile;

    fn compile_box(pattern: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
        compile(pattern, 0, None)?;
        Ok(())
    }

    fn compile_error(pattern: &[u8]) -> Result<(), Error> {
        compile(pattern, 0, None)?;
        Ok(())
    }

    #[test]
    fn compile_error_goes_through_question_mark() {
        let error = compile_box(b"(abc").unwrap_err();
        assert_eq!(
            error.to_string(),
            "pattern error at offset 4: missing closing parenthesis"
        );
        let error = compile_error(b"a{2,1}").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Compile);
        assert_eq!(error.code(), PCRE2_ERROR_QUANTIFIER_OUT_OF_ORDER);
        assert_eq!(error.offset(), Some(5));
        assert_eq!(error.message(), error_message(error.code()).unwrap());
        assert!(compile_error(b"abc").is_ok());
    }

    #[test]
    fn texts_of_other_kinds() {
        let error = Error::new(ErrorKind::Match, PCRE2_ERROR_MATCHLIMIT, None);
        assert_eq!(error.to_string(), "match error: match limit exceeded");
        let error = Error::new(ErrorKind::Substitute, PCRE2_ERROR_BADREPESCAPE, Some(3));
        assert_eq!(
            error.to_string(),
            format!("replacement error at offset 3: {}", error.message())
        );
        assert_eq!(
            Error::new(ErrorKind::Match, 1, None).message(),
            "unknown error"
        );
    }

    #[test]
    fn raw_errors_have_texts() {
        let error = compile(b"(abc", 0, None).err().unwrap();
        assert_eq!(
            error.to_string(),
            "pattern error at offset 4: missing closing parenthesis"
        );
        let error = ConvertError {
            code: PCRE2_ERROR_CONVERT_SYNTAX,
            offset: 2,
        };
        assert_eq!(
            error.to_string(),
            format!(
                "conversion error at offset 2: {}",
                error_message(PCRE2_ERROR_CONVERT_SYNTAX).unwrap()
            )
        );
        assert_eq!(Error::from(error).offset(), Some(2));
        assert_eq!(Error::from(error).kind(), ErrorKind::Convert);
    }
}
