// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ferricphp.wasm`: Emscripten WebAssembly entry point for client-side
//! PHP execution (interactive PHP playground, WordPress, MediaWiki).
//!
//! Exports a small C ABI for JavaScript (Web Worker or Node.js):
//! - `php_wasm_init()`: pre-warms the persistent VM and opcache.
//! - `php_wasm_eval(code_ptr, code_len) -> *mut u8`: executes inline PHP code.
//! - `php_wasm_request(req_json_ptr, req_json_len, body_ptr, body_len) -> *mut u8`:
//!   dispatches a full CGI/HTTP request against Emscripten's `MEMFS`.
//! - `php_wasm_free_buf(ptr)`: frees a response buffer returned above.
//!
//! Response buffer layout (little-endian):
//!   `[u32 total_bytes_following][u32 meta_json_len][meta_json UTF-8][raw body bytes]`

mod compat;

use php_cli_server::parser::Method;
use php_cli_server::request::Request;
use php_cli_server::sapi::{
    CgiInfo, CliServerModule, FastCgiStreams, PreparedVm, RequestCtx, ServerConfig, ServerOutput,
};
use php_runtime::{ArrayKey, CollectingContext, HashTable, Kind, Value, ZArray, ZStr};
use php_vm::ext::Extension;
use php_vm::{Vm, VmOptions};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

/// All extensions linked into the stripped WASM engine.
fn wasm_extensions() -> Vec<Box<dyn Extension>> {
    vec![
        Box::new(php_ext_stdstr::StdStr),
        Box::new(php_ext_streams::Streams),
        Box::new(php_ext_date::Date),
        Box::new(php_ext_ctype::Ctype),
        Box::new(php_ext_json::Json),
        Box::new(php_ext_hash::Hash),
        Box::new(php_ext_random::Random),
        Box::new(php_ext_filter::Filter),
        Box::new(php_ext_pcre::Pcre),
        Box::new(php_ext_stdarr::StdArray),
        Box::new(php_ext_stdmisc::StdMisc),
        Box::new(php_ext_spl::Spl),
        Box::new(php_ext_mbstring::Mbstring),
        Box::new(php_ext_pdo::Pdo),
        Box::new(php_ext_session::Session),
        Box::new(php_ext_exif::Exif),
        Box::new(php_ext_uri::Uri),
        Box::new(php_ext_zlib::Zlib),
        Box::new(php_ext_zlib::Bz2),
        Box::new(php_ext_calendar::Calendar),
        Box::new(php_ext_bcmath::Bcmath),
        Box::new(php_ext_tokenizer::Tokenizer),
        Box::new(php_ext_xml::Libxml),
        Box::new(php_ext_xml::Xml),
        Box::new(php_ext_xml::XmlWriter),
        Box::new(php_ext_xmlreader::XmlReaderExt),
        Box::new(php_ext_simplexml::SimpleXml),
        Box::new(php_ext_dom::Dom),
        Box::new(php_ext_opcache::Opcache),
        Box::new(compat::WasmCompat),
        Box::new(compat::WasmFileinfoCompat),
        Box::new(compat::WasmIntlCompat),
    ]
}

fn default_ini() -> Vec<(String, String)> {
    vec![
        ("memory_limit".into(), "512M".into()),
        ("max_execution_time".into(), "30".into()),
        ("display_errors".into(), "0".into()),
        ("html_errors".into(), "0".into()),
        ("log_errors".into(), "1".into()),
        ("error_reporting".into(), "22527".into()), // E_ALL & ~E_DEPRECATED & ~E_STRICT
        ("output_buffering".into(), "4096".into()),
        ("implicit_flush".into(), "0".into()),
        ("date.timezone".into(), "UTC".into()),
        ("default_charset".into(), "UTF-8".into()),
        ("zend.assertions".into(), "-1".into()),
        ("pcre.jit".into(), "0".into()),
        ("opcache.enable".into(), "1".into()),
        ("opcache.enable_cli".into(), "1".into()),
        ("opcache.validate_timestamps".into(), "0".into()),
        ("opcache.memory_consumption".into(), "64".into()),
        ("session.save_path".into(), "/tmp".into()),
        ("sys_temp_dir".into(), "/tmp".into()),
        ("upload_tmp_dir".into(), "/tmp".into()),
    ]
}

thread_local! {
    static WARM_VM: RefCell<Option<PreparedVm>> = const { RefCell::new(None) };
    static LIVE_BUFS: RefCell<HashMap<usize, Box<[u8]>>> = RefCell::new(HashMap::new());
    static EVAL_SEQ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn take_or_create_vm() -> PreparedVm {
    if let Some(vm) = WARM_VM.with(|w| w.borrow_mut().take()) {
        return vm;
    }
    let _ = std::fs::create_dir_all("/tmp");
    let opts = VmOptions { ini: default_ini() };
    let mut exts = wasm_extensions();
    exts.push(Box::new(CliServerModule {
        cgi: true,
        fpm: false,
    }));
    let refs: Vec<&dyn Extension> = exts.iter().map(AsRef::as_ref).collect();
    let slot = Rc::new(RefCell::new(None));
    let vm = Box::new(Vm::with_extensions(
        &opts,
        Box::new(ServerOutput(slot.clone())),
        &refs,
    ));
    PreparedVm { vm, slot }
}

fn return_warm_vm(mut prepared: PreparedVm) {
    prepared.vm.log_hook = None;
    prepared.vm.ini_deactivate();
    prepared.vm.request_reset();
    WARM_VM.with(|w| *w.borrow_mut() = Some(prepared));
}

#[derive(Debug, Default)]
struct WasmStreams {
    stdout: RefCell<Vec<u8>>,
    stderr: RefCell<Vec<u8>>,
}

impl FastCgiStreams for WasmStreams {
    fn stdout(&self, data: &[u8]) -> bool {
        self.stdout.borrow_mut().extend_from_slice(data);
        true
    }

    fn stderr(&self, data: &[u8]) -> bool {
        self.stderr.borrow_mut().extend_from_slice(data);
        true
    }

    fn flush(&self) -> bool {
        true
    }

    fn peer_watchable(&self) -> bool {
        false
    }
}

fn method_from(name: &[u8]) -> Method {
    match name {
        b"POST" => Method::Post,
        b"HEAD" => Method::Head,
        b"PUT" => Method::Put,
        b"DELETE" => Method::Delete,
        b"PATCH" => Method::Patch,
        b"OPTIONS" => Method::Options,
        _ => Method::Get,
    }
}

fn get_str_field(arr: &ZArray, key: &str, default: &str) -> String {
    match arr.get_str(key).map(Value::kind) {
        Some(Kind::Str(s)) => s.to_string_lossy(),
        _ => default.to_string(),
    }
}

fn get_bool_field(arr: &ZArray, key: &str, default: bool) -> bool {
    match arr.get_str(key).map(Value::kind) {
        Some(Kind::Bool(b)) => *b,
        _ => default,
    }
}

fn get_u16_field(arr: &ZArray, key: &str, default: u16) -> u16 {
    match arr.get_str(key).map(Value::kind) {
        Some(Kind::Int(i)) => u16::try_from(*i).unwrap_or(default),
        _ => default,
    }
}

fn split_cgi_response(raw: &[u8]) -> (u16, Vec<(String, String)>, &[u8]) {
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| (p, 4))
        .or_else(|| raw.windows(2).position(|w| w == b"\n\n").map(|p| (p, 2)));
    let (head_bytes, body) = match sep {
        Some((p, n)) => (&raw[..p], &raw[p + n..]),
        None => (&b""[..], raw),
    };

    let mut status: u16 = 200;
    let mut headers = Vec::new();
    for line in head_bytes.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        let name = String::from_utf8_lossy(&line[..colon]).trim().to_string();
        let val = String::from_utf8_lossy(&line[colon + 1..])
            .trim()
            .to_string();
        if name.eq_ignore_ascii_case("status") {
            if let Some(code_str) = val.split_whitespace().next() {
                if let Ok(code) = code_str.parse::<u16>() {
                    status = code;
                }
            }
            continue;
        }
        headers.push((name, val));
    }
    (status, headers, body)
}

fn pack_response(
    status: u16,
    headers: &[(String, String)],
    stderr: &[u8],
    elapsed_ms: f64,
    body: &[u8],
) -> *mut u8 {
    let mut meta = HashTable::with_capacity(6);
    meta.insert(
        ArrayKey::Str(ZStr::from("status")),
        Value::Int(i64::from(status)),
    );
    let mut hdr_rows = Vec::with_capacity(headers.len());
    for (k, v) in headers {
        let pair = ZArray::from_list_sized(
            2,
            [
                Value::Str(ZStr::from(k.as_str())),
                Value::Str(ZStr::from(v.as_str())),
            ],
        );
        hdr_rows.push(Value::Array(pair));
    }
    meta.insert(
        ArrayKey::Str(ZStr::from("headers")),
        Value::Array(ZArray::from_list_sized(hdr_rows.len(), hdr_rows)),
    );
    meta.insert(
        ArrayKey::Str(ZStr::from("stderr")),
        Value::Str(ZStr::from(String::from_utf8_lossy(stderr).into_owned())),
    );
    meta.insert(
        ArrayKey::Str(ZStr::from("elapsed_ms")),
        Value::Float((elapsed_ms * 100.0).round() / 100.0),
    );
    meta.insert(
        ArrayKey::Str(ZStr::from("php_version")),
        Value::Str(ZStr::from(php_vm::PHP_VERSION)),
    );
    let mut jctx = CollectingContext::new();
    let meta_json = php_json::encode(&Value::Array(ZArray::from_table(meta)), 0, 64, &mut jctx)
        .unwrap_or_else(|_| b"{}".to_vec());

    let meta_len = u32::try_from(meta_json.len()).unwrap_or(0);
    let total_len = u32::try_from(4 + meta_json.len() + body.len()).unwrap_or(0);
    let mut out = Vec::with_capacity(8 + meta_json.len() + body.len());
    out.extend_from_slice(&total_len.to_le_bytes());
    out.extend_from_slice(&meta_len.to_le_bytes());
    out.extend_from_slice(&meta_json);
    out.extend_from_slice(body);

    let mut boxed = out.into_boxed_slice();
    let ptr = boxed.as_mut_ptr();
    LIVE_BUFS.with(|m| {
        m.borrow_mut().insert(ptr as usize, boxed);
    });
    ptr
}

fn run_http_request(req_json: &[u8], body: &[u8]) -> *mut u8 {
    let t0 = Instant::now();
    let mut jctx = CollectingContext::new();
    let parsed = php_json::decode(req_json, Some(true), 64, 0, &mut jctx);
    let Ok(val) = parsed else {
        return pack_response(
            400,
            &[("Content-Type".into(), "text/plain".into())],
            b"invalid request JSON",
            0.0,
            b"invalid request JSON",
        );
    };
    let Kind::Array(arr) = val.kind() else {
        return pack_response(
            400,
            &[("Content-Type".into(), "text/plain".into())],
            b"request JSON must be an object",
            0.0,
            b"request JSON must be an object",
        );
    };

    let method_str = get_str_field(arr, "method", "GET").to_ascii_uppercase();
    let uri = get_str_field(arr, "uri", "/");
    let query = get_str_field(arr, "query", "");
    let docroot = get_str_field(arr, "docroot", "/tmp");
    let script = get_str_field(arr, "script", "/tmp/index.php");
    let script_name = get_str_field(arr, "script_name", "/index.php");
    let host = get_str_field(arr, "host", "localhost");
    let port = get_u16_field(arr, "port", 443);
    let https = get_bool_field(arr, "https", true);
    let path_info = get_str_field(arr, "path_info", "");

    let request_uri = if query.is_empty() {
        uri.clone()
    } else if uri.contains('?') {
        uri.clone()
    } else {
        format!("{uri}?{query}")
    };

    let mut env_vars: Vec<(Vec<u8>, Vec<u8>)> = vec![
        (b"GATEWAY_INTERFACE".to_vec(), b"CGI/1.1".to_vec()),
        (b"SERVER_SOFTWARE".to_vec(), b"ferricphp/wasm".to_vec()),
        (b"SERVER_PROTOCOL".to_vec(), b"HTTP/1.1".to_vec()),
        (b"REQUEST_METHOD".to_vec(), method_str.as_bytes().to_vec()),
        (b"REQUEST_URI".to_vec(), request_uri.as_bytes().to_vec()),
        (b"QUERY_STRING".to_vec(), query.as_bytes().to_vec()),
        (b"DOCUMENT_ROOT".to_vec(), docroot.as_bytes().to_vec()),
        (b"SCRIPT_FILENAME".to_vec(), script.as_bytes().to_vec()),
        (b"SCRIPT_NAME".to_vec(), script_name.as_bytes().to_vec()),
        (b"PHP_SELF".to_vec(), script_name.as_bytes().to_vec()),
        (b"SERVER_NAME".to_vec(), host.as_bytes().to_vec()),
        (b"SERVER_PORT".to_vec(), port.to_string().into_bytes()),
        (b"REMOTE_ADDR".to_vec(), b"127.0.0.1".to_vec()),
        (b"REMOTE_PORT".to_vec(), b"0".to_vec()),
        (b"REDIRECT_STATUS".to_vec(), b"200".to_vec()),
        (b"HTTP_HOST".to_vec(), host.as_bytes().to_vec()),
    ];
    if https {
        env_vars.push((b"HTTPS".to_vec(), b"on".to_vec()));
        env_vars.push((b"REQUEST_SCHEME".to_vec(), b"https".to_vec()));
    } else {
        env_vars.push((b"REQUEST_SCHEME".to_vec(), b"http".to_vec()));
    }
    if !path_info.is_empty() {
        env_vars.push((b"PATH_INFO".to_vec(), path_info.as_bytes().to_vec()));
    }
    if !body.is_empty() {
        env_vars.push((
            b"CONTENT_LENGTH".to_vec(),
            body.len().to_string().into_bytes(),
        ));
    }

    let mut req = Request {
        method: method_from(method_str.as_bytes()),
        protocol_version: 101,
        request_uri: Some(request_uri.as_bytes().to_vec()),
        vpath: Some(script_name.as_bytes().to_vec()),
        path_translated: Some(script.as_bytes().to_vec()),
        path_info: (!path_info.is_empty()).then(|| path_info.as_bytes().to_vec()),
        query_string: Some(query.as_bytes().to_vec()),
        content: (!body.is_empty()).then(|| body.to_vec()),
        ..Request::default()
    };
    req.compute_ext();

    if let Some(Kind::Array(hdrs)) = arr.get_str("headers").map(Value::kind) {
        for (_, v) in hdrs.iter() {
            let Kind::Array(pair) = v.kind() else {
                continue;
            };
            let Some(Kind::Str(k)) = pair.get_int(0).map(Value::kind) else {
                continue;
            };
            let Some(Kind::Str(val)) = pair.get_int(1).map(Value::kind) else {
                continue;
            };
            let orig = k.as_bytes().to_vec();
            let lc = orig.to_ascii_lowercase();
            let vbytes = val.as_bytes().to_vec();
            if lc == b"content-type" {
                env_vars.push((b"CONTENT_TYPE".to_vec(), vbytes.clone()));
            } else {
                let mut env_key = b"HTTP_".to_vec();
                for &b in &orig {
                    env_key.push(if b == b'-' {
                        b'_'
                    } else {
                        b.to_ascii_uppercase()
                    });
                }
                env_vars.push((env_key, vbytes.clone()));
            }
            req.headers.push((lc, vbytes.clone()));
            req.headers_original_case.push((orig, vbytes));
        }
    }

    let streams = Rc::new(WasmStreams::default());
    let cgi_info = CgiInfo {
        php_self: script_name.as_bytes().to_vec(),
        fcgi_env: Some(Rc::new(env_vars)),
        ..CgiInfo::default()
    };
    let ctx = Rc::new(RequestCtx::new_cgi(req, cgi_info).with_fastcgi(streams.clone()));
    let server_cfg = ServerConfig {
        document_root: docroot.as_bytes().to_vec(),
        host,
        port,
        router: None,
        ini: default_ini(),
        extensions: wasm_extensions,
    };

    let mut prepared = take_or_create_vm();
    let slot = prepared.slot.clone();
    let err_sink = streams.clone();
    prepared.vm.log_hook = Some(Box::new(move |msg: &[u8]| {
        let mut line = msg.to_vec();
        line.push(b'\n');
        err_sink.stderr(&line);
    }));

    // Change cwd to the script's parent directory (standard CGI behavior).
    if let Some(parent) = std::path::Path::new(&script).parent() {
        let _ = std::env::set_current_dir(parent);
    }

    let (_outcome, vm) = php_cli_server::sapi::run_request(prepared, &ctx, &server_cfg, false);
    return_warm_vm(PreparedVm { vm, slot });

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let raw_out = streams.stdout.borrow();
    let raw_err = streams.stderr.borrow();
    let (status, headers, resp_body) = split_cgi_response(&raw_out);
    pack_response(status, &headers, &raw_err, elapsed_ms, resp_body)
}

/// Pre-warms the persistent PHP VM and opcache.
#[no_mangle]
pub extern "C" fn php_wasm_init() -> i32 {
    let vm = take_or_create_vm();
    WARM_VM.with(|w| *w.borrow_mut() = Some(vm));
    0
}

/// Evaluates an inline PHP snippet (`code` with or without leading `<?php`).
///
/// # Safety
/// `code_ptr` must be valid for `code_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn php_wasm_eval(code_ptr: *const u8, code_len: usize) -> *mut u8 {
    let code = if code_ptr.is_null() || code_len == 0 {
        &[][..]
    } else {
        // SAFETY: caller guarantees `code_ptr..code_ptr + code_len` is valid.
        unsafe { std::slice::from_raw_parts(code_ptr, code_len) }
    };
    let _ = std::fs::create_dir_all("/tmp");
    let seq = EVAL_SEQ.with(|c| {
        let next = c.get().wrapping_add(1);
        c.set(next);
        next
    });
    if seq > 1 {
        let _ = std::fs::remove_file(format!("/tmp/_eval_{}.php", seq - 1));
    }
    let path = format!("/tmp/_eval_{seq}.php");
    let mut script = Vec::with_capacity(code.len() + 8);
    let trimmed = code
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map_or(&code[..], |i| &code[i..]);
    if !trimmed.starts_with(b"<?") {
        script.extend_from_slice(b"<?php\n");
    }
    script.extend_from_slice(code);
    if let Err(e) = std::fs::write(&path, &script) {
        let msg = format!("failed to write {path}: {e}");
        return pack_response(
            500,
            &[("Content-Type".into(), "text/plain".into())],
            msg.as_bytes(),
            0.0,
            msg.as_bytes(),
        );
    }
    let req = format!(
        r#"{{"method":"GET","uri":"/_eval_{seq}.php","docroot":"/tmp","script":"{path}","script_name":"/_eval_{seq}.php","host":"wasm.local","port":443,"https":true,"headers":[]}}"#
    );
    run_http_request(req.as_bytes(), b"")
}

/// Dispatches an HTTP request described by UTF-8 JSON `req_json` with optional
/// raw request `body` bytes.
///
/// # Safety
/// `req_json_ptr` and `body_ptr` must be valid for their respective byte lengths.
#[no_mangle]
pub unsafe extern "C" fn php_wasm_request(
    req_json_ptr: *const u8,
    req_json_len: usize,
    body_ptr: *const u8,
    body_len: usize,
) -> *mut u8 {
    let req_json = if req_json_ptr.is_null() || req_json_len == 0 {
        &[][..]
    } else {
        // SAFETY: caller guarantees valid slice.
        unsafe { std::slice::from_raw_parts(req_json_ptr, req_json_len) }
    };
    let body = if body_ptr.is_null() || body_len == 0 {
        &[][..]
    } else {
        // SAFETY: caller guarantees valid slice.
        unsafe { std::slice::from_raw_parts(body_ptr, body_len) }
    };
    run_http_request(req_json, body)
}

/// Frees a response buffer returned by `php_wasm_eval` or `php_wasm_request`.
#[no_mangle]
pub extern "C" fn php_wasm_free_buf(ptr: *mut u8) {
    if !ptr.is_null() {
        LIVE_BUFS.with(|m| {
            m.borrow_mut().remove(&(ptr as usize));
        });
    }
}

fn main() {
    // Emscripten keeps the module alive (`-sEXIT_RUNTIME=0`); pre-warming on
    // startup is optional and triggered explicitly via `php_wasm_init()`.
}
