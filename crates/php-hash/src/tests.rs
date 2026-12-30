// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Unit tests for the public API surface (errors, helpers, edge cases).
//! Bulk digest vectors live in `tests/oracle.rs`.

use super::*;

fn elems(state: &[StateValue]) -> Vec<StateElem<'_>> {
    state
        .iter()
        .map(|v| match v {
            StateValue::Int(n) => StateElem::Int(*n),
            StateValue::Bytes(b) => StateElem::Bytes(b),
        })
        .collect()
}

#[test]
fn helpers() {
    assert_eq!(bin2hex(&md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
    assert_eq!(
        bin2hex(&sha1(b"abc")),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    assert_eq!(
        crc32(b"The quick brown fox jumped over the lazy dog."),
        2_191_738_434
    );
    let mut reg = 0xFFFF_FFFF;
    reg = crc32_bulk_update(reg, b"The quick brown fox ");
    reg = crc32_bulk_update(reg, b"jumped over the lazy dog.");
    assert_eq!(!reg, 2_191_738_434);
    assert!(hash_equals(b"abc", b"abc"));
    assert!(!hash_equals(b"abc", b"abd"));
    assert!(!hash_equals(b"abc", b"ab"));
}

/// The one-shot `md5()`/`sha1()` pad the tail themselves; the lengths
/// around the 56-byte padding boundary and a multi-block input must agree
/// with `hash()` (the streaming states) and with PHP's digests.
#[test]
fn one_shot_digests_match_streaming() {
    let a = |n: usize| "a".repeat(n).into_bytes();
    let hex = |d: &[u8]| bin2hex(d);
    assert_eq!(hex(&md5(&a(55))), "ef1772b6dff9a122358552954ad0df65");
    assert_eq!(hex(&md5(&a(56))), "3b0c8ac703f828b04c6c197006d17218");
    assert_eq!(hex(&md5(&a(64))), "014842d480b571495a4a0363793f7367");
    assert_eq!(
        hex(&sha1(&a(55))),
        "c1c8bbdc22796e28c0e15163d20899b65621d65a"
    );
    assert_eq!(
        hex(&sha1(&a(56))),
        "c2db330f6083854c99d4b5bfb6e8f29f201be699"
    );
    assert_eq!(
        hex(&sha1(&a(64))),
        "0098ba824b5c16427bd7a1122a5a442a25ec644d"
    );
    let ab = "ab".repeat(100).into_bytes();
    assert_eq!(hex(&md5(&ab)), "50a69e1b1fcea9d895ad2d9e3a7b203c");
    assert_eq!(hex(&sha1(&ab)), "589f199fa273c8a6cf78c49778af8e8889b2a366");
    for len in 0..300 {
        let data = &ab.iter().cycle().take(len).copied().collect::<Vec<u8>>();
        for (algo, one_shot) in [
            (&b"md5"[..], md5(data).to_vec()),
            (&b"sha1"[..], sha1(data).to_vec()),
        ] {
            let streamed = hash(algo, data, &HashOptions::default()).unwrap().bytes;
            assert_eq!(one_shot, streamed, "{algo:?} of {len} bytes");
        }
    }
}

#[test]
fn crc32_slices_match_bytewise() {
    assert_eq!(crc32(&b"abcdefg".repeat(13)), 1_797_328_818);
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    let data: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
    for len in [0, 1, 7, 8, 9, 15, 16, 17, 63, 64, 1000] {
        let mut reg = 0xFFFF_FFFFu32;
        for &b in &data[..len] {
            reg = (reg >> 8) ^ algo::checksum::CRC32B_TABLE[((reg ^ u32::from(b)) & 0xff) as usize];
        }
        assert_eq!(crc32(&data[..len]), !reg, "{len} bytes");
    }
}

#[test]
fn plain_hash_matches_general_path() {
    let mut out = [0u8; MAX_DIGEST_SIZE];
    for name in hash_algos() {
        let a = Algorithm::find(name.as_bytes()).unwrap();
        let dynamic = digest_of(a, &[b"hello"]);
        assert_eq!(
            Algorithm::find(name.to_ascii_uppercase().as_bytes()).map(Algorithm::name),
            Some(name)
        );
        let n = hash_plain(name.as_bytes(), b"hello", &mut out).expect(name);
        assert_eq!(&out[..n], &dynamic[..], "{name}");
    }
    assert_eq!(hash_plain(b"SHA256", b"", &mut out), Some(32));
    assert_eq!(hash_plain(b"Md5", b"", &mut out), Some(16));
    assert_eq!(hash_plain(b"nope", b"", &mut out), None);
}

#[test]
fn crc32_byte_order_quirk() {
    let d = |a: &str| {
        hash(a.as_bytes(), b"abc", &HashOptions::default())
            .unwrap()
            .hex()
    };
    assert_eq!(d("crc32"), "73bb8c64");
    assert_eq!(d("crc32b"), "352441c2");
    assert_eq!(d("crc32b"), format!("{:08x}", crc32(b"abc")));
    assert_eq!(d("joaat"), "ed131f5b");
}

#[test]
fn lookup_is_case_insensitive() {
    assert_eq!(
        Algorithm::find(b"SHA256").map(Algorithm::name),
        Some("sha256")
    );
    assert_eq!(
        Algorithm::find(b"Tiger192,3").map(Algorithm::digest_size),
        Some(24)
    );
    assert!(Algorithm::find(b"sha256 ").is_none());
    assert_eq!(
        Algorithm::find(b"snefru256").map(Algorithm::ops_name),
        Some("snefru")
    );
    assert_eq!(hash_algos().len(), 60);
    assert_eq!(hash_hmac_algos().len(), 44);
}

#[test]
fn error_messages() {
    let e = hash(b"foo", b"", &HashOptions::default()).unwrap_err();
    assert_eq!(e.class, ErrorClass::ValueError);
    assert_eq!(
        e.message_for("hash"),
        "hash(): Argument #1 ($algo) must be a valid hashing algorithm"
    );

    let e = HashContext::new(b"crc32", HASH_HMAC, b"k", &HashOptions::default()).unwrap_err();
    assert_eq!(
        e.message_for("hash_init"),
        "hash_init(): Argument #1 ($algo) must be a cryptographic hashing algorithm if HMAC is requested"
    );
    let e = HashContext::new(b"md5", HASH_HMAC, b"", &HashOptions::default()).unwrap_err();
    assert_eq!(
        e.message_for("hash_init"),
        "hash_init(): Argument #3 ($key) must not be empty when HMAC is requested"
    );
    for f in ["foo", "crc32", "xxh3", "murmur3a"] {
        let e = hash_hmac(f.as_bytes(), b"", b"k").unwrap_err();
        assert_eq!(
            e.message_for("hash_hmac"),
            "hash_hmac(): Argument #1 ($algo) must be a valid cryptographic hashing algorithm"
        );
    }
    assert!(hmac_context(b"crc32", b"k").is_err());

    let e = hash_hkdf(b"sha256", b"", 0, b"", b"").unwrap_err();
    assert_eq!(
        e.message_for("hash_hkdf"),
        "hash_hkdf(): Argument #2 ($key) must not be empty"
    );
    let e = hash_hkdf(b"sha256", b"k", -1, b"", b"").unwrap_err();
    assert_eq!(
        e.message_for("hash_hkdf"),
        "hash_hkdf(): Argument #3 ($length) must be greater than or equal to 0"
    );
    let e = hash_hkdf(b"sha1", b"x", 9999, b"", b"").unwrap_err();
    assert_eq!(
        e.message_for("hash_hkdf"),
        "hash_hkdf(): Argument #3 ($length) must be less than or equal to 5100"
    );
    assert_eq!(
        hash_hkdf(b"sha1", b"x", 5100, b"", b"").unwrap().len(),
        5100
    );

    let e = hash_pbkdf2(b"md5", b"p", b"s", 0, 0, false).unwrap_err();
    assert_eq!(
        e.message_for("hash_pbkdf2"),
        "hash_pbkdf2(): Argument #4 ($iterations) must be greater than 0"
    );
    let e = hash_pbkdf2(b"md5", b"p", b"s", 1, -1, false).unwrap_err();
    assert_eq!(
        e.message_for("hash_pbkdf2"),
        "hash_pbkdf2(): Argument #5 ($length) must be greater than or equal to 0"
    );
}

#[test]
fn pbkdf2_odd_lengths() {
    assert_eq!(
        hash_pbkdf2(b"sha256", b"p", b"s", 1, 3, false).unwrap(),
        b"372"
    );
    let raw = hash_pbkdf2(b"sha1", b"p", b"s", 2, 45, true).unwrap();
    assert_eq!(
        bin2hex(&raw),
        "ea4b66d4030c711fa7c569b86856f404c929ee0a3a54b9691e65644bf909acc30aa73b150d756208a7bb2c6a2a"
    );
    assert_eq!(
        hash_pbkdf2(b"sha1", b"p", b"s", 2, 45, false).unwrap(),
        b"ea4b66d4030c711fa7c569b86856f404c929ee0a3a54b"
    );
}

#[test]
fn seed_and_secret_options() {
    let non_int = HashOptions {
        seed: Some(SeedOption::NonInt),
        secret: None,
    };
    let d = hash(b"murmur3a", b"abc", &non_int).unwrap();
    assert_eq!(
        d.bytes,
        hash(b"murmur3a", b"abc", &HashOptions::default())
            .unwrap()
            .bytes
    );
    assert_eq!(
        d.diagnostics,
        vec![Diagnostic {
            level: DiagnosticLevel::Deprecated,
            message: "Passing a seed of a type other than int is deprecated because it is the same as setting the seed to 0".into()
        }]
    );
    let d = hash(b"xxh3", b"abc", &non_int).unwrap();
    assert_eq!(
        d.diagnostics[0].message,
        "Passing a seed of a type other than int is deprecated because it is ignored"
    );
    // Options are ignored by algorithms that take none.
    assert!(hash(b"md5", b"abc", &non_int)
        .unwrap()
        .diagnostics
        .is_empty());

    let both = HashOptions {
        seed: Some(SeedOption::Int(24)),
        secret: Some(SecretOption {
            bytes: vec![b'a'; 256],
            was_string: true,
        }),
    };
    let e = HashContext::new(b"xxh128", 0, b"", &both).unwrap_err();
    assert_eq!(e.class, ErrorClass::Error);
    assert_eq!(
        e.message,
        "xxh128: Only one of seed or secret is to be passed for initialization"
    );

    let e =
        HashContext::new(b"xxh3", 0, b"", &HashOptions::with_secret(vec![b'a'; 17])).unwrap_err();
    assert_eq!(
        e.message_for("hash_init"),
        "xxh3: Secret length must be >= 136 bytes, 17 bytes passed"
    );

    let long = HashOptions::with_secret(vec![b'a'; 300]);
    let d = hash(b"xxh3", b"Lorem", &long).unwrap();
    assert_eq!(d.diagnostics[0].level, DiagnosticLevel::Warning);
    assert_eq!(
        d.diagnostics[0].message,
        "xxh3: Secret content exceeding 256 bytes discarded"
    );
    assert_eq!(
        d.bytes,
        hash(
            b"xxh3",
            b"Lorem",
            &HashOptions::with_secret(vec![b'a'; 256])
        )
        .unwrap()
        .bytes
    );

    let converted = HashOptions {
        seed: None,
        secret: Some(SecretOption {
            bytes: vec![b'1'; 200],
            was_string: false,
        }),
    };
    let d = hash(b"xxh3", b"x", &converted).unwrap();
    assert!(d.diagnostics[0]
        .message
        .starts_with("Passing a secret of a type other than string"));
}

#[test]
fn context_lifecycle() {
    let mut ctx = HashContext::new(b"sha256", 0, b"", &HashOptions::default()).unwrap();
    ctx.update(b"ab").unwrap();
    let mut copy = ctx.try_clone().unwrap();
    ctx.update(b"c").unwrap();
    copy.update(b"c").unwrap();
    let a = ctx.finalize().unwrap();
    assert_eq!(a, copy.finalize().unwrap());
    assert_eq!(
        bin2hex(&a),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert!(ctx.is_finalized());
    let e = ctx.update(b"x").unwrap_err();
    assert_eq!(e.class, ErrorClass::TypeError);
    assert_eq!(
        e.message_for("hash_update"),
        "hash_update(): Argument #1 ($context) must be a valid, non-finalized HashContext"
    );
    assert!(ctx.finalize().is_err());
    let e = ctx.try_clone().unwrap_err();
    assert_eq!(
        (e.class, e.message.as_str()),
        (
            ErrorClass::ValueError,
            "Cannot clone a finalized HashContext"
        )
    );
    assert!(ctx.clone().is_finalized());
    assert_eq!(ctx.algo_name(), "sha256");
}

#[test]
fn hmac_with_long_key_via_context() {
    let key = vec![7u8; 200];
    let mut ctx = hmac_context(b"sha3-512", &key).unwrap();
    ctx.update(b"payload").unwrap();
    assert_eq!(
        ctx.finalize().unwrap(),
        hash_hmac(b"sha3-512", b"payload", &key).unwrap()
    );
}

#[test]
fn serialization_errors() {
    let ctx = HashContext::new(b"md5", HASH_HMAC, b"key", &HashOptions::default()).unwrap();
    assert_eq!(
        ctx.serialize().unwrap_err().message,
        "HashContext with HASH_HMAC option cannot be serialized"
    );
    let ctx = HashContext::new(b"xxh128", 0, b"", &HashOptions::default()).unwrap();
    let e = ctx.serialize().unwrap_err();
    assert_eq!(
        (e.class, e.message.as_str()),
        (
            ErrorClass::Exception,
            "HashContext for algorithm \"xxh128\" cannot be serialized"
        )
    );

    let mut ctx = HashContext::new(b"sha1", 0, b"", &HashOptions::default()).unwrap();
    ctx.update(b"I can't remember anything").unwrap();
    let s = ctx.serialize().unwrap();
    assert_eq!(s.algo, "sha1");
    assert_eq!(s.magic, SERIALIZE_MAGIC_SPEC);
    assert_eq!(s.state.len(), 8);
    let good = elems(&s.state);

    // "serialization internals wrong": element 6 is a string -> code -1024.
    let mut bad = good.clone();
    bad[6] = StateElem::Bytes(b"");
    let lookup = |j: usize| bad.get(j).copied();
    let e = HashContext::unserialize(b"sha1", 0, 2, Some(&lookup)).unwrap_err();
    assert_eq!(
        e.message,
        "Incomplete or ill-formed serialization data (\"sha1\" code -1024)"
    );

    let lookup = |j: usize| good.get(j).copied();
    // Bad magic number.
    let e = HashContext::unserialize(b"sha1", 0, 0, Some(&lookup)).unwrap_err();
    assert_eq!(
        e.message,
        "Incomplete or ill-formed serialization data (\"sha1\" code -1)"
    );
    // State is not an array.
    let e = HashContext::unserialize(b"sha1", 0, 2, None).unwrap_err();
    assert_eq!(
        e.message,
        "Incomplete or ill-formed serialization data (\"sha1\" code -1)"
    );
    let e = HashContext::unserialize(b"xxx1", 0, 2, Some(&lookup)).unwrap_err();
    assert_eq!(e.message, "Unknown hash algorithm");
    let e = HashContext::unserialize(b"sha1", 1, 2, Some(&lookup)).unwrap_err();
    assert_eq!(
        e.message,
        "HashContext with HASH_HMAC option cannot be serialized"
    );
    let e = HashContext::unserialize(b"xxh3", 0, 2, Some(&lookup)).unwrap_err();
    assert_eq!(
        e.message,
        "Incomplete or ill-formed serialization data (\"xxh3\" code -1)"
    );

    let mut back = HashContext::unserialize(b"SHA1", 0, 2, Some(&lookup)).unwrap();
    assert_eq!(
        bin2hex(&back.finalize().unwrap()),
        "29f62a228f726cd728efa7a0ac6a2aba318baf15"
    );
}

#[test]
fn unserialize_validation_failure() {
    // xxh32 with memsize >= 16 is rejected (xxhash_unserialize_memsize.phpt).
    let ctx = HashContext::new(b"xxh32", 0, b"", &HashOptions::default()).unwrap();
    let s = ctx.serialize().unwrap();
    let mut e = elems(&s.state);
    e[10] = StateElem::Int(16);
    let lookup = |j: usize| e.get(j).copied();
    let err = HashContext::unserialize(b"xxh32", 0, 2, Some(&lookup)).unwrap_err();
    assert_eq!(
        err.message,
        "Incomplete or ill-formed serialization data (\"xxh32\" code -2000)"
    );

    // sha3 uses the Keccak magic.
    let ctx = HashContext::new(b"sha3-256", 0, b"", &HashOptions::default()).unwrap();
    let s = ctx.serialize().unwrap();
    assert_eq!(s.magic, 100);
    let e = elems(&s.state);
    let lookup = |j: usize| e.get(j).copied();
    assert!(HashContext::unserialize(b"sha3-256", 0, 2, Some(&lookup)).is_err());
    assert!(HashContext::unserialize(b"sha3-256", 0, 100, Some(&lookup)).is_ok());
}

#[test]
fn mhash_helpers() {
    let md5 = mhash(1, b"x", None).unwrap().unwrap();
    assert_eq!(bin2hex(&md5), "9dd4e461268c8034f5c8564e155c67a6");
    let mac = mhash(2, b"x", Some(b"k")).unwrap().unwrap();
    assert_eq!(bin2hex(&mac), "cb00131fcec602a8fc84413a2a70154d8c06a0d2");
    assert_eq!(mhash(4, b"x", None).unwrap(), None);
    assert_eq!(mhash(99, b"x", None).unwrap(), None);
    let key = mhash_keygen_s2k(2, b"pw", b"saltsalty", 50)
        .unwrap()
        .unwrap();
    assert_eq!(
        bin2hex(&key),
        "68778c5d46180727d701e54bafa1597852164d86ba0a266e25b7be070811097e9576d336572b036eade06f0dd73c7c642010"
    );
    assert_eq!(mhash_get_hash_name(7), Some("TIGER"));
    assert_eq!(mhash_get_block_size(7), Some(24));
    assert_eq!(mhash_count(), 41);
    assert_eq!(mhash_constants().len(), 39);
    let e = mhash_keygen_s2k(2, b"", b"", 0).unwrap_err();
    assert_eq!(
        e.message_for("mhash_keygen_s2k"),
        "mhash_keygen_s2k(): Argument #4 ($length) must be a greater than 0"
    );
}

#[test]
fn pbkdf2_huge_length_does_not_panic() {
    let size = hash_pbkdf2_alloc_size(b"sha256", i64::MAX, true).unwrap();
    assert_eq!(
        size,
        (usize::try_from(i64::MAX).unwrap() - 1) / 32 * 32 + 32
    );
    let e = hash_pbkdf2(b"sha256", b"p", b"s", 1, i64::MAX, true).unwrap_err();
    assert_eq!(e.out_of_memory, Some(size));
    assert_eq!(e.class, ErrorClass::Error);
    let e = hash_pbkdf2(b"md5", b"p", b"s", 1, i64::MAX - 1, false).unwrap_err();
    assert!(e.out_of_memory.is_some());
    assert_eq!(hash_pbkdf2_alloc_size(b"sha1", 0, false), Some(20));
    assert_eq!(hash_pbkdf2_alloc_size(b"crc32", 10, true), None);
    assert_eq!(hash_pbkdf2_alloc_size(b"sha1", -1, true), None);
}

#[test]
fn diagnostics_survive_error_path() {
    let opts = HashOptions {
        seed: None,
        secret: Some(SecretOption {
            bytes: b"short".to_vec(),
            was_string: false,
        }),
    };
    let e = HashContext::new(b"xxh3", 0, b"", &opts).unwrap_err();
    assert_eq!(
        e.message,
        "xxh3: Secret length must be >= 136 bytes, 5 bytes passed"
    );
    assert_eq!(e.diagnostics.len(), 1);
    assert_eq!(e.diagnostics[0].level, DiagnosticLevel::Deprecated);
    assert!(e.diagnostics[0]
        .message
        .starts_with("Passing a secret of a type other than string"));
    let e = hash(b"xxh128", b"x", &opts).unwrap_err();
    assert_eq!(e.diagnostics.len(), 1);
    // Errors without preceding diagnostics carry none.
    let e = HashContext::new(
        b"xxh3",
        0,
        b"",
        &HashOptions::with_secret(b"short".to_vec()),
    )
    .unwrap_err();
    assert!(e.diagnostics.is_empty());
}

/// md5 over every block boundary (the unrolled steps), in one call and
/// fed in pieces of 1 and 7 bytes, and bin2hex's digits
/// (`/usr/bin/php8.5 -n`: `md5()` of `chr(($i * 7 + 3) & 255)` for
/// `$i < n`).
#[test]
fn md5_block_boundaries() {
    use crate::algo::HashState;
    let cases: [(usize, &str); 12] = [
        (0, "d41d8cd98f00b204e9800998ecf8427e"),
        (1, "8666683506aacd900bbd5a74ac4edf68"),
        (3, "c9aee4810523ef8658121b8d492c6b41"),
        (55, "52c0e574e1198de5fe3f8f11440dcb1b"),
        (56, "46c9907fc908ee68b1e7b8e71286a518"),
        (63, "a62f6d59e837867693f042f5b8f5a236"),
        (64, "7160b8fb5e9e4023d549c3971fbaeead"),
        (65, "70bd662e7aefbda85a0f7244167b7897"),
        (119, "e84905d4214f4d1ca56c2cdcc152b143"),
        (120, "e3eb5a6c8669ea01a8c185b8abc8a5dc"),
        (128, "10b2da1a82f16d99a81a7203fe9f02cb"),
        (1000, "10046f077f2082ac19676b8079f1cb1a"),
    ];
    for (n, want) in cases {
        #[allow(clippy::cast_possible_truncation)]
        let data: Vec<u8> = (0..n).map(|i| ((i * 7 + 3) & 255) as u8).collect();
        assert_eq!(bin2hex(&md5(&data)), want, "md5 of {n} bytes");
        for piece in [1, 7] {
            let mut st = crate::algo::md::Md5::new();
            for p in data.chunks(piece) {
                st.update(p);
            }
            let mut out = [0u8; 16];
            st.finish(&mut out);
            assert_eq!(bin2hex(&out), want, "md5 of {n} bytes in pieces of {piece}");
        }
    }
    assert_eq!(bin2hex(b"\x00\x0f\xf0\xff\xa5"), "000ff0ffa5");
    assert_eq!(bin2hex(b""), "");
}

/// Verifies `hash_plain` against dynamic `HashState` across all 60 algorithms,
/// varied input sizes (empty, short, padding boundaries, multi-block), and
/// case-insensitive names.
#[test]
fn hash_plain_matches_dynamic_all_algos_and_cases() {
    let mut out = [0u8; MAX_DIGEST_SIZE];
    #[allow(clippy::cast_possible_truncation)]
    let big: Vec<u8> = (0..512usize).map(|i| ((i * 13 + 5) & 0xff) as u8).collect();
    for len in [0, 1, 7, 55, 56, 63, 64, 65, 119, 120, 127, 128, 129, 512] {
        let data = &big[..len];
        for name in hash_algos() {
            let a = Algorithm::find(name.as_bytes()).unwrap();
            let dynamic = digest_of(a, &[data]);
            let n = hash_plain(name.as_bytes(), data, &mut out).expect(name);
            assert_eq!(&out[..n], &dynamic[..], "{name} len={len}");
        }
    }
    for (mixed, canonical) in [
        ("MD5", "md5"),
        ("Md5", "md5"),
        ("SHA1", "sha1"),
        ("SHA224", "sha224"),
        ("SHA256", "sha256"),
        ("Sha384", "sha384"),
        ("SHA512", "sha512"),
        ("SHA512/224", "sha512/224"),
        ("Sha512/256", "sha512/256"),
        ("CRC32", "crc32"),
        ("CRC32B", "crc32b"),
        ("Crc32c", "crc32c"),
        ("XXH32", "xxh32"),
        ("XXH64", "xxh64"),
        ("XXH3", "xxh3"),
        ("Xxh128", "xxh128"),
        ("FNV1A32", "fnv1a32"),
        ("Fnv1a64", "fnv1a64"),
    ] {
        let a = Algorithm::find(canonical.as_bytes()).unwrap();
        let dynamic = digest_of(a, &[&big[..137]]);
        let n = hash_plain(mixed.as_bytes(), &big[..137], &mut out).unwrap();
        assert_eq!(&out[..n], &dynamic[..], "{mixed}");
    }
    assert_eq!(hash_plain(b"unknown-algo", b"abc", &mut out), None);
}

/// Verifies `hmac_plain` against `hmac_raw_dynamic` across all 44 cryptographic
/// algorithms, case-insensitive names, and strictly rejects all 16
/// non-cryptographic algorithms and unknown names.
#[test]
fn hmac_plain_matches_dynamic_and_rejects_non_crypto() {
    let mut out = [0u8; MAX_DIGEST_SIZE];
    let keys: [&[u8]; 3] = [b"", b"secret", &[0xABu8; 160]];
    for name in hash_hmac_algos() {
        let a = Algorithm::find(name.as_bytes()).unwrap();
        for key in keys {
            let dynamic = hmac_raw_dynamic(a, key, b"message payload");
            let n = hmac_plain(name.as_bytes(), b"message payload", key, &mut out).expect(name);
            assert_eq!(&out[..n], &dynamic[..], "{name} key_len={}", key.len());
            assert_eq!(
                hash_hmac(name.as_bytes(), b"message payload", key).unwrap(),
                dynamic,
                "hash_hmac {name} key_len={}",
                key.len()
            );
        }
        // Uppercase lookup also matches.
        let upper = name.to_ascii_uppercase();
        let dynamic = hmac_raw_dynamic(a, b"key", b"data");
        let n = hmac_plain(upper.as_bytes(), b"data", b"key", &mut out).expect(&upper);
        assert_eq!(&out[..n], &dynamic[..], "{upper}");
    }
    // Mixed-case hot crypto names.
    for mixed in [
        "Md5",
        "Sha1",
        "SHA224",
        "SHA256",
        "Sha384",
        "SHA512",
        "Sha512/224",
        "SHA512/256",
    ] {
        let a = find_crypto(mixed.as_bytes()).unwrap();
        let dynamic = hmac_raw_dynamic(a, b"k", b"v");
        let n = hmac_plain(mixed.as_bytes(), b"v", b"k", &mut out).unwrap();
        assert_eq!(&out[..n], &dynamic[..], "{mixed}");
    }
    // Every non-cryptographic algorithm MUST return `None`.
    let mut non_crypto_count = 0usize;
    for a in Algorithm::all() {
        if !a.is_crypto() {
            non_crypto_count += 1;
            assert_eq!(
                hmac_plain(a.name().as_bytes(), b"data", b"key", &mut out),
                None,
                "non-crypto {} must be rejected",
                a.name()
            );
            let upper = a.name().to_ascii_uppercase();
            assert_eq!(
                hmac_plain(upper.as_bytes(), b"data", b"key", &mut out),
                None,
                "non-crypto {upper} must be rejected"
            );
        }
    }
    assert_eq!(non_crypto_count, 16);
    assert_eq!(hmac_plain(b"nonexistent", b"data", b"key", &mut out), None);
}

/// Verifies `hmac_plain` across every key length `0..=200` (explicitly hitting
/// block-size and padding boundaries `55, 56, 63, 64, 65, 119, 120, 127, 128,
/// 129`) against `hmac_raw_dynamic` for every stack-monomorphic crypto algo.
#[test]
fn hmac_plain_key_length_boundaries() {
    let mut out = [0u8; MAX_DIGEST_SIZE];
    #[allow(clippy::cast_possible_truncation)]
    let key_buf: Vec<u8> = (0..=200usize)
        .map(|i| ((i * 29 + 11) & 0xff) as u8)
        .collect();
    let algos = [
        "md5",
        "sha1",
        "sha224",
        "sha256",
        "sha384",
        "sha512",
        "sha512/224",
        "sha512/256",
    ];
    for name in algos {
        let a = Algorithm::find(name.as_bytes()).unwrap();
        for key_len in 0..=200 {
            let key = &key_buf[..key_len];
            let dynamic = hmac_raw_dynamic(a, key, b"The quick brown fox jumps over the lazy dog");
            let n = hmac_plain(
                name.as_bytes(),
                b"The quick brown fox jumps over the lazy dog",
                key,
                &mut out,
            )
            .expect(name);
            assert_eq!(&out[..n], &dynamic[..], "{name} key_len={key_len}");
        }
    }
}

/// Verifies pre-hashed stack `pbkdf2_stack` (reached via `hash_pbkdf2`) matches
/// `pbkdf2_dynamic` across hot crypto algorithms, password lengths around
/// block boundaries, salt lengths, iteration counts, and binary/hex outputs.
#[test]
fn pbkdf2_stack_matches_dynamic() {
    let passwords: [&[u8]; 5] = [b"", b"password", &[b'p'; 64], &[b'q'; 65], &[b'r'; 129]];
    let salts: [&[u8]; 3] = [b"", b"salt", &[b's'; 70]];
    let algos = [
        "md5",
        "sha1",
        "sha224",
        "sha256",
        "sha384",
        "sha512",
        "sha512/224",
        "sha512/256",
    ];
    for name in algos {
        let a = Algorithm::find(name.as_bytes()).unwrap();
        for &password in &passwords {
            for &salt in &salts {
                for (iterations, length, binary) in [
                    (1, 0, true),
                    (1, 0, false),
                    (3, 3, false),
                    (5, 45, true),
                    (5, 45, false),
                    (12, 80, true),
                ] {
                    let got =
                        hash_pbkdf2(name.as_bytes(), password, salt, iterations, length, binary)
                            .unwrap();
                    let (out_len, digest_len, result_size) =
                        pbkdf2_sizes(a, length, binary).unwrap();
                    let loops = result_size / a.digest_size();
                    let mut dyn_res = Vec::with_capacity(result_size);
                    pbkdf2_dynamic(a, password, salt, iterations, loops, &mut dyn_res);
                    let expected = if binary {
                        dyn_res.truncate(out_len);
                        dyn_res
                    } else {
                        let mut hex = bin2hex(&dyn_res[..digest_len]).into_bytes();
                        hex.truncate(out_len);
                        hex
                    };
                    assert_eq!(
                        got,
                        expected,
                        "{name} pw_len={} salt_len={} it={iterations} len={length} bin={binary}",
                        password.len(),
                        salt.len()
                    );
                }
            }
        }
        // Case-insensitive lookup also takes the stack path.
        let upper = name.to_ascii_uppercase();
        assert_eq!(
            hash_pbkdf2(upper.as_bytes(), b"pw", b"salt", 4, 32, true).unwrap(),
            hash_pbkdf2(name.as_bytes(), b"pw", b"salt", 4, 32, true).unwrap(),
            "{upper}"
        );
    }
}

/// Verifies pre-hashed stack `hkdf_stack` (reached via `hash_hkdf`) matches
/// `hkdf_dynamic` across hot crypto algorithms, salt/info combinations, and
/// multi-round output lengths.
#[test]
fn hkdf_stack_matches_dynamic() {
    let salts: [&[u8]; 5] = [b"", b"salt", &[0x55u8; 64], &[0xAAu8; 65], &[0xCCu8; 129]];
    let infos: [&[u8]; 2] = [b"", b"hkdf-context-info"];
    let algos = [
        "md5",
        "sha1",
        "sha224",
        "sha256",
        "sha384",
        "sha512",
        "sha512/224",
        "sha512/256",
    ];
    for name in algos {
        let a = Algorithm::find(name.as_bytes()).unwrap();
        for &salt in &salts {
            for &info in &infos {
                for length in [0i64, 1, 16, 20, 32, 48, 64, 100, 255] {
                    let got =
                        hash_hkdf(name.as_bytes(), b"ikm-material", length, info, salt).unwrap();
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let resolved = if length == 0 {
                        a.digest_size()
                    } else {
                        length as usize
                    };
                    let expected = hkdf_dynamic(a, b"ikm-material", resolved, info, salt);
                    assert_eq!(
                        got,
                        expected,
                        "{name} salt_len={} info_len={} len={length}",
                        salt.len(),
                        info.len()
                    );
                }
            }
        }
        let upper = name.to_ascii_uppercase();
        assert_eq!(
            hash_hkdf(upper.as_bytes(), b"ikm", 42, b"info", b"salt").unwrap(),
            hash_hkdf(name.as_bytes(), b"ikm", 42, b"info", b"salt").unwrap(),
            "{upper}"
        );
    }
}

/// Verifies `bin2hex_into` (SSSE3 + LUT) matches the portable LUT across all
/// lengths `0..=128` and every byte value `0x00..=0xFF`.
#[test]
fn bin2hex_fast_matches_lut() {
    let all_bytes: Vec<u8> = (0..=255u8).collect();
    let mut got = vec![0u8; all_bytes.len() * 2];
    let mut want = vec![0u8; all_bytes.len() * 2];
    bin2hex_into(&all_bytes, &mut got);
    bin2hex_lut(&all_bytes, &mut want);
    assert_eq!(got, want);

    for len in 0..=128 {
        let src = &all_bytes[..len];
        let mut g = vec![0u8; len * 2];
        let mut w = vec![0u8; len * 2];
        bin2hex_into(src, &mut g);
        bin2hex_lut(src, &mut w);
        assert_eq!(g, w, "len={len}");
        assert_eq!(bin2hex(src).as_bytes(), &w[..], "bin2hex len={len}");
    }
}
