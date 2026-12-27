// Copyright (c) 2008 Christos Zoulas
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE NETBSD FOUNDATION, INC. AND CONTRIBUTORS
// ``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
// TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
// PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE FOUNDATION OR CONTRIBUTORS
// BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Copyright (c) 2008 Christos Zoulas
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE NETBSD FOUNDATION, INC. AND CONTRIBUTORS
// ``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
// TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
// PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE FOUNDATION OR CONTRIBUTORS
// BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Derived from php-src ext/fileinfo/libmagic/cdf.c, ext/fileinfo/libmagic/cdf.h (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `cdf.c`: Composite Document Files, the container of Microsoft Office
//! documents before they switched to zipped XML.
//!
//! Every multi-byte field is little-endian on disk; C reads it in host
//! order and swaps on big-endian hosts (`NEED_SWAP`), which is the same
//! as reading it little-endian here.

use std::fmt::Write as _;
use std::fs::File;
use std::os::unix::fs::FileExt;

/// `EINVAL`.
pub(crate) const EINVAL: i32 = 22;
/// `EFTYPE`, which is `EINVAL` where the system lacks it (Linux).
pub(crate) const EFTYPE: i32 = EINVAL;
/// `ESRCH`.
pub(crate) const ESRCH: i32 = 3;

const CDF_LOOP_LIMIT: usize = 10000;
const CDF_ELEMENT_LIMIT: usize = 100_000;
const CDF_SECID_FREE: i32 = -1;
const CDF_SECID_END_OF_CHAIN: i32 = -2;
const CDF_MAGIC: u64 = 0xE11A_B1A1_E011_CFD0;
const CDF_DIRECTORY_SIZE: usize = 128;
/// `sizeof(cdf_directory_t)`, as C allocates the directory.
const CDF_DIRECTORY_T_SIZE: usize = 136;
/// `sizeof(cdf_property_info_t)`.
const CDF_PROPERTY_INFO_T_SIZE: usize = 24;
/// `sizeof(cdf_catalog_entry_t)`.
const CDF_CATALOG_ENTRY_T_SIZE: usize = 528;
pub(crate) const CDF_DIR_TYPE_USER_STORAGE: u8 = 1;
pub(crate) const CDF_DIR_TYPE_USER_STREAM: u8 = 2;
const CDF_DIR_TYPE_ROOT_STORAGE: u8 = 5;
const CDF_SECTION_DECLARATION_OFFSET: usize = 0x1c;
/// `CDF_SAT_LIMIT`.
const CDF_SAT_LIMIT: usize = 16 * 1024 * 1024;
/// `CDF_SHLEN_LIMIT`.
const CDF_SHLEN_LIMIT: u32 = u32::MAX / 64;
/// `CDF_PROP_LIMIT`.
const CDF_PROP_LIMIT: usize = u32::MAX as usize / (64 * CDF_PROPERTY_INFO_T_SIZE);
/// `CDF_TIME_PREC`.
pub(crate) const CDF_TIME_PREC: i64 = 10_000_000;

// Variant types.
pub(crate) const CDF_EMPTY: u32 = 0x00;
pub(crate) const CDF_NULL: u32 = 0x01;
pub(crate) const CDF_SIGNED16: u32 = 0x02;
pub(crate) const CDF_SIGNED32: u32 = 0x03;
pub(crate) const CDF_FLOAT: u32 = 0x04;
pub(crate) const CDF_DOUBLE: u32 = 0x05;
pub(crate) const CDF_BOOL: u32 = 0x0b;
pub(crate) const CDF_UNSIGNED32: u32 = 0x13;
pub(crate) const CDF_SIGNED64: u32 = 0x14;
pub(crate) const CDF_UNSIGNED64: u32 = 0x15;
pub(crate) const CDF_LENGTH32_STRING: u32 = 0x1e;
pub(crate) const CDF_LENGTH32_WSTRING: u32 = 0x1f;
pub(crate) const CDF_FILETIME: u32 = 0x40;
pub(crate) const CDF_CLIPBOARD: u32 = 0x47;
const CDF_VECTOR: u32 = 0x1000;
const CDF_ARRAY: u32 = 0x2000;
const CDF_BYREF: u32 = 0x4000;
const CDF_RESERVED: u32 = 0x8000;
const CDF_TYPEMASK: u32 = 0x0fff;

pub(crate) const CDF_PROPERTY_NAME_OF_APPLICATION: u32 = 0x12;

fn le16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn le64(b: &[u8], o: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[o..o + 8]);
    u64::from_le_bytes(a)
}

#[allow(clippy::cast_possible_wrap)]
fn lei32(b: &[u8], o: usize) -> i32 {
    le32(b, o) as i32
}

/// `CDF_CALLOC()`: PHP's fallible allocation (`safe_femalloc()`), which
/// fails, and queues the memory-limit error, past `memory_limit`.
fn calloc(n: usize, u: usize) -> Option<Vec<u8>> {
    php_memlimit::try_reserve_n(n, u, 0).ok()?;
    let total = n.checked_mul(u)?;
    let mut v = Vec::new();
    v.try_reserve_exact(total).ok()?;
    v.resize(total, 0);
    Some(v)
}

/// `cdf_info_t`.
pub(crate) struct Info<'a> {
    /// `i_fd`.
    pub(crate) fd: Option<&'a File>,
    /// `i_buf`/`i_len`.
    pub(crate) buf: &'a [u8],
}

/// `cdf_header_t`, the fields libmagic reads.
pub(crate) struct Header {
    magic: u64,
    sec_size_p2: u16,
    short_sec_size_p2: u16,
    secid_first_directory: u32,
    min_size_standard_stream: u32,
    secid_first_sector_in_short_sat: i32,
    secid_first_sector_in_master_sat: i32,
    num_sectors_in_master_sat: u32,
    master_sat: [i32; 109],
}

impl Header {
    /// `cdf_unpack_header()` + `cdf_swap_header()`.
    fn unpack(buf: &[u8]) -> Self {
        let mut master_sat = [0i32; 109];
        for (i, m) in master_sat.iter_mut().enumerate() {
            *m = lei32(buf, 76 + i * 4);
        }
        Self {
            magic: le64(buf, 0),
            sec_size_p2: le16(buf, 30),
            short_sec_size_p2: le16(buf, 32),
            secid_first_directory: le32(buf, 48),
            min_size_standard_stream: le32(buf, 56),
            secid_first_sector_in_short_sat: lei32(buf, 60),
            secid_first_sector_in_master_sat: lei32(buf, 68),
            num_sectors_in_master_sat: le32(buf, 72),
            master_sat,
        }
    }

    /// `CDF_SEC_SIZE()`.
    pub(crate) fn sec_size(&self) -> usize {
        1 << self.sec_size_p2
    }

    /// `CDF_SHORT_SEC_SIZE()`.
    pub(crate) fn short_sec_size(&self) -> usize {
        1 << self.short_sec_size_p2
    }
}

/// `cdf_directory_t`, the fields libmagic reads.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Directory {
    /// `d_name`.
    pub(crate) name: [u16; 32],
    /// `d_type`.
    pub(crate) typ: u8,
    /// `d_storage_uuid`.
    pub(crate) storage_uuid: [u64; 2],
    /// `d_stream_first_sector`.
    stream_first_sector: i32,
    /// `d_size`.
    size: u32,
}

impl Directory {
    /// `cdf_unpack_dir()` + `cdf_swap_dir()`.
    fn unpack(buf: &[u8]) -> Self {
        let mut name = [0u16; 32];
        for (i, n) in name.iter_mut().enumerate() {
            *n = le16(buf, i * 2);
        }
        Self {
            name,
            typ: buf[66],
            storage_uuid: [le64(buf, 80), le64(buf, 88)],
            stream_first_sector: lei32(buf, 116),
            size: le32(buf, 120),
        }
    }
}

/// `cdf_sat_t`: the sector ids, kept as their little-endian bytes.
#[derive(Debug, Default)]
pub(crate) struct Sat {
    tab: Vec<u8>,
    len: usize,
}

impl Sat {
    /// `CDF_TOLE4(sat->sat_tab[sid])`.  The chains walked were first
    /// counted, which bounds every `sid` read; one out of the table reads
    /// as `CDF_SECID_FREE`.
    fn get(&self, sid: i32) -> i32 {
        usize::try_from(sid)
            .ok()
            .and_then(|s| s.checked_mul(4))
            .filter(|&o| o + 4 <= self.tab.len())
            .map_or(CDF_SECID_FREE, |o| lei32(&self.tab, o))
    }
}

/// `cdf_stream_t`.
#[derive(Debug, Default)]
pub(crate) struct Stream {
    /// `sst_tab`; `None` is `NULL`.
    pub(crate) tab: Option<Vec<u8>>,
    /// `sst_len`: the number of sectors.  (`sst_dirlen` only feeds an
    /// `assert()` that PHP's `-DNDEBUG` release builds leave out.)
    pub(crate) len: usize,
    /// `sst_ss`: the sector size.
    pub(crate) ss: usize,
}

impl Stream {
    fn bytes(&self) -> &[u8] {
        self.tab.as_deref().unwrap_or(&[])
    }
}

/// `cdf_zero_stream()`.
pub(crate) fn cdf_zero_stream(scn: &mut Stream) -> i32 {
    *scn = Stream::default();
    -1
}

/// `cdf_property_info_t`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Property {
    /// `pi_id`.
    pub(crate) id: u32,
    /// `pi_type`.
    pub(crate) typ: u32,
    /// The numeric members of `pi_val`, as their little-endian bytes.
    pub(crate) val: u64,
    /// `pi_str.s_buf`, as an offset into the stream.
    pub(crate) s_off: usize,
    /// `pi_str.s_len`.
    pub(crate) s_len: u32,
}

/// `cdf_summary_info_header_t`, the fields libmagic prints.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SummaryInfoHeader {
    pub(crate) byte_order: u16,
    pub(crate) os_version: u16,
    pub(crate) os: u16,
}

/// `cdf_catalog_entry_t`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CatalogEntry {
    pub(crate) namlen: u16,
    pub(crate) name: [u16; 256],
}

/// The reader state: the source, its header and `errno`.
pub(crate) struct Cdf<'a> {
    info: Info<'a>,
    pub(crate) h: Header,
    /// The `errno` libmagic tests after a failed stream read.
    pub(crate) errno: i32,
}

impl<'a> Cdf<'a> {
    pub(crate) fn new(info: Info<'a>) -> Self {
        Self {
            info,
            h: Header::unpack(&[0; 512]),
            errno: 0,
        }
    }

    /// `cdf_check_stream_offset()`: whether `off + tail` lies inside the
    /// stream.
    fn check_stream_offset(&mut self, sst: &Stream, off: usize, tail: usize) -> bool {
        let ss = sst.ss;
        match off.checked_add(tail) {
            Some(e) if e <= ss.saturating_mul(sst.len) => true,
            _ => {
                self.errno = EFTYPE;
                false
            }
        }
    }

    /// `cdf_read()`.
    fn read(&mut self, off: usize, out: &mut [u8]) -> isize {
        let len = out.len();
        let Some(siz) = off.checked_add(len) else {
            self.errno = EINVAL;
            return -1;
        };
        if self.info.buf.len() >= siz {
            out.copy_from_slice(&self.info.buf[off..siz]);
            return len.try_into().unwrap_or(-1);
        }
        let Some(fd) = self.info.fd else {
            self.errno = EINVAL;
            return -1;
        };
        match fd.read_exact_at(out, off as u64) {
            Ok(()) => len.try_into().unwrap_or(-1),
            Err(e) => {
                if let Some(code) = e.raw_os_error() {
                    self.errno = code;
                }
                -1
            }
        }
    }

    /// `cdf_read_header()`.
    pub(crate) fn read_header(&mut self) -> i32 {
        let mut buf = [0u8; 512];
        if self.read(0, &mut buf) == -1 {
            return -1;
        }
        self.h = Header::unpack(&buf);
        if self.h.magic != CDF_MAGIC || self.h.sec_size_p2 > 20 || self.h.short_sec_size_p2 > 20 {
            self.errno = EFTYPE;
            return -1;
        }
        0
    }

    /// `cdf_read_sector()`: sector `id` into `buf[offs..offs + len]`.
    fn read_sector(&mut self, buf: &mut [u8], offs: usize, len: usize, id: i32) -> isize {
        let ss = self.h.sec_size();
        let Ok(id) = usize::try_from(id) else {
            return -1;
        };
        if usize::MAX / ss < id {
            return -1;
        }
        let pos = ss + id * ss;
        let Some(out) = buf.get_mut(offs..offs + len) else {
            return -1;
        };
        self.read(pos, out)
    }

    /// `cdf_read_short_sector()`.
    fn read_short_sector(
        &mut self,
        sst: &Stream,
        buf: &mut [u8],
        offs: usize,
        len: usize,
        id: i32,
    ) -> isize {
        let ss = self.h.short_sec_size();
        let Ok(id) = usize::try_from(id) else {
            return -1;
        };
        if usize::MAX / ss < id {
            return -1;
        }
        let pos = id * ss;
        if pos + len > self.h.sec_size() * sst.len {
            self.errno = EFTYPE;
            return -1;
        }
        let (Some(src), Some(dst)) = (
            sst.bytes().get(pos..pos + len),
            buf.get_mut(offs..offs + len),
        ) else {
            self.errno = EFTYPE;
            return -1;
        };
        dst.copy_from_slice(src);
        len.try_into().unwrap_or(-1)
    }

    /// `cdf_read_sat()`: the sector allocation table.
    pub(crate) fn read_sat(&mut self) -> Option<Sat> {
        let ss = self.h.sec_size();
        let nsatpersec = (ss / 4).wrapping_sub(1);
        let mut i = self
            .h
            .master_sat
            .iter()
            .position(|&m| m == CDF_SECID_FREE)
            .unwrap_or(109);
        let sec_limit = u32::MAX as usize / (64 * ss);
        let num_master = self.h.num_sectors_in_master_sat as usize;
        if (nsatpersec > 0 && num_master > sec_limit / nsatpersec) || i > sec_limit {
            self.errno = EFTYPE;
            return None;
        }
        let mut sat_len = num_master.wrapping_mul(nsatpersec).wrapping_add(i);
        if sat_len > CDF_SAT_LIMIT / ss {
            self.errno = EFTYPE;
            return None;
        }
        let mut tab = calloc(sat_len, ss)?;
        i = 0;
        while i < 109 {
            let sec = self.h.master_sat[i];
            if sec < 0 {
                break;
            }
            if self.read_sector(&mut tab, ss * i, ss, sec) != ss.cast_signed() {
                return None;
            }
            i += 1;
        }
        let mut msa = calloc(1, ss)?;
        let mut mid = self.h.secid_first_sector_in_master_sat;
        'chain: for j in 0..num_master {
            if mid < 0 {
                break;
            }
            if j >= CDF_LOOP_LIMIT {
                self.errno = EFTYPE;
                return None;
            }
            if self.read_sector(&mut msa, 0, ss, mid) != ss.cast_signed() {
                return None;
            }
            for k in 0..nsatpersec {
                let sec = lei32(&msa, k * 4);
                if sec < 0 {
                    break 'chain;
                }
                if i >= sat_len {
                    self.errno = EFTYPE;
                    return None;
                }
                if self.read_sector(&mut tab, ss * i, ss, sec) != ss.cast_signed() {
                    return None;
                }
                i += 1;
            }
            mid = lei32(&msa, nsatpersec * 4);
        }
        sat_len = i;
        Some(Sat { tab, len: sat_len })
    }

    /// `cdf_count_chain()`: `usize::MAX` is C's `(size_t)-1`.
    fn count_chain(&mut self, sat: &Sat, mut sid: i32, size: usize) -> usize {
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        let maxsector = (sat.len.wrapping_mul(size) / 4) as i32;
        if sid == CDF_SECID_END_OF_CHAIN {
            // 0-length chain.
            return 0;
        }
        let mut i = 0usize;
        while sid >= 0 {
            if i >= CDF_LOOP_LIMIT || sid >= maxsector {
                self.errno = EFTYPE;
                return usize::MAX;
            }
            sid = sat.get(sid);
            i += 1;
        }
        if i == 0 {
            self.errno = EFTYPE;
            return usize::MAX;
        }
        i
    }

    /// `cdf_read_long_sector_chain()`.
    fn read_long_sector_chain(
        &mut self,
        sat: &Sat,
        mut sid: i32,
        len: usize,
        scn: &mut Stream,
    ) -> i32 {
        let ss = self.h.sec_size();
        scn.tab = None;
        scn.len = self.count_chain(sat, sid, ss);
        scn.ss = ss;
        if sid == CDF_SECID_END_OF_CHAIN || len == 0 {
            return cdf_zero_stream(scn);
        }
        if scn.len == usize::MAX {
            self.errno = EFTYPE;
            return cdf_zero_stream(scn);
        }
        let Some(mut tab) = calloc(scn.len, ss) else {
            return cdf_zero_stream(scn);
        };
        let mut i = 0usize;
        while sid >= 0 {
            if i >= CDF_LOOP_LIMIT || i >= scn.len {
                self.errno = EFTYPE;
                return cdf_zero_stream(scn);
            }
            let nr = self.read_sector(&mut tab, i * ss, ss, sid);
            if nr != ss.cast_signed() {
                if i == scn.len - 1 && nr > 0 {
                    // Last sector might be truncated.
                    scn.tab = Some(tab);
                    return 0;
                }
                self.errno = EFTYPE;
                return cdf_zero_stream(scn);
            }
            sid = sat.get(sid);
            i += 1;
        }
        scn.tab = Some(tab);
        0
    }

    /// `cdf_read_short_sector_chain()`.
    fn read_short_sector_chain(
        &mut self,
        ssat: &Sat,
        sst: &Stream,
        mut sid: i32,
        _len: usize,
        scn: &mut Stream,
    ) -> i32 {
        let ss = self.h.short_sec_size();
        scn.tab = None;
        scn.len = self.count_chain(ssat, sid, self.h.sec_size());
        scn.ss = ss;
        if scn.len == usize::MAX {
            self.errno = EFTYPE;
            return cdf_zero_stream(scn);
        }
        let Some(mut tab) = calloc(scn.len, ss) else {
            return cdf_zero_stream(scn);
        };
        let mut i = 0usize;
        while sid >= 0 {
            if i >= CDF_LOOP_LIMIT
                || i >= scn.len
                || self.read_short_sector(sst, &mut tab, i * ss, ss, sid) != ss.cast_signed()
            {
                self.errno = EFTYPE;
                return cdf_zero_stream(scn);
            }
            sid = ssat.get(sid);
            i += 1;
        }
        scn.tab = Some(tab);
        0
    }

    /// `cdf_read_sector_chain()`.
    #[allow(clippy::too_many_arguments)]
    fn read_sector_chain(
        &mut self,
        sat: &Sat,
        ssat: &Sat,
        sst: &Stream,
        sid: i32,
        len: usize,
        scn: &mut Stream,
    ) -> i32 {
        if len < self.h.min_size_standard_stream as usize && sst.tab.is_some() {
            self.read_short_sector_chain(ssat, sst, sid, len, scn)
        } else {
            self.read_long_sector_chain(sat, sid, len, scn)
        }
    }

    /// `cdf_read_dir()`.
    pub(crate) fn read_dir(&mut self, sat: &Sat) -> Option<Vec<Directory>> {
        let ss = self.h.sec_size();
        #[allow(clippy::cast_possible_wrap)]
        let mut sid = self.h.secid_first_directory as i32;
        let ns = self.count_chain(sat, sid, ss);
        if ns == usize::MAX {
            return None;
        }
        let nd = ss / CDF_DIRECTORY_SIZE;
        let dir_len = ns.checked_mul(nd)?;
        php_memlimit::try_reserve_n(dir_len, CDF_DIRECTORY_T_SIZE, 0).ok()?;
        let mut dir = Vec::new();
        dir.try_reserve_exact(dir_len).ok()?;
        dir.resize(dir_len, Directory::default());
        php_memlimit::try_reserve(ss).ok()?;
        let mut buf = vec![0u8; ss];
        let mut j = 0usize;
        for i in 0..ns {
            if j >= CDF_LOOP_LIMIT || self.read_sector(&mut buf, 0, ss, sid) != ss.cast_signed() {
                self.errno = EFTYPE;
                return None;
            }
            for k in 0..nd {
                dir[i * nd + k] = Directory::unpack(&buf[k * CDF_DIRECTORY_SIZE..]);
            }
            // C reuses `j` for the inner loop.
            j = nd + 1;
            sid = sat.get(sid);
        }
        Some(dir)
    }

    /// `cdf_read_ssat()`.
    pub(crate) fn read_ssat(&mut self, sat: &Sat) -> Option<Sat> {
        let ss = self.h.sec_size();
        let mut sid = self.h.secid_first_sector_in_short_sat;
        let len = self.count_chain(sat, sid, ss);
        if len == usize::MAX {
            self.errno = EFTYPE;
            return None;
        }
        let mut tab = calloc(len, ss)?;
        let mut i = 0usize;
        while sid >= 0 {
            if i >= CDF_LOOP_LIMIT || i >= len {
                self.errno = EFTYPE;
                return None;
            }
            if self.read_sector(&mut tab, i * ss, ss, sid) != ss.cast_signed() {
                return None;
            }
            sid = sat.get(sid);
            i += 1;
        }
        Some(Sat { tab, len })
    }

    /// `cdf_read_short_stream()`: the stream short sectors live in, and
    /// the root storage entry (by index).
    pub(crate) fn read_short_stream(
        &mut self,
        sat: &Sat,
        dir: &[Directory],
        scn: &mut Stream,
    ) -> (i32, Option<usize>) {
        // If it is not there, just fake it; some docs don't have it.
        let Some(i) = dir.iter().position(|d| d.typ == CDF_DIR_TYPE_ROOT_STORAGE) else {
            cdf_zero_stream(scn);
            return (0, None);
        };
        let d = dir[i];
        if d.stream_first_sector < 0 {
            cdf_zero_stream(scn);
            return (0, Some(i));
        }
        (
            self.read_long_sector_chain(sat, d.stream_first_sector, d.size as usize, scn),
            Some(i),
        )
    }

    /// `cdf_read_user_stream()`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn read_user_stream(
        &mut self,
        sat: &Sat,
        ssat: &Sat,
        sst: &Stream,
        dir: &[Directory],
        name: &[u8],
        scn: &mut Stream,
    ) -> i32 {
        let i = self.find_stream(dir, name, CDF_DIR_TYPE_USER_STREAM);
        if i == 0 {
            *scn = Stream::default();
            return -1;
        }
        let d = dir[i - 1];
        self.read_sector_chain(sat, ssat, sst, d.stream_first_sector, d.size as usize, scn)
    }

    /// `cdf_find_stream()`: the 1-based index of the entry, or 0.
    fn find_stream(&mut self, dir: &[Directory], name: &[u8], typ: u8) -> usize {
        let name_len = name.len() + 1;
        if let Some(i) = dir
            .iter()
            .position(|d| d.typ == typ && cdf_namecmp(name, &d.name, name_len) == 0)
        {
            i + 1
        } else {
            self.errno = ESRCH;
            0
        }
    }

    /// `cdf_get_property_info_pos()`.
    fn get_property_info_pos(
        &mut self,
        sst: &Stream,
        p: usize,
        e: usize,
        i: usize,
    ) -> Option<usize> {
        let tail = (i << 1) + 1;
        if p >= e || !self.check_stream_offset(sst, p, (tail + 1) * 4) {
            return None;
        }
        let ofs = le32(sst.bytes(), p + tail * 4) as usize;
        if ofs < 8 {
            return None;
        }
        let ofs = ofs - 8;
        if ofs > e - p {
            return None;
        }
        Some(p + ofs)
    }

    /// `cdf_read_property_info()`.
    #[allow(clippy::too_many_lines)]
    fn read_property_info(
        &mut self,
        sst: &Stream,
        offs: u32,
        info: &mut Vec<Property>,
        count: &mut usize,
        maxcount: &mut usize,
    ) -> i32 {
        let ok = 'body: {
            if offs > u32::MAX / 4 {
                break 'body false;
            }
            let shp = offs as usize;
            if !self.check_stream_offset(sst, shp, 8) {
                break 'body false;
            }
            let tab = sst.bytes();
            let sh_len = le32(tab, shp);
            if sh_len > CDF_SHLEN_LIMIT || !self.check_stream_offset(sst, shp, sh_len as usize) {
                break 'body false;
            }
            let sh_properties = le32(tab, shp + 4) as usize;
            if sh_properties > CDF_PROP_LIMIT || !cdf_grow_info(info, maxcount, sh_properties) {
                break 'body false;
            }
            let base = *count;
            *count += sh_properties;
            let p = shp + 8;
            let e = shp + sh_len as usize;
            if p >= e || !self.check_stream_offset(sst, e, 0) {
                break 'body false;
            }
            let mut i = 0usize;
            while i < sh_properties {
                let Some(q) = self.get_property_info_pos(sst, p, e, i) else {
                    break 'body false;
                };
                info[base + i].id = le32(tab, p + (i << 1) * 4);
                let left = e - q;
                if left < 4 {
                    break 'body false;
                }
                let typ = le32(tab, q);
                info[base + i].typ = typ;
                let (nelements, mut slen) = if typ & CDF_VECTOR != 0 {
                    if left < 8 {
                        break 'body false;
                    }
                    let n = le32(tab, q + 4) as usize;
                    if n > CDF_ELEMENT_LIMIT || n == 0 {
                        break 'body false;
                    }
                    (n, 2usize)
                } else {
                    (1, 1)
                };
                let mut o4 = slen * 4;
                let known = typ & (CDF_ARRAY | CDF_BYREF | CDF_RESERVED) == 0
                    && match typ & CDF_TYPEMASK {
                        CDF_NULL | CDF_EMPTY => true,
                        CDF_SIGNED16 => cdf_copy_info(&mut info[base + i], tab, q + o4, e, 2),
                        CDF_SIGNED32 | CDF_BOOL | CDF_UNSIGNED32 | CDF_FLOAT => {
                            cdf_copy_info(&mut info[base + i], tab, q + o4, e, 4)
                        }
                        CDF_SIGNED64 | CDF_UNSIGNED64 | CDF_DOUBLE | CDF_FILETIME => {
                            cdf_copy_info(&mut info[base + i], tab, q + o4, e, 8)
                        }
                        CDF_LENGTH32_STRING | CDF_LENGTH32_WSTRING => {
                            if nelements > 1 && !cdf_grow_info(info, maxcount, nelements) {
                                break 'body false;
                            }
                            let mut j = 0;
                            while j < nelements && i < sh_properties {
                                if o4 + 4 > left {
                                    break 'body false;
                                }
                                let mut l = le32(tab, q + slen * 4);
                                o4 += 4;
                                if o4 + l as usize > left {
                                    break 'body false;
                                }
                                info[base + i].s_len = l;
                                info[base + i].s_off = q + o4;
                                if l & 1 != 0 {
                                    l += 1;
                                }
                                slen += (l >> 1) as usize;
                                o4 = slen * 4;
                                j += 1;
                                i += 1;
                            }
                            i -= 1;
                            true
                        }
                        CDF_CLIPBOARD => typ & CDF_VECTOR == 0,
                        _ => false,
                    };
                if !known {
                    let pi = &mut info[base + i];
                    pi.val = 0;
                    pi.s_off = 0;
                    pi.s_len = 0;
                }
                i += 1;
            }
            true
        };
        if ok {
            return 0;
        }
        info.clear();
        *count = 0;
        *maxcount = 0;
        self.errno = EFTYPE;
        -1
    }

    /// `cdf_unpack_summary_info()`.
    pub(crate) fn unpack_summary_info(
        &mut self,
        sst: &Stream,
    ) -> Option<(SummaryInfoHeader, Vec<Property>, usize)> {
        if !self.check_stream_offset(sst, 0, 28)
            || !self.check_stream_offset(sst, CDF_SECTION_DECLARATION_OFFSET, 20)
        {
            return None;
        }
        let tab = sst.bytes();
        let si = SummaryInfoHeader {
            byte_order: le16(tab, 0),
            os_version: le16(tab, 4),
            os: le16(tab, 6),
        };
        let sd_offset = le32(tab, CDF_SECTION_DECLARATION_OFFSET + 16);
        let mut info = Vec::new();
        let mut count = 0;
        let mut maxcount = 0;
        if self.read_property_info(sst, sd_offset, &mut info, &mut count, &mut maxcount) == -1 {
            return None;
        }
        Some((si, info, count))
    }
}

/// `cdf_namecmp()`: `d` is a C string and `l` counts its NUL.
pub(crate) fn cdf_namecmp(d: &[u8], s: &[u16], l: usize) -> i32 {
    for k in 0..l {
        // `*d` is a (signed) char, compared with the promoted `uint16_t`.
        #[allow(clippy::cast_possible_wrap)]
        let dc = i32::from(d.get(k).copied().unwrap_or(0) as i8);
        let sc = i32::from(s.get(k).copied().unwrap_or(0));
        if dc != sc {
            return i32::from(d.get(k).copied().unwrap_or(0)) - sc;
        }
    }
    0
}

/// `cdf_grow_info()`: room for `incr` more entries (zeroed, where C's
/// `realloc()` leaves them unset).
fn cdf_grow_info(info: &mut Vec<Property>, maxcount: &mut usize, incr: usize) -> bool {
    let newcount = *maxcount + incr;
    if newcount <= CDF_PROP_LIMIT
        && php_memlimit::try_reserve_n(newcount, CDF_PROPERTY_INFO_T_SIZE, 0).is_ok()
        && info
            .try_reserve_exact(newcount.saturating_sub(info.len()))
            .is_ok()
    {
        info.resize(newcount, Property::default());
        *maxcount = newcount;
        return true;
    }
    info.clear();
    *maxcount = 0;
    false
}

/// `cdf_copy_info()`: the `len`-byte value at `p`, if it fits before `e`.
fn cdf_copy_info(inp: &mut Property, tab: &[u8], p: usize, e: usize, len: usize) -> bool {
    if inp.typ & CDF_VECTOR != 0 || e.checked_sub(p).is_none_or(|n| n < len) {
        return false;
    }
    inp.val = match len {
        2 => u64::from(le16(tab, p)),
        4 => u64::from(le32(tab, p)),
        _ => le64(tab, p),
    };
    true
}

/// `cdf_unpack_catalog()`: the entries, and `cat_num`.
pub(crate) fn cdf_unpack_catalog(sst: &Stream) -> Option<(Vec<CatalogEntry>, usize)> {
    let b = sst.bytes();
    let eb = (sst.ss * sst.len).min(b.len());
    let mut nr = 0usize;
    let mut o = 0usize;
    loop {
        if o + 2 > eb {
            break;
        }
        let reclen = usize::from(le16(b, o));
        if reclen == 0 {
            break;
        }
        o += reclen;
        if o > eb {
            break;
        }
        nr += 1;
    }
    if nr == 0 {
        return None;
    }
    nr -= 1;
    php_memlimit::try_reserve_n(nr, CDF_CATALOG_ENTRY_T_SIZE, CDF_CATALOG_ENTRY_T_SIZE + 8).ok()?;
    let mut ce = vec![
        CatalogEntry {
            namlen: 0,
            name: [0; 256],
        };
        nr + 1
    ];
    let mut o = 0usize;
    let (mut i, mut j) = (0usize, 0usize);
    while i < nr {
        // `extract_catalog_field()` stores each field in `ce[j]` and
        // `ce[i]`; only `ce_namlen` is read back.
        if o + 2 > eb || o + 8 > eb || o + 16 > eb {
            ce[j].namlen = 0;
            break;
        }
        let reclen = le16(b, o);
        ce[j].namlen = reclen;
        ce[i].namlen = reclen;
        if reclen < 14 {
            ce[j].namlen = 0;
            if reclen == 0 {
                // C loops forever on a zero-length record here.
                break;
            }
            o += usize::from(reclen);
            continue;
        }
        let rlen = reclen - 14;
        let namlen = 255.min(rlen);
        ce[j].namlen = namlen;
        let np = o + 16;
        let nb = np + usize::from(namlen) * 2;
        if nb > eb {
            ce[j].namlen = 0;
            break;
        }
        for (k, c) in ce[j].name[..usize::from(namlen)].iter_mut().enumerate() {
            *c = le16(b, np + k * 2);
        }
        ce[j].name[usize::from(namlen)] = 0;
        j = i;
        i += 1;
        o += usize::from(reclen);
    }
    Some((ce, j))
}

const VN: [(u32, &[u8]); 20] = [
    (0x01, b"Code page"),
    (0x02, b"Title"),
    (0x03, b"Subject"),
    (0x04, b"Author"),
    (0x05, b"Keywords"),
    (0x06, b"Comments"),
    (0x07, b"Template"),
    (0x08, b"Last Saved By"),
    (0x09, b"Revision Number"),
    (0x0a, b"Total Editing Time"),
    (0x0b, b"Last Printed"),
    (0x0c, b"Create Time/Date"),
    (0x0d, b"Last Saved Time/Date"),
    (0x0e, b"Number of Pages"),
    (0x0f, b"Number of Words"),
    (0x10, b"Number of Characters"),
    (0x11, b"Thumbnail"),
    (0x12, b"Name of Creating Application"),
    (0x13, b"Security"),
    (0x8000_0000, b"Locale ID"),
];

/// `cdf_print_property_name()`.
pub(crate) fn cdf_print_property_name(p: u32) -> Vec<u8> {
    match VN.iter().find(|(v, _)| *v == p) {
        Some((_, n)) => n.to_vec(),
        None if p == 0 => b"0".to_vec(),
        None => format!("{p:#x}").into_bytes(),
    }
}

/// `%.2d`.
fn d2(v: i64) -> String {
    if v < 0 {
        format!("-{:02}", v.unsigned_abs())
    } else {
        format!("{v:02}")
    }
}

/// `cdf_print_elapsed_time()`.
pub(crate) fn cdf_print_elapsed_time(ts: i64) -> Vec<u8> {
    let mut ts = ts / CDF_TIME_PREC;
    let secs = ts % 60;
    ts /= 60;
    let mins = ts % 60;
    ts /= 60;
    let hours = ts % 24;
    ts /= 24;
    #[allow(clippy::cast_possible_truncation)]
    let days = i64::from(ts as i32);
    let mut out = String::new();
    if days != 0 {
        let _ = write!(out, "{days}d+");
    }
    if days != 0 || hours != 0 {
        out.push_str(&d2(hours));
        out.push(':');
    }
    out.push_str(&d2(mins));
    out.push(':');
    out.push_str(&d2(secs));
    out.into_bytes()
}

/// `cdf_u16tos8()`.
pub(crate) fn cdf_u16tos8(len: usize, p: &[u16]) -> Vec<u8> {
    #[allow(clippy::cast_possible_truncation)]
    p.iter()
        .take(len)
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_times() {
        assert_eq!(cdf_print_property_name(2), b"Title");
        assert_eq!(cdf_print_property_name(0x99), b"0x99");
        assert_eq!(cdf_print_property_name(0), b"0");
        assert_eq!(cdf_print_elapsed_time(61 * CDF_TIME_PREC), b"01:01");
        assert_eq!(
            cdf_print_elapsed_time((86_400 + 3600) * CDF_TIME_PREC),
            b"1d+01:00:00"
        );
        let n: Vec<u16> = "Book".encode_utf16().chain([0]).collect();
        assert_eq!(cdf_namecmp(b"Book", &n, 5), 0);
        assert_ne!(cdf_namecmp(b"Bool", &n, 5), 0);
    }

    #[test]
    fn rejects_non_cdf() {
        let data = [0u8; 600];
        let mut cdf = Cdf::new(Info {
            fd: None,
            buf: &data,
        });
        assert_eq!(cdf.read_header(), -1);
        assert_eq!(cdf.errno, EFTYPE);
    }
}
