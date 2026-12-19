// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Minimal browser-safe compatibility shims for functions/extensions that
//! WordPress or MediaWiki require when heavy native C libraries (OpenSSL,
//! libmagic, ICU 30 MB data table, iconv) are omitted from the stripped WASM
//! binary.

use php_runtime::{Value, ZStr};
use php_vm::ext::{Args, ClassBuilder, Extension, ModuleBuilder, VmResult};
use php_vm::func::flags as mflags;
use php_vm::Vm;

/// Registers lightweight browser-safe helpers (`openssl_random_pseudo_bytes`,
/// `iconv`, `posix_*`).
#[derive(Debug)]
pub struct WasmCompat;

/// Lightweight pure-Rust `fileinfo` extension shim for browser WASM builds
/// (avoids bundling `libmagic` + its 7 MB magic database).
#[derive(Debug)]
pub struct WasmFileinfoCompat;

/// Lightweight pure-Rust `intl` extension shim for browser WASM builds
/// (avoids bundling ICU's ~30 MB `icudt` data table while satisfying MediaWiki
/// and WordPress startup/normalization checks).
#[derive(Debug)]
pub struct WasmIntlCompat;

fn openssl_random_pseudo_bytes(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let len = a.int(0);
    if len <= 0 {
        return Err(vm.throw(
            "ValueError",
            "openssl_random_pseudo_bytes(): Argument #1 ($length) must be greater than 0",
        ));
    }
    let buf = php_random::csprng::random_bytes(len).map_err(|_| {
        vm.throw(
            "Random\\RandomException",
            "Could not gather sufficient random data",
        )
    })?;
    if a.passed.get(1).copied().unwrap_or(false) {
        a.set_ref(1, Value::Bool(true));
    }
    Ok(Value::Str(ZStr::from(buf)))
}

#[allow(clippy::unnecessary_wraps)]
fn iconv_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    // Browser bundles are UTF-8; return input bytes directly for UTF-8/ASCII.
    let s = a.str_bytes(2).unwrap_or_default();
    Ok(Value::Str(ZStr::from(s)))
}

#[allow(clippy::unnecessary_wraps)]
fn iconv_strlen_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let s = a.str_bytes(0).unwrap_or_default();
    let count = String::from_utf8_lossy(s).chars().count();
    Ok(Value::Int(i64::try_from(count).unwrap_or(0)))
}

#[allow(clippy::unnecessary_wraps)]
fn iconv_substr_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let s = String::from_utf8_lossy(a.str_bytes(0).unwrap_or_default());
    let chars: Vec<char> = s.chars().collect();
    let total = i64::try_from(chars.len()).unwrap_or(0);
    let mut start = a.int(1);
    if start < 0 {
        start = (total + start).max(0);
    }
    let start_u = usize::try_from(start.min(total)).unwrap_or(0);
    let has_len = a.passed.get(2).copied().unwrap_or(false) && !a.at(2).is_null();
    let end_u = if has_len {
        let len = a.int(2);
        if len < 0 {
            let e = (total + len).max(start);
            usize::try_from(e.min(total)).unwrap_or(start_u)
        } else {
            usize::try_from((start + len).min(total)).unwrap_or(chars.len())
        }
    } else {
        chars.len()
    };
    let out: String = chars[start_u..end_u].iter().collect();
    Ok(Value::Str(ZStr::from(out)))
}

#[allow(clippy::unnecessary_wraps)]
fn posix_uid(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Int(1000))
}

#[allow(clippy::unnecessary_wraps)]
fn posix_isatty(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Bool(false))
}

fn sniff_mime(bytes: &[u8], path_hint: Option<&str>) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return "image/png";
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return "image/jpeg";
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return "image/gif";
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp";
    }
    if bytes.starts_with(b"%PDF-") {
        return "application/pdf";
    }
    if bytes.starts_with(b"\x1f\x8b") {
        return "application/gzip";
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return "application/zip";
    }
    if let Some(p) = path_hint {
        if let Some((_, ext)) = p.rsplit_once('.') {
            return match ext.to_ascii_lowercase().as_str() {
                "html" | "htm" => "text/html",
                "css" => "text/css",
                "js" | "mjs" => "application/javascript",
                "json" => "application/json",
                "xml" => "application/xml",
                "svg" => "image/svg+xml",
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "gif" => "image/gif",
                "webp" => "image/webp",
                "ico" => "image/x-icon",
                "php" => "text/x-php",
                "txt" | "md" => "text/plain",
                _ => "application/octet-stream",
            };
        }
    }
    if std::str::from_utf8(bytes).is_ok() {
        "text/plain"
    } else {
        "application/octet-stream"
    }
}

#[allow(clippy::unnecessary_wraps)]
fn mime_content_type_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let path = a
        .str_bytes(0)
        .map(|b| String::from_utf8_lossy(b).into_owned());
    let Some(path) = path else {
        return Ok(Value::Bool(false));
    };
    let head = std::fs::read(&path).unwrap_or_default();
    let sample = &head[..head.len().min(64)];
    Ok(Value::Str(ZStr::from(sniff_mime(sample, Some(&path)))))
}

#[allow(clippy::unnecessary_wraps)]
fn finfo_ctor_shim(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Null)
}

#[allow(clippy::unnecessary_wraps)]
fn finfo_file_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let path = a
        .str_bytes(0)
        .map(|b| String::from_utf8_lossy(b).into_owned());
    let Some(path) = path else {
        return Ok(Value::Bool(false));
    };
    let head = std::fs::read(&path).unwrap_or_default();
    let sample = &head[..head.len().min(64)];
    Ok(Value::Str(ZStr::from(sniff_mime(sample, Some(&path)))))
}

#[allow(clippy::unnecessary_wraps)]
fn finfo_buffer_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let data = a.str_bytes(0).unwrap_or_default();
    Ok(Value::Str(ZStr::from(sniff_mime(data, None))))
}

#[allow(clippy::unnecessary_wraps)]
fn intl_is_failure_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(Value::Bool(a.int(0) > 0))
}

#[allow(clippy::unnecessary_wraps)]
fn intl_get_error_code_shim(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Int(0))
}

#[allow(clippy::unnecessary_wraps)]
fn intl_get_error_message_shim(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Str(ZStr::from("U_ZERO_ERROR")))
}

#[allow(clippy::unnecessary_wraps)]
fn normalizer_normalize_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let s = a.str_bytes(0).unwrap_or_default();
    Ok(Value::Str(ZStr::from(s)))
}

#[allow(clippy::unnecessary_wraps)]
fn normalizer_is_normalized_shim(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Bool(true))
}

#[allow(clippy::unnecessary_wraps)]
fn idn_passthrough_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let s = a.str_bytes(0).unwrap_or_default();
    Ok(Value::Str(ZStr::from(s)))
}

#[allow(clippy::unnecessary_wraps)]
fn locale_get_default_shim(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Str(ZStr::from("en_US")))
}

#[allow(clippy::unnecessary_wraps)]
fn locale_canonicalize_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let s = a.str_bytes(0).unwrap_or_default();
    Ok(Value::Str(ZStr::from(s)))
}

#[allow(clippy::unnecessary_wraps)]
fn nf_ctor_shim(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Null)
}

fn nf_create_shim(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let Some(cls) = vm.find_class(b"NumberFormatter") else {
        return Ok(Value::Null);
    };
    let obj = vm.new_object(&cls)?;
    Ok(Value::Object(obj))
}

#[allow(clippy::unnecessary_wraps)]
fn nf_get_attr_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    // GROUPING_SIZE (10) => 3, everything else => 0.
    Ok(Value::Int(if a.int(0) == 10 { 3 } else { 0 }))
}

#[allow(clippy::unnecessary_wraps)]
fn nf_set_true_shim(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Bool(true))
}

#[allow(clippy::unnecessary_wraps)]
fn nf_get_symbol_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(Value::Str(ZStr::from(if a.int(0) == 0 {
        "."
    } else {
        ","
    })))
}

#[allow(clippy::unnecessary_wraps)]
fn nf_format_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let val = a.at(0);
    let out = match val.as_int() {
        Some(n) => format_grouped_int(n),
        None => {
            let f = a.float(0);
            if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 {
                #[allow(clippy::cast_possible_truncation)]
                format_grouped_int(f as i64)
            } else {
                format!("{f}")
            }
        }
    };
    Ok(Value::Str(ZStr::from(out)))
}

fn format_grouped_int(n: i64) -> String {
    let neg = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + usize::from(neg));
    if neg {
        out.push('-');
    }
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn collator_create_shim(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let Some(cls) = vm.find_class(b"Collator") else {
        return Ok(Value::Null);
    };
    let obj = vm.new_object(&cls)?;
    Ok(Value::Object(obj))
}

#[allow(clippy::unnecessary_wraps)]
fn collator_compare_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let s1 = a.str_bytes(0).unwrap_or_default();
    let s2 = a.str_bytes(1).unwrap_or_default();
    let cmp = match s1.cmp(s2) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    };
    Ok(Value::Int(cmp))
}

#[allow(clippy::unnecessary_wraps)]
fn collator_sort_key_shim(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let s = a.str_bytes(0).unwrap_or_default();
    Ok(Value::Str(ZStr::from(s)))
}

impl Extension for WasmCompat {
    fn name(&self) -> &'static str {
        "wasm_compat"
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        m.function_static(
            "openssl_random_pseudo_bytes(int $length, &$strong_result = null): string",
            openssl_random_pseudo_bytes,
        );
        m.function_static(
            "iconv(string $from_encoding, string $to_encoding, string $string): string|false",
            iconv_shim,
        );
        m.function_static(
            "iconv_strlen(string $string, ?string $encoding = null): int|false",
            iconv_strlen_shim,
        );
        m.function_static(
            "iconv_substr(string $string, int $offset, ?int $length = null, ?string $encoding = null): string|false",
            iconv_substr_shim,
        );
        m.function_static("posix_getuid(): int", posix_uid);
        m.function_static("posix_geteuid(): int", posix_uid);
        m.function_static("posix_getgid(): int", posix_uid);
        m.function_static("posix_getegid(): int", posix_uid);
        m.function_static("posix_isatty(mixed $file_descriptor): bool", posix_isatty);
    }
}

impl Extension for WasmFileinfoCompat {
    fn name(&self) -> &'static str {
        "fileinfo"
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        m.constant("FILEINFO_NONE", Value::Int(0));
        m.constant("FILEINFO_SYMLINK", Value::Int(2));
        m.constant("FILEINFO_MIME_TYPE", Value::Int(16));
        m.constant("FILEINFO_MIME_ENCODING", Value::Int(1024));
        m.constant("FILEINFO_MIME", Value::Int(1040));
        m.function_static(
            "mime_content_type(mixed $filename): string|false",
            mime_content_type_shim,
        );
        ClassBuilder::new("finfo")
            .method(
                "__construct(int $flags = 0, ?string $magic_database = null)",
                mflags::PUBLIC,
                finfo_ctor_shim,
            )
            .method(
                "file(string $filename, int $flags = 0, mixed $context = null): string|false",
                mflags::PUBLIC,
                finfo_file_shim,
            )
            .method(
                "buffer(string $string, int $flags = 0, mixed $context = null): string|false",
                mflags::PUBLIC,
                finfo_buffer_shim,
            )
            .register(m.vm());
    }
}

impl Extension for WasmIntlCompat {
    fn name(&self) -> &'static str {
        "intl"
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        m.constant("INTL_IDNA_VARIANT_UTS46", Value::Int(1));
        m.constant("INTL_ICU_VERSION", Value::Str(ZStr::from("74.2-wasm")));
        m.constant("INTL_ICU_DATA_VERSION", Value::Str(ZStr::from("74.2-wasm")));
        m.function_static(
            "intl_is_failure(int $errorCode): bool",
            intl_is_failure_shim,
        );
        m.function_static("intl_get_error_code(): int", intl_get_error_code_shim);
        m.function_static(
            "intl_get_error_message(): string",
            intl_get_error_message_shim,
        );
        m.function_static(
            "normalizer_normalize(string $string, int $form = 4): string|false",
            normalizer_normalize_shim,
        );
        m.function_static(
            "normalizer_is_normalized(string $string, int $form = 4): bool",
            normalizer_is_normalized_shim,
        );
        m.function_static(
            "idn_to_ascii(string $domain, int $flags = 0, int $variant = 1, &$idna_info = null): string|false",
            idn_passthrough_shim,
        );
        m.function_static(
            "idn_to_utf8(string $domain, int $flags = 0, int $variant = 1, &$idna_info = null): string|false",
            idn_passthrough_shim,
        );
        ClassBuilder::new("Normalizer")
            .constant("FORM_D", Value::Int(2))
            .constant("NFD", Value::Int(2))
            .constant("FORM_KD", Value::Int(3))
            .constant("NFKD", Value::Int(3))
            .constant("FORM_C", Value::Int(4))
            .constant("NFC", Value::Int(4))
            .constant("FORM_KC", Value::Int(5))
            .constant("NFKC", Value::Int(5))
            .method(
                "normalize(string $string, int $form = 4): string|false",
                mflags::PUBLIC | mflags::STATIC,
                normalizer_normalize_shim,
            )
            .method(
                "isNormalized(string $string, int $form = 4): bool",
                mflags::PUBLIC | mflags::STATIC,
                normalizer_is_normalized_shim,
            )
            .register(m.vm());
        ClassBuilder::new("Locale")
            .method(
                "getDefault(): string",
                mflags::PUBLIC | mflags::STATIC,
                locale_get_default_shim,
            )
            .method(
                "canonicalize(string $locale): ?string",
                mflags::PUBLIC | mflags::STATIC,
                locale_canonicalize_shim,
            )
            .register(m.vm());
        ClassBuilder::new("NumberFormatter")
            .constant("PATTERN_DECIMAL", Value::Int(0))
            .constant("DECIMAL", Value::Int(1))
            .constant("CURRENCY", Value::Int(2))
            .constant("PERCENT", Value::Int(3))
            .constant("SCIENTIFIC", Value::Int(4))
            .constant("SPELLOUT", Value::Int(5))
            .constant("ORDINAL", Value::Int(6))
            .constant("DURATION", Value::Int(7))
            .constant("PATTERN_RULEBASED", Value::Int(9))
            .constant("DEFAULT_STYLE", Value::Int(1))
            .constant("GROUPING_USED", Value::Int(1))
            .constant("DECIMAL_ALWAYS_SHOWN", Value::Int(2))
            .constant("MAX_INTEGER_DIGITS", Value::Int(3))
            .constant("MIN_INTEGER_DIGITS", Value::Int(4))
            .constant("INTEGER_DIGITS", Value::Int(5))
            .constant("MAX_FRACTION_DIGITS", Value::Int(6))
            .constant("MIN_FRACTION_DIGITS", Value::Int(7))
            .constant("FRACTION_DIGITS", Value::Int(8))
            .constant("GROUPING_SIZE", Value::Int(10))
            .constant("DECIMAL_SEPARATOR_SYMBOL", Value::Int(0))
            .constant("GROUPING_SEPARATOR_SYMBOL", Value::Int(1))
            .constant("TYPE_DEFAULT", Value::Int(0))
            .constant("TYPE_INT32", Value::Int(1))
            .constant("TYPE_INT64", Value::Int(2))
            .constant("TYPE_DOUBLE", Value::Int(3))
            .method(
                "__construct(string $locale, int $style = 1, ?string $pattern = null)",
                mflags::PUBLIC,
                nf_ctor_shim,
            )
            .method(
                "create(string $locale, int $style = 1, ?string $pattern = null): ?NumberFormatter",
                mflags::PUBLIC | mflags::STATIC,
                nf_create_shim,
            )
            .method(
                "getAttribute(int $attribute): int|float|false",
                mflags::PUBLIC,
                nf_get_attr_shim,
            )
            .method(
                "setAttribute(int $attribute, int|float $value): bool",
                mflags::PUBLIC,
                nf_set_true_shim,
            )
            .method(
                "getSymbol(int $symbol): string|false",
                mflags::PUBLIC,
                nf_get_symbol_shim,
            )
            .method(
                "setSymbol(int $symbol, string $value): bool",
                mflags::PUBLIC,
                nf_set_true_shim,
            )
            .method(
                "format(int|float $num, int $type = 0): string|false",
                mflags::PUBLIC,
                nf_format_shim,
            )
            .method(
                "getErrorCode(): int",
                mflags::PUBLIC,
                intl_get_error_code_shim,
            )
            .method(
                "getErrorMessage(): string",
                mflags::PUBLIC,
                intl_get_error_message_shim,
            )
            .register(m.vm());
        ClassBuilder::new("Collator")
            .constant("PRIMARY", Value::Int(0))
            .constant("SECONDARY", Value::Int(1))
            .constant("TERTIARY", Value::Int(2))
            .constant("DEFAULT_VALUE", Value::Int(-1))
            .constant("NUMERIC_COLLATION", Value::Int(7))
            .constant("ON", Value::Int(17))
            .constant("OFF", Value::Int(16))
            .method(
                "__construct(string $locale = 'root')",
                mflags::PUBLIC,
                nf_ctor_shim,
            )
            .method(
                "create(string $locale = 'root'): ?Collator",
                mflags::PUBLIC | mflags::STATIC,
                collator_create_shim,
            )
            .method(
                "setAttribute(int $attribute, int $value): bool",
                mflags::PUBLIC,
                nf_set_true_shim,
            )
            .method(
                "setStrength(int $strength): bool",
                mflags::PUBLIC,
                nf_set_true_shim,
            )
            .method(
                "compare(string $string1, string $string2): int|false",
                mflags::PUBLIC,
                collator_compare_shim,
            )
            .method(
                "getSortKey(string $string): string|false",
                mflags::PUBLIC,
                collator_sort_key_shim,
            )
            .register(m.vm());
    }
}
