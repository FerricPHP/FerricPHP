// Derived from libxml-rs 0.1.0-alpha.60 src/xml/parser/scan/pool.rs.
//   Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The scanner's parallelism policy. libxml-rs scanned large inputs on a
//! private Rayon pool; here the policy is fixed to sequential (see
//! [`config`]), and the parallel entry points run their exact sequential
//! equivalents.

/// Parallelism policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParallelMode {
    /// Always use the sequential scanner.
    Off,
    /// Always use the parallel scanner (for any non-empty eligible span).
    On,
    /// Use the parallel scanner only above [`Config::threshold`].
    Auto,
}

/// Resolved §16.8 configuration (read once per process).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Config {
    pub(crate) mode: ParallelMode,
    pub(crate) threads: usize,
    /// `auto` crossover: spans shorter than this stay sequential.
    pub(crate) threshold: usize,
}

/// Default `auto` crossover, established by the §16.8.7 measurement court.
///
/// This is the **cap** on the per-run escalation probe, not a constant budget:
/// the tokenizer probes `clamp(base_len / INDEX_BREAKEVEN_RATIO, BLOCK, threshold)`
/// bytes of a class run, so a small document probes only one block while a large
/// one probes up to this cap. Below the probe the run is resolved exactly with
/// no pool dispatch and no prepass; a run that reaches it has enough
/// class-scanner work to amortise the whole-input prepass. It is also the
/// minimum input size `auto` will parallelise at all.
///
/// The §16.8.7 sweep (`courts/receipts/phase-16/16-8-rayon.md`) measured 256 KiB
/// as the best cap: across 1 MiB–64 MiB single/many comment/CDATA shapes it
/// matched or beat 1 MiB and 4 MiB caps (e.g. 64 MiB one-CDATA 3.11x vs 2.54x),
/// never regressed below 1.0x, and — with the adaptive budget — still refuses to
/// build a 64 MiB prepass for a lone 100 KiB comment in a dense document.
pub(crate) const DEFAULT_THRESHOLD: usize = 256 * 1024;

/// Measured scalar-class-scan / structural-prepass throughput ratio (§16.8.7):
/// the sequential comment/CDATA classifier runs at `S ~ 2.4 GB/s` and the
/// one-load-per-byte prepass at `I ~ 27 GB/s`, so a run only justifies the
/// prepass once the *remaining* class-run work exceeds `(S/I) * len ~ len/11`.
/// The per-run probe budget is `len / INDEX_BREAKEVEN_RATIO` (capped), which is
/// exactly that break-even.
pub(crate) const INDEX_BREAKEVEN_RATIO: usize = 11;

/// Granularity of an independent parallel block (indexed chunking, §16.8.6).
pub(crate) const BLOCK: usize = 64 * 1024;

/// The configuration: always sequential. PHP runs one request per thread
/// and C libxml2 never starts threads, so the parser does not either, and
/// no environment variable changes that.
static CONFIG: Config = Config {
    mode: ParallelMode::Off,
    threads: 1,
    threshold: DEFAULT_THRESHOLD,
};

/// The resolved configuration.
pub(crate) fn config() -> &'static Config {
    &CONFIG
}

impl Config {
    /// Whether the pool should be engaged for a span of `len` bytes.
    pub(crate) fn engages(&self, len: usize) -> bool {
        match self.mode {
            ParallelMode::Off => false,
            ParallelMode::On => len > 0,
            ParallelMode::Auto => self.threads > 1 && len >= self.threshold,
        }
    }

    /// Whether the *per-call* ordered-wave scanner may engage the pool for a
    /// span of `len` bytes.
    ///
    /// `auto` deliberately keeps this off: the §16.8.7 measurements showed the
    /// per-call pool dispatch (~0.17 ms per wave set) is only amortised when it
    /// replaces a long *per-character* scan, which the whole-input structural
    /// index handles instead. `on` forces it for the measurement court.
    pub(crate) fn per_call_engages(&self, len: usize) -> bool {
        match self.mode {
            ParallelMode::Off => false,
            ParallelMode::On => len > 0,
            ParallelMode::Auto => false,
        }
    }
}

/// Runs `f` (on the calling thread: there is no pool).
pub(crate) fn install<F, R>(f: F) -> R
where
    F: FnOnce() -> R + Send,
    R: Send,
{
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_is_stable_and_positive() {
        let c = config();
        assert!(c.threads >= 1);
        assert!(c.threshold > 0);
        // Repeated reads return the same cached instance.
        assert!(core::ptr::eq(c, config()));
    }

    #[test]
    fn engages_respects_mode_and_threshold() {
        let mk = |mode, threads, threshold| Config {
            mode,
            threads,
            threshold,
        };
        assert!(!mk(ParallelMode::Off, 8, 1).engages(usize::MAX));
        assert!(mk(ParallelMode::On, 8, usize::MAX).engages(1));
        assert!(!mk(ParallelMode::Auto, 1, 1).engages(usize::MAX));
        assert!(!mk(ParallelMode::Auto, 8, 1024).engages(1023));
        assert!(mk(ParallelMode::Auto, 8, 1024).engages(1024));
    }

    #[test]
    fn install_falls_back_without_pool() {
        // There is no pool: `install` runs inline.
        let v = install(|| 7usize);
        assert_eq!(v, 7);
    }
}
