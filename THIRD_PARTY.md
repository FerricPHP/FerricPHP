# Third-party code

buzzs-rust-php-project ports php-src to Rust. Its files are derived from
php-src and from libraries that php-src bundles. This file lists where each
part comes from, who holds the copyright, and which license covers it. The
license texts are in [LICENSES/](LICENSES/), copied unchanged from php-src.
Two of them are the header comment of the C file that carries the text in
php-src: `php_glob-BSD-3-Clause.txt` (`main/php_glob.c`) and
`sdncal-Scott-E-Lee.txt` (`ext/calendar/gregor.c`).

The repository's own [LICENSE](LICENSE) (BSD-3-Clause) covers the port
**only where the upstream license allows it**. Code derived from the
components below stays under the upstream license, and its notices must be
kept.

## php-src itself

| | |
|---|---|
| Upstream | https://github.com/php/php-src (`Zend/`, `main/`, `ext/`, `sapi/`, `TSRM/`, `run-tests.php`) |
| Copyright | © 1999–2026 The PHP Group and Contributors; © 1999–2026 Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc.; plus the individual authors named in the `Authors:` block of each C file |
| License | BSD-3-Clause ([LICENSES/php-src-BSD-3-Clause.txt](LICENSES/php-src-BSD-3-Clause.txt)) |
| Used by | nearly every crate: each file's `ref:` doc comment names the C file(s) it ports |

When a Rust file ports a php-src C file, the copyright of that C file's
authors carries over into the Rust file. The `ref:` comment names that C
file, and its header names the authors.

## Libraries bundled with php-src

php-src's [`README.REDIST.BINS`](LICENSES/php-src-README.REDIST.BINS.txt)
reproduces the notices of the code it bundles. The parts this repository
ports are listed here.

| Component (php-src path) | Copyright | License | License text | Crates derived from it |
|---|---|---|---|---|
| libmbfl (`ext/mbstring/libmbfl`) | © 1998–2001 HappySize, Inc., and contributors | **LGPL-2.1-only** | [LGPL-2.1.txt](LICENSES/LGPL-2.1.txt) | `php-mbstring` (and the `php-ext-mbstring` binding) |
| libbcmath (`ext/bcmath/libbcmath`) | © 1991–1997 Free Software Foundation, Inc.; © 2000 Philip A. Nelson | **LGPL-2.0-or-later** (shipped with the 2.1 text) | [LGPL-2.1.txt](LICENSES/LGPL-2.1.txt) | `php-bcmath` |
| timelib (`ext/date/lib`) | © 2015–2021 Derick Rethans; © 2017–2019, 2021 MongoDB, Inc. | MIT | [timelib-MIT.txt](LICENSES/timelib-MIT.txt) | `php-date` |
| lexbor (`ext/lexbor`) | © 2018–2020 Alexander Borisov | Apache-2.0 | [lexbor-Apache-2.0.txt](LICENSES/lexbor-Apache-2.0.txt), [lexbor-NOTICE.txt](LICENSES/lexbor-NOTICE.txt) | `php-dom` (vendored C sources with their own notices in `crates/php-dom/vendor/`), `php-uri` (WHATWG URL) |
| uriparser (`ext/uri/uriparser`) | © 2007 Weijia Song, Sebastian Pipping, and contributors | BSD-3-Clause | [uriparser-BSD-3-Clause.txt](LICENSES/uriparser-BSD-3-Clause.txt) | `php-uri` (RFC 3986) |
| libavifinfo (`ext/standard/libavifinfo`) | © 2021 Alliance for Open Media | BSD-2-Clause | [libavifinfo-BSD-2-Clause.txt](LICENSES/libavifinfo-BSD-2-Clause.txt) | `php-exif` |
| libmagic 5.48 (`ext/fileinfo/libmagic`) and its compiled magic database (`ext/fileinfo/data_file.c`) | © Ian F. Darwin 1986–1995; © Christos Zoulas and others; `cdf.c`, `der.c`, `is_json.c`, `is_csv.c`, `is_simh.c` © Christos Zoulas | BSD-2-Clause | [libmagic-BSD-2-Clause.txt](LICENSES/libmagic-BSD-2-Clause.txt) | `php-fileinfo` (`src/libmagic/`, `data/magic.mgc`) |
| libgd, "bundled (2.4.0 compatible)" (`ext/gd/libgd`) | the holders README.REDIST.BINS §13 names: Cold Spring Harbor Laboratory; Boutell.Com, Inc.; Philip Warner (GD2); Greg Roelofs (PNG); John Ellson (gdft.c); Pierre-Alain Joye; Doug Becker and Thomas G. Lane (JPEG, color quantization; based in part on the work of the Independent JPEG Group); Jef Poskanzer and David Rowley (GIF compression); David Koblas (GIF decompression); Maurice Szmurlo and Johan Van den Brande (WBMP); Jaakko Hyvätti (GIF animations) | GD | [libgd-GD.txt](LICENSES/libgd-GD.txt) | `php-gd` (`src/libgd/`) |
| QOI (`ext/gd/libgd/gd_qoi.h`, vendored in libgd) | © 2021 Dominic Szablewski | MIT | [QOI-MIT.txt](LICENSES/QOI-MIT.txt) (the SPDX MIT text with gd_qoi.h's notice: php-src does not ship the `docs/QOI-LICENSE` the header points to) | `php-gd` (`src/libgd/gd_qoi.rs`) |
| `Tcl_UtfToUniChar` of tclUtf.c (in `ext/gd/libgd/gdft.c`) | © 1997–1998 Sun Microsystems, Inc. | Tcl license | README.REDIST.BINS §7 | `php-gd` (`src/libgd/gdft.rs`) |
| xxHash (`ext/hash/xxhash`) | © 2012–2021 Yann Collet | BSD-2-Clause | [xxHash-BSD-2-Clause.txt](LICENSES/xxHash-BSD-2-Clause.txt) | `php-hash` |
| PMurHash (`ext/hash/murmur`) | Austin Appleby, Shane Day | public domain | — | `php-hash` |
| Mersenne Twister (`ext/random/engine_mt19937.c`) | © 1997–2002 Makoto Matsumoto and Takuji Nishimura; © 2000–2003 Richard J. Wagner | BSD-3-Clause | README.REDIST.BINS §6 | `php-random` |
| FreeSec crypt (`ext/standard/crypt_freesec.c`) | © 1994 David Burren | BSD-3-Clause | README.REDIST.BINS §4 | `php-stdmisc` |
| crypt_blowfish (`ext/standard/crypt_blowfish.c`) | Solar Designer | public domain (fallback: permissive) | README.REDIST.BINS §5 | `php-stdmisc` |
| scanf (`ext/standard/scanf.c`, from Tcl 8.3) | © The Regents of the University of California, Sun Microsystems, Inc., Scriptics Corporation, and others | Tcl license | README.REDIST.BINS §7 | `php-stdstr` |
| strnatcmp (`ext/standard/strnatcmp.c`) | © 2000 Martin Pool | zlib | README.REDIST.BINS §8 | `php-stdstr` |
| uuencode (`ext/standard/uuencode.c`) | © 1983, 1993 The Regents of the University of California | BSD-4-Clause (UC) | README.REDIST.BINS §9 | `php-stdstr` |
| snprintf / spprintf (`main/snprintf.c`, `main/spprintf.c`) | © 2002, 2006 Todd C. Miller; © 1995–1998 The Apache Group | ISC; Apache-1.0 | README.REDIST.BINS §10 | `php-support` |
| phar tar code (`ext/phar/tar.c`) | © 2003–2009 Tim Kientzle | BSD-2-Clause | README.REDIST.BINS §14 | `php-phar` |
| phar zip code (`phar_zip_d2u_time()` in `ext/phar/zip.c`, from libzip) | © 1999, 2003–2005 Dieter Baron and Thomas Klausner | BSD-3-Clause | README.REDIST.BINS §15 | `php-phar` |
| FPM (`sapi/fpm`) | © 2004–2009 Andrei Nigmatulin | BSD-2-Clause | [fpm-BSD-2-Clause.txt](LICENSES/fpm-BSD-2-Clause.txt) | `php-cli` (`src/fpm`) |
| sdncal calendar conversions (`ext/calendar/{gregor,julian,jewish,french,dow}.c`) | © 1993–1995 Scott E. Lee | its own permission notice (`LicenseRef-sdncal`) | [sdncal-Scott-E-Lee.txt](LICENSES/sdncal-Scott-E-Lee.txt) | `php-calendar` |
| glob (`main/php_glob.c`) | © 1989, 1993 The Regents of the University of California | BSD-3-Clause | [php_glob-BSD-3-Clause.txt](LICENSES/php_glob-BSD-3-Clause.txt) | `php-streams` |
| ucdata (in `ext/mbstring/php_unicode.c`) | © 2001 Computing Research Labs, New Mexico State University | MIT | the notice in `crates/php-mbstring/src/unicode.rs` | `php-mbstring` |
| SHA-crypt (`ext/standard/crypt_sha256.c`, `crypt_sha512.c`) | Ulrich Drepper | public domain | — | `php-stdmisc` |
| md5crypt (in `ext/standard/php_crypt_r.c`) | Poul-Henning Kamp | Beerware | the notice in `crates/php-stdmisc/src/crypt/shacrypt.rs` | `php-stdmisc` |

Notes:

- **LGPL-2.1 (libmbfl, libbcmath).** Code derived from LGPL-2.1 code can
  only be distributed under the LGPL-2.1 (or the GPL). The BSD-3-Clause
  grant in [LICENSE](LICENSE) does not cover those crates.
- **Notices that must stay in the source (sdncal, md5crypt, ucdata).** Their
  terms are a permission notice to keep, so the ported Rust files carry the
  notice itself in their header. `LicenseRef-sdncal` is the SPDX name those
  headers give Scott E. Lee's notice, which has no identifier on the SPDX
  list.
- **zlib (strnatcmp).** Altered versions must be marked plainly as altered.
  The Rust port is one, and it is not the original software.
- **GD (libgd).** The notice must be present in user-accessible
  documentation of anything that uses the code, and credit given there;
  this file and [LICENSES/libgd-GD.txt](LICENSES/libgd-GD.txt) carry it.
- **BSD-4-Clause (uuencode) and Apache-1.0 (spprintf)** come with
  advertising and acknowledgement clauses. Keep the acknowledgements from
  README.REDIST.BINS §9 and §10 in documentation that ships binaries.

## Other libraries ported

Libraries php-src links rather than bundles, ported to Rust to replace the
C library (TODO.md section F). The ported files say which C file each one
derives from.

| Component | Copyright | License | License text | Crates derived from it |
|---|---|---|---|---|
| libxml2 2.9.14 (`uri.c`, `xmlstring.c`, `chvalid.c`, parts of `tree.c`, `parserInternals.c`, `entities.c`, `encoding.c` and `HTMLtree.c`) | © 1998–2012 Daniel Veillard | MIT | [libxml2-MIT.txt](LICENSES/libxml2-MIT.txt) | `php-libxml` (`src/port`) |
| libxml2 2.15.3, through libxml-rs (below): the parser, SAX2, tree, entities, DTDs and validation, XMLReader, XMLWriter, encodings, I/O, URI, XPath, XPointer, XInclude, RelaxNG, XML Schema, Schematron, C14N, the HTML parser and serializer, regexps and automata, `dict.c`, `hash.c`, `list.c`, globals and errors; with `xmlunicode.c` of 2.9.14 | © 1998–2012 Daniel Veillard; © The Libxml2 Contributors; `dict.c` © 2003–2012 Daniel Veillard; `list.c` © 2000 Gary Pennington and Daniel Veillard | MIT (`dict.c`, `list.c`: their own permission notice, `LicenseRef-libxml2-dict-list`) | [libxml2-2.15.3-MIT.txt](LICENSES/libxml2-2.15.3-MIT.txt), [libxml2-dict-list.txt](LICENSES/libxml2-dict-list.txt) | `php-libxml` (`src/libxml2/`: each file names the C files it derives from) |
| libxslt 1.1.45 and libexslt, through libxml-rs (below): the stylesheet compiler, transform, templates, patterns, variables, keys, numbering, sorting, documents, imports, extensions, security, serialization; EXSLT common, math, sets, strings, dynamic, functions, dates and saxon | libxslt © 2001–2002 Daniel Veillard; libexslt © 2001–2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard | MIT | [libxslt-MIT.txt](LICENSES/libxslt-MIT.txt) | `php-libxml` (`src/libxml2/xslt/`, `src/libxml2/exslt/`, `src/libxml2/abi/exports_xslt*.rs`) |
| libxml-rs 0.1.0-alpha.60 (https://github.com/infinityabundance/libxml-rs), a Rust reimplementation of libxml2 2.15.3 and libxslt 1.1.45 exporting their C ABI, vendored as our own derived copy (its `src/`, less the command-line tools, the fuzz targets and the CUDA scanner) | © 2026 libxml-rs Contributors | MIT OR Apache-2.0 | [libxml-rs-MIT.txt](LICENSES/libxml-rs-MIT.txt), [libxml-rs-Apache-2.0.txt](LICENSES/libxml-rs-Apache-2.0.txt) | `php-libxml` (`src/libxml2/`) |
| libxml2 2.9.14, libxslt 1.1.39 and libexslt 0.8.21 C headers, unchanged as Ubuntu 24.04 installs them | as for libxml2 and libxslt above | MIT | [libxml2-MIT.txt](LICENSES/libxml2-MIT.txt), [libxslt-MIT.txt](LICENSES/libxslt-MIT.txt) | `php-libxml` (`include/`, read by the C glue of `php-dom` and `php-xsl`) |
| ICU 74.2: `uresbund.cpp`'s locale fallback over the tables of `localefallback_data.h` (dumped by `crates/php-intl/tools/gen_locale_fallback.py`), `brkiter.cpp` (`makeInstance`, `buildInstance`), `ucol_res.cpp` (the `CollationLoader` locale and type fallback) and the attribute handling of `rulebasedcollator.cpp`, the collation bundles `data/coll/*.txt` that `crates/php-intl/tools/gen_coll_bundles.py` turns into tables, the collation data of `icuexportdata_release-74-2` that `crates/php-intl/tools/icu4x-datagen` bakes for ICU4X, `uts46.cpp` and `punycode.cpp` (which ICU derived from Adam M. Costello's punycode.c, whose permission notice the port keeps), `rbbi.cpp`, `rbbi_cache.cpp`, `rbbidata.cpp` and `ucptrie.cpp` (the rule-based break iterator over compiled rules), `dictbe.cpp`, `dictionarydata.cpp`, `brkeng.cpp`, `bytestrie.cpp` and `ucharstrie.cpp` (the dictionary break engines), `filteredbrk.cpp` (the `@ss=standard` sentence iterator), `listformatter.cpp`, `simpleformatter.cpp` and `uresbund.cpp`'s bundle chain (`entryOpen`, `findFirstExisting`, `loadParentsExceptRoot`, `getAllItemsWithFallback`) for `IntlListFormatter`, over the `listPattern` tables of `data/locales/*.txt` that `crates/php-intl/tools/gen_list_patterns.py` extracts, `uspoof.cpp`, `uspoof_impl.cpp` and `scriptset.cpp` (the spoof checker), `uniset.cpp`'s `_generatePattern` and `util.cpp`'s `escape` (its allowed-character patterns), `uloc.cpp` (the locale ID parser and its language and country tables, which `crates/php-intl/tools/gen_uloc_tables.py` extracts) and `locid.cpp`'s `Locale::init`, `putil.cpp`'s `uprv_getDefaultLocaleID` and `locid.cpp`'s `locale_set_default_internal` (the default locale), `uloc_tag.cpp` (`uloc_forLanguageTag`) and `uloc_keytype.cpp` (the BCP 47 key and type mapping, over the `keyTypeData` and `timezoneTypes` tables of `data/misc/keyTypeData.txt` and `data/misc/timezoneTypes.txt` that `crates/php-intl/tools/gen_keytype.py` extracts), `loclikely.cpp`, `loclikelysubtags.cpp`, `lsr.cpp`, `uscript.cpp` and `uscript_props.cpp`'s right-to-left flags (likely subtags, `uloc_isRightToLeft`, `uscript_getCode`), over the `likely` table of `data/misc/langInfo.txt` and the macroregions of `data/misc/supplementalData.txt` that `crates/php-intl/tools/gen_likely_subtags.py` extracts, `localematcher.cpp`, `locdistance.cpp` and `localeprioritylist.cpp` (`uloc_acceptLanguageFromHTTP`), over the `match` table of `data/misc/langInfo.txt` and the installed locales of `data/locales` (its `.txt` files less the aliases of `LOCALE_DEPS.json` and the locales `BUILDRULES.py` leaves out) that the same tool extracts, `locdispnames.cpp`, `locresdata.cpp` (`uloc_getTableStringWithFallback`), `locid.cpp`'s `Locale::createCanonical` language replacement and `uresbund.cpp`/`uresdata.cpp`'s bundle lookups with fallback (the locale display names), over the `lang`, `region` and `curr` bundles of `data/{lang,region,curr}/*.txt` and the `alias/language` table of `data/misc/metadata.txt` that `crates/php-intl/tools/gen_display_names.py` dumps, over ICU 74.2's `confusables.cfu`, copied unchanged out of `libicudata.so.74` by `crates/php-intl/tools/extract_icu_item.py`, and the Script_Extensions data `crates/php-intl/gen/gen_uspoof.c` dumps, the compiled break rules `brkitr/*.brk` and dictionaries `brkitr/*.dict` of ICU 74.2's data, copied unchanged out of `libicudata.so.74` by `crates/php-intl/tools/extract_icu_brkitr.py`, which also takes the Japanese phrase-breaking `extensions` of `data/brkitr/ja.txt` and the `exceptions/SentenceBreak` abbreviations of `data/brkitr/*.txt`, the grapheme cluster rules `data/brkitr/rules/char.txt`, `messagepattern.cpp`, `uchar.cpp` (`u_digit`, `u_forDigit`), `propname.cpp` (property name matching), `unames.cpp` (character names), and the normalization, character property and character name data (Unicode 15.1) that `crates/php-intl/gen/gen_unorm.c`, `gen_uprops.c` and `gen_uchar.c` dump, and the error code names `gen_errnames.c` dumps | © 2016–2023 Unicode, Inc.; © 1999–2016 International Business Machines Corporation and others | Unicode-3.0 | [ICU-Unicode-3.0.txt](LICENSES/ICU-Unicode-3.0.txt) | `php-intl` (`src/icu4x/collator.rs`, `src/icu4x/coll_bundles.rs`, `src/icu4x/data/`, `src/icu4x/locale_fallback.rs`, `src/icu4x/locale_fallback_data.rs`, `src/rbbi/`, `src/listfmt/`, `src/spoof/`, `src/uloc/`, `src/locdisp/`, `src/idna`, `src/brk.rs`, `src/msgpattern.rs`, `src/norm/data.rs`, `src/uprops/data.rs`, `src/uprops/props.rs`, `src/uprops/digit.rs`, `src/uprops/pnames.rs`, `src/uprops/charname.rs`, `src/uprops/names.rs`, `src/error_names.rs`) |
| PCRE2 10.44 (php-src bundles it in `ext/pcre/pcre2lib`): `pcre2_maketables.c`, and the error texts of `pcre2_error.c` that `crates/php-pcre/gen/gen_errors.c` dumps | © 1997–2012, 2016–2024 University of Cambridge (written by Philip Hazel) | BSD-3-Clause | [PCRE2-BSD-3-Clause.txt](LICENSES/PCRE2-BSD-3-Clause.txt) | `php-pcre` (`src/tables.rs`, `src/error_texts.rs`) |
| Oniguruma 6.9.9: `regerror.c` (the error texts) with the UTF-16 and UTF-32 decoders of `utf16_be.c`, `utf16_le.c`, `utf32_be.c` and `utf32_le.c`, the syntax tables of `regsyntax.c` and `regparse.c` that `crates/php-mbstring/gen/gen_onig_syntax.c` dumps, the single-byte encodings `koi8_r.c`, `iso8859_*.c` and `ascii.c` (their tables dumped by `gen_onig_enc.c`) with the helpers of `regenc.c` they share, the multibyte encodings without Unicode data `euc_jp.c`, `sjis.c`, `big5.c`, `euc_kr.c` and `euc_tw.c` (their byte-length tables dumped by `gen_onig_enc_mb.c`) with `euc_jp_prop.c`, `sjis_prop.c`, the multibyte helpers of `regenc.c` and `onig_is_in_code_range` of `regcomp.c`, the byte-level code of the Unicode encodings `utf8.c`, `utf16_be.c`, `utf16_le.c`, `utf32_be.c` and `utf32_le.c`, the ctype and property-name functions of `unicode.c` over the data of `unicode_property_data.c` (the ctype ranges dumped by `gen_onig_unicode.c`, the property names extracted by `gen_onig_unicode_names.py`), and `unicode.c`'s case folding over the data of `unicode_fold_data.c` and the lookups of `unicode_unfold_key.c` and `unicode_fold1_key.c` to `unicode_fold3_key.c` (dumped by `gen_onig_unicode_fold.c`) | © 2002–2023 K.Kosako | BSD-2-Clause | [Oniguruma-BSD-2-Clause.txt](LICENSES/Oniguruma-BSD-2-Clause.txt) | `php-mbstring` (`src/onig_error.rs`, `src/onig_syntax.rs`, `src/onig_enc.rs`, `src/onig_enc_tables.rs`, `src/onig_enc_mb.rs`, `src/onig_enc_mb_tables.rs`, `src/onig_enc_uni.rs`, `src/onig_unicode_data.rs`, `src/onig_unicode_names.rs`, `src/onig_unicode_fold.rs`, `src/onig_unicode_fold_data.rs`) |
| ferroni 2.9.2 (https://github.com/sebastian-software/ferroni), a Rust port of Oniguruma 6.9.10, vendored with the changes its `PATCHES.md` lists: C's case folding of classes in encodings that are not Unicode, C's error info, C's instructions only (so the stack and retry limits count as C's), and `PUSH_OR_JUMP_EXACT1` under a stack limit | © 2002–2021 K. Kosako (Oniguruma); © 2026 Sebastian Software GmbH (the Rust port) | BSD-2-Clause (`src/scanner.rs` in part MIT, from vscode-oniguruma, © Microsoft Corporation; PHP does not use it) | [ferroni-BSD-2-Clause.txt](LICENSES/ferroni-BSD-2-Clause.txt) | `php-mbstring` (`ferroni/`, the engine of `mb_ereg*`) |
| SQLite 3.45.1: the result-code texts of `sqlite3ErrStr` (`src/main.c`) and the quoting and length limit of `%q` (`src/printf.c`) | none: dedicated to the public domain | public domain | [SQLite-blessing.txt](LICENSES/SQLite-blessing.txt) | `php-sqlite` (`src/ffi.rs`) |
| OpenSSL 3.0.13: the EVP cipher layer (`crypto/evp/evp_enc.c`), the error packing of `crypto/err/err.c`, the generic, GCM, CCM, ChaCha20, ChaCha20-Poly1305, AES key wrap, AES-XTS, AES-SIV, AES-OCB, AES-CBC-HMAC-SHA1/SHA256, triple-DES key wrap, CBC-CTS and NULL cipher providers (`providers/implementations/ciphers/ciphercommon.c`, `ciphercommon_block.c`, `ciphercommon_gcm.c`, `ciphercommon_ccm.c`, `cipher_chacha20.c`, `cipher_chacha20_poly1305.c`, `cipher_aes_wrp.c`, `cipher_aes_xts.c`, `cipher_aes_siv.c`, `cipher_aes_ocb.c`, `cipher_aes_cbc_hmac_sha.c`, `cipher_aes_cbc_hmac_sha1_hw.c`, `cipher_aes_cbc_hmac_sha256_hw.c`, `cipher_tdes_common.c`, `cipher_tdes_wrap.c`, `cipher_cts.c`, `cipher_null.c`), the modes of `crypto/modes/` (`cbc128.c`, `cfb128.c`, `ofb128.c`, `ctr128.c`, `gcm128.c`, `ccm128.c`, `wrap128.c`, `xts128.c`, `siv128.c`, `ocb128.c`), CMAC (`crypto/cmac/cmac.c`), the ChaCha20 block function of `crypto/chacha/chacha_enc.c`, and the digest lookup, Keccak sponge, HMAC and PBKDF2 (`crypto/evp/digest.c`, `crypto/objects/o_names.c`, `crypto/sha/sha3.c`, `crypto/hmac/hmac.c`, `crypto/evp/p5_crpt2.c`, `providers/implementations/digests/sha3_prov.c`, `providers/implementations/kdfs/pbkdf2.c`), with the cipher and digest name tables of libcrypto 3.0.13 | © 1995–2023 The OpenSSL Project Authors | Apache-2.0 | [OpenSSL-Apache-2.0.txt](LICENSES/OpenSSL-Apache-2.0.txt) | `php-openssl` (`src/evp/`) |
| OpenSSL 3.0.13: the asymmetric keys. RSA and RSASSA-PSS (`crypto/rsa/rsa_ossl.c`, `rsa_pk1.c` with Ubuntu's implicit-rejection patch, `rsa_oaep.c`, `rsa_none.c`, `rsa_pss.c`, `rsa_sign.c`, `rsa_gen.c`, `rsa_backend.c`, `rsa_ameth.c`, `providers/common/der/der_rsa_key.c`), the signature providers' setup (`providers/implementations/signature/rsa_sig.c`, `dsa_sig.c`, `ecdsa_sig.c`, `eddsa_sig.c`, `providers/common/securitycheck.c`), DSA and DH (`crypto/dsa/dsa_ossl.c`, `dsa_gen.c`, `crypto/dh/dh_key.c`, `dh_gen.c`, `crypto/ffc/ffc_params_generate.c`), EC (`crypto/ec/ec_lib.c`, `ec_oct.c`, `ecp_oct.c`, `ec_asn1.c`, `ec_key.c`, `ecdsa_ossl.c`, `ecdh_ossl.c`, with the curve table of `ec_curve.c`), X25519, X448, Ed25519 and Ed448 (`crypto/ec/ecx_key.c`, `ecx_meth.c`, `providers/implementations/exchange/ecx_exch.c`, and `crypto/ec/curve448/curve448.c`, `eddsa.c`, © 2015–2016 Cryptography Research, Inc.), PEM and the key encodings (`crypto/pem/pem_lib.c`, `pem_pkey.c`, `crypto/evp/encode.c`, `evp_pkey.c`, `crypto/x509/x_pubkey.c`, `crypto/asn1/tasn_dec.c`, `providers/implementations/encode_decode/decode_der2key.c`, `decode_pem2der.c`, `decode_epki2pki.c`, `encode_key2any.c`), encrypted PKCS#8 (`crypto/pkcs12/p12_decr.c`, `p12_p8e.c`, `crypto/asn1/p5_pbev2.c`), the object table of `crypto/objects/obj_dat.c` and `obj_dat.h`, the random-state files of `crypto/rand/randfile.c`, and the error strings of `crypto/err/err.c` with the generated `*_err.c` tables | © 1995–2023 The OpenSSL Project Authors | Apache-2.0 | [OpenSSL-Apache-2.0.txt](LICENSES/OpenSSL-Apache-2.0.txt) | `php-openssl` (`src/pk/`, `src/asym.rs`, `src/errstr.rs`, `src/obj.rs`) |
| OpenSSL 3.0.13: X.509 certificates. The certificate and name decoding (`crypto/x509/x_x509.c`, `x_name.c`, `x_pubkey.c`, `x_exten.c`, `x509_obj.c`, `x509_cmp.c`), the strings and integers (`crypto/asn1/a_mbstr.c`, `a_strex.c` with `charmap.h`, `a_utf8.c`, `a_int.c`, `a_print.c`), the extension printers (`crypto/x509/v3_prn.c`, `v3_utl.c`, `v3_san.c`, `v3_bcons.c`, `v3_bitst.c`, `v3_extku.c`, `v3_skid.c`, `v3_akid.c`, `v3_crld.c`, `v3_info.c`, `v3_ia5.c`, `v3_int.c`, `v3_cpols.c`, `v3_pcons.c`, `v3_pmaps.c`, `v3_tlsf.c`, `v3_pku.c`, `v3_ncons.c`, `v3_enum.c`, `v3_sxnet.c`, `v3_pci.c`, `v3_pcia.c`, `v3_utf8.c`, `v3_ist.c`, `v3_admis.c`, `v3_addr.c`, `v3_asid.c`, `crypto/ocsp/v3_ocsp.c`, `ocsp_asn.c`, `crypto/ct/ct_x509v3.c`, `ct_oct.c`, `ct_sct.c`, `ct_prn.c`, `crypto/bio/bio_dump.c`, `crypto/asn1/f_string.c`), the certificate and request text (`crypto/x509/t_x509.c`, `t_req.c`, `X509_NAME_print` of `x_name.c`, `crypto/asn1/a_time.c`, `f_int.c`, `t_pkey.c`, `crypto/asn1_dsa.c`, `crypto/o_time.c`, the signature printers of `crypto/rsa/rsa_ameth.c` and `crypto/dsa/dsa_ameth.c`, `crypto/rsa/rsa_schemes.c`, `crypto/evp/p_lib.c`, `crypto/evp/ec_support.c`, `crypto/bio/bf_prefix.c` and `providers/implementations/encode_decode/encode_key2text.c`, with the explicit curve parameters of `crypto/ec/ec_asn1.c` and the DH named groups of `crypto/ffc/ffc_dh.c`, `crypto/dh/dh_group_params.c` and `crypto/bn/bn_dh.c`), request decoding (`crypto/x509/x_req.c`, `x509_req.c`, `x_attrib.c`), the purpose checks (`crypto/x509/v3_purp.c`, with the signature table of `crypto/objects/obj_xref.h`), signature verification and key matching (`crypto/x509/x_all.c`, `crypto/asn1/a_verify.c`, `crypto/evp/p_lib.c`, `crypto/evp/keymgmt_lib.c`, `crypto/asn1/x_algor.c`, `crypto/ffc/ffc_params.c`, `crypto/objects/obj_xref.c`, `crypto/core_namemap.c`, and the `match` functions of `providers/implementations/keymgmt/rsa_kmgmt.c`, `dsa_kmgmt.c`, `dh_kmgmt.c`, `ec_kmgmt.c`, `ecx_kmgmt.c`), PKCS#12 reading and writing (`crypto/pkcs12/p12_kiss.c`, `p12_crt.c`, `p12_attr.c`, `p12_mutl.c`, `p12_key.c`, `p12_crpt.c`, `p12_decr.c`, `p12_add.c`, `p12_utl.c`, `crypto/evp/evp_pbe.c`, the `SET OF` ordering of `crypto/asn1/tasn_enc.c` and the PKCS12KDF of `providers/implementations/kdfs/pkcs12kdf.c`), PKCS#7 and CMS reading (`crypto/pkcs7/pk7_asn1.c`, `crypto/cms/cms_asn1.c`, the `INT32` of `crypto/asn1/x_int64.c`, `PEM_read_bio_PKCS7` and `PEM_read_bio_CMS` of `crypto/pem/pem_lib.c` and `pem_all.c`, with the CRL decoding of `crypto/x509/x_crl.c`), and Netscape SPKI (`crypto/x509/x509spki.c`, the template decoder of `crypto/asn1/tasn_dec.c` with `asn1_lib.c`, `a_bitstr.c`, `a_object.c`, `a_int.c`, the signing of `crypto/asn1/a_sign.c`, and the signature AlgorithmIdentifiers of `providers/common/der/der_rsa_key.c`, `der_dsa_key.c`, `der_ec_key.c`, `der_ecx_key.c`) | © 1995–2023 The OpenSSL Project Authors | Apache-2.0 | [OpenSSL-Apache-2.0.txt](LICENSES/OpenSSL-Apache-2.0.txt) | `php-openssl` (`src/cert/`) |
| zlib 1.3: `deflate.c`, `trees.c`, `inflate.c`, `inffast.c`, `inftrees.c`, `adler32.c`, `crc32.c` and the error texts of `zutil.c` | © 1995–2023 Jean-loup Gailly and Mark Adler | Zlib | [zlib-Zlib.txt](LICENSES/zlib-Zlib.txt) | `php-zlib` (`src/zlib/`) |
| libsodium 1.0.18: `sodium/utils.c`, `sodium/codecs.c`, the ChaCha20, XChaCha20, Salsa20, XSalsa20, HChaCha20 and HSalsa20 cores and streams with the SSSE3/AVX2 ChaCha20 (`crypto_stream/chacha20/dolbeau/`) and SSE2/AVX2 Salsa20 (`crypto_stream/salsa20/xmm6int/`) kernels of Romain Dolbeau, Poly1305 (donna, and the SSE2 `crypto_onetimeauth/poly1305/sse2/` after Andrew Moon's poly1305-donna), the ChaCha20-Poly1305 (original, IETF, XChaCha20) and AES-256-GCM AEADs (the GCM construction over the `aes` and `ghash` crates, and the AES-NI/PCLMULQDQ `crypto_aead/aes256gcm/aesni/` code), `crypto_secretbox`, `crypto_box` incl. sealed boxes, SipHash-2-4, HMAC-SHA-256/512/512-256 (over the `sha2` crate), the Ed25519/X25519/ristretto255 ref10 code with its base-point tables (and an AVX2 X25519 ladder over ref10's `fe_25_5` limbs), `crypto_sign`, BLAKE2b with `crypto_generichash` and `crypto_kdf`, `crypto_secretstream_xchacha20poly1305`, Argon2i/Argon2id with their string encoding, and `randombytes` | © 2013–2019 Frank Denis | ISC | [libsodium-ISC.txt](LICENSES/libsodium-ISC.txt) | `php-sodium` (`src/sodium/`) |
| libsodium 1.0.18's Argon2 (`crypto_pwhash/argon2/`, with the SSSE3/AVX2 `argon2-fill-block-*.c` and `blamka-round-*.h`) and BLAKE2b code (`crypto_generichash/blake2b/ref/`, with the SSSE3/AVX2 `blake2b-compress-*.c`) | Daniel Dinu, Dmitry Khovratovich, Jean-Philippe Aumasson, Samuel Neves | CC0-1.0 | (public-domain dedication; the file headers name it) | `php-sodium` (`src/sodium/argon2.rs`, `src/sodium/argon2/`, `src/sodium/blake2b.rs`, `src/sodium/blake2b/`) |
| libsodium 1.0.18's scrypt (`crypto_pwhash/scryptsalsa208sha256/`: `crypto_scrypt-common.c`, `pbkdf2-sha256.c`, `nosse/pwhash_scryptsalsa208sha256_nosse.c`, `sse/pwhash_scryptsalsa208sha256_sse.c`) | © 2005–2009 Colin Percival, © 2012–2013 Alexander Peslyak | BSD-2-Clause | [scrypt-BSD-2-Clause.txt](LICENSES/scrypt-BSD-2-Clause.txt) | `php-sodium` (`src/sodium/scrypt.rs`, `src/sodium/scrypt/sse2.rs`) |
| bzip2 1.0.8: `blocksort.c`, `compress.c`, `decompress.c`, `huffman.c`, `bzlib.c` (the stream layer and `BZ2_bz__AssertH__fail`), `crctable.c` and `randtable.c` | © 1996–2019 Julian R Seward | bzip2-1.0.6 | [bzip2-bzip2-1.0.6.txt](LICENSES/bzip2-bzip2-1.0.6.txt) | `php-bz2` (`src/bzip2/`) |

## Not ported, only used

The oracle and test tree under `modules/php-src` (gitignored, fetched by
`scripts/fetch-phpt-tests.sh`) keeps php-src's own license. `tools/lcov` is
GPL-2.0-or-later. System libraries linked at build or run time (OpenSSL,
ICU, libcurl, libzip, and the
image-format libraries the libgd port calls: libpng, libjpeg, libwebp,
libXpm and FreeType, and Oniguruma, which only php-mbstring's
`onig-oracle` tests link) keep their own licenses, and so do the
Rust crates it depends on, among them Turso (`turso_core`, `turso_sqlite`,
MIT), the database engine of `php-sqlite`, and ICU4X (`icu_collator`,
`icu_normalizer`, `icu_provider` and the other `icu_*` crates, © 2020–2024
Unicode, Inc., Unicode-3.0, [ICU4X-Unicode-3.0.txt](LICENSES/ICU4X-Unicode-3.0.txt)),
the collation engine of `php-intl`. Apart from the ports listed in
the section above, this repository contains none of their code, with one
exception: pcre2-oxide 0.1.5, the regular-expression engine of `php-pcre`, a
port of PCRE2 10.50 to safe Rust (PCRE2 © 1997–2007 University of Cambridge,
© 2007–2024 Philip Hazel, JIT © 2010–2024 Zoltan Herczeg; Unicode data
© 1991–2025 Unicode, Inc.), under BSD-3-Clause WITH PCRE2-exception AND
Unicode-3.0, whose texts are
[pcre2-oxide-BSD-3-Clause-WITH-PCRE2-exception.txt](LICENSES/pcre2-oxide-BSD-3-Clause-WITH-PCRE2-exception.txt)
and [pcre2-oxide-Unicode-3.0.txt](LICENSES/pcre2-oxide-Unicode-3.0.txt), is
vendored in `crates/php-pcre/pcre2-oxide` with its own notices and licence
files, its parser patched to PCRE2 10.44's syntax and error offsets and its
Unicode tables replaced with those of php-src's bundled PCRE2 10.44
(`ext/pcre/pcre2lib/pcre2_ucd.c` and its companions, Unicode 15.0.0, same
licence); its `PATCHES.md` lists the changes. Its companion
pcre2-oxide-jit 0.1.5 (`crates/pcre2-jit` of the same repository, under the
same licence and notices), which gives common patterns machine code made
with Cranelift (crates.io, Apache-2.0 WITH LLVM-exception), is vendored
beside it in `crates/php-pcre/pcre2-oxide-jit`, with its own `PATCHES.md`.

## Keeping this file current

A new port of a bundled library, or of a php-src file that carries its own
third-party notice, gets a row here. If its license text is not already in
`LICENSES/`, copy it there unchanged from php-src.
