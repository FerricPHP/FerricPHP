// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Stream-level tests; expected values were taken from `/usr/bin/php8.5`.

use super::*;
use crate::memory::{memory_create, temp_create};
use crate::mode::TempMode;
use crate::open;
use crate::test_util::{on_own_heap, TempDir};

fn s(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn memory_stream_sequence() {
    let mut m = memory_create(TempMode::Default);
    assert_eq!(m.write(b"line1\nline2\r\nline3"), Ok(18));
    assert_eq!(m.tell(), 18);
    assert!(!m.eof());
    m.rewind();
    assert_eq!(m.get_line(None).unwrap(), b"line1\n");
    assert_eq!(m.get_line(Some(3)).unwrap(), b"li");
    assert_eq!(m.get_line(Some(1024)).unwrap(), b"ne2\r\n");
    assert_eq!(m.get_line(None).unwrap(), b"line3");
    assert!(m.eof());
    assert_eq!(m.get_line(None), None);
    // seeking before the start fails and leaves the position unchanged (GH-21700)
    assert_eq!(m.seek(-100, SEEK_CUR), -1);
    assert_eq!(m.tell(), 18);
    assert_eq!(m.seek(2, SEEK_SET), 0);
    assert_eq!(m.tell(), 2);
    assert_eq!(m.read_vec(3).unwrap(), b"ne1");
    assert_eq!(m.getc(), Some(b'\n'));
    assert_eq!(m.seek(5, SEEK_END), 0);
    assert_eq!(m.tell(), 23);
    assert_eq!(m.write(b"X"), Ok(1));
    m.seek(0, SEEK_SET);
    assert_eq!(m.copy_to_mem(None).unwrap().len(), 24);
    m.rewind();
    assert_eq!(m.get_record(100, b"\r\n").unwrap(), b"line1\nline2");
    assert_eq!(m.get_record(3, b"").unwrap(), b"lin");
    assert_eq!(m.get_record(100, b"zz").unwrap(), b"e3\0\0\0\0\0X");
    assert_eq!(m.truncate(3), OPT_OK);
    m.seek(0, SEEK_SET);
    assert_eq!(m.copy_to_mem(None).unwrap(), b"lin");
    assert_eq!(m.stat().unwrap().size, 3);
}

#[test]
fn readonly_memory_rejects_writes() {
    let mut r = memory_create(TempMode::ReadOnly);
    assert!(r.write(b"abc").is_err());
    assert_eq!(r.mode, "rb");
    let meta = r.meta_data();
    let keys: Vec<&str> = meta.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        [
            "timed_out",
            "blocked",
            "eof",
            "stream_type",
            "mode",
            "unread_bytes",
            "seekable"
        ]
    );
}

#[test]
fn temp_spills_to_file() {
    let mut t = temp_create(TempMode::Default, 4, None);
    assert_eq!(t.write(b"abcdef"), Ok(6));
    assert!(t
        .ops_as::<crate::memory::TempOps>()
        .unwrap()
        .is_file_backed());
    t.rewind();
    assert_eq!(t.read_vec(10).unwrap(), b"abcdef");
    assert_eq!(t.ops_label(), "TEMP");
    let meta = t.meta_data();
    assert_eq!(meta[0].0, "stream_type");
}

#[test]
fn plain_file_read_buffering() {
    let dir = TempDir::new();
    let path = dir.file("data.txt");
    let content: Vec<u8> = (0..20000u32)
        .map(|i| b'a' + u8::try_from(i % 26).unwrap())
        .collect();
    std::fs::write(crate::util::os_path(&path), &content).unwrap();
    let mut f = open::fopen(&path, "r", false, None).unwrap();
    // plain files read greedily: one fread returns everything requested
    let got = f.read_vec(15000).unwrap();
    assert_eq!(got.len(), 15000);
    assert_eq!(f.tell(), 15000);
    assert!(!f.eof());
    let rest = f.copy_to_mem(None).unwrap();
    assert_eq!(rest.len(), 5000);
    assert!(f.eof());
    let meta = f.meta_data();
    assert_eq!(
        meta[3],
        (
            "wrapper_type".to_string(),
            crate::value::Value::str("plainfile")
        )
    );
    assert_eq!(
        meta[4],
        ("stream_type".to_string(), crate::value::Value::str("STDIO"))
    );
    assert_eq!(
        meta.last().unwrap().1,
        crate::value::Value::Str(path.clone())
    );
}

#[test]
fn feof_after_exact_read() {
    let dir = TempDir::new();
    let path = dir.file("x");
    std::fs::write(crate::util::os_path(&path), b"abc").unwrap();
    let mut f = open::fopen(&path, "r", false, None).unwrap();
    assert_eq!(f.read_vec(3).unwrap(), b"abc");
    // PHP: feof() is false until a read hits the end
    assert!(!f.eof());
    assert_eq!(f.read_vec(1).unwrap(), b"");
    assert!(f.eof());
}

#[test]
fn append_mode_position_and_write_through() {
    let dir = TempDir::new();
    let path = dir.file("a");
    std::fs::write(crate::util::os_path(&path), b"12345").unwrap();
    let mut f = open::fopen(&path, "a+", false, None).unwrap();
    // PHP reports 0 before the first write and counts written bytes after
    assert_eq!(f.tell(), 0);
    f.write(b"67").unwrap();
    assert_eq!(f.tell(), 2);
    assert_eq!(
        std::fs::read(crate::util::os_path(&path)).unwrap(),
        b"1234567"
    );
    f.rewind();
    assert_eq!(f.read_vec(100).unwrap(), b"1234567");
}

#[test]
fn read_filter_and_remove() {
    let mut m = memory_create(TempMode::Default);
    m.write(b"hello world").unwrap();
    m.rewind();
    let f = crate::wrapper::create_filter("string.toupper", None, false).unwrap();
    let id = m.append_filter(crate::filter::ChainKind::Read, f).unwrap();
    assert_eq!(m.read_vec(5).unwrap(), b"HELLO");
    assert!(m.remove_filter(id));
    // data already in the read buffer stays filtered
    assert_eq!(m.copy_to_mem(None).unwrap(), b" WORLD");
}

#[test]
fn write_filter_chain() {
    let mut m = memory_create(TempMode::Default);
    let f = crate::wrapper::create_filter("string.rot13", None, false).unwrap();
    m.append_filter(crate::filter::ChainKind::Write, f);
    let f = crate::wrapper::create_filter("convert.base64-encode", None, false).unwrap();
    let id = m.append_filter(crate::filter::ChainKind::Write, f).unwrap();
    m.write(b"abcd").unwrap();
    assert!(m.remove_filter(id));
    m.rewind();
    // rot13("abcd") = "nopq", base64 = "bm9wcQ=="
    assert_eq!(s(&m.copy_to_mem(None).unwrap()), "bm9wcQ==");
}

#[test]
fn filter_appended_after_buffered_read() {
    let dir = TempDir::new();
    let path = dir.file("f");
    std::fs::write(crate::util::os_path(&path), b"abc\ndef\n").unwrap();
    let mut f = open::fopen(&path, "r", false, None).unwrap();
    assert_eq!(f.get_line(None).unwrap(), b"abc\n");
    let filt = crate::wrapper::create_filter("string.toupper", None, false).unwrap();
    f.append_filter(crate::filter::ChainKind::Read, filt);
    assert_eq!(f.get_line(None).unwrap(), b"DEF\n");
}

#[test]
fn not_writable_notice() {
    let _ = crate::diag::take();
    let mut d = crate::open::opendir(b"/", 0, None).unwrap();
    assert!(d.write(b"x").is_err());
    let diags = crate::diag::take();
    assert_eq!(diags[0].text(), "Stream is not writable");
    assert_eq!(diags[0].severity, crate::diag::Severity::Notice);
}

#[test]
fn seek_emulation_on_unseekable() {
    let _ = crate::diag::take();
    let mut d = crate::open::opendir(b"/", 0, None).unwrap();
    assert!(d.readdir().is_some());
    assert_eq!(d.rewinddir(), 0);
    let mut out = Stream::new(Box::new(crate::php_wrapper::OutputOps), "wb");
    assert_eq!(out.seek(10, SEEK_SET), -1);
    assert_eq!(
        crate::diag::take()[0].text(),
        "Stream does not support seeking"
    );
    assert!(out.read_vec(4).is_none());
}

#[test]
fn copy_between_streams() {
    let mut a = crate::memory::memory_open(TempMode::ReadOnly, b"0123456789".to_vec());
    let mut b = memory_create(TempMode::Default);
    assert_eq!(copy_to_stream(&mut a, &mut b, Some(4)), (true, 4));
    assert_eq!(copy_to_stream(&mut a, &mut b, None), (true, 6));
    b.rewind();
    assert_eq!(b.copy_to_mem(None).unwrap(), b"0123456789");
}

/// Master's `_php_stream_copy_to_stream_ex()` copies two plain files'
/// descriptors (`php_io_copy()`), moving both positions by what it copied;
/// the source is not read through the stream, so it is not at EOF after
/// it. A source with buffered data, or a destination opened for appending
/// (`copy_file_range()` refuses `O_APPEND`), copies through the streams,
/// which read the source to its end.
#[test]
fn plain_files_copy_their_descriptors() {
    let dir = TempDir::new();
    let (from, to, log) = (dir.file("from"), dir.file("to"), dir.file("log"));
    let content: Vec<u8> = (0..100_000u32)
        .map(|i| b'a' + u8::try_from(i % 26).unwrap())
        .collect();
    std::fs::write(crate::util::os_path(&from), &content).unwrap();
    let mut a = open::fopen(&from, "r", false, None).unwrap();
    let mut b = open::fopen(&to, "w+", false, None).unwrap();
    assert_eq!(copy_to_stream(&mut a, &mut b, Some(30_000)), (true, 30_000));
    assert_eq!((a.tell(), b.tell()), (30_000, 30_000));
    assert_eq!(copy_to_stream(&mut a, &mut b, None), (true, 70_000));
    assert_eq!((a.tell(), b.tell()), (100_000, 100_000));
    assert!(!a.eof());
    b.rewind();
    assert_eq!(b.copy_to_mem(None).unwrap(), content);

    // Buffered data: through the streams, from the stream's position.
    a.rewind();
    assert_eq!(a.read_vec(10).unwrap(), &content[..10]);
    assert!(a.unread_bytes() > 0);
    let mut c = open::fopen(&log, "w", false, None).unwrap();
    assert_eq!(copy_to_stream(&mut a, &mut c, None), (true, 99_990));
    assert!(a.eof());
    drop(c);
    assert_eq!(
        std::fs::read(crate::util::os_path(&log)).unwrap(),
        &content[10..]
    );

    // Appending: through the streams.
    a.rewind();
    let mut d = open::fopen(&log, "a", false, None).unwrap();
    assert_eq!(copy_to_stream(&mut a, &mut d, Some(5)), (true, 5));
    assert_eq!(copy_to_stream(&mut a, &mut d, None), (true, 99_995));
    assert!(a.eof());
    drop(d);
    assert_eq!(
        std::fs::read(crate::util::os_path(&log)).unwrap().len(),
        99_990 + 100_000
    );
}

/// A `popen()` pipe is a `FILE*` stream (`_php_stream_fopen_from_pipe()`):
/// `stream_set_write_buffer()` succeeds on it (php8.5: 0), and it copies
/// through the stream, so the source reaches EOF (php8.5: true).
#[test]
fn a_process_pipe_is_a_stdio_file() {
    let (rd, wr) = crate::sys::pipe().unwrap();
    let mut w = crate::plain::stream_from_pipe(std::fs::File::from(wr), "w");
    assert_eq!(w.tell(), 0);
    assert!(!w.is_seekable());
    assert_eq!(
        w.set_option(&mut StreamOption::WriteBuffer(BufferMode::None, None)),
        0
    );
    assert_eq!(w.write(b"piped"), Ok(5));
    drop(w);
    let mut r = crate::plain::stream_from_pipe(std::fs::File::from(rd), "r");
    let dir = TempDir::new();
    let mut f = open::fopen(&dir.file("out"), "w", false, None).unwrap();
    assert_eq!(copy_to_stream(&mut r, &mut f, None), (true, 5));
    assert!(r.eof());
}

#[test]
fn chunk_size_option() {
    let mut m = memory_create(TempMode::Default);
    assert_eq!(m.set_chunk_size(100), 8192);
    assert_eq!(m.set_chunk_size(5), 100);
}

#[test]
fn streams_take_a_resource_number_when_allocated() {
    thread_local! {
        static NEXT: std::cell::Cell<i64> = const { std::cell::Cell::new(7) };
    }
    fn next() -> i64 {
        NEXT.with(|n| n.replace(n.get() + 1))
    }
    assert_eq!(memory_create(TempMode::Default).resource_number(), None);
    set_resource_number_hook(Some(next));
    let a = memory_create(TempMode::Default);
    let b = memory_create(TempMode::Default);
    set_resource_number_hook(None);
    assert_eq!(
        (a.resource_number(), b.resource_number()),
        (Some(7), Some(8))
    );
}

/// A stream that wraps the socket of one allocated before it keeps that
/// stream's number, and the next stream takes the one after (`tcp://` &
/// `ssl://` clients through the openssl transport: one number each).
#[test]
fn a_stream_in_place_of_another_keeps_its_number() {
    #[derive(Debug)]
    struct Nothing;
    impl StreamOps for Nothing {
        fn label(&self) -> &'static str {
            "nothing"
        }
        fn read(&mut self, _st: &mut StreamState, _buf: &mut [u8]) -> Result<usize, OpFailed> {
            Ok(0)
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }
    thread_local! {
        static NEXT: std::cell::Cell<i64> = const { std::cell::Cell::new(3) };
    }
    fn next() -> i64 {
        NEXT.with(|n| n.replace(n.get() + 1))
    }
    set_resource_number_hook(Some(next));
    let plain = Stream::new(Box::new(Nothing), "r+");
    let wrapped = Stream::new_numbered(Box::new(Nothing), "r+", plain.resource_number());
    let fresh = Stream::new_numbered(Box::new(Nothing), "r+", None);
    set_resource_number_hook(None);
    assert_eq!(
        (wrapped.resource_number(), fresh.resource_number()),
        (Some(3), Some(4))
    );
}

/// [`Stream::copy_to`] reads what is buffered, then the file itself, and
/// leaves the position, the end and what follows as reading it does.
#[test]
fn copy_to_mem_after_a_buffered_read() {
    let dir = TempDir::new();
    let path = dir.file("copy.txt");
    let data: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(crate::util::os_path(&path), &data).unwrap();
    for max in [
        None,
        Some(40_000),
        Some(49_990),
        Some(49_991),
        Some(60_000),
        Some(5),
    ] {
        for skip in [0usize, 10] {
            let mut f = open::fopen(&path, "rb", false, None).unwrap();
            let mut head = vec![0u8; skip];
            if skip > 0 {
                assert_eq!(f.read(&mut head).unwrap(), skip);
            }
            let want = max.map_or(50_000 - skip, |m: usize| m.min(50_000 - skip));
            let got = f.copy_to_mem(max).unwrap();
            assert!(got == data[skip..skip + want], "{max:?} {skip}");
            assert_eq!(f.tell(), i64::try_from(skip + want).unwrap());
            let rest = f.copy_to_mem(None).unwrap_or_default();
            assert!(rest == data[skip + want..], "{max:?} {skip}");
            assert!(f.eof());
        }
    }
}

/// The blocks a stream takes fall in the `zend_mm` bins of php-src
/// master's: an enclosed `php_stream` 256 (`sizeof` 240) as its data's
/// 192 and the 64 beside it, the stdio data 192 (with the whole `struct
/// stat`), the temp data 48 and the memory data 24. A stream moves as one
/// pointer.
#[test]
fn stream_blocks_take_c_bins() {
    use std::mem::size_of;
    assert_eq!(size_of::<Stream>(), 8);
    assert!((161..=STREAM_DATA_BIN).contains(&size_of::<StreamData>()));
    assert_eq!(size_of::<InnerBlock>(), 64);
    assert!((161..=192).contains(&size_of::<crate::plain::StdioOps>()));
    assert!((41..=48).contains(&size_of::<crate::memory::TempOps>()));
    assert!((17..=24).contains(&size_of::<crate::memory::MemoryOps>()));
    assert_eq!(size_of::<StreamMode>(), 16);
}

#[test]
fn stream_mode_keeps_15_bytes_as_strlcpy() {
    assert_eq!(StreamMode::new("r+b").as_str(), "r+b");
    assert_eq!(
        StreamMode::new("rrrrrrrrrrrrrrrrrrrr").as_str(),
        "rrrrrrrrrrrrrrr"
    );
    // A character cut by the 15th byte is left out.
    assert_eq!(
        StreamMode::new("rrrrrrrrrrrrrré").as_str(),
        "rrrrrrrrrrrrrr"
    );
    assert_eq!(StreamMode::new("wb"), "wb");
}

#[test]
fn orig_path_keeps_its_nul() {
    let p = OrigPath::new(b"/tmp/x");
    assert_eq!(&*p, b"/tmp/x");
    assert_eq!(p.0.len(), 7);
}

/// Only a plain stream on descriptor 1 or 2 writes the standard output,
/// and plain, memory and temp streams run no PHP code.
#[test]
fn ops_kinds_for_the_call_fast_paths() {
    let m = memory_create(TempMode::Default);
    assert!(m.ops_run_no_php() && !m.ops_write_std_output());
    let t = temp_create(TempMode::Default, crate::memory::MAX_MEM, None);
    assert!(t.ops_run_no_php() && !t.ops_write_std_output());
    let dir = TempDir::new();
    let path = dir.file("f.txt");
    std::fs::write(crate::util::os_path(&path), b"hello\n").expect("write");
    let mut opened = None;
    let mut f = open::open_wrapper(&path, "r", 0, &mut opened, None).expect("open");
    assert!(f.ops_run_no_php() && !f.ops_write_std_output());
    // fgets() finds the line end with memchr().
    assert_eq!(f.get_line(None).as_deref(), Some(&b"hello\n"[..]));
    f.close();
}

/// `_php_stream_open_wrapper_ex()` attaches an explicitly provided
/// context to the stream, but never `FG(default_context)`.
#[test]
fn open_attaches_explicit_contexts_only() {
    use crate::context::{set_default_context, StreamContext};
    let dir = TempDir::new();
    let path = dir.file("c.txt");
    std::fs::write(crate::util::os_path(&path), b"x").expect("write");
    let default = StreamContext::new().shared();
    let explicit = StreamContext::new().shared();
    set_default_context(Some(&default));
    let mut opened = None;
    let mut a = open::open_wrapper(&path, "r", 0, &mut opened, Some(&default)).expect("open");
    assert!(a.context.is_none());
    let mut b = open::open_wrapper(&path, "r", 0, &mut opened, Some(&explicit)).expect("open");
    assert!(b
        .context
        .as_ref()
        .is_some_and(|c| std::rc::Rc::ptr_eq(c, &explicit)));
    set_default_context(None);
    a.close();
    b.close();
}

/// `_php_stream_free()` calls `php_io_poll_stream_notify_close()` only
/// for a stream with poll watchers; closing twice (`fclose()`, then the
/// drop) notifies once.
#[test]
fn close_hook_runs_only_while_closes_are_watched() {
    thread_local! {
        static SEEN: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    fn hook(id: u64) {
        SEEN.with(|s| s.borrow_mut().push(id));
    }
    set_close_hook(Some(hook));
    let mut quiet = memory_create(TempMode::Default);
    quiet.close();
    drop(quiet);
    assert!(SEEN.with(|s| s.borrow().is_empty()));
    set_closes_watched(true);
    let mut watched = memory_create(TempMode::Default);
    let id = watched.id();
    watched.close();
    drop(watched);
    let dropped = memory_create(TempMode::Default);
    let dropped_id = dropped.id();
    drop(dropped);
    assert_eq!(SEEN.with(|s| s.borrow().clone()), [id, dropped_id]);
    set_closes_watched(false);
    set_close_hook(None);
}

/// `_php_stream_opendir()` attaches no context to a directory stream, not
/// even an explicitly given one: `stream_context_set_option()` on the
/// handle then makes the stream its own context instead of changing the
/// caller's.
#[test]
fn opendir_attaches_no_context() {
    let dir = TempDir::new();
    let ctx = crate::context::StreamContext::new().shared();
    let d = open::opendir(&dir.path(), 0, Some(&ctx)).expect("opendir");
    assert!(d.context.is_none());
    assert_eq!(std::rc::Rc::strong_count(&ctx), 1);
}

/// Test filter implementing `filter_direct`: uppercases ASCII bytes,
/// returning `ErrFatal` if it sees `b'!'` (after committing earlier bytes
/// to verify caller rollback).
#[derive(Debug)]
struct DirectUpperOrFail {
    direct_calls: std::rc::Rc<std::cell::Cell<usize>>,
}

impl crate::filter::StreamFilter for DirectUpperOrFail {
    fn label(&self) -> &'static str {
        "test.direct"
    }

    fn filter(
        &mut self,
        _env: &mut crate::filter::FilterEnv,
        input: &mut Brigade,
        output: &mut Brigade,
        consumed: Option<&mut usize>,
        _flags: crate::filter::FilterFlags,
    ) -> crate::filter::FilterStatus {
        let mut n = 0;
        while let Some(mut b) = input.pop_front() {
            n += b.data.len();
            if b.data.contains(&b'!') {
                return crate::filter::FilterStatus::ErrFatal;
            }
            b.data.make_ascii_uppercase();
            output.push_back(b);
        }
        if let Some(c) = consumed {
            *c = n;
        }
        if output.is_empty() {
            crate::filter::FilterStatus::FeedMe
        } else {
            crate::filter::FilterStatus::PassOn
        }
    }

    fn filter_direct(
        &mut self,
        _env: &mut crate::filter::FilterEnv,
        input: &[u8],
        out: &mut dyn crate::filter::FilterSink,
        consumed: Option<&mut usize>,
        _flags: crate::filter::FilterFlags,
    ) -> Option<crate::filter::FilterStatus> {
        self.direct_calls.set(self.direct_calls.get() + 1);
        if input.is_empty() {
            if let Some(c) = consumed {
                *c = 0;
            }
            return Some(crate::filter::FilterStatus::FeedMe);
        }
        let Some(spare) = out.reserve_spare(input.len()) else {
            return Some(crate::filter::FilterStatus::ErrFatal);
        };
        for (i, &b) in input.iter().enumerate() {
            if b == b'!' {
                out.commit(i);
                return Some(crate::filter::FilterStatus::ErrFatal);
            }
            spare[i] = b.to_ascii_uppercase();
        }
        out.commit(input.len());
        if let Some(c) = consumed {
            *c = input.len();
        }
        Some(crate::filter::FilterStatus::PassOn)
    }
}

#[test]
fn filter_direct_read_write_and_rollback() {
    use crate::filter::ChainKind;

    // Read path (fill_read_buffer + copy_to_mem) uses filter_direct.
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut m = memory_create(TempMode::Default);
    m.write(b"hello direct world").unwrap();
    m.rewind();
    let id = m
        .append_filter(
            ChainKind::Read,
            Box::new(DirectUpperOrFail {
                direct_calls: std::rc::Rc::clone(&calls),
            }),
        )
        .unwrap();
    assert_eq!(m.read_vec(5).unwrap(), b"HELLO");
    assert_eq!(m.unread_bytes(), 13);
    assert!(!m.eof());
    assert_eq!(m.copy_to_mem(None).unwrap(), b" DIRECT WORLD");
    assert_eq!(m.tell(), 18);
    assert!(m.eof());
    assert!(calls.get() >= 2);
    assert!(m.remove_filter(id));

    // ErrFatal rollback on read: partial bytes committed before '!' are rolled back.
    let calls2 = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut m2 = memory_create(TempMode::Default);
    m2.write(b"abc!def").unwrap();
    m2.rewind();
    m2.append_filter(
        ChainKind::Read,
        Box::new(DirectUpperOrFail {
            direct_calls: std::rc::Rc::clone(&calls2),
        }),
    )
    .unwrap();
    assert!(m2.read_vec(10).is_none());
    assert_eq!(m2.unread_bytes(), 0);
    assert!(m2.eof());

    // ErrFatal rollback on copy_to: partial bytes committed before '!' are rolled back.
    let calls3 = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut m3 = memory_create(TempMode::Default);
    m3.write(b"abc!def").unwrap();
    m3.rewind();
    m3.append_filter(
        ChainKind::Read,
        Box::new(DirectUpperOrFail {
            direct_calls: std::rc::Rc::clone(&calls3),
        }),
    )
    .unwrap();
    assert_eq!(m3.copy_to_mem(None), None);

    // Write path uses filter_direct and rolls back on ErrFatal.
    let wcalls = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut w = memory_create(TempMode::Default);
    let wid = w
        .append_filter(
            ChainKind::Write,
            Box::new(DirectUpperOrFail {
                direct_calls: std::rc::Rc::clone(&wcalls),
            }),
        )
        .unwrap();
    assert_eq!(w.write(b"ok "), Ok(3));
    assert!(w.write(b"bad!data").is_err());
    assert!(w.remove_filter(wid));
    w.rewind();
    assert_eq!(w.copy_to_mem(None).unwrap(), b"OK ");
    assert!(wcalls.get() >= 2);
}

#[test]
fn read_into_buf_and_stdio_direct_read_parity() {
    let dir = TempDir::new();
    let path = dir.file("big.bin");
    let data: Vec<u8> = (0..30_000u32)
        .map(|i| u8::try_from((i * 13 + 7) % 251).unwrap())
        .collect();
    std::fs::write(crate::util::os_path(&path), &data).unwrap();

    // Non-multiple > CHUNK_SIZE: direct read of 16384, then buffered tail
    // leaving unread_bytes == 8192 - (20000 - 16384) == 4576.
    let mut f = open::fopen(&path, "rb", false, None).unwrap();
    let mut out = Vec::new();
    assert_eq!(f.read_into_buf(20_000, &mut out), Ok(20_000));
    assert_eq!(out, &data[..20_000]);
    assert_eq!(f.tell(), 20_000);
    assert_eq!(f.unread_bytes(), 4576);
    assert!(!f.eof());
    // Drain exact unread tail + rest of file.
    let mut rest = Vec::new();
    assert_eq!(f.read_into_buf(20_000, &mut rest), Ok(10_000));
    assert_eq!(rest, &data[20_000..]);
    assert_eq!(f.unread_bytes(), 0);
    assert!(f.eof());

    // Exact multiple of CHUNK_SIZE: feof stays false until next read.
    let path_exact = dir.file("exact.bin");
    std::fs::write(crate::util::os_path(&path_exact), &data[..16_384]).unwrap();
    let mut fe = open::fopen(&path_exact, "rb", false, None).unwrap();
    let mut got = Vec::new();
    assert_eq!(fe.read_into_buf(16_384, &mut got), Ok(16_384));
    assert_eq!(got, &data[..16_384]);
    assert_eq!(fe.unread_bytes(), 0);
    assert!(!fe.eof());
    assert_eq!(fe.read_into_buf(1, &mut got), Ok(0));
    assert!(fe.eof());
}

/// How [`StreamData::get_line_with`] delivered a line.
#[derive(Debug, PartialEq)]
enum Line {
    /// From the read buffer.
    Whole(Vec<u8>),
    /// Collected from more than one read.
    Collected(Vec<u8>),
}

fn line_with(s: &mut Stream, maxlen: Option<usize>) -> Option<Line> {
    s.get_line_with(
        maxlen,
        |line| Line::Whole(line.to_vec()),
        Vec::new,
        Line::Collected,
    )
}

fn whole(line: &[u8]) -> Option<Line> {
    Some(Line::Whole(line.to_vec()))
}

fn collected(line: &[u8]) -> Option<Line> {
    Some(Line::Collected(line.to_vec()))
}

/// The lines and `ftell()`s of PHP 8.5's `fgets()` with and without a
/// length, and with `stream_set_chunk_size($f, 3)`.
#[test]
fn lines_come_from_the_read_buffer_or_are_collected() {
    let d = TempDir::new();
    let f = d.file("f");
    std::fs::write(crate::util::os_path(&f), b"ab\ncdefghi\n\nxyz").unwrap();
    let open = |chunk: usize| {
        let mut s = open::fopen(&f, "r", false, None).unwrap();
        s.chunk_size = chunk;
        s
    };
    let mut s = open(CHUNK_SIZE);
    assert_eq!(line_with(&mut s, None), whole(b"ab\n"));
    assert_eq!(s.tell(), 3);
    assert_eq!(line_with(&mut s, None), whole(b"cdefghi\n"));
    assert_eq!(line_with(&mut s, None), whole(b"\n"));
    assert!(!s.eof());
    // The end is not known before a read finds it.
    assert_eq!(line_with(&mut s, None), collected(b"xyz"));
    assert_eq!((s.tell(), s.eof()), (15, true));
    assert_eq!(line_with(&mut s, None), None);

    let mut s = open(3);
    assert_eq!(line_with(&mut s, None), whole(b"ab\n"));
    assert_eq!(line_with(&mut s, None), collected(b"cdefghi\n"));
    assert_eq!(s.tell(), 11);
    assert_eq!(line_with(&mut s, None), whole(b"\n"));
    assert_eq!(line_with(&mut s, None), collected(b"xyz"));
    assert_eq!((s.tell(), s.eof()), (15, true));

    let mut s = open(3);
    let mut lines = Vec::new();
    while let Some(line) = s.get_line(Some(4)) {
        lines.push((line, s.tell()));
    }
    let expected: [(&[u8], i64); 6] = [
        (b"ab\n", 3),
        (b"cde", 6),
        (b"fgh", 9),
        (b"i\n", 11),
        (b"\n", 12),
        (b"xyz", 15),
    ];
    assert!(lines
        .iter()
        .map(|(line, pos)| (line.as_slice(), *pos))
        .eq(expected));

    // `fgets($f, 1)` reads nothing.
    let mut s = open(CHUNK_SIZE);
    assert_eq!(line_with(&mut s, Some(1)), None);
    assert_eq!(line_with(&mut s, Some(0)), None);
    assert_eq!(s.tell(), 0);
    assert_eq!(line_with(&mut s, Some(100)), whole(b"ab\n"));
}

/// PHP 8.5's `fgets()` under `auto_detect_line_endings`: the line end is
/// detected once, from what is buffered then.
#[test]
fn lines_with_a_detected_end() {
    let d = TempDir::new();
    let f = d.file("f");
    let lines = |content: &[u8], chunk: usize| {
        std::fs::write(crate::util::os_path(&f), content).unwrap();
        let mut s = open::fopen(&f, "r", false, None).unwrap();
        s.chunk_size = chunk;
        s.state.flags |= flags::DETECT_EOL;
        std::iter::from_fn(|| s.get_line(None)).collect::<Vec<_>>()
    };
    assert_eq!(lines(b"a\rbc\rd", CHUNK_SIZE), [&b"a\r"[..], b"bc\r", b"d"]);
    assert_eq!(lines(b"a\rbc\rd", 2), [&b"a\r"[..], b"bc\r", b"d"]);
    assert_eq!(
        lines(b"a\r\nbc\rd\n", CHUNK_SIZE),
        [&b"a\r\n"[..], b"bc\rd\n"]
    );
    assert_eq!(lines(b"a\r\nbc\rd\n", 2), [&b"a\r"[..], b"\nbc\r", b"d\n"]);
}

/// PHP 8.5's `stream_get_line()`: an empty record is a record.
#[test]
fn records_are_appended_to_the_buffer() {
    let d = TempDir::new();
    let f = d.file("f");
    std::fs::write(crate::util::os_path(&f), b"ab||cd||||e|f").unwrap();
    for chunk in [CHUNK_SIZE, 3] {
        let mut s = open::fopen(&f, "r", false, None).unwrap();
        s.chunk_size = chunk;
        let mut out = b">".to_vec();
        for (expected, pos) in [(">ab", 4), (">abcd", 8), (">abcd", 10), (">abcde|f", 13)] {
            assert!(s.get_record_into(8192, b"||", &mut out));
            assert_eq!(out, expected.as_bytes());
            assert_eq!(s.tell(), pos);
        }
        assert!(!s.get_record_into(8192, b"||", &mut out));
        assert_eq!(out, b">abcde|f");
    }
}

/// The idle read buffers of the thread.
fn readbuf_pool_len() -> usize {
    READBUF_POOL.with(|p| p.borrow().len)
}

/// The pool changes no figure: a stream's read buffer is charged when its
/// first read takes it and given back when it closes, new or used before.
#[test]
fn pooled_read_buffers_count_as_new_ones() {
    on_own_heap(|| {
        let d = TempDir::new();
        let (long, short) = (d.file("long"), d.file("short"));
        std::fs::write(crate::util::os_path(&long), vec![b'x'; 9000]).unwrap();
        std::fs::write(crate::util::os_path(&short), b"ab").unwrap();
        let usage = php_memlimit::usage;
        // What opening a file allocates once (its realpath cache entry).
        for f in [&long, &short] {
            drop(open::fopen(f, "r", false, None).unwrap());
        }
        assert_eq!(readbuf_pool_len(), 0);

        let before = usage();
        let mut first = open::fopen(&long, "r", false, None).unwrap();
        let mut second = open::fopen(&short, "r", false, None).unwrap();
        let opened = usage();
        assert_eq!(first.getc(), Some(b'x'));
        assert_eq!(usage() - opened, CHUNK_SIZE);
        assert_eq!(second.getc(), Some(b'a'));
        assert_eq!(usage() - opened, 2 * CHUNK_SIZE);
        let used = first.readbuf.as_ptr();
        drop(first);
        assert_eq!(readbuf_pool_len(), 1);
        drop(second);
        assert_eq!(readbuf_pool_len(), 2);
        assert_eq!(usage(), before);

        // The next streams take them, and see only what they read.
        let mut third = open::fopen(&short, "r", false, None).unwrap();
        let mut fourth = open::fopen(&short, "r", false, None).unwrap();
        let opened = usage();
        assert_eq!(third.get_line(None).as_deref(), Some(&b"ab"[..]));
        assert_eq!(third.get_line(None), None);
        assert!(third.eof());
        assert_eq!(fourth.read_vec(100).as_deref(), Some(&b"ab"[..]));
        assert_eq!(usage() - opened, 2 * CHUNK_SIZE);
        assert_eq!(fourth.readbuf.as_ptr(), used);
        assert_eq!(readbuf_pool_len(), 0);

        // A buffer that grew is not one of the pool's.
        third.rewind();
        third.chunk_size = 3 * CHUNK_SIZE;
        assert_eq!(third.getc(), Some(b'a'));
        assert!(third.readbuf.len() > CHUNK_SIZE);
        drop(third);
        assert_eq!(readbuf_pool_len(), 0);
        drop(fourth);
        assert_eq!(readbuf_pool_len(), 1);
        assert_eq!(usage(), before);
    });
}

/// More streams than the pool keeps buffers for.
#[test]
fn the_pool_keeps_a_few_read_buffers() {
    on_own_heap(|| {
        let mut streams: Vec<Stream> = (0..READBUF_POOL_CAP + 3)
            .map(|_| crate::memory::memory_open(TempMode::ReadOnly, b"a\nb".to_vec()))
            .collect();
        for s in &mut streams {
            assert_eq!(s.get_line(None).as_deref(), Some(&b"a\n"[..]));
        }
        streams.clear();
        assert_eq!(readbuf_pool_len(), READBUF_POOL_CAP);
    });
}

/// `memory_limit` stops a stream's first read where it does without a pool.
#[test]
fn pooled_read_buffers_are_under_memory_limit() {
    on_own_heap(|| {
        let d = TempDir::new();
        let f = d.file("f");
        std::fs::write(crate::util::os_path(&f), b"ab\n").unwrap();
        let mut s = open::fopen(&f, "r", false, None).unwrap();
        assert_eq!(s.get_line(None).as_deref(), Some(&b"ab\n"[..]));
        let mut full = open::fopen(&f, "r", false, None).unwrap();
        s.close();
        assert_eq!(readbuf_pool_len(), 1);

        php_memlimit::set_limit(Some(8 << 20)).expect("limit");
        let mut hold = Vec::with_capacity(1 << 12);
        while php_memlimit::would_fit(CHUNK_SIZE) {
            hold.push(vec![0u8; CHUNK_SIZE]);
        }
        assert!(!php_memlimit::is_pending());
        assert_eq!(full.get_line(None), None);
        assert!(php_memlimit::take().is_some(), "violation recorded");
        drop(hold);
        assert_eq!(full.get_line(None).as_deref(), Some(&b"ab\n"[..]));

        // A close with no room to spare records none.
        let mut hold = Vec::with_capacity(1 << 12);
        while php_memlimit::would_fit(CHUNK_SIZE) {
            hold.push(vec![0u8; CHUNK_SIZE]);
        }
        full.close();
        assert!(!php_memlimit::is_pending());
        drop(hold);
        php_memlimit::set_limit(None).expect("unlimited");
    });
}
