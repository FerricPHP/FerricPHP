// Copyright (c) 2008, 2016 Christos Zoulas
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
// Derived from php-src ext/fileinfo/libmagic/readcdf.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `readcdf.c`: names Composite Document Files from their summary
//! information, directory and catalog.

use super::buffer::Buffer;
use super::cdf::{
    cdf_namecmp, cdf_print_elapsed_time, cdf_print_property_name, cdf_u16tos8, cdf_unpack_catalog,
    cdf_zero_stream, Cdf, Directory, Info, Property, Sat, Stream, CDF_CLIPBOARD,
    CDF_DIR_TYPE_USER_STORAGE, CDF_DIR_TYPE_USER_STREAM, CDF_DOUBLE, CDF_FILETIME, CDF_FLOAT,
    CDF_LENGTH32_STRING, CDF_LENGTH32_WSTRING, CDF_NULL, CDF_PROPERTY_NAME_OF_APPLICATION,
    CDF_SIGNED16, CDF_SIGNED32, CDF_UNSIGNED32, ESRCH,
};
use super::cstd::isprint;
use super::file::MagicSet;
use super::funcs::{file_printf, Arg};
use super::print::{cdf_ctime, cdf_timestamp_to_timespec};
use super::{MAGIC_APPLE, MAGIC_EXTENSION, MAGIC_MIME, MAGIC_MIME_TYPE};

/// `NOTMIME()`.
fn notmime(ms: &MagicSet) -> bool {
    ms.flags & MAGIC_MIME == 0
}

type Nv = (&'static [u8], &'static [u8]);

const APP2MIME: [Nv; 9] = [
    (b"Word", b"msword"),
    (b"Excel", b"vnd.ms-excel"),
    (b"Powerpoint", b"vnd.ms-powerpoint"),
    (b"Crystal Reports", b"x-rpt"),
    (b"Advanced Installer", b"vnd.ms-msi"),
    (b"InstallShield", b"vnd.ms-msi"),
    (b"Microsoft Patch Compiler", b"vnd.ms-msi"),
    (b"NAnt", b"vnd.ms-msi"),
    (b"Windows Installer", b"vnd.ms-msi"),
];

const NAME2MIME: [Nv; 5] = [
    (b"Book", b"vnd.ms-excel"),
    (b"Workbook", b"vnd.ms-excel"),
    (b"WordDocument", b"msword"),
    (b"PowerPoint", b"vnd.ms-powerpoint"),
    (b"DigitalSignature", b"vnd.ms-msi"),
];

const NAME2DESC: [Nv; 5] = [
    (b"Book", b"Microsoft Excel"),
    (b"Workbook", b"Microsoft Excel"),
    (b"WordDocument", b"Microsoft Word"),
    (b"PowerPoint", b"Microsoft PowerPoint"),
    (b"DigitalSignature", b"Microsoft Installer"),
];

const MSI_CLSID: [u64; 2] = [0x0000_0000_000c_1084, 0x4600_0000_0000_00c0];
const CLSID2MIME: [([u64; 2], &[u8]); 1] = [(MSI_CLSID, b"vnd.ms-msi")];
const CLSID2DESC: [([u64; 2], &[u8]); 1] = [(MSI_CLSID, b"Microsoft Installer")];

/// `cdf_clsid_to_mime()`.
fn cdf_clsid_to_mime(clsid: [u64; 2], cv: &[([u64; 2], &'static [u8])]) -> Option<&'static [u8]> {
    cv.iter().find(|(c, _)| *c == clsid).map(|(_, m)| *m)
}

/// `cdf_app_to_mime()`: the first pattern found in `vbuf` (a C string),
/// ignoring ASCII case.
fn cdf_app_to_mime(vbuf: &[u8], nv: &[Nv]) -> Option<&'static [u8]> {
    let end = vbuf.iter().position(|&c| c == 0).unwrap_or(vbuf.len());
    let lower = vbuf[..end].to_ascii_lowercase();
    nv.iter()
        .find(|(pattern, _)| {
            let p = pattern.to_ascii_lowercase();
            lower.windows(p.len()).any(|w| w == p.as_slice())
        })
        .map(|(_, mime)| *mime)
}

/// `cdf_file_property_info()`.
#[allow(clippy::too_many_lines)]
fn cdf_file_property_info(
    ms: &mut MagicSet,
    info: &[Property],
    tab: &[u8],
    root: Option<&Directory>,
) -> i32 {
    let mut ts_sec: i64 = 0;
    let mut str: Option<&[u8]> = None;
    if !notmime(ms) {
        if let Some(r) = root {
            str = cdf_clsid_to_mime(r.storage_uuid, &CLSID2MIME);
        }
    }
    for pi in info {
        let buf = cdf_print_property_name(pi.id);
        let name = Arg::Str(&buf);
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        let rc = match pi.typ {
            CDF_NULL | CDF_CLIPBOARD => 0,
            CDF_SIGNED16 if notmime(ms) => file_printf(
                ms,
                b", %s: %hd",
                &[name, Arg::Int(i64::from(pi.val as u16 as i16))],
            ),
            CDF_SIGNED32 if notmime(ms) => file_printf(
                ms,
                b", %s: %d",
                &[name, Arg::Int(i64::from(pi.val as u32 as i32))],
            ),
            CDF_UNSIGNED32 if notmime(ms) => {
                file_printf(ms, b", %s: %u", &[name, Arg::Int(i64::from(pi.val as u32))])
            }
            CDF_FLOAT if notmime(ms) => file_printf(
                ms,
                b", %s: %g",
                &[name, Arg::Double(f64::from(f32::from_bits(pi.val as u32)))],
            ),
            CDF_DOUBLE if notmime(ms) => file_printf(
                ms,
                b", %s: %g",
                &[name, Arg::Double(f64::from_bits(pi.val))],
            ),
            CDF_SIGNED16 | CDF_SIGNED32 | CDF_UNSIGNED32 | CDF_FLOAT | CDF_DOUBLE => 0,
            CDF_LENGTH32_STRING | CDF_LENGTH32_WSTRING => {
                let mut len = pi.s_len as i32;
                let mut rc = 0;
                if len > 1 {
                    let mut vbuf = [0u8; 1024];
                    let k = if pi.typ == CDF_LENGTH32_WSTRING { 2 } else { 1 };
                    let mut s = pi.s_off;
                    let e = pi.s_off + len.unsigned_abs() as usize;
                    let mut j = 0usize;
                    while s < e && j < vbuf.len() && len != 0 {
                        len -= 1;
                        let c = tab.get(s).copied().unwrap_or(0);
                        if c == 0 {
                            break;
                        }
                        if isprint(c) {
                            vbuf[j] = c;
                            j += 1;
                        }
                        s += k;
                    }
                    if j == vbuf.len() {
                        j -= 1;
                    }
                    let v = &vbuf[..j];
                    if notmime(ms) {
                        if !v.is_empty() {
                            rc = file_printf(ms, b", %s: %s", &[name, Arg::Str(v)]);
                        }
                    } else if str.is_none() && pi.id == CDF_PROPERTY_NAME_OF_APPLICATION {
                        str = cdf_app_to_mime(v, &APP2MIME);
                    }
                }
                rc
            }
            CDF_FILETIME => {
                let tp = pi.val as i64;
                if tp == 0 {
                    0
                } else if tp < 1_000_000_000_000_000 {
                    let tbuf = cdf_print_elapsed_time(tp);
                    if notmime(ms) {
                        file_printf(ms, b", %s: %s", &[name, Arg::Str(&tbuf)])
                    } else {
                        0
                    }
                } else {
                    let _ = cdf_timestamp_to_timespec(&mut ts_sec, tp);
                    let c = cdf_ctime(ts_sec);
                    if notmime(ms) {
                        file_printf(ms, b", %s: %s", &[name, Arg::Str(&c)])
                    } else {
                        0
                    }
                }
            }
            _ => return -1,
        };
        if rc == -1 {
            return -1;
        }
    }
    if ms.flags & MAGIC_MIME_TYPE != 0 {
        let Some(s) = str else { return 0 };
        if file_printf(ms, b"application/%s", &[Arg::Str(s)]) == -1 {
            return -1;
        }
    }
    1
}

/// `cdf_file_catalog()`.
fn cdf_file_catalog(ms: &mut MagicSet, sst: &Stream) -> i32 {
    if notmime(ms) {
        if file_printf(ms, b"Microsoft Thumbs.db [", &[]) == -1 {
            return -1;
        }
        let Some((ce, cat_num)) = cdf_unpack_catalog(sst) else {
            return -1;
        };
        // Skip the first entry since it has a , or paren.
        for (i, e) in ce.iter().enumerate().take(cat_num).skip(1) {
            let name = cdf_u16tos8(usize::from(e.namlen), &e.name);
            let sep: &[u8] = if i == cat_num - 1 { b"]" } else { b", " };
            if file_printf(ms, b"%s%s", &[Arg::Str(&name), Arg::Str(sep)]) == -1 {
                return -1;
            }
        }
    } else if ms.flags & MAGIC_MIME_TYPE != 0 && file_printf(ms, b"application/CDFV2", &[]) == -1 {
        return -1;
    }
    1
}

/// `cdf_file_summary_info()`.
fn cdf_file_summary_info(
    ms: &mut MagicSet,
    cdf: &mut Cdf<'_>,
    sst: &Stream,
    root: Option<&Directory>,
) -> i32 {
    let Some((si, info, count)) = cdf.unpack_summary_info(sst) else {
        return -1;
    };
    if notmime(ms) {
        if file_printf(ms, b"Composite Document File V2 Document", &[]) == -1 {
            return -1;
        }
        let endian: &[u8] = if si.byte_order == 0xfffe {
            b"Little"
        } else {
            b"Big"
        };
        if file_printf(ms, b", %s Endian", &[Arg::Str(endian)]) == -1 {
            return -2;
        }
        let lo = Arg::Int(i64::from(si.os_version & 0xff));
        let hi = Arg::Int(i64::from(si.os_version >> 8));
        let rc = match si.os {
            2 => file_printf(ms, b", Os: Windows, Version %d.%d", &[lo, hi]),
            1 => file_printf(ms, b", Os: MacOS, Version %d.%d", &[hi, lo]),
            os => file_printf(
                ms,
                b", Os %d, Version: %d.%d",
                &[Arg::Int(i64::from(os)), lo, hi],
            ),
        };
        if rc == -1 {
            return -2;
        }
        if let Some(s) = root.and_then(|r| cdf_clsid_to_mime(r.storage_uuid, &CLSID2DESC)) {
            if file_printf(ms, b", %s", &[Arg::Str(s)]) == -1 {
                return -2;
            }
        }
    }
    let m = cdf_file_property_info(ms, &info[..count], sst.tab.as_deref().unwrap_or(&[]), root);
    if m == -1 {
        -2
    } else {
        m
    }
}

/// The tables `file_trycdf()` passes down.
struct Tables<'t> {
    sat: &'t Sat,
    ssat: &'t Sat,
    sst: &'t Stream,
    dir: &'t [Directory],
}

/// `cdf_file_catalog_info()`.
fn cdf_file_catalog_info(
    ms: &mut MagicSet,
    cdf: &mut Cdf<'_>,
    t: &Tables<'_>,
    scn: &mut Stream,
) -> i32 {
    if cdf.read_user_stream(t.sat, t.ssat, t.sst, t.dir, b"Catalog", scn) == -1 {
        return -1;
    }
    cdf_file_catalog(ms, scn)
}

/// `cdf_check_summary_info()`.
fn cdf_check_summary_info(
    ms: &mut MagicSet,
    cdf: &mut Cdf<'_>,
    t: &Tables<'_>,
    scn: &mut Stream,
    root: Option<&Directory>,
    expn: &mut &'static str,
) -> i32 {
    let mut i = cdf_file_summary_info(ms, cdf, scn, root);
    if i < 0 {
        *expn = "Can't expand summary_info";
        return i;
    }
    if i == 1 {
        return i;
    }
    let mut str = None;
    for d in t.dir {
        if str.is_some() {
            break;
        }
        #[allow(clippy::cast_possible_truncation)]
        let name: Vec<u8> = d.name.iter().map(|&c| c as u8).collect();
        str = cdf_app_to_mime(&name, if notmime(ms) { &NAME2DESC } else { &NAME2MIME });
    }
    if notmime(ms) {
        if let Some(s) = str {
            if file_printf(ms, b"%s", &[Arg::Str(s)]) == -1 {
                return -1;
            }
            i = 1;
        }
    } else if ms.flags & MAGIC_MIME_TYPE != 0 {
        let s = str.unwrap_or(b"vnd.ms-office");
        if file_printf(ms, b"application/%s", &[Arg::Str(s)]) == -1 {
            return -1;
        }
        i = 1;
    }
    if i <= 0 {
        i = cdf_file_catalog_info(ms, cdf, t, scn);
    }
    i
}

/// `sectioninfo[]`: `(name, mime, [(section, type)])`.
type SectionInfo = (&'static [u8], &'static [u8], &'static [(&'static [u8], u8)]);

const SECTIONINFO: [SectionInfo; 6] = [
    (
        b"Encrypted",
        b"encrypted",
        &[
            (b"EncryptedPackage", CDF_DIR_TYPE_USER_STREAM),
            (b"EncryptedSummary", CDF_DIR_TYPE_USER_STREAM),
        ],
    ),
    (
        b"QuickBooks",
        b"quickbooks",
        &[(b"mfbu_header", CDF_DIR_TYPE_USER_STREAM)],
    ),
    (
        b"Microsoft Excel",
        b"vnd.ms-excel",
        &[
            (b"Book", CDF_DIR_TYPE_USER_STREAM),
            (b"Workbook", CDF_DIR_TYPE_USER_STREAM),
        ],
    ),
    (
        b"Microsoft Word",
        b"msword",
        &[(b"WordDocument", CDF_DIR_TYPE_USER_STREAM)],
    ),
    (
        b"Microsoft PowerPoint",
        b"vnd.ms-powerpoint",
        &[(b"PowerPoint Document", CDF_DIR_TYPE_USER_STREAM)],
    ),
    (
        b"Microsoft Outlook Message",
        b"vnd.ms-outlook",
        &[
            (b"__properties_version1.0", CDF_DIR_TYPE_USER_STREAM),
            (b"__recip_version1.0_#00000000", CDF_DIR_TYPE_USER_STORAGE),
        ],
    ),
];

/// `cdf_file_dir_info()`.
fn cdf_file_dir_info(ms: &mut MagicSet, dir: &[Directory]) -> i32 {
    for d in dir {
        for &(name, mime, sections) in &SECTIONINFO {
            for &(section, typ) in sections {
                if typ != d.typ || cdf_namecmp(section, &d.name, section.len() + 1) != 0 {
                    continue;
                }
                if notmime(ms) {
                    if file_printf(ms, b"CDFV2 %s", &[Arg::Str(name)]) == -1 {
                        return -1;
                    }
                } else if ms.flags & MAGIC_MIME_TYPE != 0
                    && file_printf(ms, b"application/%s", &[Arg::Str(mime)]) == -1
                {
                    return -1;
                }
                return 1;
            }
        }
    }
    -1
}

/// `HWP5_SIGNATURE`.
const HWP5_SIGNATURE: &[u8] = b"HWP Document File";

/// `file_trycdf()`.
pub(crate) fn file_trycdf(ms: &mut MagicSet, b: &Buffer<'_>) -> i32 {
    if ms.flags & (MAGIC_APPLE | MAGIC_EXTENSION) != 0 {
        return 0;
    }
    let mut cdf = Cdf::new(Info {
        fd: b.fd,
        buf: b.fbuf,
    });
    if cdf.read_header() == -1 {
        return 0;
    }
    let mut expn: &'static str = "";
    let i = trycdf_tables(ms, &mut cdf, &mut expn);
    // If we handled it already, return.
    if i != -1 {
        return i;
    }
    // Provide a default handler.
    if notmime(ms) {
        if file_printf(ms, b"Composite Document File V2 Document", &[]) == -1 {
            return -1;
        }
        if !expn.is_empty() && file_printf(ms, b", %s", &[Arg::Str(expn.as_bytes())]) == -1 {
            return -1;
        }
    } else if ms.flags & MAGIC_MIME_TYPE != 0 {
        // https://reposcope.com/mimetype/application/x-ole-storage
        if file_printf(ms, b"application/x-ole-storage", &[]) == -1 {
            return -1;
        }
    }
    1
}

/// The body of `file_trycdf()` between reading the header and the default
/// handler at `out0`.
fn trycdf_tables(ms: &mut MagicSet, cdf: &mut Cdf<'_>, expn: &mut &'static str) -> i32 {
    let Some(sat) = cdf.read_sat() else {
        *expn = "Can't read SAT";
        return -1;
    };
    let Some(ssat) = cdf.read_ssat(&sat) else {
        *expn = "Can't read SSAT";
        return -1;
    };
    let Some(dir) = cdf.read_dir(&sat) else {
        *expn = "Can't read directory";
        return -1;
    };
    let mut sst = Stream::default();
    let (rc, root) = cdf.read_short_stream(&sat, &dir, &mut sst);
    if rc == -1 {
        *expn = "Cannot read short stream";
        return -1;
    }
    let root = root.map(|r| dir[r]);
    let t = Tables {
        sat: &sat,
        ssat: &ssat,
        sst: &sst,
        dir: &dir,
    };
    let mut scn = Stream::default();
    if cdf.read_user_stream(&sat, &ssat, &sst, &dir, b"FileHeader", &mut scn) != -1 {
        let tab = scn.tab.as_deref().unwrap_or(&[]);
        if scn.len * scn.ss >= HWP5_SIGNATURE.len() && tab.starts_with(HWP5_SIGNATURE) {
            if notmime(ms) {
                if file_printf(
                    ms,
                    b"Hancom HWP (Hangul Word Processor) file, version 5.0",
                    &[],
                ) == -1
                {
                    return -1;
                }
            } else if ms.flags & MAGIC_MIME_TYPE != 0
                && file_printf(ms, b"application/x-hwp", &[]) == -1
            {
                return -1;
            }
            return 1;
        }
        cdf_zero_stream(&mut scn);
    }
    let mut i = cdf.read_user_stream(&sat, &ssat, &sst, &dir, b"\x05SummaryInformation", &mut scn);
    if i == -1 {
        if cdf.errno != ESRCH {
            *expn = "Cannot read summary info";
        }
    } else {
        i = cdf_check_summary_info(ms, cdf, &t, &mut scn, root.as_ref(), expn);
        cdf_zero_stream(&mut scn);
    }
    if i <= 0 {
        i = cdf.read_user_stream(
            &sat,
            &ssat,
            &sst,
            &dir,
            b"\x05DocumentSummaryInformation",
            &mut scn,
        );
        if i == -1 {
            if cdf.errno != ESRCH {
                *expn = "Cannot read summary info";
            }
        } else {
            i = cdf_check_summary_info(ms, cdf, &t, &mut scn, root.as_ref(), expn);
        }
    }
    if i <= 0 {
        i = cdf_file_dir_info(ms, &dir);
        if i < 0 {
            *expn = "Cannot read section info";
        }
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_names() {
        assert_eq!(
            cdf_app_to_mime(b"Microsoft Office Word\0junk", &APP2MIME),
            Some(&b"msword"[..])
        );
        assert_eq!(
            cdf_app_to_mime(b"MICROSOFT EXCEL", &APP2MIME),
            Some(&b"vnd.ms-excel"[..])
        );
        assert_eq!(cdf_app_to_mime(b"LibreOffice", &APP2MIME), None);
        assert_eq!(
            cdf_clsid_to_mime(MSI_CLSID, &CLSID2DESC),
            Some(&b"Microsoft Installer"[..])
        );
    }
}
