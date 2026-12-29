// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Bit-exact implementations of PHP's `ext/hash` (and the `md5()`, `sha1()`,
//! `crc32()` helpers of `ext/standard`).
//!
//! This crate deliberately knows nothing about PHP values: it exposes plain
//! Rust APIs (bytes in, bytes out) plus error descriptions carrying PHP's
//! exact messages, which the VM wraps into `hash()`, `hash_init()`,
//! `HashContext`, etc.
//!
//! * [`hash_algos`] / [`hash_hmac_algos`] — the registered algorithm names in
//!   PHP's order.
//! * [`hash`], [`hash_hmac`], [`hash_hkdf`], [`hash_pbkdf2`], [`hash_equals`].
//! * [`HashContext`] — the incremental API (`hash_init`/`hash_update`/
//!   `hash_final`/`hash_copy`) including `HASH_HMAC` and
//!   `__serialize`/`__unserialize` support.
//! * [`md5`], [`sha1`], [`crc32`], [`bin2hex`] and the `mhash*` helpers.

// Hash algorithms are specified with single-letter state variables
// (a, b, c, d, e, h, k, ...); renaming them would obscure the
// correspondence with the reference C code.
#![allow(clippy::many_single_char_names)]

mod algo;
mod spec;

use std::fmt;

use algo::checksum::{Checksum32, Fnv64, Kind32};
use algo::gost::Gost;
use algo::haval::Haval;
use algo::md::{Md2, Md4, Md5};
use algo::murmur::{Murmur3a, Murmur3c, Murmur3f};
use algo::ripemd::{Ripemd, RipemdVariant};
use algo::sha1::Sha1;
use algo::sha2::{Sha256, Sha256Variant, Sha512, Sha512Variant};
use algo::sha3::{Sha3, KECCAK_MAGIC};
use algo::snefru::Snefru;
use algo::tiger::Tiger;
use algo::whirlpool::Whirlpool;
use algo::xxhash::{Xxh3, Xxh32, Xxh3Init, Xxh64, XXH3_SECRET_SIZE_MAX, XXH3_SECRET_SIZE_MIN};
use algo::HashState;

pub use spec::{StateElem, StateValue};

/// The `HASH_HMAC` flag of `hash_init()`.
pub const HASH_HMAC: i64 = 1;

/// `PHP_HASH_SERIALIZE_MAGIC_SPEC`.
pub const SERIALIZE_MAGIC_SPEC: i64 = 2;

// ------------------------------------------------------------------ errors

/// The PHP class of a thrown error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorClass {
    /// `ValueError`.
    ValueError,
    /// `TypeError`.
    TypeError,
    /// `Error`.
    Error,
    /// `Exception`.
    Exception,
}

/// An error PHP would throw, with its exact message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HashError {
    /// The class of the throwable.
    pub class: ErrorClass,
    /// For argument errors: the 1-based argument number and parameter name.
    pub argument: Option<(u32, &'static str)>,
    /// The message (without the `func(): Argument #n ($name) ` prefix).
    pub message: String,
    /// Set when PHP would fail the request with a memory-allocation fatal
    /// error rather than throw: the number of bytes PHP tried to `emalloc`.
    /// The binding should report `Allowed memory size of %zu bytes
    /// exhausted (tried to allocate %zu bytes)` (or `Out of memory`) itself,
    /// since only it knows `memory_limit`.
    pub out_of_memory: Option<usize>,
    /// Diagnostics PHP emits *before* throwing this error (e.g. the
    /// non-string secret deprecation preceding a too-short-secret `Error`).
    pub diagnostics: Vec<Diagnostic>,
}

impl HashError {
    fn arg(class: ErrorClass, n: u32, name: &'static str, message: impl Into<String>) -> Self {
        Self {
            class,
            argument: Some((n, name)),
            message: message.into(),
            out_of_memory: None,
            diagnostics: Vec::new(),
        }
    }

    fn plain(class: ErrorClass, message: impl Into<String>) -> Self {
        Self {
            class,
            argument: None,
            message: message.into(),
            out_of_memory: None,
            diagnostics: Vec::new(),
        }
    }

    fn invalid_algo() -> Self {
        Self::arg(
            ErrorClass::ValueError,
            1,
            "algo",
            "must be a valid hashing algorithm",
        )
    }

    fn invalid_crypto_algo() -> Self {
        Self::arg(
            ErrorClass::ValueError,
            1,
            "algo",
            "must be a valid cryptographic hashing algorithm",
        )
    }

    /// The full message as PHP reports it when raised by `function`, e.g.
    /// `hash(): Argument #1 ($algo) must be a valid hashing algorithm`.
    pub fn message_for(&self, function: &str) -> String {
        match self.argument {
            Some((n, name)) => format!("{function}(): Argument #{n} (${name}) {}", self.message),
            None => self.message.clone(),
        }
    }
}

impl fmt::Display for HashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.argument {
            Some((n, name)) => write!(f, "Argument #{n} (${name}) {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for HashError {}

/// Severity of a non-fatal diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticLevel {
    /// `E_DEPRECATED`.
    Deprecated,
    /// `E_WARNING`.
    Warning,
}

/// A `php_error_docref` diagnostic; the VM prefixes `func(): `.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Severity.
    pub level: DiagnosticLevel,
    /// Message text.
    pub message: String,
}

// ----------------------------------------------------------------- options

/// The `"seed"` entry of the `$options` array.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeedOption {
    /// An `int` seed.
    Int(i64),
    /// A value of any other type (deprecated; treated as no seed).
    NonInt,
}

/// The `"secret"` entry of the `$options` array, already converted to a
/// string by the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretOption {
    /// The string value.
    pub bytes: Vec<u8>,
    /// Whether the original value was a string (otherwise a deprecation is
    /// emitted).
    pub was_string: bool,
}

/// The `$options` array accepted by `hash()`, `hash_file()`, `hash_init()`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HashOptions {
    /// `$options["seed"]`, if present.
    pub seed: Option<SeedOption>,
    /// `$options["secret"]`, if present.
    pub secret: Option<SecretOption>,
}

impl HashOptions {
    /// Options with only an integer seed.
    pub fn with_seed(seed: i64) -> Self {
        Self {
            seed: Some(SeedOption::Int(seed)),
            secret: None,
        }
    }

    /// Options with only a string secret.
    pub fn with_secret(secret: impl Into<Vec<u8>>) -> Self {
        Self {
            seed: None,
            secret: Some(SecretOption {
                bytes: secret.into(),
                was_string: true,
            }),
        }
    }
}

// ---------------------------------------------------------------- registry

/// How an algorithm interprets `$options`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OptionKind {
    None,
    /// murmur3*, xxh32, xxh64: integer seed.
    Seed,
    /// xxh3/xxh128: seed or secret.
    Xxh3,
}

/// Resolved initialisation arguments.
#[derive(Clone, Debug)]
struct InitArgs {
    seed: u64,
    xxh3: Xxh3Init,
}

impl InitArgs {
    const fn none() -> Self {
        Self {
            seed: 0,
            xxh3: Xxh3Init::Seed(0),
        }
    }
}

type MakeFn = fn(&InitArgs) -> Box<dyn HashState>;

/// One entry of the algorithm registry (a `php_hash_ops`).
#[derive(Debug)]
struct Def {
    name: &'static str,
    /// `ops->algo` (differs from `name` for `snefru256`).
    ops_name: &'static str,
    digest_size: usize,
    block_size: usize,
    is_crypto: bool,
    spec: Option<&'static str>,
    magic: i64,
    options: OptionKind,
    make: MakeFn,
}

macro_rules! def {
    ($name:expr, $ops:expr, $digest:expr, $block:expr, $crypto:expr, $spec:expr, $make:expr) => {
        Def {
            name: $name,
            ops_name: $ops,
            digest_size: $digest,
            block_size: $block,
            is_crypto: $crypto,
            spec: $spec,
            magic: SERIALIZE_MAGIC_SPEC,
            options: OptionKind::None,
            make: $make,
        }
    };
}

#[allow(clippy::cast_possible_truncation)]
static ALGOS: [Def; 60] = [
    def!("md2", "md2", 16, 16, true, Some("b48b16b16b."), |_| {
        Box::new(Md2::new())
    }),
    def!("md4", "md4", 16, 64, true, Some("l4l2b64."), |_| Box::new(
        Md4::new()
    )),
    def!("md5", "md5", 16, 64, true, Some("llllllb64l16."), |_| {
        Box::new(Md5::new())
    }),
    def!(
        "sha1",
        "sha1",
        20,
        64,
        true,
        Some("l5l2b64."),
        |_| Box::new(Sha1::new())
    ),
    def!("sha224", "sha224", 28, 64, true, Some("l8l2b64."), |_| {
        Box::new(Sha256::new(Sha256Variant::Sha224))
    }),
    def!("sha256", "sha256", 32, 64, true, Some("l8l2b64."), |_| {
        Box::new(Sha256::new(Sha256Variant::Sha256))
    }),
    def!("sha384", "sha384", 48, 128, true, Some("q8q2b128."), |_| {
        Box::new(Sha512::new(Sha512Variant::Sha384))
    }),
    def!(
        "sha512/224",
        "sha512/224",
        28,
        128,
        true,
        Some("q8q2b128."),
        |_| { Box::new(Sha512::new(Sha512Variant::Sha512_224)) }
    ),
    def!(
        "sha512/256",
        "sha512/256",
        32,
        128,
        true,
        Some("q8q2b128."),
        |_| { Box::new(Sha512::new(Sha512Variant::Sha512_256)) }
    ),
    def!("sha512", "sha512", 64, 128, true, Some("q8q2b128."), |_| {
        Box::new(Sha512::new(Sha512Variant::Sha512))
    }),
    Def {
        magic: KECCAK_MAGIC,
        ..def!(
            "sha3-224",
            "sha3-224",
            28,
            144,
            true,
            Some("b200IiIIB"),
            |_| Box::new(Sha3::new(224))
        )
    },
    Def {
        magic: KECCAK_MAGIC,
        ..def!(
            "sha3-256",
            "sha3-256",
            32,
            136,
            true,
            Some("b200IiIIB"),
            |_| Box::new(Sha3::new(256))
        )
    },
    Def {
        magic: KECCAK_MAGIC,
        ..def!(
            "sha3-384",
            "sha3-384",
            48,
            104,
            true,
            Some("b200IiIIB"),
            |_| Box::new(Sha3::new(384))
        )
    },
    Def {
        magic: KECCAK_MAGIC,
        ..def!(
            "sha3-512",
            "sha3-512",
            64,
            72,
            true,
            Some("b200IiIIB"),
            |_| Box::new(Sha3::new(512))
        )
    },
    def!(
        "ripemd128",
        "ripemd128",
        16,
        64,
        true,
        Some("l4l2b64."),
        |_| { Box::new(Ripemd::new(RipemdVariant::R128)) }
    ),
    def!(
        "ripemd160",
        "ripemd160",
        20,
        64,
        true,
        Some("l5l2b64."),
        |_| { Box::new(Ripemd::new(RipemdVariant::R160)) }
    ),
    def!(
        "ripemd256",
        "ripemd256",
        32,
        64,
        true,
        Some("l8l2b64."),
        |_| { Box::new(Ripemd::new(RipemdVariant::R256)) }
    ),
    def!(
        "ripemd320",
        "ripemd320",
        40,
        64,
        true,
        Some("l10l2b64."),
        |_| { Box::new(Ripemd::new(RipemdVariant::R320)) }
    ),
    def!(
        "whirlpool",
        "whirlpool",
        64,
        64,
        true,
        Some("q8b32iib64."),
        |_| Box::new(Whirlpool::new())
    ),
    def!(
        "tiger128,3",
        "tiger128,3",
        16,
        64,
        true,
        Some("q3qb64l"),
        |_| Box::new(Tiger::new(false))
    ),
    def!(
        "tiger160,3",
        "tiger160,3",
        20,
        64,
        true,
        Some("q3qb64l"),
        |_| Box::new(Tiger::new(false))
    ),
    def!(
        "tiger192,3",
        "tiger192,3",
        24,
        64,
        true,
        Some("q3qb64l"),
        |_| Box::new(Tiger::new(false))
    ),
    def!(
        "tiger128,4",
        "tiger128,4",
        16,
        64,
        true,
        Some("q3qb64l"),
        |_| Box::new(Tiger::new(true))
    ),
    def!(
        "tiger160,4",
        "tiger160,4",
        20,
        64,
        true,
        Some("q3qb64l"),
        |_| Box::new(Tiger::new(true))
    ),
    def!(
        "tiger192,4",
        "tiger192,4",
        24,
        64,
        true,
        Some("q3qb64l"),
        |_| Box::new(Tiger::new(true))
    ),
    def!("snefru", "snefru", 32, 32, true, Some("l16l2bb32"), |_| {
        Box::new(Snefru::new())
    }),
    def!(
        "snefru256",
        "snefru",
        32,
        32,
        true,
        Some("l16l2bb32"),
        |_| Box::new(Snefru::new())
    ),
    def!("gost", "gost", 32, 32, true, Some("l16l2bb32"), |_| {
        Box::new(Gost::new(false))
    }),
    def!(
        "gost-crypto",
        "gost-crypto",
        32,
        32,
        true,
        Some("l16l2bb32"),
        |_| Box::new(Gost::new(true))
    ),
    def!("adler32", "adler32", 4, 4, false, Some("l."), |_| Box::new(
        Checksum32::new(Kind32::Adler32)
    )),
    def!("crc32", "crc32", 4, 4, false, Some("l."), |_| Box::new(
        Checksum32::new(Kind32::Crc32)
    )),
    def!("crc32b", "crc32b", 4, 4, false, Some("l."), |_| Box::new(
        Checksum32::new(Kind32::Crc32b)
    )),
    def!("crc32c", "crc32c", 4, 4, false, Some("l."), |_| Box::new(
        Checksum32::new(Kind32::Crc32c)
    )),
    def!("fnv132", "fnv132", 4, 4, false, Some("l."), |_| Box::new(
        Checksum32::new(Kind32::Fnv132)
    )),
    def!("fnv1a32", "fnv1a32", 4, 4, false, Some("l."), |_| Box::new(
        Checksum32::new(Kind32::Fnv1a32)
    )),
    def!("fnv164", "fnv164", 8, 4, false, Some("q."), |_| Box::new(
        Fnv64::new(false)
    )),
    def!("fnv1a64", "fnv1a64", 8, 4, false, Some("q."), |_| Box::new(
        Fnv64::new(true)
    )),
    def!("joaat", "joaat", 4, 4, false, Some("l."), |_| Box::new(
        Checksum32::new(Kind32::Joaat)
    )),
    Def {
        options: OptionKind::Seed,
        ..def!("murmur3a", "murmur3a", 4, 4, false, Some("lll"), |a| {
            Box::new(Murmur3a::new(a.seed as u32))
        })
    },
    Def {
        options: OptionKind::Seed,
        ..def!(
            "murmur3c",
            "murmur3c",
            16,
            4,
            false,
            Some("lllllllll"),
            |a| Box::new(Murmur3c::new(a.seed as u32))
        )
    },
    Def {
        options: OptionKind::Seed,
        ..def!("murmur3f", "murmur3f", 16, 8, false, Some("qqqql"), |a| {
            Box::new(Murmur3f::new(a.seed))
        })
    },
    Def {
        options: OptionKind::Seed,
        ..def!("xxh32", "xxh32", 4, 4, false, Some("llllllllllll"), |a| {
            Box::new(Xxh32::new(a.seed as u32))
        })
    },
    Def {
        options: OptionKind::Seed,
        ..def!("xxh64", "xxh64", 8, 8, false, Some("qqqqqqqqqllq"), |a| {
            Box::new(Xxh64::new(a.seed))
        })
    },
    Def {
        options: OptionKind::Xxh3,
        ..def!("xxh3", "xxh3", 8, 8, false, None, |a| Box::new(Xxh3::new(
            false, &a.xxh3
        )))
    },
    Def {
        options: OptionKind::Xxh3,
        ..def!("xxh128", "xxh128", 16, 8, false, None, |a| Box::new(
            Xxh3::new(true, &a.xxh3)
        ))
    },
    def!(
        "haval128,3",
        "haval128,3",
        16,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(3, 128))
    ),
    def!(
        "haval160,3",
        "haval160,3",
        20,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(3, 160))
    ),
    def!(
        "haval192,3",
        "haval192,3",
        24,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(3, 192))
    ),
    def!(
        "haval224,3",
        "haval224,3",
        28,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(3, 224))
    ),
    def!(
        "haval256,3",
        "haval256,3",
        32,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(3, 256))
    ),
    def!(
        "haval128,4",
        "haval128,4",
        16,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(4, 128))
    ),
    def!(
        "haval160,4",
        "haval160,4",
        20,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(4, 160))
    ),
    def!(
        "haval192,4",
        "haval192,4",
        24,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(4, 192))
    ),
    def!(
        "haval224,4",
        "haval224,4",
        28,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(4, 224))
    ),
    def!(
        "haval256,4",
        "haval256,4",
        32,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(4, 256))
    ),
    def!(
        "haval128,5",
        "haval128,5",
        16,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(5, 128))
    ),
    def!(
        "haval160,5",
        "haval160,5",
        20,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(5, 160))
    ),
    def!(
        "haval192,5",
        "haval192,5",
        24,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(5, 192))
    ),
    def!(
        "haval224,5",
        "haval224,5",
        28,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(5, 224))
    ),
    def!(
        "haval256,5",
        "haval256,5",
        32,
        128,
        true,
        Some("l8l2b128"),
        |_| Box::new(Haval::new(5, 256))
    ),
];

/// Slots of the open-addressed name index behind [`Algorithm::find`]
/// (`php_hash_fetch_ops` looks the lowercased name up in a hash table).
const ALGO_INDEX_SLOTS: usize = 128;

/// Slot index of `ALGOS` (1-based, 0 for an empty slot) by name hash.
static ALGO_INDEX: std::sync::OnceLock<[u8; ALGO_INDEX_SLOTS]> = std::sync::OnceLock::new();

/// The home slot of an algorithm name, ignoring ASCII case.
fn algo_slot(name: &[u8]) -> usize {
    let mut h = 0u32;
    for &b in name {
        h = h
            .wrapping_mul(31)
            .wrapping_add(u32::from(b.to_ascii_lowercase()));
    }
    ((h ^ (h >> 7)) as usize) % ALGO_INDEX_SLOTS
}

/// A registered hashing algorithm (a `php_hash_ops`).
#[derive(Clone, Copy, Debug)]
pub struct Algorithm(&'static Def);

impl PartialEq for Algorithm {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

impl Eq for Algorithm {}

impl Algorithm {
    /// Looks an algorithm up by name, case-insensitively
    /// (`php_hash_fetch_ops`).
    pub fn find(name: &[u8]) -> Option<Self> {
        let index = ALGO_INDEX.get_or_init(|| {
            let mut index = [0u8; ALGO_INDEX_SLOTS];
            for (i, d) in ALGOS.iter().enumerate() {
                let mut slot = algo_slot(d.name.as_bytes());
                while index[slot] != 0 {
                    slot = (slot + 1) % ALGO_INDEX_SLOTS;
                }
                // At most 60 algorithms, so the 1-based index fits a byte.
                #[allow(clippy::cast_possible_truncation)]
                {
                    index[slot] = (i + 1) as u8;
                }
            }
            index
        });
        let mut slot = algo_slot(name);
        while index[slot] != 0 {
            let d = &ALGOS[usize::from(index[slot]) - 1];
            if d.name.as_bytes().eq_ignore_ascii_case(name) {
                return Some(Self(d));
            }
            slot = (slot + 1) % ALGO_INDEX_SLOTS;
        }
        None
    }

    /// All algorithms in registration order.
    pub fn all() -> impl Iterator<Item = Self> {
        ALGOS.iter().map(Self)
    }

    /// The registered (lower-case) name, as listed by `hash_algos()`.
    pub fn name(self) -> &'static str {
        self.0.name
    }

    /// `ops->algo`: the name used by `__debugInfo()` and serialization
    /// (`"snefru"` for `snefru256`).
    pub fn ops_name(self) -> &'static str {
        self.0.ops_name
    }

    /// Digest length in bytes.
    pub fn digest_size(self) -> usize {
        self.0.digest_size
    }

    /// Block length in bytes (used by HMAC).
    pub fn block_size(self) -> usize {
        self.0.block_size
    }

    /// Whether the algorithm is usable with HMAC/HKDF/PBKDF2.
    pub fn is_crypto(self) -> bool {
        self.0.is_crypto
    }

    /// Creates a state with the given (already resolved) arguments.
    fn state(self, args: &InitArgs) -> Box<dyn HashState> {
        (self.0.make)(args)
    }

    /// Resolves `$options` for this algorithm into init arguments, emitting
    /// PHP's diagnostics and errors.
    fn resolve_options(
        self,
        options: &HashOptions,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<InitArgs, HashError> {
        let mut args = InitArgs::none();
        match self.0.options {
            OptionKind::None => {}
            OptionKind::Seed => match &options.seed {
                #[allow(clippy::cast_sign_loss)]
                Some(SeedOption::Int(s)) => args.seed = *s as u64,
                Some(SeedOption::NonInt) => diagnostics.push(Diagnostic {
                    level: DiagnosticLevel::Deprecated,
                    message: "Passing a seed of a type other than int is deprecated because it is the same as setting the seed to 0".into(),
                }),
                None => {}
            },
            OptionKind::Xxh3 => {
                let name = self.0.name;
                if options.seed.is_some() && options.secret.is_some() {
                    return Err(HashError::plain(
                        ErrorClass::Error,
                        format!("{name}: Only one of seed or secret is to be passed for initialization"),
                    ));
                }
                match (&options.seed, &options.secret) {
                    #[allow(clippy::cast_sign_loss)]
                    (Some(SeedOption::Int(s)), _) => args.xxh3 = Xxh3Init::Seed(*s as u64),
                    (Some(SeedOption::NonInt), _) => diagnostics.push(Diagnostic {
                        level: DiagnosticLevel::Deprecated,
                        message: "Passing a seed of a type other than int is deprecated because it is ignored".into(),
                    }),
                    (None, Some(secret)) => {
                        if !secret.was_string {
                            diagnostics.push(Diagnostic {
                                level: DiagnosticLevel::Deprecated,
                                message: "Passing a secret of a type other than string is deprecated because it implicitly converts to a string, potentially hiding bugs".into(),
                            });
                        }
                        let len = secret.bytes.len();
                        if len < XXH3_SECRET_SIZE_MIN {
                            return Err(HashError::plain(
                                ErrorClass::Error,
                                format!(
                                    "{name}: Secret length must be >= {XXH3_SECRET_SIZE_MIN} bytes, {len} bytes passed"
                                ),
                            ));
                        }
                        if len > XXH3_SECRET_SIZE_MAX {
                            diagnostics.push(Diagnostic {
                                level: DiagnosticLevel::Warning,
                                message: format!(
                                    "{name}: Secret content exceeding {XXH3_SECRET_SIZE_MAX} bytes discarded"
                                ),
                            });
                        }
                        args.xxh3 = Xxh3Init::Secret(secret.bytes[..len.min(XXH3_SECRET_SIZE_MAX)].to_vec());
                    }
                    (None, None) => {}
                }
            }
        }
        Ok(args)
    }
}

/// `hash_algos()`: every registered algorithm, in PHP's order.
pub fn hash_algos() -> Vec<&'static str> {
    ALGOS.iter().map(|d| d.name).collect()
}

/// `hash_hmac_algos()`: the cryptographic algorithms, in PHP's order.
pub fn hash_hmac_algos() -> Vec<&'static str> {
    ALGOS
        .iter()
        .filter(|d| d.is_crypto)
        .map(|d| d.name)
        .collect()
}

fn find_crypto(name: &[u8]) -> Result<Algorithm, HashError> {
    Algorithm::find(name)
        .filter(|a| a.is_crypto())
        .ok_or_else(HashError::invalid_crypto_algo)
}

// ----------------------------------------------------------------- one-shot

/// The result of a successful one-shot hash: raw digest plus any
/// diagnostics raised while parsing `$options`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Digest {
    /// The raw digest bytes (`$binary = true` output).
    pub bytes: Vec<u8>,
    /// Deprecations/warnings to report (prefixed with `func(): ` by the VM).
    pub diagnostics: Vec<Diagnostic>,
}

impl Digest {
    /// The lowercase hex form (`$binary = false` output).
    pub fn hex(&self) -> String {
        bin2hex(&self.bytes)
    }
}

/// `hash($algo, $data, true, $options)`: returns the raw digest.
pub fn hash(algo: &[u8], data: &[u8], options: &HashOptions) -> Result<Digest, HashError> {
    if options.seed.is_none() && options.secret.is_none() {
        let mut out = [0u8; MAX_DIGEST_SIZE];
        if let Some(len) = hash_plain(algo, data, &mut out) {
            return Ok(Digest {
                bytes: out[..len].to_vec(),
                diagnostics: Vec::new(),
            });
        }
    }
    let mut ctx = HashContext::new(algo, 0, b"", options)?;
    ctx.update(data)?;
    let diagnostics = std::mem::take(&mut ctx.diagnostics);
    Ok(Digest {
        bytes: ctx.finalize()?,
        diagnostics,
    })
}

/// The longest digest of any algorithm, in bytes (sha512, whirlpool,
/// sha3-512).
pub const MAX_DIGEST_SIZE: usize = 64;

/// Maximum HMAC block size among the stack-monomorphic hot cryptographic
/// algorithms (`SHA-384`, `SHA-512`, `SHA-512/224`, `SHA-512/256` use 128;
/// `MD5`, `SHA-1`, `SHA-224`, `SHA-256` use 64).
const MAX_STACK_BLOCK_SIZE: usize = 128;

/// Stack-allocated, monomorphic cryptographic hash state used to eliminate
/// heap allocations and vtable dispatch in `hmac_plain`, `hash_hmac`,
/// `hash_pbkdf2`, and `hash_hkdf`.
trait StackHash: Clone {
    const DIGEST_SIZE: usize;
    const BLOCK_SIZE: usize;

    fn init() -> Self;
    fn update_bytes(&mut self, data: &[u8]);
    fn finish_into(&mut self, out: &mut [u8]);
}

impl StackHash for Md5 {
    const DIGEST_SIZE: usize = 16;
    const BLOCK_SIZE: usize = 64;

    #[inline]
    fn init() -> Self {
        Self::new()
    }

    #[inline]
    fn update_bytes(&mut self, data: &[u8]) {
        self.update(data);
    }

    #[inline]
    fn finish_into(&mut self, out: &mut [u8]) {
        self.finish(out);
    }
}

impl StackHash for Sha1 {
    const DIGEST_SIZE: usize = 20;
    const BLOCK_SIZE: usize = 64;

    #[inline]
    fn init() -> Self {
        Self::new()
    }

    #[inline]
    fn update_bytes(&mut self, data: &[u8]) {
        self.update(data);
    }

    #[inline]
    fn finish_into(&mut self, out: &mut [u8]) {
        self.finish(out);
    }
}

#[derive(Clone)]
struct Sha224State(Sha256);

impl StackHash for Sha224State {
    const DIGEST_SIZE: usize = 28;
    const BLOCK_SIZE: usize = 64;

    #[inline]
    fn init() -> Self {
        Self(Sha256::new(Sha256Variant::Sha224))
    }

    #[inline]
    fn update_bytes(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    #[inline]
    fn finish_into(&mut self, out: &mut [u8]) {
        self.0.finish(out);
    }
}

#[derive(Clone)]
struct Sha256State(Sha256);

impl StackHash for Sha256State {
    const DIGEST_SIZE: usize = 32;
    const BLOCK_SIZE: usize = 64;

    #[inline]
    fn init() -> Self {
        Self(Sha256::new(Sha256Variant::Sha256))
    }

    #[inline]
    fn update_bytes(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    #[inline]
    fn finish_into(&mut self, out: &mut [u8]) {
        self.0.finish(out);
    }
}

#[derive(Clone)]
struct Sha384State(Sha512);

impl StackHash for Sha384State {
    const DIGEST_SIZE: usize = 48;
    const BLOCK_SIZE: usize = 128;

    #[inline]
    fn init() -> Self {
        Self(Sha512::new(Sha512Variant::Sha384))
    }

    #[inline]
    fn update_bytes(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    #[inline]
    fn finish_into(&mut self, out: &mut [u8]) {
        self.0.finish(out);
    }
}

#[derive(Clone)]
struct Sha512State(Sha512);

impl StackHash for Sha512State {
    const DIGEST_SIZE: usize = 64;
    const BLOCK_SIZE: usize = 128;

    #[inline]
    fn init() -> Self {
        Self(Sha512::new(Sha512Variant::Sha512))
    }

    #[inline]
    fn update_bytes(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    #[inline]
    fn finish_into(&mut self, out: &mut [u8]) {
        self.0.finish(out);
    }
}

#[derive(Clone)]
struct Sha512t224State(Sha512);

impl StackHash for Sha512t224State {
    const DIGEST_SIZE: usize = 28;
    const BLOCK_SIZE: usize = 128;

    #[inline]
    fn init() -> Self {
        Self(Sha512::new(Sha512Variant::Sha512_224))
    }

    #[inline]
    fn update_bytes(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    #[inline]
    fn finish_into(&mut self, out: &mut [u8]) {
        self.0.finish(out);
    }
}

#[derive(Clone)]
struct Sha512t256State(Sha512);

impl StackHash for Sha512t256State {
    const DIGEST_SIZE: usize = 32;
    const BLOCK_SIZE: usize = 128;

    #[inline]
    fn init() -> Self {
        Self(Sha512::new(Sha512Variant::Sha512_256))
    }

    #[inline]
    fn update_bytes(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    #[inline]
    fn finish_into(&mut self, out: &mut [u8]) {
        self.0.finish(out);
    }
}

/// Hot algorithms dispatched monomorphically on the stack in [`hash_plain`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HotHash {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
    Sha512t224,
    Sha512t256,
    Crc32,
    Crc32b,
    Crc32c,
    Xxh32,
    Xxh64,
    Xxh3,
    Xxh128,
    Fnv1a32,
    Fnv1a64,
}

#[inline]
fn hot_hash_exact(name: &[u8]) -> Option<HotHash> {
    match name {
        b"md5" => Some(HotHash::Md5),
        b"sha1" => Some(HotHash::Sha1),
        b"sha224" => Some(HotHash::Sha224),
        b"sha256" => Some(HotHash::Sha256),
        b"sha384" => Some(HotHash::Sha384),
        b"sha512" => Some(HotHash::Sha512),
        b"sha512/224" => Some(HotHash::Sha512t224),
        b"sha512/256" => Some(HotHash::Sha512t256),
        b"crc32" => Some(HotHash::Crc32),
        b"crc32b" => Some(HotHash::Crc32b),
        b"crc32c" => Some(HotHash::Crc32c),
        b"xxh32" => Some(HotHash::Xxh32),
        b"xxh64" => Some(HotHash::Xxh64),
        b"xxh3" => Some(HotHash::Xxh3),
        b"xxh128" => Some(HotHash::Xxh128),
        b"fnv1a32" => Some(HotHash::Fnv1a32),
        b"fnv1a64" => Some(HotHash::Fnv1a64),
        _ => None,
    }
}

/// Runs a [`HotHash`] directly on the stack with zero heap allocations.
fn run_hot_hash(hot: HotHash, data: &[u8], out: &mut [u8; MAX_DIGEST_SIZE]) -> usize {
    match hot {
        HotHash::Md5 => {
            out[..16].copy_from_slice(&Md5::digest(data));
            16
        }
        HotHash::Sha1 => {
            out[..20].copy_from_slice(&Sha1::digest(data));
            20
        }
        HotHash::Sha224 => {
            let d = Sha256::digest(Sha256Variant::Sha224, data);
            out[..28].copy_from_slice(&d[..28]);
            28
        }
        HotHash::Sha256 => {
            out[..32].copy_from_slice(&Sha256::digest(Sha256Variant::Sha256, data));
            32
        }
        HotHash::Sha384 => {
            let mut st = Sha512::new(Sha512Variant::Sha384);
            st.update(data);
            st.finish(&mut out[..48]);
            48
        }
        HotHash::Sha512 => {
            let mut st = Sha512::new(Sha512Variant::Sha512);
            st.update(data);
            st.finish(&mut out[..64]);
            64
        }
        HotHash::Sha512t224 => {
            let mut st = Sha512::new(Sha512Variant::Sha512_224);
            st.update(data);
            st.finish(&mut out[..28]);
            28
        }
        HotHash::Sha512t256 => {
            let mut st = Sha512::new(Sha512Variant::Sha512_256);
            st.update(data);
            st.finish(&mut out[..32]);
            32
        }
        HotHash::Crc32 => {
            let mut st = Checksum32::new(Kind32::Crc32);
            st.update(data);
            st.finish(&mut out[..4]);
            4
        }
        HotHash::Crc32b => {
            out[..4].copy_from_slice(&crc32(data).to_be_bytes());
            4
        }
        HotHash::Crc32c => {
            let mut st = Checksum32::new(Kind32::Crc32c);
            st.update(data);
            st.finish(&mut out[..4]);
            4
        }
        HotHash::Xxh32 => {
            let mut st = Xxh32::new(0);
            st.update(data);
            st.finish(&mut out[..4]);
            4
        }
        HotHash::Xxh64 => {
            let mut st = Xxh64::new(0);
            st.update(data);
            st.finish(&mut out[..8]);
            8
        }
        HotHash::Xxh3 => {
            out[..8].copy_from_slice(&twox_hash::XxHash3_64::oneshot(data).to_be_bytes());
            8
        }
        HotHash::Xxh128 => {
            out[..16].copy_from_slice(&twox_hash::XxHash3_128::oneshot(data).to_be_bytes());
            16
        }
        HotHash::Fnv1a32 => {
            let mut st = Checksum32::new(Kind32::Fnv1a32);
            st.update(data);
            st.finish(&mut out[..4]);
            4
        }
        HotHash::Fnv1a64 => {
            let mut st = Fnv64::new(true);
            st.update(data);
            st.finish(&mut out[..8]);
            8
        }
    }
}

/// Hot cryptographic algorithms (`is_crypto == true`) dispatched
/// monomorphically on the stack for HMAC, PBKDF2, and HKDF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HotCrypto {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
    Sha512t224,
    Sha512t256,
}

#[inline]
fn hot_crypto_exact(name: &[u8]) -> Option<HotCrypto> {
    match name {
        b"md5" => Some(HotCrypto::Md5),
        b"sha1" => Some(HotCrypto::Sha1),
        b"sha224" => Some(HotCrypto::Sha224),
        b"sha256" => Some(HotCrypto::Sha256),
        b"sha384" => Some(HotCrypto::Sha384),
        b"sha512" => Some(HotCrypto::Sha512),
        b"sha512/224" => Some(HotCrypto::Sha512t224),
        b"sha512/256" => Some(HotCrypto::Sha512t256),
        _ => None,
    }
}

/// Prepares `k_ipad` (key padded with zeros to `S::BLOCK_SIZE` and `XORed`
/// with `0x36`) in a stack buffer, hashing `key` first when
/// `key.len() > S::BLOCK_SIZE`.
#[inline]
fn prep_hmac_ipad<S: StackHash>(key: &[u8]) -> [u8; MAX_STACK_BLOCK_SIZE] {
    debug_assert!(S::BLOCK_SIZE <= MAX_STACK_BLOCK_SIZE);
    let mut k = [0x36u8; MAX_STACK_BLOCK_SIZE];
    if key.len() > S::BLOCK_SIZE {
        let mut st = S::init();
        st.update_bytes(key);
        let mut hashed = [0u8; MAX_DIGEST_SIZE];
        st.finish_into(&mut hashed[..S::DIGEST_SIZE]);
        for (dst, &b) in k[..S::DIGEST_SIZE]
            .iter_mut()
            .zip(&hashed[..S::DIGEST_SIZE])
        {
            *dst ^= b;
        }
    } else {
        for (dst, &b) in k[..key.len()].iter_mut().zip(key) {
            *dst ^= b;
        }
    }
    k
}

/// Stack-allocated monomorphic `HMAC(key, data)` written into `out` with zero
/// heap allocations.
fn hmac_stack<S: StackHash>(key: &[u8], data: &[u8], out: &mut [u8; MAX_DIGEST_SIZE]) -> usize {
    let mut k = prep_hmac_ipad::<S>(key);
    let mut inner = S::init();
    inner.update_bytes(&k[..S::BLOCK_SIZE]);
    inner.update_bytes(data);
    let mut inner_digest = [0u8; MAX_DIGEST_SIZE];
    inner.finish_into(&mut inner_digest[..S::DIGEST_SIZE]);

    for b in &mut k[..S::BLOCK_SIZE] {
        *b ^= 0x6A;
    }
    let mut outer = S::init();
    outer.update_bytes(&k[..S::BLOCK_SIZE]);
    outer.update_bytes(&inner_digest[..S::DIGEST_SIZE]);
    outer.finish_into(&mut out[..S::DIGEST_SIZE]);
    S::DIGEST_SIZE
}

fn run_hot_hmac(hot: HotCrypto, key: &[u8], data: &[u8], out: &mut [u8; MAX_DIGEST_SIZE]) -> usize {
    match hot {
        HotCrypto::Md5 => hmac_stack::<Md5>(key, data, out),
        HotCrypto::Sha1 => hmac_stack::<Sha1>(key, data, out),
        HotCrypto::Sha224 => hmac_stack::<Sha224State>(key, data, out),
        HotCrypto::Sha256 => hmac_stack::<Sha256State>(key, data, out),
        HotCrypto::Sha384 => hmac_stack::<Sha384State>(key, data, out),
        HotCrypto::Sha512 => hmac_stack::<Sha512State>(key, data, out),
        HotCrypto::Sha512t224 => hmac_stack::<Sha512t224State>(key, data, out),
        HotCrypto::Sha512t256 => hmac_stack::<Sha512t256State>(key, data, out),
    }
}

/// `hash($algo, $data, true)` with no options, written into `out`: returns the
/// digest length, or `None` when `algo` is unknown.
///
/// Observability invariant: when `$options` is absent (empty), no registered
/// PHP hashing algorithm emits diagnostics or errors (including `xxh32`,
/// `xxh64`, `xxh3`, `xxh128`, and `murmur3*`, which default to seed `0`).
/// Unknown algorithm names return `None` so callers fall back to raise PHP's
/// exact `ValueError`. Hot algorithms run monomorphically on the stack with
/// zero heap allocations; uncommon algorithms fall back to `HashState`.
pub fn hash_plain(algo: &[u8], data: &[u8], out: &mut [u8; MAX_DIGEST_SIZE]) -> Option<usize> {
    if let Some(hot) = hot_hash_exact(algo) {
        return Some(run_hot_hash(hot, data, out));
    }
    hash_plain_slow(algo, data, out)
}

#[cold]
#[inline(never)]
fn hash_plain_slow(algo: &[u8], data: &[u8], out: &mut [u8; MAX_DIGEST_SIZE]) -> Option<usize> {
    let a = Algorithm::find(algo)?;
    if let Some(hot) = hot_hash_exact(a.0.name.as_bytes()) {
        return Some(run_hot_hash(hot, data, out));
    }
    let size = a.digest_size();
    if size > MAX_DIGEST_SIZE {
        return None;
    }
    if a.0.options == OptionKind::Xxh3 {
        algo::xxhash::xxh3(data, &mut out[..size]);
        return Some(size);
    }
    let mut st = a.state(&InitArgs::none());
    st.update(data);
    st.finish(&mut out[..size]);
    Some(size)
}

/// Computes the plain digest of `data` with a default-initialised state.
fn digest_of(algo: Algorithm, parts: &[&[u8]]) -> Vec<u8> {
    let mut st = algo.state(&InitArgs::none());
    for p in parts {
        st.update(p);
    }
    let mut out = vec![0; algo.digest_size()];
    st.finish(&mut out);
    out
}

/// `php_hash_hmac_prep_key`: the key padded to the block size and `XORed`
/// with the ipad (`0x36`).
fn hmac_prep_key(algo: Algorithm, key: &[u8]) -> Vec<u8> {
    let mut k = vec![0u8; algo.block_size()];
    if key.len() > algo.block_size() {
        let d = digest_of(algo, &[key]);
        k[..d.len()].copy_from_slice(&d);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    for b in &mut k {
        *b ^= 0x36;
    }
    k
}

/// Dynamic `HMAC(key, data)` fallback for uncommon cryptographic algorithms
/// (including `sha3-224`/`sha3-256` whose block sizes exceed 128 bytes).
fn hmac_raw_dynamic(algo: Algorithm, key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut k = hmac_prep_key(algo, key);
    let inner = digest_of(algo, &[&k, data]);
    for b in &mut k {
        *b ^= 0x6A;
    }
    digest_of(algo, &[&k, &inner])
}

/// `hash_hmac($algo, $data, $key, true)` written into `out`: returns the MAC
/// length, or `None` when `algo` is unknown or non-cryptographic.
///
/// Observability invariant: `hash_hmac()` accepts any key length (including
/// empty keys) and rejects unknown or non-cryptographic algorithms (`crc32*`,
/// `xxh*`, `fnv*`, `adler32`, `joaat`, `murmur3*`) with `ValueError`.
/// `HotCrypto` includes only algorithms with `is_crypto == true`, and the
/// slow path validates with `find_crypto`, so every unknown or
/// non-cryptographic algorithm returns `None`. Hot algorithms run on the stack
/// with `[u8; 128]` key pads and zero heap allocations.
pub fn hmac_plain(
    algo: &[u8],
    data: &[u8],
    key: &[u8],
    out: &mut [u8; MAX_DIGEST_SIZE],
) -> Option<usize> {
    if let Some(hot) = hot_crypto_exact(algo) {
        return Some(run_hot_hmac(hot, key, data, out));
    }
    hmac_plain_slow(algo, data, key, out)
}

#[cold]
#[inline(never)]
fn hmac_plain_slow(
    algo: &[u8],
    data: &[u8],
    key: &[u8],
    out: &mut [u8; MAX_DIGEST_SIZE],
) -> Option<usize> {
    let a = find_crypto(algo).ok()?;
    if let Some(hot) = hot_crypto_exact(a.0.name.as_bytes()) {
        return Some(run_hot_hmac(hot, key, data, out));
    }
    let size = a.digest_size();
    if size > MAX_DIGEST_SIZE {
        return None;
    }
    let mac = hmac_raw_dynamic(a, key, data);
    out[..size].copy_from_slice(&mac);
    Some(size)
}

/// `hash_hmac($algo, $data, $key, true)`: returns the raw MAC.
pub fn hash_hmac(algo: &[u8], data: &[u8], key: &[u8]) -> Result<Vec<u8>, HashError> {
    let mut out = [0u8; MAX_DIGEST_SIZE];
    if let Some(hot) = hot_crypto_exact(algo) {
        let len = run_hot_hmac(hot, key, data, &mut out);
        return Ok(out[..len].to_vec());
    }
    let a = find_crypto(algo)?;
    if let Some(hot) = hot_crypto_exact(a.0.name.as_bytes()) {
        let len = run_hot_hmac(hot, key, data, &mut out);
        return Ok(out[..len].to_vec());
    }
    Ok(hmac_raw_dynamic(a, key, data))
}

/// A streaming HMAC context as used by `hash_hmac_file()` (which reports a
/// non-cryptographic algorithm like `hash_hmac()`, not like `hash_init()`).
pub fn hmac_context(algo: &[u8], key: &[u8]) -> Result<HashContext, HashError> {
    let a = find_crypto(algo)?;
    Ok(HashContext::with_algorithm_hmac(a, key))
}

/// Stack-allocated HKDF extract + expand with pre-hashed `ipad`/`opad` base
/// states for `prk`: zero heap allocations per expand round and one
/// compression fewer per HMAC call than re-hashing the key block each round.
///
/// Observability invariant: pure byte-in/byte-out RFC 5869 HKDF after argument
/// validation in [`hash_hkdf`]; absorbing `k_ipad` / `k_opad` (exact whole
/// blocks of length `S::BLOCK_SIZE`) once into `inner_base` / `outer_base` and
/// cloning per round is bit-identical to hashing `k || msg` from scratch.
fn hkdf_stack<S: StackHash>(ikm: &[u8], length: usize, info: &[u8], salt: &[u8]) -> Vec<u8> {
    let ds = S::DIGEST_SIZE;
    let mut prk = [0u8; MAX_DIGEST_SIZE];
    hmac_stack::<S>(salt, ikm, &mut prk);

    let mut k = prep_hmac_ipad::<S>(&prk[..ds]);
    let mut inner_base = S::init();
    inner_base.update_bytes(&k[..S::BLOCK_SIZE]);
    for b in &mut k[..S::BLOCK_SIZE] {
        *b ^= 0x6A;
    }
    let mut outer_base = S::init();
    outer_base.update_bytes(&k[..S::BLOCK_SIZE]);

    let mut out = Vec::with_capacity(length);
    let mut prev = [0u8; MAX_DIGEST_SIZE];
    let rounds = length.div_ceil(ds);
    for i in 1..=rounds {
        #[allow(clippy::cast_possible_truncation)]
        let c = [(i & 0xff) as u8];
        let mut inner = inner_base.clone();
        if i > 1 {
            inner.update_bytes(&prev[..ds]);
        }
        if !info.is_empty() {
            inner.update_bytes(info);
        }
        inner.update_bytes(&c);
        inner.finish_into(&mut prev[..ds]);

        let mut outer = outer_base.clone();
        outer.update_bytes(&prev[..ds]);
        outer.finish_into(&mut prev[..ds]);

        let take = (length - out.len()).min(ds);
        out.extend_from_slice(&prev[..take]);
    }
    out
}

fn run_hot_hkdf(hot: HotCrypto, ikm: &[u8], length: usize, info: &[u8], salt: &[u8]) -> Vec<u8> {
    match hot {
        HotCrypto::Md5 => hkdf_stack::<Md5>(ikm, length, info, salt),
        HotCrypto::Sha1 => hkdf_stack::<Sha1>(ikm, length, info, salt),
        HotCrypto::Sha224 => hkdf_stack::<Sha224State>(ikm, length, info, salt),
        HotCrypto::Sha256 => hkdf_stack::<Sha256State>(ikm, length, info, salt),
        HotCrypto::Sha384 => hkdf_stack::<Sha384State>(ikm, length, info, salt),
        HotCrypto::Sha512 => hkdf_stack::<Sha512State>(ikm, length, info, salt),
        HotCrypto::Sha512t224 => hkdf_stack::<Sha512t224State>(ikm, length, info, salt),
        HotCrypto::Sha512t256 => hkdf_stack::<Sha512t256State>(ikm, length, info, salt),
    }
}

#[cold]
#[inline(never)]
fn hkdf_dynamic(a: Algorithm, ikm: &[u8], length: usize, info: &[u8], salt: &[u8]) -> Vec<u8> {
    let ds = a.digest_size();
    let prk = hmac_raw_dynamic(a, salt, ikm);
    let mut k = hmac_prep_key(a, &prk);
    let mut inner_base = a.state(&InitArgs::none());
    inner_base.update(&k);
    for b in &mut k {
        *b ^= 0x6A;
    }
    let mut outer_base = a.state(&InitArgs::none());
    outer_base.update(&k);

    let mut out = Vec::with_capacity(length);
    let mut prev = [0u8; MAX_DIGEST_SIZE];
    let rounds = length.div_ceil(ds);
    for i in 1..=rounds {
        #[allow(clippy::cast_possible_truncation)]
        let c = [(i & 0xff) as u8];
        let mut inner = inner_base.box_clone();
        if i > 1 {
            inner.update(&prev[..ds]);
        }
        if !info.is_empty() {
            inner.update(info);
        }
        inner.update(&c);
        inner.finish(&mut prev[..ds]);

        let mut outer = outer_base.box_clone();
        outer.update(&prev[..ds]);
        outer.finish(&mut prev[..ds]);

        let take = (length - out.len()).min(ds);
        out.extend_from_slice(&prev[..take]);
    }
    out
}

/// `hash_hkdf($algo, $key, $length, $info, $salt)`: RFC 5869 HKDF.
pub fn hash_hkdf(
    algo: &[u8],
    ikm: &[u8],
    length: i64,
    info: &[u8],
    salt: &[u8],
) -> Result<Vec<u8>, HashError> {
    let a = find_crypto(algo)?;
    if ikm.is_empty() {
        return Err(HashError::arg(
            ErrorClass::ValueError,
            2,
            "key",
            "must not be empty",
        ));
    }
    let ds = a.digest_size();
    let length = match length {
        l if l < 0 => {
            return Err(HashError::arg(
                ErrorClass::ValueError,
                3,
                "length",
                "must be greater than or equal to 0",
            ))
        }
        0 => ds,
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        l if l as u64 <= (ds * 255) as u64 => l as usize,
        _ => {
            return Err(HashError::arg(
                ErrorClass::ValueError,
                3,
                "length",
                format!("must be less than or equal to {}", ds * 255),
            ))
        }
    };
    if let Some(hot) = hot_crypto_exact(a.0.name.as_bytes()) {
        return Ok(run_hot_hkdf(hot, ikm, length, info, salt));
    }
    Ok(hkdf_dynamic(a, ikm, length, info, salt))
}

fn out_of_memory(size: usize) -> HashError {
    HashError {
        out_of_memory: Some(size),
        ..HashError::plain(
            ErrorClass::Error,
            format!("Out of memory (tried to allocate {size} bytes)"),
        )
    }
}

/// Computes `(length, digest_length, result_size)` for `hash_pbkdf2` with
/// checked arithmetic; `length` must already be validated as non-negative.
fn pbkdf2_sizes(
    a: Algorithm,
    length: i64,
    binary: bool,
) -> Result<(usize, usize, usize), HashError> {
    let ds = a.digest_size();
    let mut length = usize::try_from(length).map_err(|_| out_of_memory(usize::MAX))?;
    if length == 0 {
        length = if binary { ds } else { ds * 2 };
    }
    let digest_length = if binary {
        length
    } else {
        length / 2 + length % 2
    };
    let loops = (digest_length - 1) / ds + 1;
    // `safe_emalloc(loops, digest_size, 0)`.
    let size = loops.checked_mul(ds).ok_or_else(|| HashError {
        out_of_memory: Some(usize::MAX),
        ..HashError::plain(
            ErrorClass::Error,
            format!("Possible integer overflow in memory allocation ({loops} * {ds} + 0)"),
        )
    })?;
    Ok((length, digest_length, size))
}

/// The size of the first large buffer `hash_pbkdf2()` allocates
/// (`safe_emalloc(loops, digest_size, 0)`), so the binding can enforce
/// `memory_limit` before doing any work. `None` for an unknown or
/// non-cryptographic algorithm or a negative length.
pub fn hash_pbkdf2_alloc_size(algo: &[u8], length: i64, binary: bool) -> Option<usize> {
    let a = find_crypto(algo).ok()?;
    if length < 0 {
        return None;
    }
    pbkdf2_sizes(a, length, binary)
        .ok()
        .map(|(_, _, size)| size)
}

/// Stack-allocated monomorphic PBKDF2 loop with pre-hashed `ipad`/`opad` base
/// states: zero heap allocations per iteration and half the block compressions
/// of hashing the padded key from scratch on every round.
///
/// Observability invariant: all argument checks and `result.try_reserve_exact`
/// (`memory_limit` / OOM) run in [`hash_pbkdf2`] before entry; feeding
/// `k_ipad` / `k_opad` once into `inner_base` / `outer_base` and cloning the
/// stack struct per iteration is mathematically identical to re-hashing
/// `k || msg` from scratch, and streaming `salt` followed by `counter` avoids
/// copying `salt` into a temporary vector.
fn pbkdf2_stack<S: StackHash>(
    password: &[u8],
    salt: &[u8],
    iterations: i64,
    loops: usize,
    result: &mut Vec<u8>,
) {
    let mut k = prep_hmac_ipad::<S>(password);
    let mut inner_base = S::init();
    inner_base.update_bytes(&k[..S::BLOCK_SIZE]);

    for b in &mut k[..S::BLOCK_SIZE] {
        *b ^= 0x6A;
    }
    let mut outer_base = S::init();
    outer_base.update_bytes(&k[..S::BLOCK_SIZE]);

    let mut digest = [0u8; MAX_DIGEST_SIZE];
    let mut temp = [0u8; MAX_DIGEST_SIZE];
    let ds = S::DIGEST_SIZE;

    for i in 1..=loops {
        #[allow(clippy::cast_possible_truncation)]
        let counter = (i as u32).to_be_bytes();
        let mut inner = inner_base.clone();
        inner.update_bytes(salt);
        inner.update_bytes(&counter);
        inner.finish_into(&mut digest[..ds]);

        let mut outer = outer_base.clone();
        outer.update_bytes(&digest[..ds]);
        outer.finish_into(&mut digest[..ds]);

        temp[..ds].copy_from_slice(&digest[..ds]);

        for _ in 1..iterations {
            let mut inner = inner_base.clone();
            inner.update_bytes(&digest[..ds]);
            inner.finish_into(&mut digest[..ds]);

            let mut outer = outer_base.clone();
            outer.update_bytes(&digest[..ds]);
            outer.finish_into(&mut digest[..ds]);

            for (t, &d) in temp[..ds].iter_mut().zip(&digest[..ds]) {
                *t ^= d;
            }
        }
        result.extend_from_slice(&temp[..ds]);
    }
}

fn run_hot_pbkdf2(
    hot: HotCrypto,
    password: &[u8],
    salt: &[u8],
    iterations: i64,
    loops: usize,
    result: &mut Vec<u8>,
) {
    match hot {
        HotCrypto::Md5 => pbkdf2_stack::<Md5>(password, salt, iterations, loops, result),
        HotCrypto::Sha1 => pbkdf2_stack::<Sha1>(password, salt, iterations, loops, result),
        HotCrypto::Sha224 => pbkdf2_stack::<Sha224State>(password, salt, iterations, loops, result),
        HotCrypto::Sha256 => pbkdf2_stack::<Sha256State>(password, salt, iterations, loops, result),
        HotCrypto::Sha384 => pbkdf2_stack::<Sha384State>(password, salt, iterations, loops, result),
        HotCrypto::Sha512 => pbkdf2_stack::<Sha512State>(password, salt, iterations, loops, result),
        HotCrypto::Sha512t224 => {
            pbkdf2_stack::<Sha512t224State>(password, salt, iterations, loops, result);
        }
        HotCrypto::Sha512t256 => {
            pbkdf2_stack::<Sha512t256State>(password, salt, iterations, loops, result);
        }
    }
}

#[cold]
#[inline(never)]
fn pbkdf2_dynamic(
    a: Algorithm,
    password: &[u8],
    salt: &[u8],
    iterations: i64,
    loops: usize,
    result: &mut Vec<u8>,
) {
    let ds = a.digest_size();
    let mut k = hmac_prep_key(a, password);
    let mut inner_base = a.state(&InitArgs::none());
    inner_base.update(&k);
    for b in &mut k {
        *b ^= 0x6A;
    }
    let mut outer_base = a.state(&InitArgs::none());
    outer_base.update(&k);

    let mut digest = [0u8; MAX_DIGEST_SIZE];
    let mut temp = [0u8; MAX_DIGEST_SIZE];
    for i in 1..=loops {
        #[allow(clippy::cast_possible_truncation)]
        let counter = (i as u32).to_be_bytes();
        let mut inner = inner_base.box_clone();
        inner.update(salt);
        inner.update(&counter);
        inner.finish(&mut digest[..ds]);

        let mut outer = outer_base.box_clone();
        outer.update(&digest[..ds]);
        outer.finish(&mut digest[..ds]);

        temp[..ds].copy_from_slice(&digest[..ds]);
        for _ in 1..iterations {
            let mut inner = inner_base.box_clone();
            inner.update(&digest[..ds]);
            inner.finish(&mut digest[..ds]);

            let mut outer = outer_base.box_clone();
            outer.update(&digest[..ds]);
            outer.finish(&mut digest[..ds]);

            for (t, &d) in temp[..ds].iter_mut().zip(&digest[..ds]) {
                *t ^= d;
            }
        }
        result.extend_from_slice(&temp[..ds]);
    }
}

/// `hash_pbkdf2($algo, $password, $salt, $iterations, $length, $binary)`:
/// returns exactly what PHP returns (hex unless `binary`).
pub fn hash_pbkdf2(
    algo: &[u8],
    password: &[u8],
    salt: &[u8],
    iterations: i64,
    length: i64,
    binary: bool,
) -> Result<Vec<u8>, HashError> {
    let a = find_crypto(algo)?;
    if salt.len() > (i32::MAX as usize) - 4 {
        return Err(HashError::arg(
            ErrorClass::ValueError,
            3,
            "salt",
            "must be less than or equal to INT_MAX - 4 bytes",
        ));
    }
    if iterations <= 0 {
        return Err(HashError::arg(
            ErrorClass::ValueError,
            4,
            "iterations",
            "must be greater than 0",
        ));
    }
    if length < 0 {
        return Err(HashError::arg(
            ErrorClass::ValueError,
            5,
            "length",
            "must be greater than or equal to 0",
        ));
    }
    let (length, digest_length, result_size) = pbkdf2_sizes(a, length, binary)?;
    let ds = a.digest_size();
    let loops = result_size / ds;

    let mut result = Vec::new();
    if result.try_reserve_exact(result_size).is_err() {
        return Err(out_of_memory(result_size));
    }
    if let Some(hot) = hot_crypto_exact(a.0.name.as_bytes()) {
        run_hot_pbkdf2(hot, password, salt, iterations, loops, &mut result);
    } else {
        pbkdf2_dynamic(a, password, salt, iterations, loops, &mut result);
    }
    if binary {
        result.truncate(length);
        Ok(result)
    } else {
        let mut hex = vec![0u8; digest_length * 2];
        bin2hex_into(&result[..digest_length], &mut hex);
        hex.truncate(length);
        Ok(hex)
    }
}

/// `hash_equals($known, $user)`: timing-safe comparison (a length
/// difference leaks, as in PHP).
pub fn hash_equals(known: &[u8], user: &[u8]) -> bool {
    if known.len() != user.len() {
        return false;
    }
    known
        .iter()
        .zip(user)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

/// 512-byte lowercase hex lookup table (`HEX_LUT[b] = [hi, lo]`).
const HEX_LUT: [[u8; 2]; 256] = {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut table = [[0u8; 2]; 256];
    let mut i = 0;
    while i < 256 {
        table[i] = [DIGITS[i >> 4], DIGITS[i & 0x0f]];
        i += 1;
    }
    table
};

/// Portable 2-byte LUT lowercase hex encoder (`dst.len() == src.len() * 2`).
#[inline]
fn bin2hex_lut(src: &[u8], dst: &mut [u8]) {
    for (pair, &b) in dst.as_chunks_mut::<2>().0.iter_mut().zip(src) {
        *pair = HEX_LUT[usize::from(b)];
    }
}

#[cfg(target_arch = "x86_64")]
static HAVE_SSSE3: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(target_arch = "x86_64")]
#[inline]
fn have_ssse3() -> bool {
    use std::sync::atomic::Ordering;
    match HAVE_SSSE3.load(Ordering::Relaxed) {
        2 => true,
        1 => false,
        _ => detect_ssse3(),
    }
}

#[cfg(target_arch = "x86_64")]
#[cold]
#[inline(never)]
fn detect_ssse3() -> bool {
    use std::sync::atomic::Ordering;
    let ok = std::arch::is_x86_feature_detected!("ssse3");
    HAVE_SSSE3.store(if ok { 2 } else { 1 }, Ordering::Relaxed);
    ok
}

/// SSSE3 `pshufb` lowercase hex encoder for `src.len() >= 16`
/// (`dst.len() == src.len() * 2`).
///
/// Encodes 16 input bytes into 32 ASCII hex bytes per step; any trailing
/// `1..=15` bytes are encoded with one overlapping 16-byte vector at
/// `src.len() - 16`.
///
/// # Safety
/// The caller must ensure `have_ssse3()` returned `true`, `src.len() >= 16`,
/// and `dst.len() == src.len() * 2`.
#[cfg(target_arch = "x86_64")]
#[allow(clippy::cast_ptr_alignment)]
#[target_feature(enable = "sse2,ssse3")]
unsafe fn bin2hex_ssse3(src: &[u8], dst: &mut [u8]) {
    use std::arch::x86_64::{
        __m128i, _mm_and_si128, _mm_loadu_si128, _mm_set1_epi8, _mm_shuffle_epi8, _mm_srli_epi16,
        _mm_storeu_si128, _mm_unpackhi_epi8, _mm_unpacklo_epi8,
    };
    const HEX: &[u8; 16] = b"0123456789abcdef";

    let len = src.len();
    debug_assert!(len >= 16 && dst.len() == len * 2);
    let chunks = len / 16;

    // SAFETY: Caller verified SSSE3 (plus baseline x86-64 SSE2), `len >= 16`,
    // and `dst.len() == len * 2`. `HEX` is 16 readable bytes. Each loop step
    // reads 16 bytes inside `src[..chunks * 16]` and writes 32 bytes inside
    // `dst[..chunks * 32]`; the overlapping tail reads `src[len - 16..len]`
    // and writes `dst[(len - 16) * 2..len * 2]`, both strictly in bounds.
    unsafe {
        let lut = _mm_loadu_si128(HEX.as_ptr().cast::<__m128i>());
        let mask = _mm_set1_epi8(0x0f);
        let mut s = src.as_ptr();
        let mut d = dst.as_mut_ptr();
        for _ in 0..chunks {
            let v = _mm_loadu_si128(s.cast::<__m128i>());
            let hi = _mm_and_si128(_mm_srli_epi16::<4>(v), mask);
            let lo = _mm_and_si128(v, mask);
            let hi_hex = _mm_shuffle_epi8(lut, hi);
            let lo_hex = _mm_shuffle_epi8(lut, lo);
            let out_lo = _mm_unpacklo_epi8(hi_hex, lo_hex);
            let out_hi = _mm_unpackhi_epi8(hi_hex, lo_hex);
            _mm_storeu_si128(d.cast::<__m128i>(), out_lo);
            _mm_storeu_si128(d.add(16).cast::<__m128i>(), out_hi);
            s = s.add(16);
            d = d.add(32);
        }
        if len & 15 != 0 {
            let tail = len - 16;
            let v = _mm_loadu_si128(src.as_ptr().add(tail).cast::<__m128i>());
            let hi = _mm_and_si128(_mm_srli_epi16::<4>(v), mask);
            let lo = _mm_and_si128(v, mask);
            let hi_hex = _mm_shuffle_epi8(lut, hi);
            let lo_hex = _mm_shuffle_epi8(lut, lo);
            let out_lo = _mm_unpacklo_epi8(hi_hex, lo_hex);
            let out_hi = _mm_unpackhi_epi8(hi_hex, lo_hex);
            let td = dst.as_mut_ptr().add(tail * 2);
            _mm_storeu_si128(td.cast::<__m128i>(), out_lo);
            _mm_storeu_si128(td.add(16).cast::<__m128i>(), out_hi);
        }
    }
}

/// Writes lowercase hex encoding of `src` directly into `dst`.
///
/// Uses runtime-detected SSSE3 `pshufb` (16 input bytes -> 32 hex bytes) on
/// x86-64 for `src.len() >= 16` (covering `md5`, `sha1`, `sha2*`, `xxh128`),
/// and a 512-byte 2-byte-pair LUT for shorter digests or CPUs without SSSE3.
#[inline]
pub fn bin2hex_into(src: &[u8], dst: &mut [u8]) {
    assert_eq!(src.len().checked_mul(2), Some(dst.len()));
    #[cfg(target_arch = "x86_64")]
    if src.len() >= 16 && have_ssse3() {
        // SAFETY: `have_ssse3()` verified SSSE3, `src.len() >= 16`, and
        // `dst.len() == src.len() * 2` was asserted above.
        unsafe {
            bin2hex_ssse3(src, dst);
        }
        return;
    }
    bin2hex_lut(src, dst);
}

/// Lowercase hex encoding (`bin2hex`).
pub fn bin2hex(bytes: &[u8]) -> String {
    let mut out = vec![0u8; bytes.len() * 2];
    bin2hex_into(bytes, &mut out);
    // Hex digits are ASCII, so the check always passes.
    String::from_utf8(out).unwrap_or_default()
}

/// `md5($data, true)`.
pub fn md5(data: &[u8]) -> [u8; 16] {
    Md5::digest(data)
}

/// `sha1($data, true)`.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    Sha1::digest(data)
}

/// `crc32($data)` (the zlib CRC, identical to `hash('crc32b')`). PHP
/// returns it as a non-negative int on 64-bit builds.
pub fn crc32(data: &[u8]) -> u32 {
    !algo::checksum::crc32b_update(!0, data)
}

/// Incremental `crc32()` as used by `php_crc32_bulk_update`: feed the raw
/// register (start with `0xFFFF_FFFF`, invert at the end).
pub fn crc32_bulk_update(crc: u32, data: &[u8]) -> u32 {
    algo::checksum::crc32b_update(crc, data)
}

// ------------------------------------------------------------- HashContext

/// The incremental hashing object (`HashContext`).
#[derive(Debug)]
pub struct HashContext {
    algo: Algorithm,
    /// `None` once finalized.
    state: Option<Box<dyn HashState>>,
    options: i64,
    /// The HMAC key (already `XORed` with ipad) when `HASH_HMAC` is set.
    key: Option<Vec<u8>>,
    diagnostics: Vec<Diagnostic>,
}

/// The `__serialize()` payload of a [`HashContext`] (minus the members
/// array, which the VM owns).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerializedContext {
    /// Index 0: `ops->algo`.
    pub algo: &'static str,
    /// Index 1: options flags.
    pub options: i64,
    /// Index 2: hash-specific state array.
    pub state: Vec<StateValue>,
    /// Index 3: the magic number describing the state layout.
    pub magic: i64,
}

fn not_finalized_error() -> HashError {
    HashError::arg(
        ErrorClass::TypeError,
        1,
        "context",
        "must be a valid, non-finalized HashContext",
    )
}

impl HashContext {
    /// `hash_init($algo, $flags, $key, $options)`.
    ///
    /// Diagnostics raised by `$options` are available via
    /// [`HashContext::take_diagnostics`].
    pub fn new(
        algo: &[u8],
        flags: i64,
        key: &[u8],
        options: &HashOptions,
    ) -> Result<Self, HashError> {
        let a = Algorithm::find(algo).ok_or_else(HashError::invalid_algo)?;
        if flags & HASH_HMAC != 0 {
            if !a.is_crypto() {
                return Err(HashError::arg(
                    ErrorClass::ValueError,
                    1,
                    "algo",
                    "must be a cryptographic hashing algorithm if HMAC is requested",
                ));
            }
            if key.is_empty() {
                return Err(HashError::arg(
                    ErrorClass::ValueError,
                    3,
                    "key",
                    "must not be empty when HMAC is requested",
                ));
            }
        }
        let mut diagnostics = Vec::new();
        let args = a
            .resolve_options(options, &mut diagnostics)
            .map_err(|mut e| {
                e.diagnostics = std::mem::take(&mut diagnostics);
                e
            })?;
        let mut ctx = Self {
            algo: a,
            state: Some(a.state(&args)),
            options: flags,
            key: None,
            diagnostics,
        };
        if flags & HASH_HMAC != 0 {
            ctx.start_hmac(key);
        }
        Ok(ctx)
    }

    fn with_algorithm_hmac(algo: Algorithm, key: &[u8]) -> Self {
        let mut ctx = Self {
            algo,
            state: Some(algo.state(&InitArgs::none())),
            options: HASH_HMAC,
            key: None,
            diagnostics: Vec::new(),
        };
        ctx.start_hmac(key);
        ctx
    }

    fn start_hmac(&mut self, key: &[u8]) {
        let k = hmac_prep_key(self.algo, key);
        if let Some(st) = &mut self.state {
            st.update(&k);
        }
        self.key = Some(k);
    }

    /// Takes the diagnostics raised while parsing `$options`.
    pub fn take_diagnostics(&mut self) -> Vec<Diagnostic> {
        std::mem::take(&mut self.diagnostics)
    }

    /// The algorithm.
    pub fn algorithm(&self) -> Algorithm {
        self.algo
    }

    /// `__debugInfo()['algo']` (`ops->algo`).
    pub fn algo_name(&self) -> &'static str {
        self.algo.ops_name()
    }

    /// The flags passed to `hash_init()`.
    pub fn options(&self) -> i64 {
        self.options
    }

    /// Whether `hash_final()` has been called.
    pub fn is_finalized(&self) -> bool {
        self.state.is_none()
    }

    /// `hash_update()`.
    pub fn update(&mut self, data: &[u8]) -> Result<(), HashError> {
        let st = self.state.as_mut().ok_or_else(not_finalized_error)?;
        st.update(data);
        Ok(())
    }

    /// `hash_final($ctx, true)`: returns the raw digest and invalidates the
    /// context.
    pub fn finalize(&mut self) -> Result<Vec<u8>, HashError> {
        let mut st = self.state.take().ok_or_else(not_finalized_error)?;
        let mut digest = vec![0u8; self.algo.digest_size()];
        st.finish(&mut digest);
        if let Some(mut k) = self.key.take() {
            for b in &mut k {
                *b ^= 0x6A;
            }
            digest = digest_of(self.algo, &[&k, &digest]);
        }
        Ok(digest)
    }

    /// `clone $ctx` / `hash_copy()`.
    pub fn try_clone(&self) -> Result<Self, HashError> {
        let st = self.state.as_ref().ok_or_else(|| {
            HashError::plain(
                ErrorClass::ValueError,
                "Cannot clone a finalized HashContext",
            )
        })?;
        Ok(Self {
            algo: self.algo,
            state: Some(st.box_clone()),
            options: self.options,
            key: self.key.clone(),
            diagnostics: Vec::new(),
        })
    }

    /// `HashContext::__serialize()` (state part).
    pub fn serialize(&self) -> Result<SerializedContext, HashError> {
        if self.options & HASH_HMAC != 0 {
            return Err(HashError::plain(
                ErrorClass::Exception,
                "HashContext with HASH_HMAC option cannot be serialized",
            ));
        }
        let fail = || {
            HashError::plain(
                ErrorClass::Exception,
                format!(
                    "HashContext for algorithm \"{}\" cannot be serialized",
                    self.algo.ops_name()
                ),
            )
        };
        let (Some(st), Some(spec)) = (&self.state, self.algo.0.spec) else {
            return Err(fail());
        };
        let state = spec::serialize(&st.image(), spec).ok_or_else(fail)?;
        Ok(SerializedContext {
            algo: self.algo.ops_name(),
            options: self.options,
            state,
            magic: self.algo.0.magic,
        })
    }

    /// `HashContext::__unserialize()` (after the VM validated the shape of
    /// the outer array). `state` is `None` when index 2 is not an array;
    /// otherwise it looks up element `j` of that array.
    pub fn unserialize<'a>(
        algo: &[u8],
        options: i64,
        magic: i64,
        state: Option<&dyn Fn(usize) -> Option<StateElem<'a>>>,
    ) -> Result<Self, HashError> {
        if options & HASH_HMAC != 0 {
            return Err(HashError::plain(
                ErrorClass::Exception,
                "HashContext with HASH_HMAC option cannot be serialized",
            ));
        }
        let a = Algorithm::find(algo)
            .ok_or_else(|| HashError::plain(ErrorClass::Exception, "Unknown hash algorithm"))?;
        let ill_formed = |code: i64| {
            HashError::plain(
                ErrorClass::Exception,
                format!(
                    "Incomplete or ill-formed serialization data (\"{}\" code {code})",
                    a.ops_name()
                ),
            )
        };
        let mut st = a.state(&InitArgs::none());
        let (Some(spec), Some(lookup)) = (a.0.spec, state) else {
            return Err(ill_formed(spec::SPEC_FAILURE));
        };
        if magic != a.0.magic {
            return Err(ill_formed(spec::SPEC_FAILURE));
        }
        let mut image = st.image();
        spec::unserialize(&mut image, spec, lookup).map_err(ill_formed)?;
        st.load_image(&image);
        if !st.is_valid() {
            return Err(ill_formed(spec::CONTEXT_VALIDATION_FAILURE));
        }
        Ok(Self {
            algo: a,
            state: Some(st),
            options,
            key: None,
            diagnostics: Vec::new(),
        })
    }
}

impl Clone for HashContext {
    /// Clones the context; a finalized context clones to a finalized one.
    fn clone(&self) -> Self {
        Self {
            algo: self.algo,
            state: self.state.as_ref().map(|s| s.box_clone()),
            options: self.options,
            key: self.key.clone(),
            diagnostics: Vec::new(),
        }
    }
}

// ------------------------------------------------------------------- mhash

/// `(MHASH name, hash algorithm)` indexed by mhash id; `None` for holes.
const MHASH: [Option<(&str, &str)>; 42] = [
    Some(("CRC32", "crc32")),
    Some(("MD5", "md5")),
    Some(("SHA1", "sha1")),
    Some(("HAVAL256", "haval256,3")),
    None,
    Some(("RIPEMD160", "ripemd160")),
    None,
    Some(("TIGER", "tiger192,3")),
    Some(("GOST", "gost")),
    Some(("CRC32B", "crc32b")),
    Some(("HAVAL224", "haval224,3")),
    Some(("HAVAL192", "haval192,3")),
    Some(("HAVAL160", "haval160,3")),
    Some(("HAVAL128", "haval128,3")),
    Some(("TIGER128", "tiger128,3")),
    Some(("TIGER160", "tiger160,3")),
    Some(("MD4", "md4")),
    Some(("SHA256", "sha256")),
    Some(("ADLER32", "adler32")),
    Some(("SHA224", "sha224")),
    Some(("SHA512", "sha512")),
    Some(("SHA384", "sha384")),
    Some(("WHIRLPOOL", "whirlpool")),
    Some(("RIPEMD128", "ripemd128")),
    Some(("RIPEMD256", "ripemd256")),
    Some(("RIPEMD320", "ripemd320")),
    None,
    Some(("SNEFRU256", "snefru256")),
    Some(("MD2", "md2")),
    Some(("FNV132", "fnv132")),
    Some(("FNV1A32", "fnv1a32")),
    Some(("FNV164", "fnv164")),
    Some(("FNV1A64", "fnv1a64")),
    Some(("JOAAT", "joaat")),
    Some(("CRC32C", "crc32c")),
    Some(("MURMUR3A", "murmur3a")),
    Some(("MURMUR3C", "murmur3c")),
    Some(("MURMUR3F", "murmur3f")),
    Some(("XXH32", "xxh32")),
    Some(("XXH64", "xxh64")),
    Some(("XXH3", "xxh3")),
    Some(("XXH128", "xxh128")),
];

fn mhash_entry(id: i64) -> Option<(&'static str, &'static str)> {
    usize::try_from(id)
        .ok()
        .and_then(|i| MHASH.get(i).copied().flatten())
}

/// The `MHASH_*` constants: `(constant suffix, value)` pairs, e.g.
/// `("MD5", 1)` for `MHASH_MD5`.
pub fn mhash_constants() -> Vec<(&'static str, i64)> {
    MHASH
        .iter()
        .zip(0i64..)
        .filter_map(|(e, i)| e.map(|(name, _)| (name, i)))
        .collect()
}

/// `mhash_count()`.
pub fn mhash_count() -> i64 {
    41
}

/// `mhash_get_hash_name($id)`.
pub fn mhash_get_hash_name(id: i64) -> Option<&'static str> {
    mhash_entry(id).map(|(name, _)| name)
}

/// `mhash_get_block_size($id)` (which, as in PHP, is the digest size).
pub fn mhash_get_block_size(id: i64) -> Option<usize> {
    mhash_entry(id)
        .and_then(|(_, algo)| Algorithm::find(algo.as_bytes()))
        .map(Algorithm::digest_size)
}

/// `mhash($id, $data, $key)`: `None` means `false`.
pub fn mhash(id: i64, data: &[u8], key: Option<&[u8]>) -> Result<Option<Vec<u8>>, HashError> {
    let Some((_, algo)) = mhash_entry(id) else {
        return Ok(None);
    };
    match key {
        Some(k) => hash_hmac(algo.as_bytes(), data, k).map(Some),
        None => hash(algo.as_bytes(), data, &HashOptions::default()).map(|d| Some(d.bytes)),
    }
}

/// `mhash_keygen_s2k($id, $password, $salt, $length)`: `None` means `false`.
pub fn mhash_keygen_s2k(
    id: i64,
    password: &[u8],
    salt: &[u8],
    length: i64,
) -> Result<Option<Vec<u8>>, HashError> {
    if length <= 0 {
        return Err(HashError::arg(
            ErrorClass::ValueError,
            4,
            "length",
            "must be a greater than 0",
        ));
    }
    if length > i64::from(i32::MAX) {
        return Err(HashError::arg(
            ErrorClass::ValueError,
            4,
            "length",
            format!("must be less than or equal to {}", i32::MAX),
        ));
    }
    let Some(a) = mhash_entry(id).and_then(|(_, algo)| Algorithm::find(algo.as_bytes())) else {
        return Ok(None);
    };
    let mut padded_salt = [0u8; 8];
    let n = salt.len().min(8);
    padded_salt[..n].copy_from_slice(&salt[..n]);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let bytes = length as usize;
    let ds = a.digest_size();
    let times = bytes.div_ceil(ds);
    let mut key = Vec::with_capacity(times * ds);
    for i in 0..times {
        let zeros = vec![0u8; i];
        key.extend_from_slice(&digest_of(a, &[&zeros, &padded_salt, password]));
    }
    key.truncate(bytes);
    Ok(Some(key))
}

#[cfg(test)]
mod tests;
