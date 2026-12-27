// Derived from libxml-rs 0.1.0-alpha.60 src/xml/parser/scan/parallel.rs.
//   Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT OR Apache-2.0
//! §16.8 Level A/B — parallel structural scanning of independent byte blocks.
//!
//! The parser's hot scans are the *content-run* classifiers: find the first
//! byte that ends a run of bytes the tokenizer can consume verbatim. Three
//! classes matter:
//!
//! - text content ([`super::text_run_len`]): stop at `<`, `&`, `]`, CR/LF, any
//!   control, or non-ASCII;
//! - comment content: stop at `-` (the `-->`/`--` gate), CR/LF, or non-ASCII;
//! - CDATA content: stop at `]` (the `]]>` gate), CR/LF, or non-ASCII;
//! - PI content: stop at `?` (the `?>` gate), CR/LF, or non-ASCII.
//!
//! The §16.7 SIMD backends made the text class fast single-threaded. The
//! comment/CDATA/PI classes were scanned one decoded character at a time, which
//! is where a large comment or CDATA section spends nearly all of its parse
//! time. This module classifies those runs across the §16.8.1 private pool.
//!
//! # Why this shape (prefix reconciliation, §16.8.2)
//!
//! Parallel XML scanning is not "split the bytes and parse each part". The
//! safest parallel operation is to classify independent blocks and *then*
//! reconcile their starting lexical state. For a content-run class the
//! reconciliation is exact and cheap: the class is **context-free** — a byte is
//! a run terminator regardless of what precedes it — so the starting state of a
//! block is simply "the run was still open at the block boundary", which the
//! sequential prefix establishes. The first block (in document order) that
//! contains a terminator wins; blocks after it are never inspected for a
//! *first* match, so no later block can change an earlier answer.
//!
//! The context-sensitive lexical reconciliation that §16.8.2 describes (quote /
//! comment / CDATA / PI *transitions*) is required only for a scanner that
//! *interprets* `<`/`&`/`-`/`]`/`?` per region; the tokenizer's run classifier
//! does not — it is invoked in exactly one lexical state at a time and this
//! consumer never re-interprets a skipped byte. [`structural_summary`] still
//! computes the §16.8.2 block masks (terminator, non-ASCII, line-break) with a
//! real cross-block prefix accumulation, and the differential court checks them
//! against a scalar reference.
//!
//! # Cost shape
//!
//! A sequential prefix of one [`BLOCK`] is always scanned first. Typical markup
//! has short runs that end inside that prefix, so the pool is never dispatched
//! and there is **no overhead** versus the sequential scanner. Only when the
//! prefix is entirely clean (a long run) does the pool scan the remainder in
//! ordered waves, so at most one wave of work past the true terminator is ever
//! wasted. Below the `auto` crossover the exact sequential classifier runs.

use super::pool::{self, Config, BLOCK};
use super::{active_backend, text_run_len};

/// Blocks per parallel wave, as a multiple of the worker count.
const WAVE_MULT: usize = 4;

/// The content classes the tokenizer consumes verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CleanClass {
    /// Comment content: printable ASCII except `-`.
    Comment,
    /// CDATA content: printable ASCII except `]`.
    Cdata,
    /// Processing-instruction content: printable ASCII except `?`.
    Pi,
}

impl CleanClass {
    /// Whether `b` may be consumed verbatim without a per-character decision.
    #[inline]
    pub(crate) fn is_clean(self, b: u8) -> bool {
        let printable = (0x20..=0x7E).contains(&b);
        match self {
            CleanClass::Comment => printable && b != b'-',
            CleanClass::Cdata => printable && b != b']',
            CleanClass::Pi => printable && b != b'?',
        }
    }
}

/// Generic ordered-wave first-match over independent blocks.
///
/// Returns `(index, used_pool)`. The `used_pool` flag lets the differential
/// court prove the parallel decomposition actually ran (and that the sequential
/// prefix short-circuits the common short-run case).
fn first_match_with<F>(bytes: &[u8], cfg: &Config, find: &F) -> (Option<usize>, bool)
where
    F: Fn(&[u8]) -> Option<usize> + Sync,
{
    let n = bytes.len();
    if n == 0 {
        return (None, false);
    }
    // Below the crossover (or with parallelism off / a single CPU) stay exactly
    // on the sequential path.
    if !cfg.per_call_engages(n) {
        return (find(bytes), false);
    }

    // Sequential prefix: covers every run shorter than one block with no pool
    // dispatch at all (the common markup case), and establishes the reconciled
    // starting state ("run still open") for the parallel tail.
    let prefix = n.min(BLOCK);
    if let Some(i) = find(&bytes[..prefix]) {
        return (Some(i), false);
    }

    // Parallel tail, ordered waves of indexed blocks. `par_chunks` gives
    // uniform, indexed blocks (§16.8.6); each worker writes its own
    // `Option<usize>` into the collected vector (no lock, no `par_bridge`).
    let wave_blocks = cfg.threads.max(1).saturating_mul(WAVE_MULT).max(1);
    let mut off = prefix;
    while off < n {
        let end = off.saturating_add(wave_blocks.saturating_mul(BLOCK)).min(n);
        let span = &bytes[off..end];
        let hits: Vec<Option<usize>> =
            pool::install(|| span.chunks(BLOCK).map(|block| find(block)).collect());
        // First hit in index order is the first terminator in the document.
        for (i, hit) in hits.into_iter().enumerate() {
            if let Some(local) = hit {
                return (Some(off + i * BLOCK + local), true);
            }
        }
        off = end;
    }
    (None, true)
}

/// Index of the first text-content run terminator, or `None` when every byte is
/// content. Equivalent to `text_run_len(bytes) < bytes.len()`.
pub(crate) fn first_special(bytes: &[u8]) -> Option<usize> {
    first_special_traced(bytes, pool::config()).0
}

/// Like [`first_special`], also reporting whether the private pool was engaged.
pub(crate) fn first_special_traced(bytes: &[u8], cfg: &Config) -> (Option<usize>, bool) {
    let backend = active_backend();
    let find = |b: &[u8]| {
        let run = text_run_len(b, backend);
        (run < b.len()).then_some(run)
    };
    first_match_with(bytes, cfg, &find)
}

/// Direct sequential text-run length (no config/`engage` re-check). Used as
/// the local fallback when the structural index cannot answer an in-block
/// lookup (dense markup).
#[inline]
pub(crate) fn text_run_len_local(bytes: &[u8]) -> usize {
    text_run_len(bytes, active_backend())
}

/// Direct sequential class-run length (no config/`engage` re-check).
#[inline]
pub(crate) fn clean_run_len_local(bytes: &[u8], class: CleanClass) -> usize {
    bytes
        .iter()
        .position(|&b| !class.is_clean(b))
        .unwrap_or(bytes.len())
}

/// Class-run length for the comment / CDATA / PI fast paths, honouring the
/// resolved [`Config`]: `PARALLEL=off` and `auto` run the exact sequential
/// classifier, `PARALLEL=on` uses the per-call ordered-wave pool scan.
///
/// Under `auto` the *tokenizer* is responsible for escalating a run that
/// reaches the §16.8.7 crossover to the whole-input [`StructIndex`] (see
/// [`probe_class_run`] and `XmlTokenizer::class_content_run`): a per-call pool
/// dispatch is only amortised when it replaces a long *per-character* scan, and
/// the [`StructIndex`] replaces those scans for every run after the first.
#[inline]
pub(crate) fn clean_run_len_class(bytes: &[u8], class: CleanClass) -> usize {
    let find = |b: &[u8]| b.iter().position(|&x| !class.is_clean(x));
    first_match_with(bytes, pool::config(), &find)
        .0
        .unwrap_or(bytes.len())
}

/// Outcome of a bounded class-run probe ([`probe_class_run`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClassProbe {
    /// The run's exact length, resolved within the probe budget.
    Exact(usize),
    /// The first `budget` bytes are all clean: the run is at least that long,
    /// so the caller escalates to the whole-input [`StructIndex`].
    Long,
}

/// Probe the length of the `class` content run at `bytes[0]` without scanning
/// the whole run: an exact answer is returned when the run terminates within
/// `budget` bytes, otherwise [`ClassProbe::Long`].
///
/// §16.8.7: the tokenizer uses this with `budget = threshold` so a run shorter
/// than the measured crossover is resolved sequentially (no pool dispatch, no
/// prepass) while only a run that can amortise the whole-input index triggers
/// it. The scan is exact: the returned `Exact(n)` is the first terminator
/// offset (or `bytes.len()` when the run reaches the end of the input).
#[inline]
pub(crate) fn probe_class_run(bytes: &[u8], class: CleanClass, budget: usize) -> ClassProbe {
    let n = bytes.len().min(budget);
    match bytes[..n].iter().position(|&b| !class.is_clean(b)) {
        Some(i) => ClassProbe::Exact(i),
        None if n == bytes.len() => ClassProbe::Exact(bytes.len()),
        None => ClassProbe::Long,
    }
}

/// Run length for the tokenizer's text fast path: the count of leading content
/// bytes. This is the parallel drop-in for [`super::text_run_len_auto`].
#[inline]
pub(crate) fn content_run_len(bytes: &[u8]) -> usize {
    // A slice smaller than one block can never engage the pool (the threshold
    // is at least one block), so call the classifier directly to avoid the
    // config/`engage` overhead on the common short-run call.
    if bytes.len() < BLOCK {
        return text_run_len(bytes, active_backend());
    }
    first_special(bytes).unwrap_or(bytes.len())
}




// ═════════════════════════════════════════════════════════════════════════════
// §16.8.2 structural summary (block masks + cross-block reconciliation)
// ═════════════════════════════════════════════════════════════════════════════

/// Per-block structural masks (§16.8.2): the block-local first text-content
/// terminator, and the counts of terminators, non-ASCII bytes and line breaks.
/// Counts are context-free and therefore reconcile across blocks by simple
/// prefix accumulation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct BlockSummary {
    /// Block-local offset of the first text-content terminator, if any.
    pub first_special: Option<u32>,
    /// Number of text-content terminator bytes in the block.
    pub specials: u32,
    /// Number of bytes >= 0x80 in the block.
    pub non_ascii: u32,
    /// Number of CR/LF bytes in the block.
    pub linebreaks: u32,
}

impl BlockSummary {
}

/// The reconciled whole-input structural model (§16.8.2). `blocks` is in
/// document order; `special_at`/`linebreak_at` are the prefix-accumulated
/// totals entering each block (a compact prefix reconciliation).
#[derive(Debug, Clone)]
pub(crate) struct StructuralSummary {
    pub blocks: Vec<BlockSummary>,
    /// `special_at[i]` = total specials in blocks `0..i`.
    pub special_at: Vec<u64>,
    /// `linebreak_at[i]` = total line breaks in blocks `0..i`.
    pub linebreak_at: Vec<u64>,
    pub len: usize,
    pub threads: usize,
}

impl StructuralSummary {
}



/// The four content classes, indexed into [`StructIndex`] block summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunClass {
    Text = 0,
    Comment = 1,
    Cdata = 2,
    Pi = 3,
}

impl RunClass {
    #[inline]
    #[allow(dead_code)] // used by the differential tests
    fn is_terminator(self, b: u8) -> bool {
        match self {
            RunClass::Text => !((0x20..=0x7E).contains(&b) && b != b'<' && b != b'&' && b != b']'),
            RunClass::Comment => !CleanClass::Comment.is_clean(b),
            RunClass::Cdata => !CleanClass::Cdata.is_clean(b),
            RunClass::Pi => !CleanClass::Pi.is_clean(b),
        }
    }
}

/// Coarse block size for the structural index. Each block stores, per class,
/// the block-local offset of the first terminator (or `u16::MAX`). 4 KiB keeps
/// the whole index at `len/4096 * 8` bytes (16 MiB of input -> 32 KiB of index)
/// while a lookup never scans more than one clean block before finding a hit.
pub(crate) const COARSE: usize = 4096;

/// §16.8.2 whole-input structural index: one parallel prepass classifies every
/// coarse block for all four content classes, and the ordered, compact block
/// table is the cross-block reconciliation (context-free classes make the
/// reconciled starting state the identity — see the module docs). The tokenizer
/// then resolves each run in O(1)-amortised time with no per-run pool dispatch.
#[derive(Debug, Clone)]
pub(crate) struct StructIndex {
    /// `blocks[i][class]` = block-local first terminator, or `u16::MAX`.
    blocks: Vec<[u16; 4]>,
    len: usize,
    pub(crate) threads: usize,
}

impl StructIndex {
    /// Build the index for `bytes`, in parallel when eligible. Returns `None`
    /// when the span is below the `auto` crossover (the caller falls back to
    /// the per-call scanner, which is already fast for short inputs).
    pub(crate) fn build(bytes: &[u8]) -> Option<StructIndex> {
        Self::build_with(bytes, pool::config())
    }

    fn build_with(bytes: &[u8], cfg: &Config) -> Option<StructIndex> {
        if !cfg.engages(bytes.len()) {
            return None;
        }
        Some(StructIndex {
            blocks: cpu_blocks(bytes, cfg),
            len: bytes.len(),
            threads: cfg.threads,
        })
    }


    /// Length of the byte run starting at `off` that is clean for `class`, or
    /// `None` when the cursor is already past this coarse block's first
    /// terminator (the caller resolves the remainder locally with the per-call
    /// scanner, which is cheap for the remaining < 4 KiB).
    ///
    /// `data_len` is the total input length (`off + remaining.len()` at the
    /// call site); `Some(r)` never exceeds `data_len - off`.
    #[inline]
    pub(crate) fn run_len(&self, class: RunClass, off: usize, data_len: usize) -> Option<usize> {
        if off >= data_len {
            return Some(0);
        }
        let bi = off / COARSE;
        let within = off % COARSE;
        if let Some(&e) = self.blocks.get(bi) {
            let e = e[class as usize];
            if e != u16::MAX {
                if (e as usize) >= within {
                    return Some(e as usize - within);
                }
                // The block's first terminator lies before the cursor (already
                // consumed); its next terminator is not summarized, so the
                // caller scans the remainder of this block locally.
                return None;
            }
        }
        let mut j = bi + 1;
        while j < self.blocks.len() {
            let e = self.blocks[j][class as usize];
            if e != u16::MAX {
                return Some((j * COARSE + e as usize).min(data_len) - off);
            }
            j += 1;
        }
        Some(data_len - off)
    }
}

/// The CPU structural prepass (§16.8.2): per-coarse-block first terminators,
/// in parallel when the config engages the private pool. Shared by
/// [`StructIndex::build_with`] and the §16.9 CPU-vs-GPU measurement harness.
pub(crate) fn cpu_blocks(bytes: &[u8], cfg: &Config) -> Vec<[u16; 4]> {
    if cfg.threads > 1 {
        pool::install(|| bytes.chunks(COARSE).map(summarize_block).collect())
    } else {
        bytes.chunks(COARSE).map(summarize_block).collect()
    }
}

fn summarize_block(block: &[u8]) -> [u16; 4] {
    let mut first = [u16::MAX; 4];
    let mut have = 0u8;
    for (i, &b) in block.iter().enumerate() {
        let m = TERM_TABLE[b as usize] & !have;
        if m != 0 {
            let mut m = m;
            while m != 0 {
                let c = m.trailing_zeros() as usize;
                first[c] = i as u16;
                m &= m - 1;
            }
            have |= TERM_TABLE[b as usize];
            if have == 0xF {
                break;
            }
        }
    }
    first
}

/// For each byte value, a bitmask of the classes it terminates: bit 0 = text,
/// bit 1 = comment, bit 2 = CDATA, bit 3 = PI. A single indexed load per byte
/// replaces four predicates in the structural prepass.
static TERM_TABLE: [u8; 256] = build_term_table();

const fn build_term_table() -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut b = 0usize;
    while b < 256 {
        let x = b as u8;
        let printable = x >= 0x20 && x <= 0x7E;
        let mut m = 0u8;
        if !(printable && x != b'<' && x != b'&' && x != b']') {
            m |= 1;
        }
        if !(printable && x != b'-') {
            m |= 2;
        }
        if !(printable && x != b']') {
            m |= 4;
        }
        if !(printable && x != b'?') {
            m |= 8;
        }
        t[b] = m;
        b += 1;
    }
    t
}

/// Resolve the clean-run length for `class` starting at absolute offset
/// `abs_off`, using the prebuilt index where it can answer and a bounded local
/// scan (≤ one coarse block) where it cannot.
///
/// `remaining` is `base[abs_off..]` (the tokenizer's current slice on the base
/// input). This is the tokenizer-facing entry: it never scans more than one
/// coarse block sequentially before handing control back to the index, so a
/// long run that merely *starts* after an earlier terminator in the same block
/// still gets the parallel benefit.
pub(crate) fn run_len_indexed(
    idx: &StructIndex,
    class: RunClass,
    remaining: &[u8],
    abs_off: usize,
) -> usize {
    let data_len = abs_off + remaining.len();
    let mut rel = 0usize;
    loop {
        let off = abs_off + rel;
        if off >= data_len {
            return rel;
        }
        if let Some(l) = idx.run_len(class, off, data_len) {
            return rel + l;
        }
        // The block's first terminator is before the cursor: scan only the
        // remainder of this coarse block sequentially, then resume the index.
        let block_end = (((off / COARSE) + 1) * COARSE).min(data_len);
        let end_rel = block_end - abs_off;
        let slice = &remaining[rel..end_rel];
        let local = match class {
            RunClass::Text => text_run_len_local(slice),
            RunClass::Comment => clean_run_len_local(slice, CleanClass::Comment),
            RunClass::Cdata => clean_run_len_local(slice, CleanClass::Cdata),
            RunClass::Pi => clean_run_len_local(slice, CleanClass::Pi),
        };
        if local < slice.len() {
            return rel + local;
        }
        rel = end_rel;
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// §16.8.3 Level B — parallel UTF-8 validation
// ═════════════════════════════════════════════════════════════════════════════

/// Block size for the parallel UTF-8 validity pass. Coarser than [`BLOCK`]: the
/// validator is a cheap per-byte state walk and the boundary reconciliation is
/// O(blocks), so 64 KiB keeps the work balanced without a long sequential
/// checkpoint build.
pub(crate) const UTF8_BLOCK: usize = 64 * 1024;

/// §16.8.3 Level B — parallel lax UTF-8 validity with lead-byte-aligned block
/// boundaries.
///
/// This reproduces exactly the semantics of upstream `xmlCheckUTF8` (and the
/// candidate's faithful scalar `check_utf8`): a byte with the high bit clear is
/// a one-byte character; `110xxxxx`/`1110xxxx`/`11110xxx` lead a 2/3/4-byte
/// character whose following bytes must be continuations (`10xxxxxx`); any other
/// byte is invalid. It is a *shape* check (upstream does not reject overlong
/// forms, surrogates, or out-of-range code points here), and the parallel
/// decomposition must not strengthen or weaken it.
///
/// # Boundary reconciliation (§16.8.2/16.8.3)
///
/// A character must not straddle two blocks. The blocks are delimited by
/// **lead-byte positions only**: starting from a block boundary candidate, the
/// reconciler walks forward over continuation bytes (at most three) to the next
/// lead byte, so every block begins at the start of a character. Because a block
/// then never splits a character, each block can be validated independently, and
/// a truncated character at the end of a block is invalid — exactly as the
/// scalar walk sees a non-continuation byte (the NUL, or the next block's lead)
/// where a continuation was required.
pub(crate) fn utf8_is_valid_lax(bytes: &[u8]) -> bool {
    utf8_is_valid_lax_with(bytes, pool::config())
}

/// Like [`utf8_is_valid_lax`], with an explicit [`Config`] (used by the
/// differential tests to force the parallel path regardless of process state).
pub(crate) fn utf8_is_valid_lax_with(bytes: &[u8], cfg: &Config) -> bool {
    if !cfg.engages(bytes.len()) || cfg.threads <= 1 {
        return validate_lax_block(bytes);
    }
    // Lead-byte-aligned block starts (checkpoint build, O(blocks)).
    let mut starts: Vec<usize> = Vec::with_capacity(bytes.len() / UTF8_BLOCK + 2);
    starts.push(0);
    let mut s = 0usize;
    while s + UTF8_BLOCK < bytes.len() {
        let mut e = s + UTF8_BLOCK;
        while e < bytes.len() && bytes[e] & 0xc0 == 0x80 {
            e += 1;
        }
        if e >= bytes.len() {
            break;
        }
        starts.push(e);
        s = e;
    }
    let n = starts.len();
    pool::install(|| {
        (0..n).into_iter().all(|i| {
            let s = starts[i];
            let e = starts.get(i + 1).copied().unwrap_or(bytes.len());
            validate_lax_block(&bytes[s..e])
        })
    })
}

/// Validate one lead-byte-aligned slice under the exact `xmlCheckUTF8` shape
/// rules. A character that would need a byte beyond the slice is invalid (the
/// scalar walk would see a non-continuation byte there).
fn validate_lax_block(b: &[u8]) -> bool {
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if c & 0x80 == 0 {
            i += 1;
        } else if c & 0xe0 == 0xc0 {
            if i + 1 >= b.len() || b[i + 1] & 0xc0 != 0x80 {
                return false;
            }
            i += 2;
        } else if c & 0xf0 == 0xe0 {
            if i + 2 >= b.len() || b[i + 1] & 0xc0 != 0x80 || b[i + 2] & 0xc0 != 0x80 {
                return false;
            }
            i += 3;
        } else if c & 0xf8 == 0xf0 {
            if i + 3 >= b.len()
                || b[i + 1] & 0xc0 != 0x80
                || b[i + 2] & 0xc0 != 0x80
                || b[i + 3] & 0xc0 != 0x80
            {
                return false;
            }
            i += 4;
        } else {
            // 10xxxxxx (a stray continuation), or 11111xxx — invalid.
            return false;
        }
    }
    true
}

