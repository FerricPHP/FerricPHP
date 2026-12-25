# TODO — FerricPHP (entire project)

The single priority-ordered work queue for the entire project, listing only unfinished work (completed items are deleted rather than ticked; finished work lives in git history). Companion docs: **`FEATURE_GAP.md`** is the factual per-area completion scorecard (`%` pass rates and status, refreshed from PHPT runs by `scripts/update_feature_gap.py`), and **`ALIGNING_DATA.md`** is the VM architecture specification, C-layout reference, and WordPress/MediaWiki profiling log that feeds the performance work below.

Status: [ ] open · [~] in progress · [-] blocked/awaiting.
Last updated 18 Dec 2026.

## F. Replacing the C libraries with Rust (owner, 24 Dec 2026: the current work)

C libraries are a liability: null pointers, buffer overflows, memory safety unknown. Each one
below is replaced by Rust code covering only what PHP can reach through it (the paths our
crates call), not the whole library.

Rule: each library gets 2 hours, timed. At the 2-hour mark, estimate its % done as
done ÷ (done + remaining). Under 20%: mark it "not working: too complex", keep what was
written, move to the next. 20% or more: keep working on it until it is bare minimum viable
(the extension runs on the Rust code for PHP's used paths and its tests pass), then move on.

Owner, 25 Dec 21:09: instead of one task for 2 hours, then the next for 2 hours, six tasks now
run concurrently for 8 hours (25 Dec 21:08 to 26 Dec 05:08), one agent each in its own worktree:
rows 12, 13 and 14 (libxml2/libxslt, PCRE2, ICU), and the bzip2 memory accounting and the two
libsodium SIMD tasks (rows 8 and 9). They share 16 CPUs (owner, 21:11): 4 for row 12, 3 each for
rows 13 and 14, 2 each for the other three. The rule above is applied to each row at the end
of the 8 hours. At 22:45 the disk filled and stopped three of the agents; at 23:16 the five
agents resumed, and a sixth started on row 15, OpenSSL on existing Rust crates (owner,
23:14: "find more to run"). At 23:55 the libsodium agent finished and row 16, Oniguruma on
ferroni, took its place. The CPUs are now 4 for row 12, 3 each for rows 13 and 14, and
2 each for the bzip2, OpenSSL and Oniguruma agents.

Order: first the libraries `php` loads at every start, then the ones it loads on first use.
Row 12, a second attempt at libxml2 and libxslt, comes after libmagic. Row 11, libgd, started early alongside libmagic, with agents (owner, 25 Dec). Rows 13 and 14, second attempts at PCRE2 and ICU on existing Rust reimplementations, run alongside row 12, one agent each (owner, 25 Dec).
liblzma has no row: only libxml2 and libxslt load it.

| # | Library | Used by | Status | Started | Check at 2 h |
|---|---|---|---|---|---|
| 1 | libxml2 (and libxslt, which works on libxml2's trees) | php-libxml, php-dom, php-xsl, php-simplexml, php-xmlreader, php-soap | not working: too complex. About 3% at the check: about 4,400 of the roughly 200,000 C lines PHP reaches (libxml2 about 169,000, libxslt about 30,000) are in safe Rust in `crates/php-libxml/src/port/` (uri.c; xmlstring.c's UTF-8 helpers; chvalid.c; tree.c's name checks, QName splitting, node paths, namespace list and search, text content, attribute lookups and xml:base; xmlEncodeEntitiesReentrant; xmlParseCharEncoding; htmlGetMetaEncoding), each checked against libxml2 by an oracle test, and the extensions call them. What is left cannot move one function at a time: the parser, XPath, the schema and RelaxNG validators, the serializer, XMLReader, XMLWriter and libxslt all build or walk libxml2's C tree structs, so replacing them means a Rust XML tree that all of them use | 24 Dec 16:13 (worked 16:13–17:08, 25 Dec 04:09–04:15 and 09:50–10:49; the clock stops while the session is down) | 25 Dec 10:49: about 3% |
| 2 | ICU | php-intl (and libxml2, libxslt) | not working: too complex. About 4% at the check: about 13,000 of the roughly 300,000 C++ lines PHP reaches, plus their data, are in safe Rust in `crates/php-intl/src/`: Unicode normalization (`norm/`), IDNA and punycode (`idna/`), grapheme cluster breaks (`brk.rs`), the message pattern parser (`msgpattern.rs`), every IntlChar method (`uprops/`: binary and enumerated properties, predicates, mappings and case folding, digits, numeric values, ages, FC_NFKC closures, property and value names, character names), the error code names (`error_names.rs`) and grapheme_strpos()'s grapheme counting. Each is checked against ICU by tests, and the extensions call them. What is left needs ICU's CLDR locale data and its large engines: collation and string search (Collator, grapheme_strpos()), number, date, message, list and relative-date formatting, plural rules, calendars and time zones, dictionary-based word, line and sentence breaks, Transliterator, Spoofchecker, UConverter's charsets, resource bundles and locale display names | 25 Dec 10:49 (worked 10:49–12:31) | 25 Dec 12:31, 18 minutes early, when nothing left fitted in them: about 4% |
| 3 | PCRE2 | php-pcre | not working: too complex. About 1% at the check: about 800 of the roughly 114,000 C lines PHP reaches (PCRE2 about 64,000, its sljit JIT compiler about 50,000) are in safe Rust in `crates/php-pcre/src/`: the error message texts (`error_texts.rs`, the linked 10.42's), the locale character tables (`tables.rs`, `pcre2_maketables`) and the UTF-8 checks of `/u` patterns and, before JIT matching, of subjects (`valid_utf.rs`), each checked against libpcre2 by tests. What is left is the engine, which cannot move one function at a time: the pattern compiler (`pcre2_compile`, auto-possessification, study), the interpreter (`pcre2_match`), the JIT compiler and sljit, and the Unicode tables they share. Without JIT the subject check stays in C: there `PCRE2_NO_UTF_CHECK` would also move the point where lookbehinds and `\b` stop | 25 Dec 12:31 (worked 12:31–12:54, less 4 minutes on the ccache crash) | 25 Dec 12:54, 101 minutes early, when nothing left fitted in them: about 1% |
| 4 | Oniguruma | php-mbstring (`mb_ereg*`) | not working: too complex. About 7% of the work at the check. By C lines it is about 49,000 of the roughly 78,000 PHP reaches (63%), but 41,000 of those are Unicode tables (`unicode_property_data.c`, the case-fold data and lookups) that generators dumped through the library; the engine left is about 25,000 lines of dense code, about 27 hours. In safe Rust in `crates/php-mbstring/src/onig_*.rs`, each checked against libonig by tests and used by the engine: the error texts (`regerror.c`), the syntax tables, all 28 encodings `mb_regex_encoding()` selects (the ISO-8859 family, KOI8-R, ASCII, EUC-JP, Shift_JIS, Big5, EUC-KR, EUC-CN, EUC-TW, UTF-8, UTF-16 and UTF-32) with `regenc.c`'s helpers, and `unicode.c`'s ctypes, property names and case folding over its data, so no encoding callback runs C. What is left cannot move one function at a time: the parser, compiler and matcher (`regparse.c`, `regcomp.c`, `regexec.c`) share the node trees and bytecode, and the grapheme-cluster and word breaks (`\X`, `\y`) and `st.c` are called only from them | 25 Dec 12:54 (worked 12:54–13:52) | 25 Dec 13:52, 62 minutes early, when nothing left fitted in them: about 7% |
| 5 | SQLite | php-sqlite | bare minimum viable: the C library is gone. ext/sqlite3 and ext/pdo_sqlite run on Turso (`turso_core` 0.9, MIT), an in-process reimplementation of SQLite in Rust, through `crates/php-sqlite/src/ffi.rs`, which keeps the interface the rest of the crate used and reproduces SQLite's result codes, error texts, statement states, `%q` quoting, URI filenames, shared cache, busy and locked rules, functions, aggregates, collations, blobs and backups on top of it. 329 of the 340 tests that passed on libsqlite3 pass. The 10 left (in `phpt-baseline.txt`) need the engine itself to change: the authorizer is called once per statement from the parsed SQL, not with each column's `SQLITE_READ` or the schema-table writes of `DROP TABLE` (2 tests); `EXPLAIN` lists Turso's opcodes, not SQLite's (2); a collation is called a different number of times (2); text that is not UTF-8 becomes U+FFFD (2); an application collation is not found in a compound `SELECT`'s `ORDER BY` (1); a schema lock reads "database table is locked" (1). `loadExtension()` always fails, as SQLite C extensions cannot load into Turso. `sqlite3.defensive` has nothing to lock. `SQLite3::version()` reports 3.50.4 | 25 Dec 13:52 (worked 13:52–14:35) | 25 Dec 14:35, 77 minutes early: bare minimum viable |
| 6 | OpenSSL | php-openssl, php-ext-openssl, php-cli, php-ftp, php-mysqlnd | not working: too complex. About 10% at the check: about 33,500 of the roughly 313,000 C lines PHP reaches in libcrypto, libssl and the default provider are replaced by safe Rust in `crates/php-openssl/src/evp/`, each checked against libcrypto by oracle tests and used by the extension: every cipher of the default provider (AES, ARIA, Camellia, SM4 and triple DES in ECB, CBC, CFB, OFB and CTR; CBC-CTS, GCM, CCM, OCB, SIV, XTS, AES key wrap, CBC-HMAC-SHA1/SHA256, ChaCha20, ChaCha20-Poly1305, DES3-WRAP and NULL) with the EVP layer's name lookup, init, ctrls, update, final and error queue; the digests and their name tables; HMAC and PBKDF2; random bytes from getrandom(2); `EVP_CIPHER_CTX_rand_key` and the cipher half of `EVP_SealInit`/`EVP_OpenInit`. The block-cipher and hash cores are RustCrypto crates; the modes, providers and EVP behaviour are ports. `openssl_encrypt()`, `openssl_decrypt()`, `openssl_digest()`, `openssl_pbkdf2()`, `openssl_random_pseudo_bytes()`, the cipher and digest listings, `openssl_x509_fingerprint()` and the TLS `peer_fingerprint` check run on them, and the ciphers of `openssl_seal()`/`openssl_open()`. What is left cannot move one function at a time: keys (RSA, DSA, DH, EC, X25519 and Ed25519: generation, PEM and DER import and export, sign, verify, encrypt, derive) on libcrypto's bignum and EC code, ASN.1 and X.509 (certificates, CSRs, extensions, verification against stores), PEM, PKCS#7, CMS, PKCS#12 and SPKI, which share libcrypto's ASN.1 templates and key structures, and TLS (libssl, used by the stream layer, ftp and mysqlnd) | 25 Dec 14:35 (worked 14:35–15:58) | 25 Dec 15:58, 37 minutes early, when nothing left fitted in them: about 10% |
| 7 | zlib | php-zlib (and libxml2, libpng, libzip, libmagic, libcurl) | bare minimum viable: the C library is gone from ext/zlib. It runs on a safe Rust port of zlib 1.3 in `crates/php-zlib/src/zlib/` (deflate.c, trees.c, inflate.c, inffast.c, inftrees.c, adler32.c, crc32.c and zutil.c's error texts): deflate at every level, strategy, window and memory level, with `deflateParams()`, dictionaries and every flush mode; inflate of raw, zlib, gzip and auto-detected streams, with dictionaries; and the checksums. Oracle tests run each call through the system libz as well (a test-only dependency) and compare output, return codes, counters, checksums and messages byte for byte, including streaming with random buffer sizes, flushes and parameter changes, and corrupt input. The ext/zlib, ext/phar and ext/soap PHPT tests pass as before. Deflate takes fewer instructions than C at levels 2 to 9 (1% more at level 1), and inflate fewer. libz.so itself still loads: libxml2 links it, and libpng, libzip, libmagic and libcurl when they load | 25 Dec 15:58 (worked 15:58–17:00) | 25 Dec 17:00, 58 minutes early: bare minimum viable |
| 8 | bzip2 | php-bz2, php-phar | bare minimum viable: the C library is gone. ext/bz2 and phar run on a safe Rust port of bzip2 1.0.8 in `crates/php-bz2/src/bzip2/` (blocksort.c, compress.c, decompress.c, huffman.c, the stream layer of bzlib.c, crctable.c and randtable.c): the main and fallback block sorts with the work factor budget, Huffman coding, run/flush/finish, and the fast and small decompressors with randomised blocks. Oracle tests run each call through the system libbz2 as well (a test-only dependency) and compare output, return codes and byte counts, including block sizes 1 to 9, work factors 0 to 250, streaming with random buffer sizes and flushes, and corrupt input; the 8 GiB output of ext/bz2's gh20807 input matched C chunk by chunk. The ext/bz2 and ext/phar PHPT tests pass as before; libbz2.so no longer loads. Instructions against the system libbz2: decompression 0.91 to 1.10 times, compression 1.11 to 1.22 times (the block sort: its comparisons must stay C's, since they set the order of equal rotations and the work factor budget, and what is left is bounds checks). memory_get_usage() and the peak follow C's at every step of a bzip2.* filter and a bzopen()/compress.bzip2:// stream: the compress and decompress states have C's sizes (55,768 and 64,144 bytes) and C's arrays in C's order, the filters, buckets and BZFILE allocate as C's do. The rest followed by 26 Dec 00:12: php-phar compresses and decompresses through the zlib.* and bzip2.* filters as C does ("BZh4"), bzcompress()/bzdecompress() allocate as C does, stream filters, buckets and the read buffer allocate as C's do (zlib.inflate and zlib.deflate appends cost exactly C's), realloc peaks follow zend_mm, and a huge block holds master's 32-byte zend_mm_huge_list node. Left, with the same agent: a plain-file fopen() keeps 240 bytes more than C (C keeps php_stream 256 in master, php_stdio_stream_data 192, zend_resource 32 and the path; ours keeps 7 blocks, 40 bytes of them in php-runtime's Resource), and `$s .= $t` grows a string to 1.5× (below 2 MiB) where C's zend_string_extend reallocs to the exact size and lets zend_mm absorb it, so memory_get_usage() after one short append differs from C's 0 at every size (64 bytes at 100, 569,344 at 1,000,000); the release acceptance check of the zlib.* filter changes is still to run. Not with the agent (owner's call, 2–4 h, a hot path): strings of 1–7 bytes live inside the ZStr handle (php-runtime's INLINE_SHORT) and allocate nothing, where C's take a 32-byte block, so `$u = 'c'; $u .= 'x';` costs C 32 bytes and us 0, then +40 at 8 bytes; matching it means charging inline strings C's block or turning them off, either with a cost on every short string | 25 Dec 16:47 (worked 16:47–17:36) | 25 Dec 17:15, 92 minutes early: bare minimum viable; instruction counts brought down by 17:36 |
| 9 | libsodium | php-sodium | bare minimum viable: the C library is gone. ext/sodium and the argon2 `password_hash()` backend run on a safe Rust port of libsodium 1.0.18 in `crates/php-sodium/src/sodium/`: `sodium/utils.c` and `codecs.c`; ChaCha20 (original and IETF), HChaCha20, XChaCha20, Salsa20, HSalsa20 and XSalsa20; Poly1305 (donna); the ChaCha20-Poly1305, XChaCha20-Poly1305 and AES-256-GCM AEADs; secretbox, box and sealed boxes; SipHash-2-4; HMAC-SHA-256/512/512-256; the Ed25519, X25519 and ristretto255 ref10 code with its tables, and Ed25519 signatures; BLAKE2b with generichash (its 384-byte state string in libsodium's layout) and kdf; secretstream (the 52-byte state); Argon2i/Argon2id and scrypt with their string formats; randombytes over getrandom(2). SHA-2, the AES block cipher and GHASH come from RustCrypto crates. Each primitive passes its published test vectors (RFC 7748, 7914, 8032, 8439, 4231, 7693, the Argon2 reference); the ext/sodium and password PHPT tests pass, and the oracle replay against PHP 8.5 matches. The work areas of Argon2 and scrypt stay outside `memory_limit` and the peak, as C's mmap() ones do. libsodium.so no longer loads. Speed (release build, user-space instructions against libsodium 1.0.18, same output), with the SIMD kernels libsodium picks at run time ported as `std::arch` code (AVX2/SSSE3 BLAKE2b and Argon2, AVX2/SSSE3 ChaCha20, AVX2/SSE2 Salsa20, SSE2 Poly1305): generichash 1.00× (16 MiB), Argon2id 0.96× (t=3, 64 MiB), XChaCha20-Poly1305 0.93×, secretbox 0.96×, box's symmetric part 0.96× (16 MiB each; 64 B and 1 KiB messages at or below C too), Ed25519 sign+verify 1.08×, ristretto255 0.98×. AES-256-GCM on AES-NI with PCLMULQDQ (libsodium's aesni code): 0.85× encrypting and 0.87× decrypting 1 MiB, 0.58× on short messages; scrypt on libsodium's SSE2 Salsa20/8: 0.74× with AVX, 0.95× SSE2 only (interactive limits); X25519 on an AVX2 ladder: scalarmult 0.93×, scalarmult_base 0.62×, box 0.94× (25 Dec 23:45) | 25 Dec 17:39 (worked 17:39–18:20) | |
| 10 | libmagic | php-fileinfo | bare minimum viable: the C library is gone. ext/fileinfo runs on a safe Rust port of php-src master's libmagic 5.48 in `crates/php-fileinfo/src/libmagic/` (magic.c, apprentice.c, softmagic.c, ascmagic.c, encoding.c, funcs.c, print.c with cdf_time.c, is_csv.c, is_json.c, is_simh.c, is_tar.c, der.c, cdf.c, readcdf.c, buffer.c, and php_libmagic.c's PCRE glue; about 10,300 Rust lines for about 16,500 of C), with master's compiled database built in (`data/magic.mgc`, extracted from `ext/fileinfo/data_file.c` by `scripts/fileinfo-magic-db.py`). PHP leaves out compress.c, readelf.c, apptype.c and fsmagic.c, and so does the port. The CDF reader keeps master's fallible allocations charged to memory_limit. All 68 ext/fileinfo PHPT tests pass (bug74170 with a private ru_RU.KOI8-R locale); 1,788 fixture×flag results match `/usr/bin/php8.5` for `finfo_file()` and `finfo_buffer()`, and the 12 others differ only where master's 5.48 database describes a file differently from 8.5's bundled 5.46; libmagic's upstream regression files match their `.result`. libmagic.so no longer loads | 25 Dec 18:22 (worked 18:22–19:50) | 25 Dec 19:50, 32 minutes early: bare minimum viable |
| 11 | libgd | php-gd | bare minimum viable: the C library is gone. ext/gd runs on a safe Rust port of php-src master's bundled libgd ("bundled (2.4.0 compatible)", `GD_BUNDLED` 1) in `crates/php-gd/src/libgd/`, made by five agents and integrated here: gd.c, gd_color.c, gd_color_match.c, gd_security.c, gdhelpers.c and gdtables.c; the gdIOCtx layer (gd_io.c, gd_io_dp.c, gd_io_file.c, gd_io_ss.c, gd_ss.c); the GD, GD2, WBMP (with wbmp.c), XBM, BMP, TGA, QOI and GIF formats; gd_topal.c, gd_nnquant.c and gd_color_map.c; gd_interpolation.c, gd_filter.c, gd_matrix.c, gd_rotate.c, gd_transform.c and gd_crop.c; gdcache.c, the five gdfont*.c, gdkanji.c, gd_metadata.c and gdft.c's FreeType text; gd_png.c, gd_jpeg.c, gd_webp.c and gdxpm.c over libpng, libjpeg, libwebp and libXpm, which stay C, as FreeType does, and load on first use. About 28,000 Rust lines for about 31,000 of C, not counting the five bitmap fonts (18,000 and 99,000). gd.c calls none of the bundle's newer files (paths, surfaces, compositing, TIFF, HEIF, JPEG XL, UHDR), and the port leaves them out; without libavif, gd_avif.c is the stub a build without it compiles. libgd's gdMalloc allocations are charged to memory_limit, as the bundle's emalloc is. ext/gd: 339 of 349 PHPT tests pass and 10 skip, as in a bundled build here (AVIF twice, external libgd only three times, Windows only, 32-bit only, and the two resource-heavy tests, which pass when enabled); FreeType text matches `/usr/bin/php8.5` byte for byte over 432 renders. libgd.so no longer loads | 25 Dec 19:21 (worked 19:21–20:35) | 25 Dec 20:35, 46 minutes early: bare minimum viable |
| 12 | libxml2 and libxslt, second attempt (owner, 25 Dec): on an existing Rust reimplementation instead of a port of the C. Top candidates: **libxml-rs** (MIT OR Apache-2.0, alpha, one owner; exports libxml2's and libxslt's C ABI with struct layouts it says match upstream, so the bindings in our seven XML crates, which call about 290 libxml2/libxslt functions and read 18 of its structs directly, could stay as they are; pointer-based, with about 1,800 unsafe functions; its oracle is libxml2 2.15.3 and libxslt 1.1.45, while C PHP here links 2.9.14) and **rusty_xml** (MIT OR Apache-2.0; no unsafe code; W3C conformance 2034 of 2036; no C ABI yet, no XSLT, partial XSD and RelaxNG, so the bindings would move onto its API and libxslt would stay C). Plan: build libxml-rs, load it in place of libxml2 and libxslt, and run the ext/dom, simplexml, xml, xmlreader, xmlwriter, xsl, soap and libxml PHPT dirs against the baseline; then weigh rusty_xml for the parser and tree, with the bindings rewritten. Owner, 25 Dec: the safe parts of both may serve our own derived port. Both are MIT OR Apache-2.0, so code may be taken as well as ideas, with their notices kept, a THIRD_PARTY.md row and their license texts in LICENSES/ (check first that each states its own origin, since libxml-rs follows libxml2's code closely). Also weigh **Xee** (github.com/Paligo/xee; license to check) for XPath and XSLT: it targets XPath 3.1 and part of XSLT 3.0, while PHP's DOMXPath is XPath 1.0 and ext/xsl is libxslt's XSLT 1.0, whose results and error texts the tests check, so it would be a source for the evaluator, not a drop-in. Row 1's safe-Rust ports stay either way | php-libxml, php-dom, php-xsl, php-simplexml, php-xmlreader, php-soap | bare minimum viable: the C libraries are gone. ext/dom, libxml, simplexml, soap, xml, xmlreader, xmlwriter and xsl run on libxml-rs 0.1.0-alpha.60 (a Rust port of libxml2 2.15.3, libxslt 1.1.45 and libexslt that exports their C ABI), vendored as our own derived copy in `crates/php-libxml/src/libxml2/` and linked into `php` statically: the system libxml2, libxslt and libexslt are not needed to build or run it and no longer load. It reports the reference system's versions (libxml2 2.9.14, libxslt 1.1.39), as C PHP prints them, and its messages, error codes, lines and columns follow 2.9.14's where the tests check them. PHPT, the 8 XML dirs: all 2,084 tests that pass on the system libraries pass (2,084 of 2,084; 42 skip on both). Left, what still differs from C with 2.9.14 (step 3, about 8 to 12 h): invalid UTF-8 gets 2.15's error and U+FFFD, not 2.9.14's "Input is not proper UTF-8, indicate encoding !" and its switch to Latin-1; the HTML parser is 2.15's, which builds a different tree from 2.9.14's for some malformed HTML; xml_get_current_column_number() in a SAX start-element handler is one column past C's; an XInclude with an invalid fragment identifier raises no error; and C-ABI functions that 13 oracle unit tests show differ from 2.9.14 in edge cases (xmlBuildURI, xmlNormalizeURIPath, xmlURIEscapeStr, xmlParseURIRaw, xmlUTF8Strlen, xmlSplitQName2, xmlValidateName, xmlParseCharEncoding of "", xmlEncodeEntitiesReentrant, htmlGetMetaEncoding, xmlNodeGetBase, xmlNodeListGetString, xmlGetNodePath, xmlSearchNs and xmlGetProp on entity references). Then performance against C, not measured yet (step 4), and clippy pedantic (step 5, about 2 to 3 h) | 25 Dec 20:35 (worked 20:35–23:43) | 40% (estimate, 22:35): 2 hours done, about 3 left to bare minimum viable; 25 Dec 23:43: bare minimum viable, 100% |
| 13 | PCRE2, second attempt (owner, 25 Dec): on **pcre2-oxide** (github.com/BrineStorm/pcre2-oxide), which says it is a pure Rust port of PCRE2 10.49 with no unsafe code, compiling patterns to the same code as C and passing PCRE2's own test suite byte for byte, with a drop-in `libpcre2-8.so` and no JIT; if it does not work, **fancy-regex** is weighed instead. C PHP here links 10.42 with JIT on (`pcre.jit=1`), and master bundles 10.44 | php-pcre (and libmagic's regexes through it) | in progress, one agent: licence and origin, `php-pcre`'s 67 `pcre2_*` calls on it, ext/pcre and a broad PHPT sample against the baseline, instructions against C with JIT, the 10.42/10.44/10.49 differences and what a missing JIT changes | 25 Dec 21:06 | |
| 14 | ICU, second attempt (owner, 25 Dec): on **ICU4X** (Unicode's Rust ICU, Unicode-3.0 licence), which has no ICU4C C ABI, a narrower scope (no MessageFormat 1, number parsing or patterns, spellout, date parsing, ICU's Calendar field model, Spoofchecker, legacy converters, resource bundles or string search) and newer CLDR data than the CLDR 44 of ICU 74.2, which C PHP links here | php-intl | in progress, one agent: every ICU4C function `php-intl` calls mapped to ICU4X or "missing", whether CLDR 44 data can be built for ICU4X, Collator and IntlBreakIterator tried on it against ext/intl, and an estimate | 25 Dec 21:06 | |
| 15 | OpenSSL, second attempt (owner, 25 Dec 23:14): on existing pure-Rust crates instead of a port of the C, after row 6 stopped at 10% with the ciphers, digests, HMAC, PBKDF2 and random bytes in Rust. Candidates: RustCrypto's key crates (`rsa`, `dsa`, `p256`/`p384`/`p521`, `ecdsa`, `ed25519-dalek`, `x25519-dalek`), its encoding crates (`der`, `spki`, `pkcs1`, `pkcs5`, `pkcs8`, `sec1`, `x509-cert`, `cms`, `pkcs12`), and `rustls` for TLS with a pure-Rust crypto provider (aws-lc-rs and ring contain C and assembly). C PHP here links OpenSSL 3.0.13 | php-openssl, php-ext-openssl, php-cli, php-ftp, php-mysqlnd | in progress, one agent. Done: keys (`openssl_pkey_*`, `openssl_sign`/`verify`, the four `*_encrypt`/`*_decrypt`, `openssl_pkey_derive` and `openssl_dh_compute_key` no longer call libcrypto), RSASSA-PSS keys, OpenSSL's error texts and object table, `openssl_x509_parse`, `openssl_x509_verify`, `openssl_x509_check_private_key`, `openssl_spki_*` (SM2 keys still on libcrypto), the text of `openssl_x509_export` and `openssl_csr_export` (X9.42 DH keys outside the named groups, binary-field curves and extension values libcrypto refuses with errors fall back to libcrypto), `openssl_csr_get_subject`, `openssl_csr_get_public_key`, `openssl_pkcs12_export` and `openssl_pkcs12_read` (friendly names libcrypto refuses, and files the reader cannot follow, such as RC2 or RC4, BER, PBES2 ciphers other than DES, 3DES and AES-CBC, or a wrong password, go to libcrypto, which raises C's errors), `openssl_get_curve_names`, `openssl_pkcs7_read` and `openssl_cms_read` (content other than signed data, BER, encrypted PEM blocks, CMS's attribute and other certificate choices, and CRLs whose extensions libcrypto decodes raising errors go to libcrypto); ext/openssl's 297 PHPT tests: 280 pass, 17 skip, none fail. Next: the rest of X.509 and CSRs, then PKCS#7, CMS and PKCS#12, then TLS on rustls. **Crates** (all MIT OR Apache-2.0; the der 0.8 generation, stable releases unless marked): `rsa` 0.10 (constant-time `crypto-bigint`; 0.9 carries the Marvin timing advisory RUSTSEC-2023-0071), `dsa` 0.7, `ecdsa` 0.17, `p256`/`p384`/`p521`/`k256` 0.14 (`p224` 0.14 is only a release candidate), `ed25519-dalek` 3, `x25519-dalek` 3, `crypto-bigint` 0.7, `crypto-primes` 0.7, `der` 0.8, `spki`/`pkcs1`/`sec1` 0.8, `pkcs8` 0.11, `pkcs5` 0.8, `const-oid` 0.10, `x509-cert` 0.3; pre-release only: `cms` 0.3.0-rc.2, `pkcs12` 0.2.0-rc.0, `ed448-goldilocks`/`x448` 0.14.0-pre, and `rustls-rustcrypto` 0.1.0-pre.0, the only pure-Rust provider for `rustls` 0.23 (aws-lc-rs and ring contain C and assembly). **Map** of the 304 libcrypto functions `php-openssl` declares and the libssl API of the TLS code: errors (`ERR_*`): the Rust queue of `evp/`, and `ERR_error_string_n` with OpenSSL's 43 library, 39 common and 1,660 reason texts as Rust tables (the SM2, encoder and decoder reasons print as `reason(N)`, as libcrypto never loads them) (`errstr.rs`, done); `BIO_*`: `Vec<u8>` and `std::fs` (system-library and BIO errors raised as OpenSSL does); ciphers, digests, HMAC, PBKDF2, random bytes: done in row 6 (`evp/`); `BN_*`: `crypto-bigint`; RSA keygen, `fromdata`, parameters, PKCS#1 v1.5/OAEP/PSS/X9.31/no-padding encrypt, decrypt, sign, verify and verify-recover: done, a port of rsa_*.c over `crypto-bigint` with Ubuntu's implicit rejection (the `rsa` crate cannot raise OpenSSL's errors, keep a key without CRT values or reject padding as 3.0.13 does); DSA parameters, keys, sign and verify, DH parameters, keys, derive and `openssl_dh_compute_key`: done, ports of dsa_*.c, dh_*.c and ffc_params_generate.c over `crypto-primes` and `crypto-bigint`; EC keygen, ECDSA and ECDH on all 82 prime curves of ec_curve.c, explicit GF(p) curves and `EC_GROUP_check_named_curve`: done, generic short-Weierstrass arithmetic over `crypto-bigint` (not constant time yet; `p256` and friends cover four curves and no explicit parameters); binary curves (`sect*`, `c2*`): missing, no PHPT test uses them; X25519, Ed25519: done on `x25519-dalek`, `ed25519-dalek`; X448, Ed448: done, a port of curve448.c and eddsa.c (the `ed448-goldilocks`/`x448` crates are pre-release only); PEM and DER of keys (`PEM_read/write_bio_PrivateKey`, `_PUBKEY`; PKCS#1, PKCS#3, PKCS#8, SEC1, SPKI, RFC 3279), the decoder chain's error queue, encrypted PKCS#8 (PBES2/PBKDF2 over any `evp/` cipher) and traditional `Proc-Type`/`DEK-Info` PEM: done, ports of pem_lib.c, pem_pkey.c, the encode_decode providers, p12_decr.c and p5_pbev2.c over a small DER reader and writer (`der` and its crates cannot reproduce OpenSSL's ASN.1 error chains); `OBJ_*` (NIDs, short and long names, `OBJ_create`): obj_dat.h's 1,248-object table and its lookups in Rust (`obj.rs`), with obj_dat.c's table of added objects, which `OBJ_create` and `OBJ_create_objects` fill (both still on libcrypto, which numbers the objects and raises their errors), and `OBJ_txt2nid` of the CSR code still on libcrypto for the errors it raises; `X509_*` parse, accessors, sign, verify, `X509_NAME_*`, `ASN1_STRING`/`INTEGER`/`TIME`: `openssl_x509_parse` done in Rust (`src/cert/`: decoding, `X509_NAME_oneline`, the canonical name hash and compare, serials, times, `X509_check_purpose` with its per-object cache, and the printers of basicConstraints, keyUsage, extendedKeyUsage, the key identifiers, subject and issuer alternative names, CRL distribution points, certificate policies, authority and subject information access, the Netscape extensions, policy constraints and mappings, inhibitAnyPolicy, name constraints, the private key usage period, the TLS feature, the CRL entry and issuing distribution point extensions, the OCSP extensions, CT SCT lists and the poison, proxyCertInfo, SXNet, the Russian sign tools, the RFC 3779 address and AS blocks and the admission syntax), `X509_verify` and `X509_check_private_key` done (ports of a_verify.c, x_all.c and the key-match functions), reading, signing and the other extension printers still libcrypto; `X509_print` and `X509_REQ_print`: done, ports of t_x509.c and t_req.c with the key text encoders (`src/cert/text.rs`); `X509V3_EXT_print`: every printer done (`src/cert/ext.rs`), a value libcrypto refuses still left to it for its error queue; `X509_STORE`/`X509_verify_cert` (checkpurpose, PKCS#7/CMS verify): missing, a port of x509_vfy.c's subset (`rustls-webpki` has other semantics and error codes); `NCONF_*` (openssl.cnf) and `X509V3_EXT_add_nconf` (extension text syntax): missing, ports of conf_def.c and v3_conf.c with each extension's parser; `X509_REQ_*`: `x509-cert`'s request types and builder; `NETSCAPE_SPKI_*`: done, a port of x509spki.c, tasn_dec.c's template decoder and a_sign.c (`src/cert/spki.rs`); `PKCS7_*`, `SMIME_*`: `PEM_read_bio_PKCS7` of signed data with its certificates and CRLs done (`src/cert/pkcs7.rs`, a port of pk7_asn1.c and x_crl.c), the rest `cms` (pre-release) for the structures, S/MIME framing missing (pk7_mime.c, asn_mime.c); `CMS_*`: `PEM_read_bio_CMS` of signed data with `CMS_get1_certs` and `CMS_get1_crls` done (`src/cert/pkcs7.rs`, a port of cms_asn1.c), the rest `cms`; `PKCS12_*`: `PKCS12_parse` and `PKCS12_create` with OpenSSL 3's defaults done, a port of p12_kiss.c, p12_crt.c, p12_mutl.c, p12_key.c, p12_crpt.c and the PKCS12KDF (`src/cert/pkcs12.rs`), the certificate and key still handed over from libcrypto; `RAND_*` files: done, a port of randfile.c; TLS (libssl through the `openssl` crate: contexts, sessions, PSK, early data, renegotiation, cipher strings, verification): `rustls` + `rustls-rustcrypto`; missing there: TLS 1.0/1.1, renegotiation, OpenSSL's cipher-string syntax and names, security levels, DHE, TLS 1.2 PSK, OpenSSL's session API | 25 Dec 23:20 | 26 Dec 05:00: about 46%, done ÷ (done + remaining) in agent hours: the map, the error texts, the object table and keys (about 14 h), `openssl_x509_parse` (2 h), X.509 verification, the key checks, the export text and every extension printer (5 h), the CSR text, subject and public key (1 h), SPKI, PKCS#12 reading and writing, PKCS#7 and CMS reading (6 h) done, 28 h; about 33 h left: certificates kept, read and signed in Rust and `X509_verify_cert` (5 h), CSRs with `openssl.cnf` and the extension syntax (5 h), PKCS#7 and CMS signing, encryption and verification with S/MIME (8 h), TLS (10 h), the libcrypto fallbacks listed above (5 h). At 20% or more: continuing to bare minimum viable, until 26 Dec 05:08. |
| 16 | Oniguruma, second attempt (owner, 25 Dec 23:14, "find more to run"): on **ferroni** (docs.rs/crate/ferroni), which says it is a line-by-line pure-Rust port of Oniguruma (BSD-2-Clause, as Oniguruma is) that keeps its parser, compiler and optimizer and passes all 2,974 of upstream's UTF-8 test cases. Row 4 stopped at 7% with the error texts, syntax tables, all 28 encodings and the Unicode data already in Rust, and the engine (`regparse.c`, `regcomp.c`, `regexec.c`, about 25,000 lines) left. C PHP here links libonig 6.9.9 | php-mbstring (`mb_ereg*`) | bare minimum viable: the C library is gone from `php`. Study: ferroni 2.9.2 (crates.io, github.com/sebastian-software/ferroni) is BSD-2-Clause and its `LICENSE` keeps K. Kosako's Oniguruma notice beside Sebastian Software's (its TextMate scanner, which PHP does not use, is partly MIT, from vscode-oniguruma). It ports Oniguruma 6.9.10, not 6.9.9, with its Unicode tables regenerated at Unicode 18.0 (6.9.9: 15.1). What PHP can see of 6.9.10: the retry limit counts differently (fails when the count reaches the limit, 0 unlimited; 6.9.9 fails past it, 0 at the first retry); the syntax tables (Java and Perl lose POSIX brackets, `[\w-%]` is allowed, Emacs gains shy groups); parser fixes #292, #293, #295 and `(*SKIP)`; and the Unicode data. It ships only UTF-8 and ASCII, but its `Encoding` trait takes any encoding. Its name table is a `HashMap`, so `onig_foreach_name`'s order (the order of `mb_ereg`'s named keys) is random; C's is `st.c`'s. Its case-insensitive classes fold through Unicode tables in every encoding. Map of `onig.rs`'s libonig calls: `onig_new` → `onig_new_with_einfo` (added, for `einfo->par`); `onig_search_with_param`, `onig_match_with_param`, `onig_region_new`, the `OnigMatchParam` setters, `onig_foreach_name`, `onig_noname_group_capture_is_active` and `onig_get_options` → ferroni's of the same names; `onig_init`, `onig_version` and `onig_error_code_to_str` → none needed (row 4's `onig_error.rs`; version "6.9.9"). Done: ferroni vendored in `crates/php-mbstring/ferroni/` (`PATCHES.md`: C's folding of classes in non-Unicode encodings, C's error info, C's instructions only, since ferroni's own star, counted-repeat, trie and possessive forms hold fewer backtrack entries and count fewer retries than C under PHP's default stack limit of 100000, and C's `PUSH_OR_JUMP_EXACT1` under a stack limit); `mb_ereg*` runs on it with 6.9.9's syntax tables, limit + 1, row 4's 26 other encodings through an adapter and `st.c`'s name order, and `php` no longer links libonig (only the `onig-oracle` tests do). ext/mbstring: 461 of 463 pass, 2 skip, 0 new failures, as on libonig; 340 stack- and retry-limit cases match C. Then (`PATCHES.md` 5 to 8): no built-in callouts, as C PHP's `onig_init()` registers none; 6.9.9's parser (intervals with no target in the GNU regex, grep, Emacs and POSIX basic syntaxes, and repeats of `^`, `\b` and `$`); 6.9.9's Unicode 15.1 tables, rewritten from row 4's; and the start-map search kept in the VM under PHP's stack limit. So every 6.9.10 difference PHP can see is reverted: the retry limit and the syntax tables in `onig.rs`, the rest in the vendored copy. 555 lines of parser, callout and Unicode results, 215 of syntax-table results and 1,735 of stack- and retry-limit results (each over up to 7 subjects) match C; ext/mbstring 461 pass, 2 skip, 0 new failures. Then (`PATCHES.md` 9) ferroni's VM checks the stack limit at each push, as C's `STACK_PUSH` does, not at every instruction, and runs C's loops of one single-byte class (`PUSH; CCLASS; JUMP` and the possessive `PUSH; CCLASS; POP; JUMP`) in one step with C's pushes and retries, and a map search with groups but no push captures records them as it goes. Then (`PATCHES.md` 10) ferroni keeps C's stack capacity through a search, as 6.9.9's `stack_double` grows it from the alloca stack of 160 entries and `STACK_SAVE` carries it to the next attempt, so a stack limit stops the same searches as in C. Instructions against C (release, `perf stat -e instructions:u`, startup subtracted, 5 patterns, 300 rounds): UTF-8 `mb_ereg` 0.53, `mb_ereg_replace` 0.88, `mb_split` 0.86; EUC-JP 0.89, 0.98, 0.91; per pattern every `mb_ereg_replace` is at or below 1.08 (`\s+[A-Z]\w*` in EUC-JP), `([a-z]+)@([a-z]+)\.com` 0.87 and 0.96. All 838 lines of class-loop results under swept retry and stack limits match C. | 25 Dec 23:55 | 26 Dec 00:34, 84 minutes early: bare minimum viable; every workload and pattern at or below 1.10× C by 02:40; C's stack capacity by 03:05 |

## A. Current Steering Priority (Track 1: Exceed C on user-experienced performance, no JIT)

**Active rule (owner, 18 Dec):** Stay on Track 1 until general-purpose PHP runtime performance (measured via `perf/bench/timing.py` plus WordPress / MediaWiki as useful real-world metrics, **not** targets to overfit or PGO-train toward) **exceeds C PHP** (`< 1.00× C`) — **without a JIT compiler**. Once Track 1 crosses that bar, re-evaluate Sections B–D (several earlier conformance/community/opcache failures have already been fixed and must be re-measured before working them).

**Baseline after Wave 16 general-purpose VM/optimizer/stdlib wave (`6865a7aed`..`682c2f72e`, plain release, 18 Dec 2026):**
- **`perf/bench/timing.py` (plain release, all ops + suite)**: **`0.988× C` wall / `0.988× C` cpu** (`15.578s` ours vs `15.774s` C, **faster than C overall**; worst single op down from `1.37×` to `1.29×`; `>= 1.12×` count down `49 -> 42`; 13 ops graduated below `1.10×` screening including `array_replace`, `array_diff_key`, `array_diff_assoc`, `array_intersect_assoc`, `levenshtein`, `mb_encoding_aliases`, `ip2long`, `soundex`).
- **`apps/wordpress/home` (JIT off both, plain release — no app-specific PGO)**: cached **304.6M vs 235.8M (1.29× C, -6.4M Ir vs prior plain release `311.0M`, gap 68.8M)**, `perf stat` **261.3 vs 165.4 Mcycles (1.58× C, IPC 1.15 vs C 1.41, L1i 14.0M vs 5.58M)**. `Heap::gc_count_and_unlink` (`2.72M`) and `IssetIsemptyDim<2,8>` (`1.55M`) are eliminated, and `Assign<8,2>` dropped by `-46,040` calls via `FE_FETCH_R -> CV` fusion. Note: app-specific WP/MW PGO training + `-hot-cold-split=true` was reverted in `d9bb83fb4` so general stdlib functions are never cold-split.

### Next Track 1 Workpieces (closing the remaining `68.8M` Ir / L1i `2.51×` gap & slow general builtins):

1. [ ] **Reduce VM interpreter instruction-cache footprint (`L1i 14.0M vs 5.58M`, `2.51× C`)**: merge/deduplicate cold specializations of hot `tc::` handlers (`LeaveFast` `7.17M`, `DoFcall<false>` `5.62M`, `FetchDim` `6.08M`, `FeFetchR` `8.82M`, `DoIcall` `3.83M`) and keep slow paths `#[cold] #[inline(never)]` so general-purpose `.text` hot footprint fits better in L1i and IPC rises toward C's `1.41`.
2. [ ] **General VM/array/call-frame hot paths**: cut `free_array_with` (`11.3M` combined), `ZArray::separate` (`5.31M`), `HashTable::insert_sym_if_not_ref` (`4.70M`), `LeaveFast`/`zend_leave_resume_cvs` (`10.9M` combined), and add chained `FETCH_DIM_R + FETCH_DIM_R` fusion where safe.
3. [ ] **Remaining slow general builtins (`ops/* >= 1.18×` + `suite/objects` 1.11× / `suite/strings` 1.09×)**: optimize `preg_split` (`1.29×`), `preg_match_all` (`1.27×`), `chop` (`1.24×`), `array_slice` (`1.24×`), `wordwrap` (`1.23×`), `parse_url` (`1.21×`), `array_count_values` (`1.20×`), `array_merge`/`array_keys` (`1.19×`), `date_timezone_get`/`date_diff` (`1.18×`), `in_array_identical` (`3.65M`), and `php_json::scanner::Scanner::scan` (`2.78M`).

### Secondary Track 1 outliers:

- [ ] **Real-world builtin outliers** (non-benchmark slowdowns):
  - `unserialize()` about **5.3× C** (25 Nov): two-pass node tree — rethink representation before micro-fixing.
  - `get_browser()` about **30× C** (`1.1 s` vs `0.03 s` release on test `browscap.ini`, `php-stdmisc` browscap matching; causes `gh12621.phpt` timeout in debug runs).
  - Measured 26 Dec 01:50 (plain release, `instructions:u` against php8.5):
    - generator `->send()` in a loop: **4.9× C** (`ext/zlib/tests/inflate_add_basic.phpt`, 18.5 G against 3.76 G). The time is in the VM's internal method-call path: `call_builtin_impl` 9%, `ObjectData::extra_entry` 5.6%, the cold `InitMethodCallFull` 4.7%, a `ParamInfo` clone and drop per call 3%, and an INI quantity `parse_internal` per call 1.2%. zlib itself is 5.7%.
    - the `zlib.*` stream filters on 16 MiB, the filter's cost alone: deflate **1.18× C** (69% in php-zlib's `longest_match` and `deflate_slow`, the Rust zlib port's match finder) and inflate **1.29× C** (`ZStream::run` and a memmove on the filter read path).

## B. Deferred until Track 1 exceeds C (re-measure first)

- [ ] **Re-check `php-vm --lib` unit tests** (8 pre-existing failures noted in `ALIGNING_DATA.md` from `69e916133`) and run a fresh full-suite PHPT archive (`e098719f1` resolved the 5 `17-DEC` baseline regressions).
- [~] **FPM** (in scope since 22 Nov, owner): `php-fpm` is done (see `FEATURE_GAP.md`), with `crates/php-cli/tests/fpm_e2e.rs` (nginx -> php-fpm). Open (besides `get_browser()` in §A):
  - The slowlog trace is written by the worker at its next safe point, so a builtin that blocks (`sleep()`) shows its caller, not itself (C reads the stopped worker by ptrace).
- [~] Re-derive the 8.3 data with 8.5.12 (owner, 22 Nov). Done: php-hash vectors, php-filter HTML/Unicode tables, php-ctype/php-json/php-filter `oracle.txt` (only filter's differed; its replay now matches 8.5 on every record). To do: the other oracle fixtures recorded from 8.3 (php-sodium, php-fileinfo, php-support fmt/ini cases, php-intl constants, php-mbstring and the php-stdstr/stdarr/stdmisc fixtures) with `/usr/bin/php8.5`, re-check the "(8.3)" expected outputs in the php-vm tests, and fix toward 8.5/master whatever then differs. About 60 lines under `crates/` still name 8.3 or 8.3.6.
- [ ] Per-request state in long-running workers: `php -S`, php-cgi's FastCGI loop and php-fpm keep one VM per worker and reset it (`Vm::request_reset`, as mod_php does) instead of making a new VM per request. The check: every php-src test script run in order on one `php -S` against a fresh server per script (scripts whose two fresh runs agree); still to do: act on its differences, and the cost of an empty request (`request_reset` rebuilds tables such as `CallBufs` and `ExtState`).

## C. Conformance and features

- [ ] **php-cli's `suite` test, found 26 Dec 04:40 by the coordinator:** it did not compile
  (fixed in 64aa16939); now it builds, segfaults in its XML tests, and 32 tests fail that
  passed in 23-DEC-2026.full-test-run.log (29 in the full run before the crash, and xsl's 3
  in a run filtered to them). No §F integration since then ran the suite.
  - Segfault: in the php_xsl/php_dom/php_simplexml/php_xmlreader/php_libxml tests, in
    process, so about 230 tests after it never run (row 12, libxml-rs; also check whether PHP
    code can reach it).
  - XML, 20: php_xsl_tests 3 (profiling_writes_a_report, bug71540_unknown_xpath_function,
    whose runtime error names the directory, not the .xsl file; read_file_security_pref_blocks_document),
    php_simplexml_tests 7 (t001_load_file, bug24392_items, simplexml_import_old_dom,
    simplexml_load_file_book, t000_isset_bool_count_dump, t001_mb_filename,
    sxe::add_attribute_basic), php_xmlreader_tests 7 (bug73053_schema_with_huge,
    open_error_missing_file, static_constructors, t002_open_file, t003_attributes,
    t007_relaxng, t008_dtd_validation), php_libxml_tests 3 (disable_entity_loader: the
    external entity does not load; entity_loading_disabled_by_default;
    resolver_returning_a_path). Most load files through the harnesses' stream hooks (row 12).
  - SQLite on Turso (since 853d87884, 25 Dec), 7 + 1: the authorizer callback never sees READ,
    DELETE or DROP_TABLE (pdo::authorizer, sqlite3_40_setauthorizer); EXPLAIN modes are
    refused (statement_attributes_and_explain, explain_modes); openBlob errors read
    "Internal error: no such table: nope" where C reads "no such table: main.nope" and
    "no such column: \"nope\"" (blob_and_load_extension, sqlite3_30_blobopen_and_streams);
    a statement's SQL loses its trailing space (bug33841_row_count_and_bind_param); a Latin-1
    literal comes back as 3 bytes, not 1 (php_pdo_tests bug_36798_latin1_literal).
  - libgd port (row 11): BMP output differs from the oracle's bytes
    (jpeg_wbmp_bmp_xbm_webp_match_oracle), and gd_formats_are_disabled_in_the_system_libgd.
  - libmagic port (row 10): fileinfo oracle known_divergences_are_stable, "ASCII text" where
    the test holds "PHP core test, ASCII text" for precedural_finfo_in_method.phpt.
  - php_cli_tests argument_messages::names_of_any_bytes_in_function_messages: one message of
    a function given a non-UTF-8 name differs (from item 4 on).
- [ ] **Found 26 Dec 00:33 by the stream-allocation agent, outside its crates:**
  - `-d zend_test.zend_mm_custom_handlers.enabled=1` given at startup: our zend_test observer
    prints almost no "Freed" lines (1 in 719); enabled by `ini_set()` it prints them, and C
    prints the frees in both modes (php-ext-zendtest).
  - `php://stdin` when fd 0 is a socket: C's `php_stream_url_wrap_php` opens it with
    `php_stream_sock_open_from_socket` (a 32-byte netstream data, another stream type); ours
    always makes a STDIO stream (php-streams; whether ours handles `S_ISSOCK` is unchecked).
- [ ] **The PHPT variants upstream's CI runs**, open when they were last counted (27 Nov):
  - `Zend/tests/stack_limit/stack_limit_010.phpt`, in every variant and in every CI job (it
    runs only with `STACK_LIMIT_DEFAULTS_CHECK=1`, which CI sets): it expects the stack
    `zend_call_stack_get()` detects to be the system's default (8 MB; 16 MB on GitHub's
    runners), and ours is the 256 MB the VM raises `RLIMIT_STACK` to (`main_stack.rs`). The
    owner's call: report the limit the process started with (it has to survive the
    re-execution), or keep the true figure and the failure.
  - opcache with the tracing JIT asked for (`-d opcache.enable_cli=1 -d opcache.jit=tracing
    -d opcache.jit_buffer_size=64M`): `ext/opcache/tests/jit/gh13400`
    (`opcache_get_status()['jit']['buffer_free']` does not shrink in the parent after a
    forked child compiled), `jit/preload_restart_function_jit` and
    `jit/preload_restart_hot_counters` ("Call to undefined function preloaded_sum()" after
    an opcache restart). All three are skipped in the default run.
  - the observer variant (`-d zend_test.observer.enabled=1 -d
    zend_test.observer.show_output=0`): `ext/openssl/tests/bug79881` and
    `ext/standard/tests/serialize/bug81142` compare `memory_get_usage()` before and after
    (192 bytes more with the observer on).
- [ ] **Preloading, found with a Symfony application's preload file** (1,750 classes; it
  preloads and runs since `f81aea0d`, and `997fbbadb` caches the installed preload image per
  thread: ~2.2 ms -> ~0.36 ms per request for 1,000 classes). Open:
  - `get_declared_classes()` in a request does not list a preloaded anonymous class,
    which C lists.
  - Not ours to fix: php-src master warns that a class implementing
    `SessionHandlerInterface` lacks `create_sid()` (8.5 does not), and a Symfony 8.1
    application in debug mode turns that warning into an exception.
- [ ] **curl's verbose log in a stream without a descriptor, while a handle is freed**
  (27 Nov). `CURLOPT_STDERR` given a `php://memory`, user-space or filtered stream writes
  through an `fopencookie()` FILE whose text reaches the stream by way of the running
  transfer (`Handler::stderr`). What libcurl prints outside a transfer (`* Closing
  connection` when a handle with a kept-alive connection is freed, or a multi handle is
  cleaned up) has no transfer to go through and is dropped; C writes it to the stream. A
  plain file and `php://temp` get it (they are written through a descriptor). Also not
  ported: C's FILE is buffered and reaches the stream at the stream's next seek, so
  `ftell()` straight after `curl_exec()` says 0 there and the log's length here.
- [ ] **The nightly's community job, read from the run of 27 Nov** (`b22a5d8f`, issue #27).
  A step of that job fails only on a crash or a timeout (an exit status above 128, as
  upstream), so a green step can hold failing tests. Open, to be read again from the next
  run's log:
  - `mysqli.default_socket` has no default here, where `/usr/bin/php8.5` (Debian's build)
    has `/var/run/mysqld/mysqld.sock`, the default our `pdo_mysql.default_socket` already
    has. `mysqli_connect('localhost', ...)` therefore fails here ("No such file or
    directory") on a host where it connects under C. The WordPress step ended there
    before its first test and passed; the job now sets both sockets, as upstream's install
    action does, so that suite runs for the first time in the next nightly.
  - Laravel, 13 of 16,853: `usort()` refusing the callback of `Collection::sortBy()` with
    several keys (2), cached routes not found (3), `config:cache` not failing on a value
    that cannot be serialized (3), `FileFailedJobProviderTest` counting and flushing (4),
    `ProviderMakeCommandTest` (1).
  - PHPUnit's own suite, 11 of 10,795, all in its property-based testing
    (`GeneratorDeriverTest`, 8: `Closure` is given a constructor to call, "Instantiation
    of class Closure is not allowed"; three end-to-end tests of it print something else).
  - ReactPHP async, 2: `AwaitTest::testAwaitShouldNotCreateAnyGarbageReferences...` counts
    8 collected cycles where it expects 0.
  - Symfony, about 96: FrameworkBundle's secrets vault
    (sodium, about 12), Routing's compiled URL generator for route names with special
    characters (11), HtmlSanitizer's `UrlSanitizer::parse()` giving null (8), Ldap's
    security listener (10, `Call to a member function escape() on null`), Intl's
    `GzipStreamWrapper` (`require` through a user wrapper returns an int;
    `url_stat`/`mkdir` "is not implemented"), DependencyInjection's `AbstractKernelTest`
    (5), VarDumper's closure caster (4), Config's `ReflectionClassResourceTest` (4: the
    string form of an attribute evaluates `new MissingClass` when the source cannot be
    read again), Security/Http's stubbed `refreshUser()` returning null (3), Cache's
    `PhpArrayAdapter` (2: "Warm up should create a PHP file that OPCache can load in
    memory"), AssetMapper (4), Messenger's configuration (4) and its AMPHP SQL transport
    (4, needs a database service).
- [ ] **When a user stream without `stream_stat()` is told so** (27 Nov). Reading a whole
  stream (`file_get_contents()`, `stream_get_contents()` without a length) asks it for its
  size first, as `_php_stream_copy_to_mem()` does, so a user wrapper's `stream_stat()` runs.
  One without that method gets "`V::stream_stat is not implemented!`": C prints it straight
  after `stream_open()`, ours after the read has finished (the warning is raised when the
  call returns to the VM). The text and count match; only the place in the output differs.
- [ ] **The size a growing array asks for when it crosses the memory limit**: `$x[] = $i`
  in a loop past a 4M limit reports "tried to allocate 2097152 bytes" where C 8.5 reports
  2101248 (the fatal's frame and trace match C's).
- [ ] An object of another class as intl's `$timezone`
  (`IntlDateFormatter::create('en', 0, 0, new stdClass)`): C throws `Error: Object of class
  stdClass could not be converted to string`, ours a `TypeError` with the argument's prefix.
- [ ] **Reflection of internal functions against C** (27 Nov;
  `crates/php-cli/tests/differential/refldiff.py` dumps every parameter of every internal
  function and method under both and compares). Of 5,594 parameters both know, 154 differ
  from PHP 8.5 (some will be php-src master's own changes: to be separated). A generator of
  test doubles or proxies reads exactly this; a missing default made one declare
  `SplFileInfo::setFileClass()` incompatibly and ended a framework's test run (the
  `X::class` defaults are fixed).
  - (8 Dec: SPL, Phar, intl, sysv, `mkdir`, `extract`, `debug_backtrace`, `openBlob` done;
    150 -> 80 differing parameters; subsequent commits `6c5446877`, `1691c3c50`, `d9d121db7`
    fixed `SplTempFileObject`'s `2 * 1024 * 1024`, constant/octal stub default texts, and
    `IDNA_DEFAULT`. Re-run `refldiff.py` to recount what remains.)
  - Types (8 Dec: 51 -> 15; arginfo types written as `@unchecked T` where the builtin checks
    its argument itself). Left on purpose: intl's `$timezone` stays `object|string|null`
    (the VM's check of it gives C's TypeError for an array), `getPartsIterator(int)` is
    master's, and so are `openssl_*()`'s `?string $aad` and `pcntl_signal()`'s `?bool`.
  - (8 Dec, later: 44 -> 30.) The CSV functions, `session_set_save_handler()`,
    `Dom\TokenList` and SPL's quote style now match. `ReflectionMethod::invoke()`/`invokeArgs()`
    and `DatePeriod::__construct()` show their required parameters (`@self-counted`: required
    for Reflection, counted by the function). Found on the way: a builtin parameter skipped by
    a named argument now gets its default *as passed* (`zend_handle_undef_args`), so
    `fputcsv($f, $r, eol: "\r\n")` no longer warns about `$escape`; one with no known default
    throws "must be passed explicitly" (`mt_rand(max: 5)`).
- [ ] SAPIs (from PR #9, whose `php-sapi` crate gave every SAPI one `RequestInfo`): the
  SAPI-internal request structs (the CLI's `Request`, CGI's `RequestInfo`, the built-in
  server's `Request`, Apache's accessors) still exist; move them onto `RequestInfo` with a
  `SapiModule` trait after `sapi_module_struct`. `crates/php-vm/src/include.rs` still
  resolves include paths with `std::fs::canonicalize`, not the realpath cache
  (`tsrm_realpath`); measure before changing it, it is on the include path.
- [ ] A long-running `php -S` dies (`_exit(137)` from the memory limit's hard-limit path)
  after scripts that exhaust a lowered `memory_limit` (`Zend/tests/oom_*`,
  `json_decode_oom_utf8_substitute`); C ends only the request with "Allowed memory size
  exhausted". Found by the shared-server check (every php-src test script in order on one
  `php -S`), which otherwise showed 19 differences against fresh servers before
  `c6419b5a` fixed 5 of them (mbstring regex state), 11 of them also in C's own `php -S`;
  the rest: `Zend/tests/gc/bug70805*`, `generators/gh9801`. Run it again after this.
- [ ] One `#[ignore]`d server test (`TEST_PHP_EXECUTABLE=<debug php> cargo test -p php-cli
  --test suite php_cli_server_tests::server -- --ignored`):
  `header_callback_exception_reaches_the_script` (an exception the header callback throws at
  the first `echo` lets the script go on to the next `echo` before the fatal error; php8.5
  stops at once). (`filter_default_reaches_a_jit_server` was fixed in `b17f52ab8`.)
- [ ] opcache's own JIT (`opcache.jit=tracing|function`) reports "JIT is not available",
  so 5 `ext/opcache/tests/jit` tests skip (bug80426, gh13400, gh21710,
  preload_restart_function_jit, preload_restart_hot_counters). C's CLI default has it
  disabled.
- [ ] Needs host libraries this box does not have (the tests skip): sodium
  AEGIS/IPCrypt/XOF/ML-KEM (libsodium >= 1.0.19/1.0.21; 9 tests); `setlocale(LC_CTYPE)`
  table selection in ext/ctype (lc_ctype_inheritance needs a de_DE locale);
  newer-libzip paths (seekable streams, torrentzip, zstd).
- [ ] No test covers (FEATURE_GAP "Missing"): http `ftp://` proxying; ext/zip callbacks
  when a stream closes the last reference.

## D. Housekeeping

- [ ] Update this file after each evidence run.
- [ ] CI: reuse what php-src's GitHub Actions do (reviewed 24 Nov in `modules/php-src/.github`
  at the pin: `workflows/test-suite.yml`, `actions/*`). Our CI so far is
  `.github/workflows/aarch64-linux.yml`. Worth taking, roughly in this order:
  - The variants of a test run (`actions/test-linux`): the suite again with
    `-d opcache.enable_cli=1`, and with `--repeat 2` (every test twice in one process: the
    per-request state; `php --repeat` and the runner's `--repeat` exist); run-tests.php's
    `-g FAIL,BORK,LEAK,XLEAK --offline --show-slow 1000 --set-timeout 120` and the
    environment `SKIP_IO_CAPTURE_TESTS=1 STACK_LIMIT_DEFAULTS_CHECK=1
    RUN_RESOURCE_HEAVY_TESTS=1`.
  - `OPCACHE_VARIATION`: the file cache primed, then used (after shared memory, and with
    `opcache.file_cache_only=1` both ways). The runner needs `--file-cache-prime` and
    `--file-cache-use` (run-tests.php sets `opcache.file_cache`, `opcache.record_warnings=1`,
    `opcache.jit=0`, `opcache.validate_timestamps=0` when using, and skips the opcache tests).
  - The host setup that turns on tests that skip here (`actions/apt-x64`, `setup-x64`):
    the `de_DE` locale (`language-pack-de`, `locale-gen de_DE`: ext/ctype
    lc_ctype_inheritance), MySQL 8.4 as a service (mysqli and pdo_mysql against MySQL as
    well as MariaDB), the Caddy server for HTTP tests (`actions/setup-caddy`), newer
    library versions on a newer image (libsodium >= 1.0.19 for AEGIS/ML-KEM).
  - The 32-bit job (`LINUX_X32`): the 32-bit-only tests that skip here, on an
    `i686-unknown-linux-gnu` build.
  - `COMMUNITY`: the test suites of real projects run on the built `php` (AMPHP, Laravel,
    ReactPHP, Revolt, Symfony, PHPUnit, ...: `git clone --depth 1`, `composer install
    --ignore-platform-req=php+`, `vendor/bin/phpunit`), and the Symfony demo with preloading.
  - `BENCHMARKING`: `benchmark/benchmark.php` counts instructions under valgrind for
    `Zend/bench.php` and two framework applications through `php-cgi` (50 warm-ups, 50 runs),
    and php-src keeps every commit's numbers in `php/benchmarking-data`: a C baseline per
    commit to compare `perf/bench` with.
  - Scheduling (`workflows/test.yml`, `.github/matrix.php`): a nightly run of every job;
    pull-request labels (`CI: All jobs`) select the heavy ones.
  - Later: sanitizer jobs (ours would be nightly Rust's address sanitizer over the FFI
    code), macOS, Alpine (musl) and FreeBSD builds, the stale-PR and labeler workflows.
    Not applicable: stub/arginfo verification (`verify-generated-files`), the
    bundled-library checks, Windows builds, the C unit tests, the self-hosted benchmark
    (`real-time-benchmark.yml`).
- [ ] CI, low priority (owner, 26 Nov): the x86-64 and AArch64 release jobs keep the binaries
  they built (`php`, `php-cgi`, `php-fpm`) as a downloadable artifact for 90 days
  (`actions/upload-artifact` with `retention-days: 90`, named by architecture and commit), so
  that a past day's build can be fetched and measured without building it again. The jobs keep
  only the PHPT reports (14 days) and the benchmark's profiles (30 days) so far.
- [ ] (8 Dec: `-T` now runs on one module startup, the VM reset between runs as FastCGI's
  workers do; an empty request went from ~1.8 ms to ~0.04 ms in a release build; C ~0.005 ms.) CI `BENCHMARKING` counts too much for us: C's `php-cgi -T <warmup>,<runs>` switches
  callgrind's counting off for start-up and the warm-up runs (`CALLGRIND_STOP_INSTRUMENTATION`,
  `CALLGRIND_ZERO_STATS`, `CALLGRIND_START_INSTRUMENTATION` in `sapi/cgi/cgi_main.c`); ours
  (`crates/php-cli/src/cgi/main.rs`) does not, so start-up and the 50 warm-up runs are in the
  total that `benchmark.php` divides by 50. Our figures are comparable with each other from
  run to run, but not with php-src's in `php/benchmarking-data` (they are about twice the
  request's cost). Issue the three client requests, or count the measured runs alone.
- Rule that stays: never push unless the owner asks (`git push davidbuzz master`).

## E. Very low priority (owner, 21 Dec 2026: not to be worked on for now)

- [ ] The php-cli test suite segfaulted once (20 Dec 2026); the reruns passed and it has not been reproduced.
- [ ] `php_ext_zlib_tests` `incremental_contexts` fails now and then in parallel suite runs; it passes when run alone.
- [ ] `php_ext_zlib_tests` `output_alias_conflicts_and_does_not_add_a_buffer` failed once in the 21 Dec 2026 full run (`21-DEC-2026.full-test-run.log`) with another test's memory-limit fatal as its output: `run()` in `crates/php-ext-zlib/tests/script.rs` does not call `php_memlimit::attach_thread()` as php-ext-json's does, so `memory_limit_model`'s 4M limit on the shared allocator fires in a test running beside it (likely `incremental_contexts`'s cause too). Test-only; the SAPIs attach.
- [ ] With opcache on, executed op arrays do not run C's DFA pass (SCCP, DCE), so a dead store C removes stays and what it holds is destroyed later (`$b = ['k' => $o]; unset($o); echo 1;`: C runs `$o`'s destructor before `1`).
- [ ] `opcache.opt_debug_level` dumps at non-default `opcache.optimization_level` masks differ from C's (with pass 5 off, unreachable blocks; temporaries reused where C keeps their numbers).
- [ ] No handlers for `EXT_STMT`, `EXT_FCALL_BEGIN` and `EXT_FCALL_END`, the debugger and profiler ops.
- [ ] Our hash table is 40 bytes where C's `zend_array` is 56: accepted, smaller is fine.
