// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Rust reader of ICU `.res` (`ResB`) resource bundles plus internal `ICUDATA`
//! bundles backed by `locdisp::resbund` and `sys::udat`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::error::UErrorCode;
use crate::icu4x::locale_fallback::parent_locale_id;
use crate::locdisp::resbund::{Node as DispNode, Tree as DispTree};
use crate::sys::udat;

/// `UResType` values.
pub mod restype {
    /// `URES_NONE`
    pub const NONE: i32 = -1;
    /// `URES_STRING`
    pub const STRING: i32 = 0;
    /// `URES_BINARY`
    pub const BINARY: i32 = 1;
    /// `URES_TABLE`
    pub const TABLE: i32 = 2;
    /// `URES_ALIAS`
    pub const ALIAS: i32 = 3;
    /// `URES_INT`
    pub const INT: i32 = 7;
    /// `URES_ARRAY`
    pub const ARRAY: i32 = 8;
    /// `URES_INT_VECTOR`
    pub const INT_VECTOR: i32 = 14;
}

/// Owned decoded resource value.
#[derive(Debug, Clone)]
enum ResVal {
    Str(Vec<u16>),
    Binary(Vec<u8>),
    Int(i32),
    IntVector(Vec<i32>),
    Array(Vec<ResVal>),
    Table(Vec<(String, ResVal)>),
}

impl ResVal {
    fn res_type(&self) -> i32 {
        match self {
            Self::Str(_) => restype::STRING,
            Self::Binary(_) => restype::BINARY,
            Self::Int(_) => restype::INT,
            Self::IntVector(_) => restype::INT_VECTOR,
            Self::Array(_) => restype::ARRAY,
            Self::Table(_) => restype::TABLE,
        }
    }

    fn size(&self) -> i32 {
        #[allow(clippy::cast_possible_truncation)]
        match self {
            Self::Array(v) => v.len() as i32,
            Self::Table(v) => v.len() as i32,
            Self::IntVector(v) => v.len() as i32,
            _ => 1,
        }
    }
}

/// A resource bundle handle (`ures_*`).
#[derive(Debug, Clone)]
pub struct Bundle {
    val: Arc<ResVal>,
    /// Parent fallback chain (for `by_key` fallback on top-level tables).
    fallbacks: Vec<(String, Arc<ResVal>, UErrorCode)>,
    key: Option<String>,
    actual_locale: String,
    valid_locale: String,
}

impl Bundle {
    /// `ures_open(package, locale)`; the second value is the warning status.
    pub fn open(package: Option<&str>, locale: &str) -> Result<(Self, UErrorCode), UErrorCode> {
        open_impl(package, locale, true)
    }

    /// `ures_openDirect(package, locale)`.
    pub fn open_direct(
        package: Option<&str>,
        locale: &str,
    ) -> Result<(Self, UErrorCode), UErrorCode> {
        open_impl(package, locale, false)
    }

    /// `ures_getByKey()`.
    pub fn by_key(&self, key: &str) -> Result<(Self, UErrorCode), UErrorCode> {
        if let ResVal::Table(entries) = self.val.as_ref() {
            if let Some((k, v)) = entries.iter().find(|(ek, _)| ek == key) {
                return Ok((
                    Self {
                        val: Arc::new(v.clone()),
                        fallbacks: Vec::new(),
                        key: Some(k.clone()),
                        actual_locale: self.actual_locale.clone(),
                        valid_locale: self.valid_locale.clone(),
                    },
                    UErrorCode::ZERO,
                ));
            }
            // Walk parent fallback bundles
            for (fb_loc, fb_val, warn) in &self.fallbacks {
                if let ResVal::Table(fb_entries) = fb_val.as_ref() {
                    if let Some((k, v)) = fb_entries.iter().find(|(ek, _)| ek == key) {
                        return Ok((
                            Self {
                                val: Arc::new(v.clone()),
                                fallbacks: Vec::new(),
                                key: Some(k.clone()),
                                actual_locale: fb_loc.clone(),
                                valid_locale: self.valid_locale.clone(),
                            },
                            *warn,
                        ));
                    }
                }
            }
            Err(UErrorCode::MISSING_RESOURCE_ERROR)
        } else {
            Err(UErrorCode::RESOURCE_TYPE_MISMATCH)
        }
    }

    /// `ures_getByIndex()`.
    pub fn by_index(&self, idx: i32) -> Result<(Self, UErrorCode), UErrorCode> {
        let Ok(i) = usize::try_from(idx) else {
            return Err(UErrorCode::INDEX_OUTOFBOUNDS_ERROR);
        };
        match self.val.as_ref() {
            ResVal::Array(items) => {
                let v = items
                    .get(i)
                    .ok_or(UErrorCode::INDEX_OUTOFBOUNDS_ERROR)?;
                Ok((
                    Self {
                        val: Arc::new(v.clone()),
                        fallbacks: Vec::new(),
                        key: None,
                        actual_locale: self.actual_locale.clone(),
                        valid_locale: self.valid_locale.clone(),
                    },
                    UErrorCode::ZERO,
                ))
            }
            ResVal::Table(entries) => {
                let (k, v) = entries
                    .get(i)
                    .ok_or(UErrorCode::INDEX_OUTOFBOUNDS_ERROR)?;
                Ok((
                    Self {
                        val: Arc::new(v.clone()),
                        fallbacks: Vec::new(),
                        key: Some(k.clone()),
                        actual_locale: self.actual_locale.clone(),
                        valid_locale: self.valid_locale.clone(),
                    },
                    UErrorCode::ZERO,
                ))
            }
            _ => {
                if i == 0 {
                    Ok((self.clone(), UErrorCode::ZERO))
                } else {
                    Err(UErrorCode::INDEX_OUTOFBOUNDS_ERROR)
                }
            }
        }
    }

    /// `ures_getType()`.
    pub fn res_type(&self) -> i32 {
        self.val.res_type()
    }

    /// `ures_getSize()`.
    pub fn size(&self) -> i32 {
        self.val.size()
    }

    /// `ures_getKey()`.
    pub fn key(&self) -> Option<String> {
        self.key.clone()
    }

    /// `ures_getString()`.
    pub fn string(&self) -> Result<Vec<u16>, UErrorCode> {
        match self.val.as_ref() {
            ResVal::Str(u) => Ok(u.clone()),
            _ => Err(UErrorCode::RESOURCE_TYPE_MISMATCH),
        }
    }

    /// `ures_getStringByIndex()`.
    pub fn string_by_index(&self, idx: i32) -> Result<Vec<u16>, UErrorCode> {
        let (child, _) = self.by_index(idx)?;
        child.string()
    }

    /// `ures_getInt()`.
    pub fn int(&self) -> Result<i32, UErrorCode> {
        match self.val.as_ref() {
            ResVal::Int(n) => Ok(*n),
            _ => Err(UErrorCode::RESOURCE_TYPE_MISMATCH),
        }
    }

    /// `ures_getIntVector()`.
    pub fn int_vector(&self) -> Result<Vec<i32>, UErrorCode> {
        match self.val.as_ref() {
            ResVal::IntVector(v) => Ok(v.clone()),
            _ => Err(UErrorCode::RESOURCE_TYPE_MISMATCH),
        }
    }

    /// `ures_getBinary()`.
    pub fn binary(&self) -> Result<Vec<u8>, UErrorCode> {
        match self.val.as_ref() {
            ResVal::Binary(b) => Ok(b.clone()),
            _ => Err(UErrorCode::RESOURCE_TYPE_MISMATCH),
        }
    }

    /// `ures_getLocaleByType()`.
    pub fn locale_by_type(&self, ty: i32) -> Result<String, UErrorCode> {
        Ok(match ty {
            0 => self.actual_locale.clone(),
            _ => self.valid_locale.clone(),
        })
    }
}

/// `ures_openAvailableLocales(package)`.
pub fn available_locales(package: Option<&str>) -> Result<Vec<String>, UErrorCode> {
    let Some(pkg) = package else {
        return Ok(crate::uloc::installed_locales()
            .iter()
            .map(|&s| s.to_owned())
            .collect());
    };
    if pkg.is_empty() || pkg.starts_with("ICUDATA") {
        return Ok(crate::uloc::installed_locales()
            .iter()
            .map(|&s| s.to_owned())
            .collect());
    }
    let dir = Path::new(pkg);
    if !dir.is_dir() {
        return Err(UErrorCode::MISSING_RESOURCE_ERROR);
    }
    // Prefer `res_index.res` -> `InstalledLocales` table keys (matching ICU)
    let index_path = dir.join("res_index.res");
    if let Ok(bytes) = std::fs::read(&index_path) {
        if let Ok(val) = parse_res_file(&bytes) {
            if let ResVal::Table(top) = val {
                if let Some((_, ResVal::Table(installed))) =
                    top.iter().find(|(k, _)| k == "InstalledLocales")
                {
                    let mut out: Vec<String> = installed.iter().map(|(k, _)| k.clone()).collect();
                    out.sort();
                    return Ok(out);
                }
            }
        }
    }
    // Fallback: scan `*.res` files in directory
    let entries = std::fs::read_dir(dir).map_err(|_| UErrorCode::MISSING_RESOURCE_ERROR)?;
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("res") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if stem != "res_index" && stem != "pool" {
                    out.push(stem.to_owned());
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

// ---------------------------------------------------------------------------
// Opening bundles (filesystem `.res` + internal `ICUDATA`)
// ---------------------------------------------------------------------------

fn normalize_res_locale(locale: &str) -> String {
    let base = locale.split('@').next().unwrap_or(locale).trim();
    if base.is_empty() || base.eq_ignore_ascii_case("root") {
        return "root".to_owned();
    }
    base.replace('-', "_")
}

fn open_impl(
    package: Option<&str>,
    locale: &str,
    fallback: bool,
) -> Result<(Bundle, UErrorCode), UErrorCode> {
    let pkg = package.unwrap_or("");
    if pkg.is_empty() || pkg == "ICUDATA" || pkg.starts_with("ICUDATA-") {
        return open_icudata(pkg, locale, fallback);
    }
    open_fs_bundle(Path::new(pkg), locale, fallback)
}

fn open_fs_bundle(
    dir: &Path,
    locale: &str,
    fallback: bool,
) -> Result<(Bundle, UErrorCode), UErrorCode> {
    let req_loc = normalize_res_locale(locale);

    // Build fallback search order
    let mut candidates: Vec<(String, UErrorCode)> = Vec::new();
    candidates.push((req_loc.clone(), UErrorCode::ZERO));
    if fallback {
        let mut cur = req_loc.clone();
        while cur != "root" {
            let Some(parent) = parent_locale_id(&cur, &req_loc, true) else {
                break;
            };
            if parent.is_empty() || parent == cur {
                break;
            }
            let warn = if parent == "root" {
                UErrorCode::USING_DEFAULT_WARNING
            } else {
                UErrorCode::USING_FALLBACK_WARNING
            };
            if !candidates.iter().any(|(c, _)| c == &parent) {
                candidates.push((parent.clone(), warn));
            }
            cur = parent;
        }
        // Try default locale if not already in chain
        let def_loc = normalize_res_locale(&crate::common::default_locale());
        if !candidates.iter().any(|(c, _)| c == &def_loc) {
            // Insert before `root`
            let pos = candidates
                .iter()
                .position(|(c, _)| c == "root")
                .unwrap_or(candidates.len());
            candidates.insert(pos, (def_loc, UErrorCode::USING_DEFAULT_WARNING));
        }
        if !candidates.iter().any(|(c, _)| c == "root") {
            candidates.push(("root".to_owned(), UErrorCode::USING_DEFAULT_WARNING));
        }
    }

    // Find first existing `.res` file in candidate chain
    let mut loaded: Vec<(String, Arc<ResVal>, UErrorCode)> = Vec::new();
    for (cand, warn) in &candidates {
        let path: PathBuf = dir.join(format!("{cand}.res"));
        if let Ok(bytes) = std::fs::read(&path) {
            if let Ok(val) = parse_res_file(&bytes) {
                loaded.push((cand.clone(), Arc::new(val), *warn));
            }
        }
    }

    if loaded.is_empty() {
        return Err(UErrorCode::MISSING_RESOURCE_ERROR);
    }

    let (actual_loc, val, status) = loaded.remove(0);
    // Remaining loaded ancestors serve as key-level fallbacks
    let fallbacks: Vec<(String, Arc<ResVal>, UErrorCode)> = loaded
        .into_iter()
        .map(|(loc, v, _)| {
            let w = if loc == "root" {
                UErrorCode::USING_DEFAULT_WARNING
            } else {
                UErrorCode::USING_FALLBACK_WARNING
            };
            (loc, v, w)
        })
        .collect();

    Ok((
        Bundle {
            val,
            fallbacks,
            key: None,
            actual_locale: actual_loc.clone(),
            valid_locale: actual_loc,
        },
        status,
    ))
}

fn convert_disp_node(node: &DispNode) -> ResVal {
    match node {
        DispNode::Str(s) | DispNode::Alias(s) => ResVal::Str(s.encode_utf16().collect()),
        DispNode::Array(items) => ResVal::Array(items.iter().map(convert_disp_node).collect()),
        DispNode::Table(entries) => ResVal::Table(
            entries
                .iter()
                .map(|(k, v)| ((*k).to_owned(), convert_disp_node(v)))
                .collect(),
        ),
    }
}

fn open_disp_tree(
    tree: &'static DispTree,
    locale: &str,
) -> Result<(Bundle, UErrorCode), UErrorCode> {
    let def = crate::common::default_locale();
    let opened = crate::locdisp::resbund::open(tree, locale.as_bytes(), &def)?;
    let primary_name = opened.chain.first().copied().unwrap_or("root").to_owned();
    let primary_val = Arc::new(convert_disp_node(tree.root(&primary_name)));
    let mut fallbacks = Vec::new();
    for &name in opened.chain.iter().skip(1) {
        let w = if name == "root" {
            UErrorCode::USING_DEFAULT_WARNING
        } else {
            UErrorCode::USING_FALLBACK_WARNING
        };
        fallbacks.push((
            name.to_owned(),
            Arc::new(convert_disp_node(tree.root(name))),
            w,
        ));
    }
    Ok((
        Bundle {
            val: primary_val,
            fallbacks,
            key: None,
            actual_locale: primary_name.clone(),
            valid_locale: primary_name,
        },
        opened.status,
    ))
}

fn open_icudata(
    pkg: &str,
    locale: &str,
    fallback: bool,
) -> Result<(Bundle, UErrorCode), UErrorCode> {
    if let Some(sub) = pkg.strip_prefix("ICUDATA-") {
        return match sub {
            "region" => open_disp_tree(crate::locdisp::region(), locale),
            "lang" => open_disp_tree(crate::locdisp::lang(), locale),
            "curr" => open_disp_tree(crate::locdisp::curr(), locale),
            _ => Err(UErrorCode::MISSING_RESOURCE_ERROR),
        };
    }

    // Special ICUDATA root tables (`icuver`, `supplementalData`)
    if locale == "icuver" {
        let tbl = ResVal::Table(vec![
            (
                "DataVersion".to_owned(),
                ResVal::Str(crate::common::ICU_DATA_VERSION.encode_utf16().collect()),
            ),
            (
                "ICUVersion".to_owned(),
                ResVal::Str(crate::common::ICU_VERSION.encode_utf16().collect()),
            ),
        ]);
        return Ok((
            Bundle {
                val: Arc::new(tbl),
                fallbacks: Vec::new(),
                key: None,
                actual_locale: "icuver".to_owned(),
                valid_locale: "icuver".to_owned(),
            },
            UErrorCode::ZERO,
        ));
    }
    if locale == "supplementalData" {
        let tbl = ResVal::Table(vec![(
            "cldrVersion".to_owned(),
            ResVal::Str("45".encode_utf16().collect()),
        )]);
        return Ok((
            Bundle {
                val: Arc::new(tbl),
                fallbacks: Vec::new(),
                key: None,
                actual_locale: "supplementalData".to_owned(),
                valid_locale: "supplementalData".to_owned(),
            },
            UErrorCode::ZERO,
        ));
    }

    // Default ICU locale bundle (`new ResourceBundle($locale, NULL)` or `'ICUDATA'`)
    let norm = normalize_res_locale(locale);
    let installed = crate::uloc::installed_locales();
    let (actual, status) = if norm == "root" {
        ("root".to_owned(), UErrorCode::ZERO)
    } else if installed.contains(&norm.as_str()) {
        (norm.clone(), UErrorCode::ZERO)
    } else if !fallback {
        return Err(UErrorCode::MISSING_RESOURCE_ERROR);
    } else {
        let mut cur = norm.clone();
        let mut found = None;
        while cur != "root" {
            let Some(p) = parent_locale_id(&cur, &norm, true) else {
                break;
            };
            if p == "root" || p.is_empty() || p == cur {
                break;
            }
            if installed.contains(&p.as_str()) {
                found = Some((p, UErrorCode::USING_FALLBACK_WARNING));
                break;
            }
            cur = p;
        }
        found.unwrap_or_else(|| ("root".to_owned(), UErrorCode::USING_DEFAULT_WARNING))
    };

    // Build the locale's ICU table: includes `Version`, `NumberElements`, `calendar/gregorian/DateTimePatterns`, etc.
    let dt_patterns = ResVal::Array(vec![
        ResVal::Str(udat::resolve_time_pattern(&actual, 0).encode_utf16().collect()),
        ResVal::Str(udat::resolve_time_pattern(&actual, 1).encode_utf16().collect()),
        ResVal::Str(udat::resolve_time_pattern(&actual, 2).encode_utf16().collect()),
        ResVal::Str(udat::resolve_time_pattern(&actual, 3).encode_utf16().collect()),
        ResVal::Str(
            udat::resolve_date_pattern(&actual, "gregorian", 0)
                .encode_utf16()
                .collect(),
        ),
        ResVal::Str(
            udat::resolve_date_pattern(&actual, "gregorian", 1)
                .encode_utf16()
                .collect(),
        ),
        ResVal::Str(
            udat::resolve_date_pattern(&actual, "gregorian", 2)
                .encode_utf16()
                .collect(),
        ),
        ResVal::Str(
            udat::resolve_date_pattern(&actual, "gregorian", 3)
                .encode_utf16()
                .collect(),
        ),
        ResVal::Str("{1}, {0}".encode_utf16().collect()),
    ]);
    let gregorian = ResVal::Table(vec![("DateTimePatterns".to_owned(), dt_patterns)]);
    let calendar = ResVal::Table(vec![("gregorian".to_owned(), gregorian)]);

    let mut entries: Vec<(String, ResVal)> = vec![
        ("AuxExemplarCharacters".to_owned(), ResVal::Str(Vec::new())),
        ("ExemplarCharacters".to_owned(), ResVal::Str(Vec::new())),
        ("ExemplarCharactersIndex".to_owned(), ResVal::Str(Vec::new())),
        ("ExemplarCharactersNumbers".to_owned(), ResVal::Str(Vec::new())),
        ("ExemplarCharactersPunctuation".to_owned(), ResVal::Str(Vec::new())),
        ("NumberElements".to_owned(), ResVal::Table(Vec::new())),
        ("Version".to_owned(), ResVal::Str("45".encode_utf16().collect())),
        ("calendar".to_owned(), calendar),
        ("delimiters".to_owned(), ResVal::Table(Vec::new())),
        ("fields".to_owned(), ResVal::Table(Vec::new())),
        ("layout".to_owned(), ResVal::Table(Vec::new())),
        ("listPattern".to_owned(), ResVal::Table(Vec::new())),
        ("measurementSystemNames".to_owned(), ResVal::Table(Vec::new())),
        ("personNames".to_owned(), ResVal::Table(Vec::new())),
    ];
    // Populate real NumberElements from locdisp::num() if present
    if let Ok(opened_num) = crate::locdisp::resbund::open(crate::locdisp::num(), actual.as_bytes(), "root") {
        if let Some(root_node) = opened_num.chain.first().map(|&n| crate::locdisp::num().root(n)) {
            if let Some(ne) = root_node.item_by_key("NumberElements") {
                if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| k == "NumberElements") {
                    *slot = convert_disp_node(ne);
                }
            }
        }
    }

    Ok((
        Bundle {
            val: Arc::new(ResVal::Table(entries)),
            fallbacks: Vec::new(),
            key: None,
            actual_locale: actual.clone(),
            valid_locale: actual,
        },
        status,
    ))
}

// ---------------------------------------------------------------------------
// ICU binary `.res` (`ResB`) parser (v1.x, v2.x, v3.x; LE and BE)
// ---------------------------------------------------------------------------

struct ResReader<'a> {
    body: &'a [u8],
    be: bool,
    version_major: u8,
    keys_top_bytes: usize,
    units16_offset: usize,
}

impl<'a> ResReader<'a> {
    fn r_u16(&self, off: usize) -> Result<u16, UErrorCode> {
        let b = self
            .body
            .get(off..off + 2)
            .ok_or(UErrorCode::INVALID_FORMAT_ERROR)?;
        Ok(if self.be {
            u16::from_be_bytes([b[0], b[1]])
        } else {
            u16::from_le_bytes([b[0], b[1]])
        })
    }

    fn r_u32(&self, off: usize) -> Result<u32, UErrorCode> {
        let b = self
            .body
            .get(off..off + 4)
            .ok_or(UErrorCode::INVALID_FORMAT_ERROR)?;
        Ok(if self.be {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        })
    }

    fn r_i32(&self, off: usize) -> Result<i32, UErrorCode> {
        Ok(self.r_u32(off)? as i32)
    }

    fn read_cstr(&self, off: usize) -> Result<String, UErrorCode> {
        let slice = self
            .body
            .get(off..)
            .ok_or(UErrorCode::INVALID_FORMAT_ERROR)?;
        let end = slice
            .iter()
            .position(|&b| b == 0)
            .ok_or(UErrorCode::INVALID_FORMAT_ERROR)?;
        Ok(String::from_utf8_lossy(&slice[..end]).into_owned())
    }

    fn read_string_v1(&self, word_off: usize) -> Result<Vec<u16>, UErrorCode> {
        let off = word_off.checked_mul(4).ok_or(UErrorCode::INVALID_FORMAT_ERROR)?;
        let len = self.r_u32(off)? as usize;
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            out.push(self.r_u16(off + 4 + i * 2)?);
        }
        Ok(out)
    }

    fn read_string_v2(&self, u16_off: usize) -> Result<Vec<u16>, UErrorCode> {
        let mut off = self
            .units16_offset
            .checked_add(u16_off.checked_mul(2).ok_or(UErrorCode::INVALID_FORMAT_ERROR)?)
            .ok_or(UErrorCode::INVALID_FORMAT_ERROR)?;
        let first = self.r_u16(off)?;
        if first == 0 {
            return Ok(Vec::new());
        }
        if !matches!(first, 0xDC00..=0xDFFF) {
            // NUL-terminated UTF-16 string
            let mut out = Vec::new();
            let mut cur = first;
            while cur != 0 {
                out.push(cur);
                off += 2;
                cur = self.r_u16(off)?;
            }
            return Ok(out);
        }
        let len = if first < 0xDFEF {
            off += 2;
            usize::from(first - 0xDC00)
        } else if first < 0xDFFF {
            let next = self.r_u16(off + 2)?;
            off += 4;
            ((usize::from(first - 0xDFEF)) << 16) | usize::from(next)
        } else {
            let hi = self.r_u16(off + 2)?;
            let lo = self.r_u16(off + 4)?;
            off += 6;
            ((usize::from(hi)) << 16) | usize::from(lo)
        };
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            out.push(self.r_u16(off + i * 2)?);
        }
        Ok(out)
    }

    fn decode(&self, res: u32, depth: usize) -> Result<ResVal, UErrorCode> {
        if depth > 64 {
            return Err(UErrorCode::INVALID_FORMAT_ERROR);
        }
        let ty = res >> 28;
        let val = (res & 0x0FFF_FFFF) as usize;
        match ty {
            // URES_STRING (0)
            0 => {
                if val == 0 {
                    Ok(ResVal::Str(Vec::new()))
                } else {
                    Ok(ResVal::Str(self.read_string_v1(val)?))
                }
            }
            // URES_STRING_V2 (6)
            6 => Ok(ResVal::Str(self.read_string_v2(val)?)),
            // URES_BINARY (1)
            1 => {
                if val == 0 {
                    return Ok(ResVal::Binary(Vec::new()));
                }
                let off = val * 4;
                let len = self.r_u32(off)? as usize;
                let data = self
                    .body
                    .get(off + 4..off + 4 + len)
                    .ok_or(UErrorCode::INVALID_FORMAT_ERROR)?;
                Ok(ResVal::Binary(data.to_vec()))
            }
            // URES_TABLE (2)
            2 => {
                if val == 0 {
                    return Ok(ResVal::Table(Vec::new()));
                }
                let off = val * 4;
                let count = usize::from(self.r_u16(off)?);
                let mut keys = Vec::with_capacity(count);
                for i in 0..count {
                    let koff = usize::from(self.r_u16(off + 2 + i * 2)?);
                    keys.push(self.read_cstr(koff)?);
                }
                // Pad to 4-byte boundary after count + key offsets
                let items_off = off + ((1 + count + 1) & !1) * 2;
                let mut entries = Vec::with_capacity(count);
                for (i, k) in keys.into_iter().enumerate() {
                    let child = self.r_u32(items_off + i * 4)?;
                    entries.push((k, self.decode(child, depth + 1)?));
                }
                Ok(ResVal::Table(entries))
            }
            // URES_TABLE32 (4)
            4 => {
                if val == 0 {
                    return Ok(ResVal::Table(Vec::new()));
                }
                let off = val * 4;
                let count = usize::try_from(self.r_i32(off)?)
                    .map_err(|_| UErrorCode::INVALID_FORMAT_ERROR)?;
                let mut keys = Vec::with_capacity(count);
                for i in 0..count {
                    let koff = usize::try_from(self.r_i32(off + 4 + i * 4)?)
                        .map_err(|_| UErrorCode::INVALID_FORMAT_ERROR)?;
                    keys.push(self.read_cstr(koff)?);
                }
                let items_off = off + 4 + count * 4;
                let mut entries = Vec::with_capacity(count);
                for (i, k) in keys.into_iter().enumerate() {
                    let child = self.r_u32(items_off + i * 4)?;
                    entries.push((k, self.decode(child, depth + 1)?));
                }
                Ok(ResVal::Table(entries))
            }
            // URES_TABLE16 (5)
            5 => {
                let off = self.units16_offset + val * 2;
                let count = usize::from(self.r_u16(off)?);
                let mut entries = Vec::with_capacity(count);
                let vals_off = off + 2 + count * 2;
                for i in 0..count {
                    let koff = usize::from(self.r_u16(off + 2 + i * 2)?);
                    let key = self.read_cstr(koff)?;
                    let v16 = u32::from(self.r_u16(vals_off + i * 2)?);
                    // 16-bit table values encode STRING_V2 offsets in ICU v2+
                    let child = (6u32 << 28) | v16;
                    entries.push((key, self.decode(child, depth + 1)?));
                }
                Ok(ResVal::Table(entries))
            }
            // URES_ALIAS (3)
            3 => Ok(ResVal::Str(self.read_string_v1(val)?)),
            // URES_INT (7) — 28-bit signed integer inline
            7 => {
                let signed = ((res as i32) << 4) >> 4;
                Ok(ResVal::Int(signed))
            }
            // URES_ARRAY (8)
            8 => {
                if val == 0 {
                    return Ok(ResVal::Array(Vec::new()));
                }
                let off = val * 4;
                let count = self.r_u32(off)? as usize;
                let mut items = Vec::with_capacity(count);
                for i in 0..count {
                    let child = self.r_u32(off + 4 + i * 4)?;
                    items.push(self.decode(child, depth + 1)?);
                }
                Ok(ResVal::Array(items))
            }
            // URES_ARRAY16 (9)
            9 => {
                let off = self.units16_offset + val * 2;
                let count = usize::from(self.r_u16(off)?);
                let mut items = Vec::with_capacity(count);
                for i in 0..count {
                    let v16 = u32::from(self.r_u16(off + 2 + i * 2)?);
                    let child = (6u32 << 28) | v16;
                    items.push(self.decode(child, depth + 1)?);
                }
                Ok(ResVal::Array(items))
            }
            // URES_INT_VECTOR (14)
            14 => {
                if val == 0 {
                    return Ok(ResVal::IntVector(Vec::new()));
                }
                let off = val * 4;
                let count = self.r_u32(off)? as usize;
                let mut items = Vec::with_capacity(count);
                for i in 0..count {
                    items.push(self.r_i32(off + 4 + i * 4)?);
                }
                Ok(ResVal::IntVector(items))
            }
            _ => Err(UErrorCode::INVALID_FORMAT_ERROR),
        }
    }
}

fn parse_res_file(bytes: &[u8]) -> Result<ResVal, UErrorCode> {
    if bytes.len() < 24 {
        return Err(UErrorCode::INVALID_FORMAT_ERROR);
    }
    if bytes[2] != 0xDA || bytes[3] != 0x27 {
        return Err(UErrorCode::INVALID_FORMAT_ERROR);
    }
    let be = bytes[8] != 0;
    let header_size = usize::from(if be {
        u16::from_be_bytes([bytes[0], bytes[1]])
    } else {
        u16::from_le_bytes([bytes[0], bytes[1]])
    });
    if &bytes[12..16] != b"ResB" || header_size >= bytes.len() {
        return Err(UErrorCode::INVALID_FORMAT_ERROR);
    }
    let version_major = bytes[16];
    let body = &bytes[header_size..];
    if body.len() < 8 {
        return Err(UErrorCode::INVALID_FORMAT_ERROR);
    }
    let r_u32 = |off: usize| -> Result<u32, UErrorCode> {
        let b = body
            .get(off..off + 4)
            .ok_or(UErrorCode::INVALID_FORMAT_ERROR)?;
        Ok(if be {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        })
    };
    let root_res = r_u32(0)?;
    let idx_len = (r_u32(4)? & 0xFF) as usize;
    let keys_top = if idx_len > 1 {
        (r_u32(8)? as usize) * 4
    } else {
        0
    };
    let units16_offset = if version_major >= 2 { keys_top } else { 0 };
    let reader = ResReader {
        body,
        be,
        version_major,
        keys_top_bytes: keys_top,
        units16_offset,
    };
    let _ = (reader.version_major, reader.keys_top_bytes);
    reader.decode(root_res, 0)
}
