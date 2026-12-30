// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Memory, temp and `data:` (RFC 2397) streams (`main/streams/memory.c`).

use crate::context::ContextRef;
use crate::mode::TempMode;
use crate::stat::{mode as smode, StatBuf};
use crate::stream::{
    flags, CastAs, InnerStream, OpFailed, OrigPath, Stream, StreamMode, StreamOps, StreamOption,
    StreamState, WrapperInfo, OPT_ERR, OPT_NOTIMPL, OPT_OK, SEEK_CUR, SEEK_END, SEEK_SET,
};
use crate::value::{Key, Value};
use crate::wrapper::{OpenError, Wrapper};
use php_runtime::ZStr;

/// `PHP_STREAM_MAX_MEM`: default `php://temp` memory limit (2 MiB).
pub const MAX_MEM: usize = 2 * 1024 * 1024;

/// What `zend_string_frealloc(s, len)` asks `zend_mm` for beyond `len`:
/// `ZEND_MM_ALIGNED_SIZE(_ZSTR_STRUCT_SIZE(0))`.
const REALLOC_OVERHEAD: usize = 32;

/// `php_stream_memory_ops`. The data is a string, as `ms->data` is, and
/// grows and shrinks as `zend_string_frealloc` and `zend_string_ftruncate`
/// resize it.
#[derive(Debug)]
pub struct MemoryOps {
    data: ZStr,
    fpos: usize,
    mode: TempMode,
}

impl MemoryOps {
    /// The buffer (`php_stream_memory_get_buffer`).
    pub fn buffer(&self) -> &[u8] {
        self.data.as_bytes()
    }

    /// `zend_string_frealloc(ms->data, len, 0, /* fallible */ true)`: the
    /// data resized to `len` bytes, the new ones zero; `false`, with nothing
    /// allocated, when a block that must move does not fit `memory_limit`
    /// (the violation stays recorded for the VM).
    fn resize(&mut self, len: usize) -> bool {
        if len > self.data.len()
            && len > self.data.realloc_room()
            && php_memlimit::try_reserve(len.saturating_add(REALLOC_OVERHEAD)).is_err()
        {
            return false;
        }
        self.data.try_realloc(len)
    }
}

/// `php_stream_memory_create()`.
pub fn memory_create(mode: TempMode) -> Stream {
    let mut s = Stream::new(
        Box::new(MemoryOps {
            data: ZStr::empty(),
            fpos: 0,
            mode,
        }),
        mode.as_mode(),
    );
    s.add_flags(flags::NO_BUFFER);
    s
}

/// `php_stream_memory_open()`: a memory stream over `data`.
pub fn memory_open(mode: TempMode, data: Vec<u8>) -> Stream {
    let mut s = memory_create(mode);
    if let Some(m) = s.ops_as_mut::<MemoryOps>() {
        m.data = ZStr::from(data);
    }
    s
}

impl StreamOps for MemoryOps {
    fn label(&self) -> &'static str {
        "MEMORY"
    }

    fn runs_no_php(&self) -> bool {
        true
    }

    fn read(&mut self, st: &mut StreamState, buf: &mut [u8]) -> Result<usize, OpFailed> {
        if self.fpos >= self.data.len() {
            st.eof = true;
            return Ok(0);
        }
        let n = buf.len().min(self.data.len() - self.fpos);
        buf[..n].copy_from_slice(&self.data.as_bytes()[self.fpos..self.fpos + n]);
        self.fpos += n;
        Ok(n)
    }

    fn read_into(
        &mut self,
        st: &mut StreamState,
        out: &mut dyn crate::sys::ByteBuf,
        n: usize,
    ) -> Result<usize, OpFailed> {
        if self.fpos >= self.data.len() {
            st.eof = true;
            return Ok(0);
        }
        let take = n.min(self.data.len() - self.fpos);
        out.push(&self.data.as_bytes()[self.fpos..self.fpos + take]);
        self.fpos += take;
        Ok(take)
    }

    fn write(&mut self, _st: &mut StreamState, buf: &[u8]) -> Result<usize, OpFailed> {
        if self.mode == TempMode::ReadOnly {
            return Err(OpFailed);
        }
        if self.mode == TempMode::Append {
            self.fpos = self.data.len();
        }
        let Some(end) = self
            .fpos
            .checked_add(buf.len())
            .filter(|&e| isize::try_from(e).is_ok())
        else {
            return Err(OpFailed);
        };
        if end > self.data.len() {
            // Bytes a seek past the end skipped are zero, as `memset` makes
            // them.
            if !self.resize(end) {
                // memory_limit: php://memory cannot grow.
                return Err(OpFailed);
            }
        }
        // `zend_string_separate` where the data stays (a no-op for a block
        // the stream alone holds), then the `memcpy`.
        let data = self.data.make_mut();
        data[self.fpos..end].copy_from_slice(buf);
        self.fpos = end;
        Ok(buf.len())
    }

    fn can_seek(&self) -> bool {
        true
    }

    #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
    fn seek(&mut self, st: &mut StreamState, offset: i64, whence: i32, newpos: &mut i64) -> bool {
        // size_t arithmetic as in php_stream_memory_seek() (wrapping; the
        // new offset is reported as zend_off_t).
        let len = self.data.len() as u64;
        let fpos = self.fpos as u64;
        let mag = offset.unsigned_abs();
        let target: Option<u64> = match whence {
            SEEK_CUR if offset < 0 => fpos.checked_sub(mag),
            SEEK_CUR => Some(fpos.wrapping_add(mag)),
            SEEK_SET => (offset >= 0).then_some(mag),
            SEEK_END if offset > 0 => Some(len.wrapping_add(mag)),
            SEEK_END => len.checked_sub(mag),
            _ => {
                *newpos = self.fpos as i64;
                return false;
            }
        };
        if let Some(t) = target {
            self.fpos = usize::try_from(t).unwrap_or(usize::MAX);
            *newpos = t as i64;
            st.eof = false;
            st.fatal_error = false;
            true
        } else {
            self.fpos = 0;
            *newpos = -1;
            false
        }
    }

    fn stat(&mut self, _st: &mut StreamState) -> Option<StatBuf> {
        Some(StatBuf {
            mode: if self.mode == TempMode::ReadOnly {
                0o444
            } else {
                0o666
            } | smode::S_IFREG,
            size: i64::try_from(self.data.len()).unwrap_or(i64::MAX),
            nlink: 1,
            rdev: -1,
            dev: 0xC,
            ino: 0,
            blksize: -1,
            blocks: -1,
            ..StatBuf::default()
        })
    }

    fn set_option(&mut self, _st: &mut StreamState, opt: &mut StreamOption<'_>) -> i64 {
        match opt {
            StreamOption::TruncateSupported => OPT_OK,
            StreamOption::TruncateSetSize(size) => {
                if self.mode == TempMode::ReadOnly {
                    return OPT_ERR;
                }
                let Ok(size) = usize::try_from(*size) else {
                    return OPT_ERR;
                };
                if size <= self.data.len() {
                    // `zend_string_ftruncate`.
                    self.data.realloc(size);
                    if size < self.fpos {
                        self.fpos = size;
                    }
                } else if !self.resize(size) {
                    // `zend_string_frealloc(..., /* fallible */ true)`: a
                    // size beyond `memory_limit` fails the truncate and
                    // leaves the "Allowed memory size" violation recorded
                    // for the VM, instead of attempting the allocation.
                    return OPT_ERR;
                }
                OPT_OK
            }
            _ => OPT_NOTIMPL,
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// `php_stream_temp_ops` (and `php_stream_rfc2397_ops`).
#[derive(Debug)]
pub struct TempOps {
    inner: Option<InnerStream>,
    smax: usize,
    mode: TempMode,
    /// The `data:` URL's meta data (`zval meta`): one pointer, as C's
    /// array is, so that the ops stay `php_stream_temp_data`'s 48 bytes.
    #[allow(clippy::box_collection)]
    meta: Option<Box<Vec<(String, Value)>>>,
    tmpdir: Option<OrigPath>,
    rfc2397: bool,
}

impl TempOps {
    /// Whether the data has been moved to a temporary file.
    pub fn is_file_backed(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|s| s.ops_label() == "STDIO")
    }

    fn spill(&mut self) -> bool {
        let Some(inner) = self.inner.as_mut() else {
            return false;
        };
        let pos = inner.tell();
        // `php_stream_memory_get_buffer`: the string itself, not a copy.
        let data = inner
            .ops_as::<MemoryOps>()
            .map(|m| m.data.clone())
            .unwrap_or_default();
        let Some(mut file) = crate::plain::temporary_stream(self.tmpdir.as_deref(), b"php") else {
            return false;
        };
        let _ = file.write(data.as_bytes());
        file.seek(pos, SEEK_SET);
        self.inner = Some(InnerStream::new(file));
        true
    }
}

/// `php_stream_temp_create_ex()`.
pub fn temp_create(mode: TempMode, max_memory: usize, tmpdir: Option<&[u8]>) -> Stream {
    let inner = memory_create(mode);
    let mut s = Stream::new(
        Box::new(TempOps {
            inner: None,
            smax: max_memory,
            mode,
            meta: None,
            tmpdir: tmpdir.map(OrigPath::new),
            rfc2397: false,
        }),
        mode.as_mode(),
    );
    // C allocates the temp stream first and its memory stream next: the
    // temp stream takes the first of the two numbers, and the enclosed
    // stream's resource the second (`Resource id #N+1`).
    s.take_number_of(&inner);
    if let Some(t) = s.ops_as_mut::<TempOps>() {
        t.inner = Some(InnerStream::new(inner));
    }
    s.add_flags(flags::NO_BUFFER);
    s
}

/// `php_stream_temp_open()`: a temp stream pre-filled with `data`.
pub fn temp_open(mode: TempMode, max_memory: usize, data: &[u8]) -> Stream {
    let mut s = temp_create(TempMode::Default, max_memory, None);
    if !data.is_empty() {
        if let Some(t) = s.ops_as_mut::<TempOps>() {
            let mut st = dummy_state();
            let _ = t.write(&mut st, data);
            let mut p = 0;
            t.seek(&mut st, 0, SEEK_SET, &mut p);
        }
    }
    if let Some(t) = s.ops_as_mut::<TempOps>() {
        t.mode = mode;
    }
    s
}

fn dummy_state() -> StreamState {
    StreamState::new(0, 0)
}

impl StreamOps for TempOps {
    fn label(&self) -> &'static str {
        if self.rfc2397 {
            "RFC2397"
        } else {
            "TEMP"
        }
    }

    /// The memory or plain-file stream it holds runs none either.
    fn runs_no_php(&self) -> bool {
        true
    }

    fn read(&mut self, st: &mut StreamState, buf: &mut [u8]) -> Result<usize, OpFailed> {
        let inner = self.inner.as_mut().ok_or(OpFailed)?;
        let got = inner.read(buf);
        st.eof = inner.state.eof;
        got
    }

    fn can_write(&self) -> bool {
        !self.rfc2397
    }

    fn write(&mut self, _st: &mut StreamState, buf: &[u8]) -> Result<usize, OpFailed> {
        let Some(inner) = self.inner.as_mut() else {
            return Err(OpFailed);
        };
        if inner.ops_label() == "MEMORY" {
            let pos = usize::try_from(inner.tell()).unwrap_or(0);
            if pos + buf.len() >= self.smax && !self.spill() {
                crate::wrapper::wrapper_warn(
                    crate::wrapper::DEFAULT_WRAPPER_NAME,
                    crate::wrapper::REPORT_ERRORS,
                    crate::diag::StreamErrorCode::PermissionDenied,
                    "Unable to create temporary file, Check permissions in temporary files directory.",
                );
                return Ok(0);
            }
        }
        self.inner.as_mut().ok_or(OpFailed)?.write(buf)
    }

    fn close(&mut self, _st: &mut StreamState, preserve: bool) -> i32 {
        self.inner.take().map_or(0, |mut s| s.close_ex(preserve))
    }

    fn flush(&mut self, _st: &mut StreamState) -> i32 {
        self.inner.as_mut().map_or(-1, |s| s.flush())
    }

    fn can_seek(&self) -> bool {
        true
    }

    fn seek(&mut self, st: &mut StreamState, offset: i64, whence: i32, newpos: &mut i64) -> bool {
        let Some(inner) = self.inner.as_mut() else {
            *newpos = -1;
            return false;
        };
        let r = inner.seek(offset, whence);
        *newpos = inner.tell();
        st.eof = inner.state.eof;
        r == 0
    }

    fn stat(&mut self, _st: &mut StreamState) -> Option<StatBuf> {
        self.inner.as_mut()?.stat()
    }

    fn set_option(&mut self, _st: &mut StreamState, opt: &mut StreamOption<'_>) -> i64 {
        if let StreamOption::MetaData(out) = opt {
            if let Some(m) = &self.meta {
                out.extend(m.iter().cloned());
            }
            return OPT_OK;
        }
        match self.inner.as_mut() {
            Some(inner) => inner.set_option(opt),
            None => OPT_NOTIMPL,
        }
    }

    fn cast(
        &mut self,
        _st: &mut StreamState,
        kind: CastAs,
        report_errors: bool,
    ) -> Option<std::os::fd::RawFd> {
        let inner = self.inner.as_mut()?;
        if inner.ops_label() == "STDIO" {
            return inner.cast(kind, report_errors);
        }
        if !report_errors {
            return None;
        }
        if !self.spill() {
            crate::wrapper::wrapper_warn(
                crate::wrapper::DEFAULT_WRAPPER_NAME,
                crate::wrapper::REPORT_ERRORS,
                crate::diag::StreamErrorCode::PermissionDenied,
                "Unable to create temporary file.",
            );
            return None;
        }
        self.inner.as_mut()?.cast(kind, report_errors)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// Decodes base64 like `php_base64_decode_ex(..., strict)`.
pub fn base64_decode(input: &[u8], strict: bool) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3 + 3);
    let mut i = 0usize;
    let mut padding = 0usize;
    let mut cur: u8 = 0;
    for &c in input {
        if c == b'=' {
            padding += 1;
            continue;
        }
        let v: i16 = match c {
            b'A'..=b'Z' => i16::from(c - b'A'),
            b'a'..=b'z' => i16::from(c - b'a') + 26,
            b'0'..=b'9' => i16::from(c - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            b'\t' | b'\n' | b'\r' | b' ' => -1,
            _ => -2,
        };
        if strict {
            if v == -1 {
                continue;
            }
            if v == -2 || padding > 0 {
                return None;
            }
        } else if v < 0 {
            continue;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ch = v as u8;
        match i % 4 {
            0 => cur = ch << 2,
            1 => {
                out.push(cur | (ch >> 4));
                cur = (ch & 0x0f) << 4;
            }
            2 => {
                out.push(cur | (ch >> 2));
                cur = (ch & 0x03) << 6;
            }
            _ => out.push(cur | ch),
        }
        i += 1;
    }
    if strict && i % 4 == 1 {
        return None;
    }
    if strict && padding > 0 && (padding > 2 || (i + padding) % 4 != 0) {
        return None;
    }
    Some(out)
}

/// `php_url_decode()`: `+` to space and `%XX` escapes.
pub fn url_decode(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < s.len()
                && s[i + 1].is_ascii_hexdigit()
                && s[i + 2].is_ascii_hexdigit() =>
            {
                let h = |c: u8| -> u8 {
                    match c {
                        b'0'..=b'9' => c - b'0',
                        b'a'..=b'f' => c - b'a' + 10,
                        _ => c - b'A' + 10,
                    }
                };
                out.push(h(s[i + 1]) << 4 | h(s[i + 2]));
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// A parsed `data:` URL.
#[derive(Debug, Clone, PartialEq)]
pub struct DataUrl {
    /// The meta data entries (mediatype, parameters, base64) in PHP order.
    pub meta: Vec<(String, Value)>,
    /// The decoded payload.
    pub data: Vec<u8>,
}

/// Parses an RFC 2397 URL (`php_stream_url_wrap_rfc2397`). Errors are the
/// logged messages ("rfc2397: no comma in URL", …).
pub fn parse_data_url(path: &[u8]) -> Result<DataUrl, &'static str> {
    let Some(mut p) = path.strip_prefix(b"data:") else {
        return Err("");
    };
    if p.starts_with(b"//") {
        p = &p[2..];
    }
    let Some(comma) = p.iter().position(|&c| c == b',') else {
        return Err("rfc2397: no comma in URL");
    };
    let mut meta: Vec<(String, Value)> = Vec::new();
    let mut base64 = false;
    if comma != 0 {
        let mut m = &p[..comma];
        let semi = m.iter().position(|&c| c == b';');
        let sep = m.iter().position(|&c| c == b'/');
        if semi.is_none() && sep.is_none() {
            return Err("rfc2397: illegal media type");
        }
        match (semi, sep) {
            (None, _) => {
                meta.push(("mediatype".into(), Value::Str(m.to_vec())));
                m = b"";
            }
            (Some(se), Some(sp)) if sp < se => {
                meta.push(("mediatype".into(), Value::Str(m[..se].to_vec())));
                m = &m[se..];
            }
            (Some(se), _) => {
                if se != 0 || m != b";base64" {
                    return Err("rfc2397: illegal media type");
                }
            }
        }
        while m.first() == Some(&b';') {
            m = &m[1..];
            let eq = m.iter().position(|&c| c == b'=');
            let semi = m.iter().position(|&c| c == b';');
            match eq {
                Some(e) if semi.is_none_or(|s| s > e) => {
                    let vlen = semi.map_or(m.len() - e, |s| s - e) - 1;
                    let name = &m[..e];
                    if name != b"mediatype" {
                        let key = String::from_utf8_lossy(name).into_owned();
                        let val = Value::Str(m[e + 1..e + 1 + vlen].to_vec());
                        if let Some(slot) = meta.iter_mut().find(|(k, _)| *k == key) {
                            slot.1 = val;
                        } else {
                            meta.push((key, val));
                        }
                    }
                    m = &m[e + 1 + vlen..];
                }
                _ => {
                    if m != b"base64" {
                        return Err("rfc2397: illegal parameter");
                    }
                    base64 = true;
                    m = b"";
                    break;
                }
            }
        }
        if !m.is_empty() {
            return Err("rfc2397: illegal URL");
        }
    }
    meta.push(("base64".into(), Value::Bool(base64)));
    let payload = &p[comma + 1..];
    let data = if base64 {
        base64_decode(payload, true).ok_or("rfc2397: unable to decode")?
    } else {
        url_decode(payload)
    };
    Ok(DataUrl { meta, data })
}

/// Builds the stream for a parsed data URL.
pub fn data_url_stream(url: DataUrl, mode: &str) -> Stream {
    let mut s = temp_create(TempMode::Default, usize::MAX, None);
    if let Some(t) = s.ops_as_mut::<TempOps>() {
        let mut st = dummy_state();
        let _ = t.write(&mut st, &url.data);
        let mut p = 0;
        t.seek(&mut st, 0, SEEK_SET, &mut p);
        t.rfc2397 = true;
        let mb = mode.as_bytes();
        t.mode = if mb.first() == Some(&b'r') && mb.get(1) != Some(&b'+') {
            TempMode::ReadOnly
        } else {
            TempMode::Default
        };
        t.meta = Some(Box::new(url.meta));
    }
    s.mode = StreamMode::new(mode);
    s
}

/// The `data:` wrapper (`php_stream_rfc2397_wrapper`).
#[derive(Debug, Default)]
pub struct DataWrapper;

impl Wrapper for DataWrapper {
    fn label(&self) -> &'static str {
        "RFC2397"
    }

    fn is_url(&self) -> bool {
        true
    }

    fn open(
        &self,
        path: &[u8],
        mode: &str,
        _options: u32,
        _opened_path: &mut Option<Vec<u8>>,
        _context: Option<&ContextRef>,
    ) -> Result<Stream, OpenError> {
        match parse_data_url(path) {
            Ok(url) => Ok(data_url_stream(url, mode)),
            Err("") => Err(OpenError::silent()),
            Err(m) => Err(OpenError::msg(m)),
        }
    }
}

/// The [`WrapperInfo`] for `data:` streams.
pub fn data_wrapper_info() -> WrapperInfo {
    WrapperInfo {
        label: "RFC2397",
        is_url: true,
        is_plain_files: false,
    }
}

/// Meta data entries as a PHP array (for tests and the VM).
pub fn meta_value(meta: &[(String, Value)]) -> Value {
    Value::Array(
        meta.iter()
            .map(|(k, v)| (Key::str(k.as_bytes()), v.clone()))
            .collect(),
    )
}

#[cfg(test)]
mod tests;
