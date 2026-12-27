// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! PHP's `ext/fileinfo` for phprust, on a safe Rust port of the libmagic
//! 5.48 php-src bundles ([`libmagic`]), with its magic database built in.
//!
//! * [`Finfo`] — the state behind a `finfo` object: `finfo_open()` /
//!   `new finfo()` ([`Finfo::open`]), `finfo_set_flags()`,
//!   `finfo_file()` ([`Finfo::file`], [`Finfo::file_handle`],
//!   [`Finfo::reader`]) and `finfo_buffer()` ([`Finfo::buffer`]).
//! * [`mime_content_type`] / [`mime_content_type_stream`].
//! * Argument validation with PHP's exact texts: [`check_filename`],
//!   [`check_mime_content_type_filename`], [`mime_content_type_type_error`],
//!   [`buffer_context_deprecation`], [`INVALID_OBJECT`],
//!   [`CONSTRUCTOR_FAILED`].
//!
//! # Conventions
//!
//! Warnings are delivered, in PHP's order, to a caller-supplied sink as
//! [`Warning`] values without the `function(): ` prefix; the VM adds it
//! (`Warning::param` is the extra `function(param)` docref argument PHP's
//! stream layer uses, e.g. `finfo_open(/x): Failed to open stream: …`).
//! When `new finfo()` fails, PHP's constructor turns the *first* warning
//! into an `Exception` (or throws [`CONSTRUCTOR_FAILED`] if there was none).
//! A CDF file whose tables would exceed `memory_limit` makes the reader
//! fail as PHP's fallible allocation does, leaving the "Allowed memory
//! size exhausted" error pending in `php-memlimit` for the VM to raise.

pub mod libmagic;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::{FileExt, MetadataExt};

use libmagic::MagicSet;
pub use libmagic::StreamIo;

/// `FILEINFO_NONE`.
pub const FILEINFO_NONE: i64 = 0x0;
/// `FILEINFO_SYMLINK`.
pub const FILEINFO_SYMLINK: i64 = 0x2;
/// `FILEINFO_MIME`.
pub const FILEINFO_MIME: i64 = FILEINFO_MIME_TYPE | FILEINFO_MIME_ENCODING;
/// `FILEINFO_MIME_TYPE`.
pub const FILEINFO_MIME_TYPE: i64 = 0x10;
/// `FILEINFO_MIME_ENCODING`.
pub const FILEINFO_MIME_ENCODING: i64 = 0x400;
/// `FILEINFO_DEVICES`.
pub const FILEINFO_DEVICES: i64 = 0x8;
/// `FILEINFO_CONTINUE`.
pub const FILEINFO_CONTINUE: i64 = 0x20;
/// `FILEINFO_PRESERVE_ATIME`.
pub const FILEINFO_PRESERVE_ATIME: i64 = 0x80;
/// `FILEINFO_RAW`.
pub const FILEINFO_RAW: i64 = 0x100;
/// `FILEINFO_APPLE`.
pub const FILEINFO_APPLE: i64 = 0x800;
/// `FILEINFO_EXTENSION`.
pub const FILEINFO_EXTENSION: i64 = 0x0100_0000;

/// Every `FILEINFO_*` constant, in registration order.
pub const CONSTANTS: &[(&str, i64)] = &[
    ("FILEINFO_NONE", FILEINFO_NONE),
    ("FILEINFO_SYMLINK", FILEINFO_SYMLINK),
    ("FILEINFO_MIME", FILEINFO_MIME),
    ("FILEINFO_MIME_TYPE", FILEINFO_MIME_TYPE),
    ("FILEINFO_MIME_ENCODING", FILEINFO_MIME_ENCODING),
    ("FILEINFO_DEVICES", FILEINFO_DEVICES),
    ("FILEINFO_CONTINUE", FILEINFO_CONTINUE),
    ("FILEINFO_PRESERVE_ATIME", FILEINFO_PRESERVE_ATIME),
    ("FILEINFO_RAW", FILEINFO_RAW),
    ("FILEINFO_APPLE", FILEINFO_APPLE),
    ("FILEINFO_EXTENSION", FILEINFO_EXTENSION),
];

/// What `finfo_file()` returns for directories.
pub const DIRECTORY: &[u8] = b"directory";
/// The `Error` thrown when a `finfo` object was never constructed.
pub const INVALID_OBJECT: &str = "Invalid finfo object";
/// The `Exception` thrown by a failing constructor that emitted no warning.
pub const CONSTRUCTOR_FAILED: &str = "Constructor failed";

/// A PHP warning (or notice), without the `function(): ` prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// The docref parameter shown as `function(param): …` (stream-open
    /// failures carry the path, like PHP's wrapper error reporting).
    pub param: Option<String>,
    /// The message text.
    pub message: String,
    /// An `E_NOTICE` rather than an `E_WARNING`.
    pub notice: bool,
}

impl Warning {
    /// PHP's stream-layer "Failed to open stream" warning for `path`.
    pub fn open_failed(path: &[u8], err: &std::io::Error) -> Self {
        Self {
            param: Some(php_runtime::message::text(path).into_owned()),
            message: format!("Failed to open stream: {}", strerror(err)),
            notice: false,
        }
    }
}

/// An exception/error to throw, with its full message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Thrown {
    /// `ValueError`.
    ValueError(String),
    /// `TypeError`.
    TypeError(String),
    /// `Error`.
    Error(String),
}

/// Whether a function was invoked procedurally (`finfo_file($f, …)`) or as
/// a method (`$f->file(…)`): PHP's messages name the function and number
/// the arguments differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallStyle {
    /// `finfo_*()`.
    Function,
    /// `finfo::*()`.
    Method,
}

/// The text `strerror()` gives for `err` (Rust appends ` (os error N)`).
pub fn strerror(err: &std::io::Error) -> String {
    let text = err.to_string();
    match text.rfind(" (os error ") {
        Some(i) if err.raw_os_error().is_some() => text[..i].to_owned(),
        _ => text,
    }
}

/// The `finfo_file()`/`finfo::file()` checks on `$filename` that are not
/// plain type juggling: the null-byte check of the `P` specifier (done
/// before the "Invalid finfo object" check) and the empty-string check
/// (done after it).
pub fn check_filename(style: CallStyle, filename: &[u8]) -> Result<(), Thrown> {
    let (func, arg) = match style {
        CallStyle::Function => ("finfo_file", 2),
        CallStyle::Method => ("finfo::file", 1),
    };
    if filename.contains(&0) {
        return Err(Thrown::ValueError(format!(
            "{func}(): Argument #{arg} ($filename) must not contain any null bytes"
        )));
    }
    if filename.is_empty() {
        return Err(Thrown::ValueError(format!(
            "{func}(): Argument #{arg} ($filename) must not be empty"
        )));
    }
    Ok(())
}

/// The `$magic_database` null-byte check (`p!` specifier).
pub fn check_magic_database(style: CallStyle, database: &[u8]) -> Result<(), Thrown> {
    let func = match style {
        CallStyle::Function => "finfo_open",
        CallStyle::Method => "finfo::__construct",
    };
    if database.contains(&0) {
        return Err(Thrown::ValueError(format!(
            "{func}(): Argument #2 ($magic_database) must not contain any null bytes"
        )));
    }
    Ok(())
}

/// `mime_content_type()`'s checks on a string `$filename`.
pub fn check_mime_content_type_filename(filename: &[u8]) -> Result<(), Thrown> {
    if filename.is_empty() {
        return Err(Thrown::ValueError(
            "mime_content_type(): Argument #1 ($filename) must not be empty".into(),
        ));
    }
    if filename.contains(&0) {
        return Err(Thrown::TypeError(
            "mime_content_type(): Argument #1 ($filename) must not contain any null bytes".into(),
        ));
    }
    Ok(())
}

/// `mime_content_type()` given neither a string nor a resource; `type_name`
/// is `zend_zval_value_name()` (`int`, `null`, `stdClass`, `array`, …).
pub fn mime_content_type_type_error(type_name: &str) -> Thrown {
    Thrown::TypeError(format!(
        "mime_content_type(): Argument #1 ($filename) must be of type resource|string, {type_name} given"
    ))
}

/// The `E_DEPRECATED` text `finfo_buffer()` emits when a `$context` is
/// passed (4 arguments procedurally, 3 as a method).
pub fn buffer_context_deprecation() -> &'static str {
    "The $context parameter has no effect for finfo_buffer()"
}

/// The `libmagic` row of `phpinfo()`: `magic_version()` as `"5.48"`.
pub fn libmagic_version() -> String {
    let v = libmagic::magic_version();
    format!("{}.{}", v / 100, v % 100)
}

/// `expand_filepath()` in `CWD_EXPAND` mode: makes `path` absolute against
/// `cwd` and folds `.`/`..`/repeated slashes, without resolving symlinks.
/// `None` when the result would exceed `MAXPATHLEN`.
pub fn expand_filepath(path: &[u8], cwd: &[u8]) -> Option<Vec<u8>> {
    let mut full = Vec::with_capacity(cwd.len() + path.len() + 1);
    if !path.starts_with(b"/") {
        full.extend_from_slice(cwd);
        full.push(b'/');
    }
    full.extend_from_slice(path);
    let mut parts: Vec<&[u8]> = Vec::new();
    for seg in full.split(|&b| b == b'/') {
        match seg {
            b"" | b"." => {}
            b".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    let mut out = Vec::with_capacity(full.len());
    for p in &parts {
        out.push(b'/');
        out.extend_from_slice(p);
    }
    if out.is_empty() {
        out.push(b'/');
    }
    (out.len() < 4096).then_some(out)
}

/// The state of a `finfo` object: an open, loaded magic set.
pub struct Finfo {
    ms: MagicSet,
}

impl std::fmt::Debug for Finfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Finfo")
            .field("flags", &self.ms.flags)
            .finish_non_exhaustive()
    }
}

/// `(int)` of a `zend_long`, as PHP passes `$flags` to `magic_setflags()`.
#[allow(clippy::cast_possible_truncation)]
fn c_int(v: i64) -> i32 {
    v as i32
}

/// `"%s"` of a C string that may be `NULL`.
fn c_str_or_null(s: Option<&[u8]>) -> String {
    s.map_or_else(
        || "(null)".to_owned(),
        |s| php_runtime::message::text(s).into_owned(),
    )
}

/// The "Failed identify data %d:%s" warning, from `magic_errno()` and
/// `magic_error()`.
fn failed_identify(ms: &MagicSet) -> Warning {
    Warning::new(format!(
        "Failed identify data {}:{}",
        libmagic::magic_errno(ms),
        c_str_or_null(libmagic::magic_error(ms))
    ))
}

impl Finfo {
    /// `finfo_open($flags, $magic_database)` / `finfo::__construct()`.
    ///
    /// `magic_database` is `None` (or empty) for the built-in database
    /// (or `$MAGIC`); otherwise it must already be open_basedir-checked
    /// and expanded (see [`expand_filepath`]), and a `:`-separated list of
    /// files/directories.  Returns `None` after emitting PHP's warnings
    /// (ending with `Failed to load magic database at "<path>"`).
    pub fn open(
        flags: i64,
        magic_database: Option<&[u8]>,
        warn: &mut dyn FnMut(Warning),
    ) -> Option<Self> {
        let Some(mut ms) = libmagic::magic_open(c_int(flags)) else {
            warn(Warning::new(format!("Invalid mode '{flags}'.")));
            return None;
        };
        let file = magic_database.filter(|d| !d.is_empty());
        let rc = libmagic::magic_load(&mut ms, file);
        for w in ms.take_warnings() {
            warn(w);
        }
        if rc == -1 {
            warn(Warning::new(format!(
                "Failed to load magic database at \"{}\"",
                c_str_or_null(file)
            )));
            return None;
        }
        Some(Self { ms })
    }

    /// `finfo_set_flags()`.
    pub fn set_flags(&mut self, flags: i64) {
        // Only fails for MAGIC_PRESERVE_ATIME without utime(); PHP ignores it.
        let _ = libmagic::magic_setflags(&mut self.ms, c_int(flags));
    }

    /// `magic_getflags()`.
    pub fn flags(&self) -> i32 {
        libmagic::magic_getflags(&self.ms)
    }

    /// Runs `f` with the per-call `$flags` applied when non-zero (restored
    /// afterwards, as `finfo_file()`/`finfo_buffer()` do), emitting the
    /// warnings raised meanwhile.
    fn with_flags<R>(
        &mut self,
        flags: i64,
        warn: &mut dyn FnMut(Warning),
        f: impl FnOnce(&mut MagicSet) -> R,
    ) -> R {
        let old = libmagic::magic_getflags(&self.ms);
        if flags != 0 {
            let _ = libmagic::magic_setflags(&mut self.ms, c_int(flags));
        }
        let r = f(&mut self.ms);
        if flags != 0 {
            let _ = libmagic::magic_setflags(&mut self.ms, old);
        }
        for w in self.ms.take_warnings() {
            warn(w);
        }
        r
    }

    /// `finfo_buffer($finfo, $string, $flags)`.
    pub fn buffer(
        &mut self,
        data: &[u8],
        flags: i64,
        warn: &mut dyn FnMut(Warning),
    ) -> Option<Vec<u8>> {
        let r = self.with_flags(flags, warn, |ms| libmagic::magic_buffer(ms, data));
        if r.is_none() {
            warn(failed_identify(&self.ms));
        }
        r
    }

    /// `finfo_file($finfo, $filename, $flags)` for a local path (PHP's
    /// plain-files wrapper): "Failed to open stream" warning when it cannot
    /// be opened, `"directory"` for directories, otherwise the content.
    /// Other wrappers go through [`Finfo::stream`].
    pub fn file(
        &mut self,
        filename: &[u8],
        flags: i64,
        warn: &mut dyn FnMut(Warning),
    ) -> Option<Vec<u8>> {
        match File::open(libmagic_path(filename)) {
            Ok(file) => self.file_handle(&file, flags, warn),
            Err(e) => {
                warn(Warning::open_failed(filename, &e));
                None
            }
        }
    }

    /// `finfo_file()` on a freshly opened local file (`php_fileinfo_from_path()`
    /// over the plain-files wrapper): `"directory"` when its mode has the
    /// `S_IFDIR` bit (as C tests it, so block devices and sockets too),
    /// otherwise `magic_stream()` with the descriptor, so the CDF reader
    /// can read past the first `bytes_max` bytes.
    pub fn file_handle(
        &mut self,
        file: &File,
        flags: i64,
        warn: &mut dyn FnMut(Warning),
    ) -> Option<Vec<u8>> {
        let mut stream = PlainFile(file);
        if stream.stat().is_some_and(|(mode, _)| is_directory(mode)) {
            return Some(DIRECTORY.to_vec());
        }
        self.stream(&mut stream, flags, warn)
    }

    /// `finfo_file()` on a stream with no stat or descriptor: `reader`
    /// fills the buffer as `php_stream_read()` on a plain file would.
    pub fn reader(
        &mut self,
        reader: &mut dyn Read,
        flags: i64,
        warn: &mut dyn FnMut(Warning),
    ) -> Option<Vec<u8>> {
        self.stream(&mut ReadOnly(reader), flags, warn)
    }

    /// `magic_stream()` on a PHP stream, with the "Failed identify data"
    /// warning.  The caller handles directories (see [`is_directory`]).
    pub fn stream(
        &mut self,
        stream: &mut dyn StreamIo,
        flags: i64,
        warn: &mut dyn FnMut(Warning),
    ) -> Option<Vec<u8>> {
        let r = self.with_flags(flags, warn, |ms| libmagic::magic_stream(ms, stream));
        if r.is_none() {
            warn(failed_identify(&self.ms));
        }
        r
    }
}

/// A plain file's stream: `fstat()`, reads from the start, and its own
/// descriptor.
struct PlainFile<'a>(&'a File);

impl StreamIo for PlainFile<'_> {
    fn stat(&mut self) -> Option<(u32, u64)> {
        self.0.metadata().ok().map(|m| (m.mode(), m.size()))
    }

    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        read_full_at(self.0, buf)
    }

    fn cast_fd(&mut self) -> Option<File> {
        self.0.try_clone().ok()
    }
}

/// A stream known only by its content.
struct ReadOnly<'a>(&'a mut dyn Read);

impl StreamIo for ReadOnly<'_> {
    fn stat(&mut self) -> Option<(u32, u64)> {
        None
    }

    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        read_full(self.0, buf)
    }

    fn cast_fd(&mut self) -> Option<File> {
        None
    }
}

/// `php_fileinfo_from_path()`'s directory test, `st_mode & S_IFDIR`.
pub fn is_directory(mode: u32) -> bool {
    mode & 0o040_000 != 0
}

/// `php_stream_read()` on a plain file: reads until `buf` is full or EOF.
fn read_full_at(file: &File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut len = 0;
    while len < buf.len() {
        match file.read_at(&mut buf[len..], len as u64) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(len)
}

/// Reads until `buf` is full or EOF.
fn read_full(reader: &mut dyn Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut len = 0;
    while len < buf.len() {
        match reader.read(&mut buf[len..]) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(len)
}

fn libmagic_path(bytes: &[u8]) -> &std::path::Path {
    use std::os::unix::ffi::OsStrExt;
    std::path::Path::new(std::ffi::OsStr::from_bytes(bytes))
}

/// A fresh `MAGIC_MIME_TYPE` set on the default database, as
/// `mime_content_type()` opens for every call.
fn mime_magic(warn: &mut dyn FnMut(Warning)) -> Option<Finfo> {
    let Some(mut ms) = libmagic::magic_open(libmagic::MAGIC_MIME_TYPE) else {
        warn(Warning::new("Failed to load magic database"));
        return None;
    };
    let rc = libmagic::magic_load(&mut ms, None);
    for w in ms.take_warnings() {
        warn(w);
    }
    if rc == -1 {
        warn(failed_identify(&ms));
        return None;
    }
    Some(Finfo { ms })
}

/// `mime_content_type($filename)` for a local path (already validated with
/// [`check_mime_content_type_filename`]).
pub fn mime_content_type(filename: &[u8], warn: &mut dyn FnMut(Warning)) -> Option<Vec<u8>> {
    mime_magic(warn)?.file(filename, 0, warn)
}

/// `mime_content_type($stream)`: rewinds, describes, and restores the
/// stream position.
pub fn mime_content_type_stream<R: Read + Seek>(
    stream: &mut R,
    warn: &mut dyn FnMut(Warning),
) -> Option<Vec<u8>> {
    let mut finfo = mime_magic(warn)?;
    let pos = stream.stream_position().ok();
    let _ = stream.seek(SeekFrom::Start(0));
    let result = finfo.reader(stream, 0, warn);
    if let Some(pos) = pos {
        let _ = stream.seek(SeekFrom::Start(pos));
    }
    result
}

#[cfg(test)]
mod tests;
