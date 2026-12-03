// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `sendfile(2)` under hyper, for large static files on HTTP/1.x.
//!
//! hyper writes a response body from memory buffers only. To send a file
//! with no copy into user space, as nginx's `sendfile on` does, the body
//! is the file mapped into memory ([`mapped`]), registered with the
//! connection, and the connection's stream ([`Stream`]) recognises a write
//! from inside a registered mapping and calls `sendfile` on the file
//! instead, from the same offset. Nobody reads the mapped memory on that
//! path, so its pages are never faulted in, and a file truncated meanwhile
//! makes `sendfile` stop short (the connection then closes, the length
//! having been sent) rather than raise `SIGBUS`.
//!
//! hyper keeps body buffers as they are, and writes them with
//! `poll_write_vectored`, when the stream reports vectored writes (its
//! "queue" strategy), which [`Stream`] does. Were some other path to copy
//! the body, it would read the mapping and still send the file's bytes.
//! The head before a mapped body is sent with `MSG_MORE`, so it leaves in
//! the same packet as the file's start (nginx's `tcp_nopush`).
//!
//! HTTP/2 frames the body itself, and TLS would encrypt it, so neither uses
//! this path.

use bytes::Bytes;
use std::fs::File;
use std::io::{self, IoSlice};
use std::os::fd::AsRawFd;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{ready, Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, Interest, ReadBuf};
use tokio::net::TcpStream;

/// A mapping registered with a connection: its address range and file.
#[derive(Debug)]
struct Range {
    start: usize,
    len: usize,
    file: Arc<File>,
}

/// The mappings a connection's responses send from.
#[derive(Debug, Default)]
pub struct Registry {
    ranges: Mutex<Vec<Range>>,
}

impl Registry {
    /// The file and offset `buf` starts at, and how much of `buf` lies in
    /// that mapping, when it starts inside one.
    fn find(&self, buf: &[u8]) -> Option<(Arc<File>, u64, usize)> {
        if buf.is_empty() {
            return None;
        }
        let at = buf.as_ptr() as usize;
        let ranges = self.ranges.lock().ok()?;
        ranges
            .iter()
            .find(|r| at >= r.start && at < r.start + r.len)
            .map(|r| {
                let offset = at - r.start;
                (r.file.clone(), offset as u64, buf.len().min(r.len - offset))
            })
    }

    fn add(&self, range: Range) {
        if let Ok(mut ranges) = self.ranges.lock() {
            ranges.push(range);
        }
    }

    /// Unregisters one registration of the mapping at `start` (a mapping
    /// kept by the cache is registered once per response using it).
    fn remove(&self, start: usize) {
        if let Ok(mut ranges) = self.ranges.lock() {
            if let Some(i) = ranges.iter().position(|r| r.start == start) {
                ranges.swap_remove(i);
            }
        }
    }
}

/// A file mapped read-only: made once, kept for as long as a holder (the
/// static cache's entry, a response in flight) has it, and unmapped by the
/// last. Each response sends it through [`SharedMap::body`], which
/// registers it with the response's connection.
#[derive(Debug)]
pub struct SharedMap {
    ptr: *const u8,
    len: usize,
    file: Arc<File>,
}

// SAFETY: the mapping is read-only, shared by nothing that writes it, and
// unmapped once, by the last owner's `drop`.
unsafe impl Send for SharedMap {}
// SAFETY: as above; `&SharedMap` only gives out `&[u8]` reads.
unsafe impl Sync for SharedMap {}

impl SharedMap {
    /// The first `size` bytes of `file` mapped. `None` when the file
    /// cannot be mapped (or is empty).
    pub fn new(file: File, size: u64) -> Option<Arc<SharedMap>> {
        let len = usize::try_from(size).ok().filter(|&l| l > 0)?;
        // SAFETY: a fresh read-only shared mapping of an open file; the
        // kernel checks the descriptor and length, and the result is
        // checked below.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return None;
        }
        Some(Arc::new(SharedMap {
            ptr: ptr.cast::<u8>().cast_const(),
            len,
            file: Arc::new(file),
        }))
    }

    /// The mapped length.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether nothing is mapped (never: an empty file is not mapped).
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The whole mapping as a body that `registry`'s stream sends with
    /// `sendfile`; the registration lasts until the last clone of the
    /// returned `Bytes` is dropped.
    pub fn body(self: &Arc<Self>, registry: &Arc<Registry>) -> Bytes {
        registry.add(Range {
            start: self.ptr as usize,
            len: self.len,
            file: self.file.clone(),
        });
        Bytes::from_owner(Lease {
            map: self.clone(),
            registry: registry.clone(),
        })
    }
}

impl Drop for SharedMap {
    fn drop(&mut self) {
        // SAFETY: `ptr`/`len` are the mapping `new` made; nothing borrows
        // it any more (every `Lease` holds an `Arc` of this).
        unsafe {
            libc::munmap(self.ptr.cast_mut().cast(), self.len);
        }
    }
}

/// A response's hold on a mapping: the bytes are the mapping's (only read
/// as the fallback; see the module docs), and dropping it unregisters the
/// mapping from the connection.
struct Lease {
    map: Arc<SharedMap>,
    registry: Arc<Registry>,
}

impl AsRef<[u8]> for Lease {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: `ptr` is a live `PROT_READ` mapping of `len` bytes while
        // `map` is held.
        unsafe { std::slice::from_raw_parts(self.map.ptr, self.map.len) }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.registry.remove(self.map.ptr as usize);
    }
}

/// The first `size` bytes of `file` as a body that `registry`'s stream
/// sends with `sendfile`, mapped for this response alone. `None` when the
/// file cannot be mapped (or is empty).
pub fn mapped(file: File, size: u64, registry: &Arc<Registry>) -> Option<Bytes> {
    Some(SharedMap::new(file, size)?.body(registry))
}

/// A connection's TCP stream, sending registered mappings with `sendfile`.
#[derive(Debug)]
pub struct Stream {
    inner: TcpStream,
    registry: Arc<Registry>,
}

impl Stream {
    /// `inner`, sending what `registry` holds with `sendfile`.
    pub fn new(inner: TcpStream, registry: Arc<Registry>) -> Self {
        Stream { inner, registry }
    }

    /// `sendfile` of up to `count` bytes of `file` from `offset`.
    fn poll_sendfile(
        &self,
        cx: &mut Context<'_>,
        file: &File,
        offset: u64,
        count: usize,
    ) -> Poll<io::Result<usize>> {
        let (out, input) = (self.inner.as_raw_fd(), file.as_raw_fd());
        loop {
            ready!(self.inner.poll_write_ready(cx))?;
            let sent = self.inner.try_io(Interest::WRITABLE, || {
                let mut off = libc::off_t::try_from(offset)
                    .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
                // SAFETY: two open descriptors and a valid offset pointer;
                // the kernel copies between them, touching no user memory.
                let n = unsafe { libc::sendfile(out, input, &raw mut off, count.min(1 << 30)) };
                usize::try_from(n).map_err(|_| io::Error::last_os_error())
            });
            match sent {
                // The file got shorter than the length already sent.
                Ok(0) => return Poll::Ready(Err(io::ErrorKind::UnexpectedEof.into())),
                Ok(n) => return Poll::Ready(Ok(n)),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Poll::Ready(Err(e)),
            }
        }
    }

    /// `bufs` (a response's head) sent with `MSG_MORE`: a mapped body
    /// follows, and the two should share packets.
    fn poll_send_more(
        &self,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let fd = self.inner.as_raw_fd();
        loop {
            ready!(self.inner.poll_write_ready(cx))?;
            let sent = self.inner.try_io(Interest::WRITABLE, || {
                // SAFETY: `IoSlice` is ABI-compatible with `iovec` on Unix;
                // the message only borrows `bufs` for the call.
                let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
                msg.msg_iov = bufs.as_ptr().cast_mut().cast();
                msg.msg_iovlen = bufs.len().min(64);
                // SAFETY: an open socket and a message over live buffers.
                let n = unsafe {
                    libc::sendmsg(fd, &raw const msg, libc::MSG_MORE | libc::MSG_NOSIGNAL)
                };
                usize::try_from(n).map_err(|_| io::Error::last_os_error())
            });
            match sent {
                Ok(n) => return Poll::Ready(Ok(n)),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Poll::Ready(Err(e)),
            }
        }
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if let Some((file, offset, count)) = self.registry.find(buf) {
            return self.poll_sendfile(cx, &file, offset, count);
        }
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        match bufs.iter().position(|b| self.registry.find(b).is_some()) {
            None => Pin::new(&mut self.inner).poll_write_vectored(cx, bufs),
            Some(0) => match self.registry.find(&bufs[0]) {
                Some((file, offset, count)) => self.poll_sendfile(cx, &file, offset, count),
                None => Pin::new(&mut self.inner).poll_write_vectored(cx, bufs),
            },
            Some(i) => self.poll_send_more(cx, &bufs[..i]),
        }
    }

    fn is_write_vectored(&self) -> bool {
        true
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn a_mapped_body_is_sent_with_sendfile() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let path = std::env::temp_dir().join(format!("php-server-sendfile-{}", std::process::id()));
        let content: Vec<u8> = (0..300_000u32)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        std::fs::write(&path, &content).unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let client = tokio::spawn(async move {
                let mut c = TcpStream::connect(addr).await.unwrap();
                let mut all = Vec::new();
                c.read_to_end(&mut all).await.unwrap();
                all
            });
            let (sock, _) = listener.accept().await.unwrap();
            let registry = Arc::new(Registry::default());
            let mut stream = Stream::new(sock, registry.clone());
            let body = mapped(File::open(&path).unwrap(), 300_000, &registry).unwrap();
            assert_eq!(registry.ranges.lock().unwrap().len(), 1);
            // The head, then the body from its middle on (as hyper writes
            // what is left after a partial write).
            let head = b"HEAD\r\n".to_vec();
            let mut rest = body.slice(1000..);
            let first = body.slice(..1000);
            let mut n = stream
                .write_vectored(&[IoSlice::new(&head), IoSlice::new(&first)])
                .await
                .unwrap();
            assert_eq!(n, head.len(), "the head goes alone, with MSG_MORE");
            n = stream
                .write_vectored(&[IoSlice::new(&first)])
                .await
                .unwrap();
            assert!(n > 0 && n <= 1000);
            stream.write_all(&first[n..]).await.unwrap();
            while !rest.is_empty() {
                let n = stream.write(&rest).await.unwrap();
                rest = rest.slice(n..);
            }
            stream.shutdown().await.unwrap();
            drop((body, first, rest));
            assert!(registry.ranges.lock().unwrap().is_empty());
            let got = client.await.unwrap();
            assert_eq!(&got[..6], b"HEAD\r\n");
            assert!(got[6..] == content[..], "the file's bytes, in order");
        });
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_empty_file_is_not_mapped() {
        let registry = Arc::new(Registry::default());
        let path = std::env::temp_dir().join(format!("php-server-empty-{}", std::process::id()));
        std::fs::write(&path, b"").unwrap();
        assert!(mapped(File::open(&path).unwrap(), 0, &registry).is_none());
        let _ = std::fs::remove_file(&path);
    }
}
