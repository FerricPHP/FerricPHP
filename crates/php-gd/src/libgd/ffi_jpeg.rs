// gd_jpeg.c: Read and write JPEG (JFIF) format image files using the
// gd graphics library (https://libgd.github.io).
//
// This software is based in part on the work of the Independent JPEG
// Group.  For more information on the IJG JPEG software (and JPEG
// documentation, etc.), see ftp://ftp.uu.net/graphics/jpeg/.
//
// Copyright 2000 Doug Becker, mailto:thebeckers@home.com
//
// Derived from php-src ext/gd/libgd/gd_jpeg.c (the libgd copy PHP bundles): its libjpeg glue
// (jpeg_emit_message, fatal_jpeg_error, the gdIOCtx source and destination managers) and the
// libjpeg-turbo 2.1.5 declarations it uses (/usr/include/jpeglib.h, jerror.h; JPEG_LIB_VERSION
// 80, BITS_IN_JSAMPLE 8).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! libjpeg, for `gd_jpeg.rs`: the struct layouts and calls libgd's JPEG codec uses, and safe
//! wrappers over a decompressor ([`JpegDecompress`]) and a compressor ([`JpegCompress`]).
//!
//! # Errors without `setjmp`
//!
//! libjpeg's `error_exit` must not return. C libgd's `fatal_jpeg_error` reports the message,
//! calls `jpeg_destroy` and `longjmp`s to the `setjmp` in the codec. Here it does the same and
//! then unwinds with a private payload through `std::panic::resume_unwind` (no panic hook runs,
//! nothing is printed). Every libjpeg entry point is declared `extern "C-unwind"`, and every call
//! is made inside [`guard`], which catches that payload and returns `Err(JpegError)`: the point
//! where C's `setjmp` returns non-zero. Any other panic keeps unwinding.
//!
//! Unwinding through libjpeg's frames is sound for the same reason the `longjmp` is: libjpeg is
//! built to be left from its error handler (jpeglib.h: `error_exit` "must not return"; libjpeg's
//! example.c `longjmp`s out), so its C frames hold nothing that must run, and they carry unwind
//! tables on this target. libjpeg-turbo's SIMD (assembly) routines never call back into the
//! error handler, so no unwind passes through them. The struct is then in the state the
//! `longjmp` leaves (already `jpeg_destroy`ed), and destroying it again is a no-op. This needs
//! `panic = "unwind"` (the workspace default; only the wasm profile aborts, and wasm builds have
//! no libjpeg).
//!
//! The source and destination managers live in Rust memory owned by the wrapper (C allocates
//! them from libjpeg's permanent and image pools); the wrapper frees them after destroying the
//! libjpeg struct, so libjpeg never sees them dangle.

// C's integer conversions are kept as `as` casts.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr};
use std::marker::PhantomData;
use std::mem::{offset_of, size_of};
use std::panic::{self, AssertUnwindSafe};
use std::ptr;

use super::gd::{gd_error, gd_error_ex, GD_WARNING};
use super::gd_io::{gd_get_buf, gd_put_buf};
use super::gd_io_h::GdIoCtx;

/// `JPEG_LIB_VERSION` of the installed libjpeg-turbo.
pub(crate) const JPEG_LIB_VERSION: i32 = 80;
pub(crate) const JPEG_HEADER_OK: i32 = 1;
pub(crate) const JPEG_APP0: i32 = 0xE0;
pub(crate) const JPEG_COM: i32 = 0xFE;
const JPEG_EOI: u8 = 0xD9;
const JMSG_LENGTH_MAX: usize = 200;
const TRUE: Boolean = 1;
const FALSE: Boolean = 0;

/// `J_COLOR_SPACE` values.
pub(crate) const JCS_RGB: i32 = 2;
pub(crate) const JCS_CMYK: i32 = 4;
pub(crate) const JCS_YCCK: i32 = 5;

/// jerror.h message codes the managers raise (libjpeg-turbo 2.1.5, `JPEG_LIB_VERSION` 80).
const JERR_FILE_WRITE: c_int = 38;
const JERR_INPUT_EMPTY: c_int = 43;
const JWRN_JPEG_EOF: c_int = 123;

type Boolean = c_int;
type JDimension = c_uint;

/// `struct jpeg_common_struct`.
#[repr(C)]
pub(crate) struct JpegCommonStruct {
    err: *mut JpegErrorMgr,
    mem: *mut c_void,
    progress: *mut c_void,
    client_data: *mut c_void,
    is_decompressor: Boolean,
    global_state: c_int,
}

type ErrorExitFn = unsafe extern "C-unwind" fn(*mut JpegCommonStruct);
type EmitMessageFn = unsafe extern "C-unwind" fn(*mut JpegCommonStruct, c_int);
type FormatMessageFn = unsafe extern "C-unwind" fn(*mut JpegCommonStruct, *mut c_char);

/// `struct jpeg_error_mgr`.
#[repr(C)]
struct JpegErrorMgr {
    error_exit: Option<ErrorExitFn>,
    emit_message: Option<EmitMessageFn>,
    output_message: Option<ErrorExitFn>,
    format_message: Option<FormatMessageFn>,
    reset_error_mgr: Option<ErrorExitFn>,
    msg_code: c_int,
    /// `union { int i[8]; char s[JMSG_STR_PARM_MAX]; }` (80 bytes, int-aligned).
    msg_parm: [c_int; 20],
    trace_level: c_int,
    num_warnings: c_long,
    jpeg_message_table: *const *const c_char,
    last_jpeg_message: c_int,
    addon_message_table: *const *const c_char,
    first_addon_message: c_int,
    last_addon_message: c_int,
}

/// `jpeg_component_info`.
#[repr(C)]
struct JpegComponentInfo {
    component_id: c_int,
    component_index: c_int,
    h_samp_factor: c_int,
    v_samp_factor: c_int,
    quant_tbl_no: c_int,
    dc_tbl_no: c_int,
    ac_tbl_no: c_int,
    width_in_blocks: JDimension,
    height_in_blocks: JDimension,
    dct_h_scaled_size: c_int,
    dct_v_scaled_size: c_int,
    downsampled_width: JDimension,
    downsampled_height: JDimension,
    component_needed: Boolean,
    mcu_width: c_int,
    mcu_height: c_int,
    mcu_blocks: c_int,
    mcu_sample_width: c_int,
    last_col_width: c_int,
    last_row_height: c_int,
    quant_table: *mut c_void,
    dct_table: *mut c_void,
}

/// `struct jpeg_marker_struct`.
#[repr(C)]
struct JpegMarkerStruct {
    next: *mut JpegMarkerStruct,
    marker: u8,
    original_length: c_uint,
    data_length: c_uint,
    data: *mut u8,
}

/// `struct jpeg_source_mgr`.
#[repr(C)]
struct JpegSourceMgr {
    next_input_byte: *const u8,
    bytes_in_buffer: usize,
    init_source: Option<unsafe extern "C-unwind" fn(*mut JpegDecompressStruct)>,
    fill_input_buffer: Option<unsafe extern "C-unwind" fn(*mut JpegDecompressStruct) -> Boolean>,
    skip_input_data: Option<unsafe extern "C-unwind" fn(*mut JpegDecompressStruct, c_long)>,
    resync_to_restart:
        Option<unsafe extern "C-unwind" fn(*mut JpegDecompressStruct, c_int) -> Boolean>,
    term_source: Option<unsafe extern "C-unwind" fn(*mut JpegDecompressStruct)>,
}

/// `struct jpeg_destination_mgr`.
#[repr(C)]
struct JpegDestinationMgr {
    next_output_byte: *mut u8,
    free_in_buffer: usize,
    init_destination: Option<unsafe extern "C-unwind" fn(*mut JpegCompressStruct)>,
    empty_output_buffer: Option<unsafe extern "C-unwind" fn(*mut JpegCompressStruct) -> Boolean>,
    term_destination: Option<unsafe extern "C-unwind" fn(*mut JpegCompressStruct)>,
}

/// `struct jpeg_compress_struct` (`JPEG_LIB_VERSION` 80).
#[repr(C)]
#[allow(non_snake_case)]
pub(crate) struct JpegCompressStruct {
    err: *mut JpegErrorMgr,
    mem: *mut c_void,
    progress: *mut c_void,
    client_data: *mut c_void,
    is_decompressor: Boolean,
    global_state: c_int,
    dest: *mut JpegDestinationMgr,
    image_width: JDimension,
    image_height: JDimension,
    input_components: c_int,
    in_color_space: c_int,
    input_gamma: f64,
    scale_num: c_uint,
    scale_denom: c_uint,
    jpeg_width: JDimension,
    jpeg_height: JDimension,
    data_precision: c_int,
    num_components: c_int,
    jpeg_color_space: c_int,
    comp_info: *mut JpegComponentInfo,
    quant_tbl_ptrs: [*mut c_void; 4],
    q_scale_factor: [c_int; 4],
    dc_huff_tbl_ptrs: [*mut c_void; 4],
    ac_huff_tbl_ptrs: [*mut c_void; 4],
    arith_dc_L: [u8; 16],
    arith_dc_U: [u8; 16],
    arith_ac_K: [u8; 16],
    num_scans: c_int,
    scan_info: *const c_void,
    raw_data_in: Boolean,
    arith_code: Boolean,
    optimize_coding: Boolean,
    CCIR601_sampling: Boolean,
    do_fancy_downsampling: Boolean,
    smoothing_factor: c_int,
    dct_method: c_int,
    restart_interval: c_uint,
    restart_in_rows: c_int,
    write_JFIF_header: Boolean,
    JFIF_major_version: u8,
    JFIF_minor_version: u8,
    density_unit: u8,
    X_density: u16,
    Y_density: u16,
    write_Adobe_marker: Boolean,
    next_scanline: JDimension,
    progressive_mode: Boolean,
    max_h_samp_factor: c_int,
    max_v_samp_factor: c_int,
    min_DCT_h_scaled_size: c_int,
    min_DCT_v_scaled_size: c_int,
    total_iMCU_rows: JDimension,
    comps_in_scan: c_int,
    cur_comp_info: [*mut JpegComponentInfo; 4],
    MCUs_per_row: JDimension,
    MCU_rows_in_scan: JDimension,
    blocks_in_MCU: c_int,
    MCU_membership: [c_int; 10],
    Ss: c_int,
    Se: c_int,
    Ah: c_int,
    Al: c_int,
    block_size: c_int,
    natural_order: *const c_int,
    lim_Se: c_int,
    master: *mut c_void,
    main: *mut c_void,
    prep: *mut c_void,
    coef: *mut c_void,
    marker: *mut c_void,
    cconvert: *mut c_void,
    downsample: *mut c_void,
    fdct: *mut c_void,
    entropy: *mut c_void,
    script_space: *mut c_void,
    script_space_size: c_int,
}

/// `struct jpeg_decompress_struct` (`JPEG_LIB_VERSION` 80).
#[repr(C)]
#[allow(non_snake_case)]
pub(crate) struct JpegDecompressStruct {
    err: *mut JpegErrorMgr,
    mem: *mut c_void,
    progress: *mut c_void,
    client_data: *mut c_void,
    is_decompressor: Boolean,
    global_state: c_int,
    src: *mut JpegSourceMgr,
    image_width: JDimension,
    image_height: JDimension,
    num_components: c_int,
    jpeg_color_space: c_int,
    out_color_space: c_int,
    scale_num: c_uint,
    scale_denom: c_uint,
    output_gamma: f64,
    buffered_image: Boolean,
    raw_data_out: Boolean,
    dct_method: c_int,
    do_fancy_upsampling: Boolean,
    do_block_smoothing: Boolean,
    quantize_colors: Boolean,
    dither_mode: c_int,
    two_pass_quantize: Boolean,
    desired_number_of_colors: c_int,
    enable_1pass_quant: Boolean,
    enable_external_quant: Boolean,
    enable_2pass_quant: Boolean,
    output_width: JDimension,
    output_height: JDimension,
    out_color_components: c_int,
    output_components: c_int,
    rec_outbuf_height: c_int,
    actual_number_of_colors: c_int,
    colormap: *mut *mut u8,
    output_scanline: JDimension,
    input_scan_number: c_int,
    input_iMCU_row: JDimension,
    output_scan_number: c_int,
    output_iMCU_row: JDimension,
    coef_bits: *mut c_void,
    quant_tbl_ptrs: [*mut c_void; 4],
    dc_huff_tbl_ptrs: [*mut c_void; 4],
    ac_huff_tbl_ptrs: [*mut c_void; 4],
    data_precision: c_int,
    comp_info: *mut JpegComponentInfo,
    is_baseline: Boolean,
    progressive_mode: Boolean,
    arith_code: Boolean,
    arith_dc_L: [u8; 16],
    arith_dc_U: [u8; 16],
    arith_ac_K: [u8; 16],
    restart_interval: c_uint,
    saw_JFIF_marker: Boolean,
    JFIF_major_version: u8,
    JFIF_minor_version: u8,
    density_unit: u8,
    X_density: u16,
    Y_density: u16,
    saw_Adobe_marker: Boolean,
    Adobe_transform: u8,
    CCIR601_sampling: Boolean,
    marker_list: *mut JpegMarkerStruct,
    max_h_samp_factor: c_int,
    max_v_samp_factor: c_int,
    min_DCT_h_scaled_size: c_int,
    min_DCT_v_scaled_size: c_int,
    total_iMCU_rows: JDimension,
    sample_range_limit: *mut u8,
    comps_in_scan: c_int,
    cur_comp_info: [*mut JpegComponentInfo; 4],
    MCUs_per_row: JDimension,
    MCU_rows_in_scan: JDimension,
    blocks_in_MCU: c_int,
    MCU_membership: [c_int; 10],
    Ss: c_int,
    Se: c_int,
    Ah: c_int,
    Al: c_int,
    block_size: c_int,
    natural_order: *const c_int,
    lim_Se: c_int,
    unread_marker: c_int,
    master: *mut c_void,
    main: *mut c_void,
    coef: *mut c_void,
    post: *mut c_void,
    inputctl: *mut c_void,
    marker: *mut c_void,
    entropy: *mut c_void,
    idct: *mut c_void,
    upsample: *mut c_void,
    cconvert: *mut c_void,
    cquantize: *mut c_void,
}

// The layouts above, checked against what gcc reports for the installed jpeglib.h.
const _: () = {
    assert!(size_of::<JpegDecompressStruct>() == 656);
    assert!(size_of::<JpegCompressStruct>() == 584);
    assert!(size_of::<JpegErrorMgr>() == 168);
    assert!(size_of::<JpegSourceMgr>() == 56);
    assert!(size_of::<JpegDestinationMgr>() == 40);
    assert!(size_of::<JpegComponentInfo>() == 96);
    assert!(size_of::<JpegMarkerStruct>() == 32);
    assert!(offset_of!(JpegDecompressStruct, src) == 40);
    assert!(offset_of!(JpegDecompressStruct, jpeg_color_space) == 60);
    assert!(offset_of!(JpegDecompressStruct, out_color_space) == 64);
    assert!(offset_of!(JpegDecompressStruct, output_gamma) == 80);
    assert!(offset_of!(JpegDecompressStruct, output_width) == 136);
    assert!(offset_of!(JpegDecompressStruct, output_components) == 148);
    assert!(offset_of!(JpegDecompressStruct, coef_bits) == 192);
    assert!(offset_of!(JpegDecompressStruct, density_unit) == 382);
    assert!(offset_of!(JpegDecompressStruct, X_density) == 384);
    assert!(offset_of!(JpegDecompressStruct, Y_density) == 386);
    assert!(offset_of!(JpegDecompressStruct, marker_list) == 400);
    assert!(offset_of!(JpegDecompressStruct, sample_range_limit) == 432);
    assert!(offset_of!(JpegDecompressStruct, unread_marker) == 564);
    assert!(offset_of!(JpegDecompressStruct, cquantize) == 648);
    assert!(offset_of!(JpegCompressStruct, dest) == 40);
    assert!(offset_of!(JpegCompressStruct, input_components) == 56);
    assert!(offset_of!(JpegCompressStruct, in_color_space) == 60);
    assert!(offset_of!(JpegCompressStruct, num_components) == 92);
    assert!(offset_of!(JpegCompressStruct, comp_info) == 104);
    assert!(offset_of!(JpegCompressStruct, num_scans) == 272);
    assert!(offset_of!(JpegCompressStruct, dct_method) == 312);
    assert!(offset_of!(JpegCompressStruct, density_unit) == 330);
    assert!(offset_of!(JpegCompressStruct, X_density) == 332);
    assert!(offset_of!(JpegCompressStruct, Y_density) == 334);
    assert!(offset_of!(JpegCompressStruct, next_scanline) == 340);
    assert!(offset_of!(JpegCompressStruct, natural_order) == 480);
    assert!(offset_of!(JpegCompressStruct, script_space_size) == 576);
    assert!(offset_of!(JpegErrorMgr, msg_code) == 40);
    assert!(offset_of!(JpegErrorMgr, trace_level) == 124);
    assert!(offset_of!(JpegErrorMgr, num_warnings) == 128);
    assert!(offset_of!(JpegErrorMgr, last_addon_message) == 164);
    assert!(offset_of!(JpegComponentInfo, h_samp_factor) == 8);
    assert!(offset_of!(JpegComponentInfo, v_samp_factor) == 12);
    assert!(offset_of!(JpegComponentInfo, quant_table) == 80);
    assert!(offset_of!(JpegMarkerStruct, marker) == 8);
    assert!(offset_of!(JpegMarkerStruct, data_length) == 16);
    assert!(offset_of!(JpegMarkerStruct, data) == 24);
};

// "C-unwind": libjpeg's calls may unwind (see the module documentation).
// The library is bound lazily (see build.rs): the generated stubs define the
// functions declared here and load libjpeg on the first call.
include!(concat!(env!("OUT_DIR"), "/lazy_jpeg.rs"));

unsafe extern "C-unwind" {
    fn jpeg_std_error(err: *mut JpegErrorMgr) -> *mut JpegErrorMgr;
    fn jpeg_CreateDecompress(cinfo: *mut JpegDecompressStruct, version: c_int, structsize: usize);
    fn jpeg_CreateCompress(cinfo: *mut JpegCompressStruct, version: c_int, structsize: usize);
    fn jpeg_destroy(cinfo: *mut JpegCommonStruct);
    fn jpeg_destroy_decompress(cinfo: *mut JpegDecompressStruct);
    fn jpeg_destroy_compress(cinfo: *mut JpegCompressStruct);
    fn jpeg_save_markers(
        cinfo: *mut JpegDecompressStruct,
        marker_code: c_int,
        length_limit: c_uint,
    );
    fn jpeg_read_header(cinfo: *mut JpegDecompressStruct, require_image: Boolean) -> c_int;
    fn jpeg_start_decompress(cinfo: *mut JpegDecompressStruct) -> Boolean;
    fn jpeg_read_scanlines(
        cinfo: *mut JpegDecompressStruct,
        scanlines: *mut *mut u8,
        max_lines: JDimension,
    ) -> JDimension;
    fn jpeg_finish_decompress(cinfo: *mut JpegDecompressStruct) -> Boolean;
    fn jpeg_resync_to_restart(cinfo: *mut JpegDecompressStruct, desired: c_int) -> Boolean;
    fn jpeg_set_defaults(cinfo: *mut JpegCompressStruct);
    fn jpeg_set_quality(cinfo: *mut JpegCompressStruct, quality: c_int, force_baseline: Boolean);
    fn jpeg_simple_progression(cinfo: *mut JpegCompressStruct);
    fn jpeg_start_compress(cinfo: *mut JpegCompressStruct, write_all_tables: Boolean);
    fn jpeg_write_marker(
        cinfo: *mut JpegCompressStruct,
        marker: c_int,
        dataptr: *const u8,
        datalen: c_uint,
    );
    fn jpeg_write_scanlines(
        cinfo: *mut JpegCompressStruct,
        scanlines: *mut *mut u8,
        num_lines: JDimension,
    ) -> JDimension;
    fn jpeg_finish_compress(cinfo: *mut JpegCompressStruct);
}

/// The unwind payload `fatal_jpeg_error` raises: C's `longjmp(jmpbufw->jmpbuf, 1)`.
struct JpegLongjmp;

/// libjpeg reported a fatal error (its message already went to `gd_error_ex`): C's `setjmp`
/// returning non-zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct JpegError;

/// Runs libjpeg calls; `Err` when libjpeg's `error_exit` ran.
fn guard<R>(f: impl FnOnce() -> R) -> Result<R, JpegError> {
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(value) => Ok(value),
        Err(payload) if payload.is::<JpegLongjmp>() => Err(JpegError),
        Err(payload) => panic::resume_unwind(payload),
    }
}

/// The `jmpbuf_wrapper` fields other than the `jmp_buf`: what `client_data` points at.
#[repr(C)]
struct ClientData {
    ignore_warning: c_int,
}

/// `(*cinfo->err->format_message)(cinfo, buffer)` as text.
///
/// # Safety
/// `cinfo` must be a live libjpeg struct whose `err` is set.
unsafe fn format_message(cinfo: *mut JpegCommonStruct) -> String {
    let mut buffer = [0u8; JMSG_LENGTH_MAX];
    // SAFETY: per the contract `err` is live; format_message writes at most JMSG_LENGTH_MAX
    // bytes, NUL included.
    unsafe {
        if let Some(format) = (*(*cinfo).err).format_message {
            format(cinfo, buffer.as_mut_ptr().cast());
        }
    }
    CStr::from_bytes_until_nul(&buffer)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `jpeg_emit_message`: libjpeg's warnings (level < 0) and trace messages, as gd errors.
unsafe extern "C-unwind" fn jpeg_emit_message(jpeg_info: *mut JpegCommonStruct, level: c_int) {
    // SAFETY: libjpeg calls this with its live struct, whose client_data is a ClientData or NULL.
    unsafe {
        let client = (*jpeg_info).client_data.cast::<ClientData>();
        let ignore_warning = if client.is_null() {
            0
        } else {
            (*client).ignore_warning
        };
        let message = format_message(jpeg_info);
        let err = (*jpeg_info).err;

        if level < 0 {
            // It is a warning message: display only the 1st warning, as would do a default
            // libjpeg unless strace_level >= 3
            if ((*err).num_warnings == 0 || (*err).trace_level >= 3) && ignore_warning == 0 {
                gd_error(&format!("gd-jpeg, libjpeg: recoverable error: {message}\n"));
            }
            (*err).num_warnings += 1;
        } else if (*err).trace_level >= level && ignore_warning == 0 {
            // strace msg, Show it if trace_level >= level.
            gd_error(&format!("gd-jpeg, libjpeg: strace message: {message}\n"));
        }
    }
}

/// `fatal_jpeg_error`: called by libjpeg upon encountering a fatal error. Reports it, destroys
/// the struct and unwinds to the [`guard`] around the libjpeg call (C `longjmp`s).
unsafe extern "C-unwind" fn fatal_jpeg_error(cinfo: *mut JpegCommonStruct) {
    // SAFETY: libjpeg calls this with its live struct.
    let message = unsafe { format_message(cinfo) };
    gd_error_ex(
        GD_WARNING,
        &format!("gd-jpeg: JPEG library reports unrecoverable error: {message}"),
    );
    // SAFETY: as above; jpeg_destroy may be called again later (it is then a no-op).
    unsafe { jpeg_destroy(cinfo) };
    panic::resume_unwind(Box::new(JpegLongjmp));
}

/// `ERREXIT(cinfo, code)`.
///
/// # Safety
/// `cinfo` must be a live libjpeg struct whose `err` is set.
unsafe fn errexit(cinfo: *mut JpegCommonStruct, code: c_int) {
    // SAFETY: per the contract.
    unsafe {
        (*(*cinfo).err).msg_code = code;
        if let Some(error_exit) = (*(*cinfo).err).error_exit {
            error_exit(cinfo);
        }
    }
}

/// `WARNMS(cinfo, code)`.
///
/// # Safety
/// `cinfo` must be a live libjpeg struct whose `err` is set.
unsafe fn warnms(cinfo: *mut JpegCommonStruct, code: c_int) {
    // SAFETY: per the contract.
    unsafe {
        (*(*cinfo).err).msg_code = code;
        if let Some(emit_message) = (*(*cinfo).err).emit_message {
            emit_message(cinfo, -1);
        }
    }
}

/// The gdIOCtx a manager reads or writes.
struct IoSlot<'a> {
    ctx: &'a mut dyn GdIoCtx,
}

const INPUT_BUF_SIZE: usize = 4096; // choose an efficiently fread'able size
const OUTPUT_BUF_SIZE: usize = 4096; // choose an efficiently fwrite'able size

/// `my_source_mgr`: expanded data source object for gdIOCtx input.
#[repr(C)]
struct MySourceMgr {
    pub_: JpegSourceMgr,
    /// source stream (an `IoSlot`)
    infile: *mut c_void,
    /// the input buffer
    buffer: [u8; INPUT_BUF_SIZE],
    /// have we gotten any data yet?
    start_of_file: Boolean,
}

/// `my_destination_mgr`.
#[repr(C)]
struct MyDestinationMgr {
    pub_: JpegDestinationMgr,
    /// target stream (an `IoSlot`)
    outfile: *mut c_void,
    buffer: [u8; OUTPUT_BUF_SIZE],
}

/// `init_source`: called by `jpeg_read_header` before any data is actually read.
unsafe extern "C-unwind" fn init_source(cinfo: *mut JpegDecompressStruct) {
    // SAFETY: `src` is the MySourceMgr installed by JpegDecompress::set_source.
    unsafe {
        let src = (*cinfo).src.cast::<MySourceMgr>();
        // We reset the empty-input-file flag for each image, but we don't clear the input
        // buffer.
        (*src).start_of_file = TRUE;
    }
}

/// `fill_input_buffer`: reads up to `INPUT_BUF_SIZE` bytes; at end of input inserts a fake EOI
/// marker (after a warning), or fails on an empty file.
unsafe extern "C-unwind" fn fill_input_buffer(cinfo: *mut JpegDecompressStruct) -> Boolean {
    // SAFETY: `src` is the MySourceMgr installed by JpegDecompress::set_source, whose infile is
    // a live IoSlot; libjpeg holds no reference into the buffer while it asks for a refill.
    unsafe {
        let src = (*cinfo).src.cast::<MySourceMgr>();
        let slot = &mut *(*src).infile.cast::<IoSlot<'_>>();
        let buffer = &mut (*src).buffer;
        // 2.0.12: signed size. Thanks to Geert Jansen
        let mut nbytes: isize = 0;
        buffer.fill(0);

        while nbytes < INPUT_BUF_SIZE as isize {
            let got = gd_get_buf(&mut buffer[nbytes.unsigned_abs()..], &mut *slot.ctx);
            // C stops at EOF (-1) or 0; other negative counts would make it index before the
            // buffer, so they stop here too.
            if got <= 0 {
                // EOF or error. If we got any data, don't worry about it. If we didn't, then
                // this is unexpected.
                if nbytes == 0 {
                    nbytes = -1;
                }
                break;
            }
            nbytes += got as isize;
        }

        if nbytes <= 0 {
            if (*src).start_of_file != 0 {
                // Treat empty input file as fatal error
                errexit(cinfo.cast(), JERR_INPUT_EMPTY);
            }
            warnms(cinfo.cast(), JWRN_JPEG_EOF);
            // Insert a fake EOI marker
            buffer[0] = 0xFF;
            buffer[1] = JPEG_EOI;
            nbytes = 2;
        }

        (*src).pub_.next_input_byte = buffer.as_ptr();
        (*src).pub_.bytes_in_buffer = nbytes.unsigned_abs();
        (*src).start_of_file = FALSE;
    }
    TRUE
}

/// `skip_input_data`: just a dumb implementation, as C's.
unsafe extern "C-unwind" fn skip_input_data(cinfo: *mut JpegDecompressStruct, num_bytes: c_long) {
    // SAFETY: `src` is the MySourceMgr installed by JpegDecompress::set_source.
    unsafe {
        let src = (*cinfo).src.cast::<MySourceMgr>();
        if num_bytes > 0 {
            let mut num_bytes = num_bytes;
            while num_bytes > (*src).pub_.bytes_in_buffer as c_long {
                num_bytes -= (*src).pub_.bytes_in_buffer as c_long;
                // note we assume that fill_input_buffer will never return FALSE, so suspension
                // need not be handled.
                let _ = fill_input_buffer(cinfo);
            }
            let skip = num_bytes.unsigned_abs() as usize;
            (*src).pub_.next_input_byte = (*src).pub_.next_input_byte.add(skip);
            (*src).pub_.bytes_in_buffer -= skip;
        }
    }
}

/// `term_source`: no work necessary here.
unsafe extern "C-unwind" fn term_source(_cinfo: *mut JpegDecompressStruct) {}

/// `init_destination`: the output buffer is the manager's own.
unsafe extern "C-unwind" fn init_destination(cinfo: *mut JpegCompressStruct) {
    // SAFETY: `dest` is the MyDestinationMgr installed by JpegCompress::set_destination.
    unsafe {
        let dest = (*cinfo).dest.cast::<MyDestinationMgr>();
        (*dest).pub_.next_output_byte = (*dest).buffer.as_mut_ptr();
        (*dest).pub_.free_in_buffer = OUTPUT_BUF_SIZE;
    }
}

/// `empty_output_buffer`: writes the whole buffer, then resets it.
unsafe extern "C-unwind" fn empty_output_buffer(cinfo: *mut JpegCompressStruct) -> Boolean {
    // SAFETY: `dest` is the MyDestinationMgr installed by JpegCompress::set_destination, whose
    // outfile is a live IoSlot.
    unsafe {
        let dest = (*cinfo).dest.cast::<MyDestinationMgr>();
        let slot = &mut *(*dest).outfile.cast::<IoSlot<'_>>();
        if gd_put_buf(&(*dest).buffer, &mut *slot.ctx) != OUTPUT_BUF_SIZE as i32 {
            errexit(cinfo.cast(), JERR_FILE_WRITE);
        }
        (*dest).pub_.next_output_byte = (*dest).buffer.as_mut_ptr();
        (*dest).pub_.free_in_buffer = OUTPUT_BUF_SIZE;
    }
    TRUE
}

/// `term_destination`: writes any data remaining in the buffer.
unsafe extern "C-unwind" fn term_destination(cinfo: *mut JpegCompressStruct) {
    // SAFETY: as in empty_output_buffer.
    unsafe {
        let dest = (*cinfo).dest.cast::<MyDestinationMgr>();
        let slot = &mut *(*dest).outfile.cast::<IoSlot<'_>>();
        let datacount = OUTPUT_BUF_SIZE - (*dest).pub_.free_in_buffer;
        if datacount > 0 {
            let buffer = &(*dest).buffer;
            let written = gd_put_buf(&buffer[..datacount], &mut *slot.ctx);
            if written as usize != datacount {
                errexit(cinfo.cast(), JERR_FILE_WRITE);
            }
        }
    }
}

/// A `ClientData` with the cinfo and error manager C keeps on its stack, at a fixed address.
#[repr(C)]
struct DecompressState {
    cinfo: JpegDecompressStruct,
    jerr: JpegErrorMgr,
    client: ClientData,
    src: MySourceMgr,
    io: *mut IoSlot<'static>,
}

/// A libjpeg decompressor reading from a gdIOCtx; dropping it is `jpeg_destroy_decompress`.
pub(crate) struct JpegDecompress<'a> {
    /// A `Box::into_raw` allocation: libjpeg holds pointers into it, so Rust only reaches it
    /// through this raw pointer.
    state: *mut DecompressState,
    _ctx: PhantomData<&'a mut dyn GdIoCtx>,
}

impl std::fmt::Debug for JpegDecompress<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JpegDecompress").finish_non_exhaustive()
    }
}

impl<'a> JpegDecompress<'a> {
    /// The start of gdImageCreateFromJpegCtxEx: clears cinfo and jerr, `jpeg_std_error`, sets
    /// `client_data`, `emit_message`, `error_exit`, then `jpeg_create_decompress`.
    pub(crate) fn create(ignore_warning: i32) -> Result<Self, JpegError> {
        // SAFETY: every field of DecompressState is an integer, float, raw pointer, array of
        // those, or Option of a function pointer: all-zero is a valid value of each (C memsets).
        let state: Box<DecompressState> = Box::new(unsafe { std::mem::zeroed() });
        let this = Self {
            state: Box::into_raw(state),
            _ctx: PhantomData,
        };
        let s = this.state;
        // SAFETY: `s` is the live allocation just made; the pointers stored into it point into
        // the same allocation, which stays put until Drop.
        guard(|| unsafe {
            (*s).client.ignore_warning = ignore_warning;
            (*s).cinfo.err = jpeg_std_error(&raw mut (*s).jerr);
            (*s).cinfo.client_data = (&raw mut (*s).client).cast();
            (*(*s).cinfo.err).emit_message = Some(jpeg_emit_message);
            (*(*s).cinfo.err).error_exit = Some(fatal_jpeg_error);
            jpeg_CreateDecompress(
                &raw mut (*s).cinfo,
                JPEG_LIB_VERSION,
                size_of::<JpegDecompressStruct>(),
            );
        })?;
        Ok(this)
    }

    /// `jpeg_gdIOCtx_src`: installs the gdIOCtx source manager.
    pub(crate) fn set_source(&mut self, infile: &'a mut dyn GdIoCtx) {
        let s = self.state;
        let slot: *mut IoSlot<'a> = Box::into_raw(Box::new(IoSlot { ctx: infile }));
        // SAFETY: `s` is live; the slot outlives the libjpeg struct (Drop frees it after
        // destroying the struct); the lifetime is erased only for storage.
        unsafe {
            free_slot((*s).io);
            (*s).io = slot.cast();
            let src = &raw mut (*s).src;
            (*s).cinfo.src = src.cast();
            (*src).pub_.init_source = Some(init_source);
            (*src).pub_.fill_input_buffer = Some(fill_input_buffer);
            (*src).pub_.skip_input_data = Some(skip_input_data);
            (*src).pub_.resync_to_restart = Some(jpeg_resync_to_restart); // use default method
            (*src).pub_.term_source = Some(term_source);
            (*src).infile = slot.cast();
            (*src).pub_.bytes_in_buffer = 0; // forces fill_input_buffer on first read
            (*src).pub_.next_input_byte = ptr::null(); // until buffer loaded
        }
    }

    fn cinfo(&self) -> *mut JpegDecompressStruct {
        // SAFETY: `state` is live for the lifetime of `self`; no reference is made.
        unsafe { &raw mut (*self.state).cinfo }
    }

    pub(crate) fn save_markers(
        &mut self,
        marker_code: i32,
        length_limit: u32,
    ) -> Result<(), JpegError> {
        let cinfo = self.cinfo();
        // SAFETY: a live decompressor.
        guard(|| unsafe { jpeg_save_markers(cinfo, marker_code, length_limit) })
    }

    pub(crate) fn read_header(&mut self, require_image: bool) -> Result<i32, JpegError> {
        let cinfo = self.cinfo();
        // SAFETY: a live decompressor with its source manager set.
        guard(|| unsafe { jpeg_read_header(cinfo, Boolean::from(require_image)) })
    }

    pub(crate) fn image_width(&self) -> u32 {
        // SAFETY: a live decompressor; plain field read.
        unsafe { (*self.cinfo()).image_width }
    }

    pub(crate) fn image_height(&self) -> u32 {
        // SAFETY: as above.
        unsafe { (*self.cinfo()).image_height }
    }

    pub(crate) fn density_unit(&self) -> u8 {
        // SAFETY: as above.
        unsafe { (*self.cinfo()).density_unit }
    }

    pub(crate) fn x_density(&self) -> u16 {
        // SAFETY: as above.
        unsafe { (*self.cinfo()).X_density }
    }

    pub(crate) fn y_density(&self) -> u16 {
        // SAFETY: as above.
        unsafe { (*self.cinfo()).Y_density }
    }

    pub(crate) fn jpeg_color_space(&self) -> i32 {
        // SAFETY: as above.
        unsafe { (*self.cinfo()).jpeg_color_space }
    }

    pub(crate) fn out_color_space(&self) -> i32 {
        // SAFETY: as above.
        unsafe { (*self.cinfo()).out_color_space }
    }

    pub(crate) fn set_out_color_space(&mut self, color_space: i32) {
        // SAFETY: as above; plain field write, as C's.
        unsafe { (*self.cinfo()).out_color_space = color_space };
    }

    pub(crate) fn start_decompress(&mut self) -> Result<bool, JpegError> {
        let cinfo = self.cinfo();
        // SAFETY: a live decompressor after jpeg_read_header.
        guard(|| unsafe { jpeg_start_decompress(cinfo) == TRUE })
    }

    pub(crate) fn output_components(&self) -> i32 {
        // SAFETY: a live decompressor; plain field read.
        unsafe { (*self.cinfo()).output_components }
    }

    pub(crate) fn output_width(&self) -> u32 {
        // SAFETY: as above.
        unsafe { (*self.cinfo()).output_width }
    }

    pub(crate) fn output_height(&self) -> u32 {
        // SAFETY: as above.
        unsafe { (*self.cinfo()).output_height }
    }

    /// Whether a saved APP14 marker of at least 12 bytes starts with "Adobe" (C's
    /// `strncmp(data, "Adobe", 5)`): an Adobe Photoshop CMYK file with inverted components.
    pub(crate) fn has_adobe_marker(&self) -> bool {
        // SAFETY: marker_list is libjpeg's list of saved markers, each with `data_length`
        // bytes at `data`, alive while the decompressor is.
        unsafe {
            let mut marker = (*self.cinfo()).marker_list;
            while !marker.is_null() {
                if i32::from((*marker).marker) == JPEG_APP0 + 14 && (*marker).data_length >= 12 {
                    let data = std::slice::from_raw_parts((*marker).data, 5);
                    if data == b"Adobe" {
                        return true;
                    }
                }
                marker = (*marker).next;
            }
        }
        false
    }

    /// `jpeg_read_scanlines(&cinfo, rowptr, 1)` into `row`, which must hold one output row
    /// (`output_width * output_components` bytes; checked).
    pub(crate) fn read_scanline(&mut self, row: &mut [u8]) -> Result<u32, JpegError> {
        let needed =
            u64::from(self.output_width()) * u64::from(self.output_components().unsigned_abs());
        if (row.len() as u64) < needed {
            return Err(JpegError);
        }
        let cinfo = self.cinfo();
        let mut rowptr = [row.as_mut_ptr()];
        // SAFETY: one writable row of the size libjpeg writes (checked above).
        guard(|| unsafe { jpeg_read_scanlines(cinfo, rowptr.as_mut_ptr(), 1) })
    }

    pub(crate) fn finish_decompress(&mut self) -> Result<bool, JpegError> {
        let cinfo = self.cinfo();
        // SAFETY: a live decompressor.
        guard(|| unsafe { jpeg_finish_decompress(cinfo) == TRUE })
    }
}

impl Drop for JpegDecompress<'_> {
    fn drop(&mut self) {
        let s = self.state;
        // SAFETY: `s` came from Box::into_raw in `create` and is freed exactly once, after
        // libjpeg is done with it (jpeg_destroy_decompress releases libjpeg's memory and is a
        // no-op if fatal_jpeg_error already destroyed the struct).
        unsafe {
            let _ = guard(|| jpeg_destroy_decompress(&raw mut (*s).cinfo));
            free_slot((*s).io);
            drop(Box::from_raw(s));
        }
    }
}

/// Frees an io slot made with `Box::into_raw` (NULL is ignored).
///
/// # Safety
/// `slot` must be NULL or an unfreed `Box::into_raw(Box<IoSlot>)` that libjpeg no longer uses.
unsafe fn free_slot(slot: *mut IoSlot<'_>) {
    if !slot.is_null() {
        // SAFETY: per the contract.
        drop(unsafe { Box::from_raw(slot) });
    }
}

/// The compressor's counterpart of [`DecompressState`].
#[repr(C)]
struct CompressState {
    cinfo: JpegCompressStruct,
    jerr: JpegErrorMgr,
    client: ClientData,
    dest: MyDestinationMgr,
    io: *mut IoSlot<'static>,
}

/// A libjpeg compressor writing to a gdIOCtx; dropping it is `jpeg_destroy_compress`.
pub(crate) struct JpegCompress<'a> {
    /// A `Box::into_raw` allocation: libjpeg holds pointers into it.
    state: *mut CompressState,
    _ctx: PhantomData<&'a mut dyn GdIoCtx>,
}

impl std::fmt::Debug for JpegCompress<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JpegCompress").finish_non_exhaustive()
    }
}

impl<'a> JpegCompress<'a> {
    /// The start of _gdImageJpegCtx: clears cinfo and jerr, `jpeg_std_error`, sets
    /// `client_data`, `emit_message`, `error_exit`, then `jpeg_create_compress`.
    ///
    /// C never sets `ignore_warning` here (it reads an uninitialised field); it is 0.
    pub(crate) fn create() -> Result<Self, JpegError> {
        // SAFETY: all-zero is a valid value of every field (see JpegDecompress::create).
        let state: Box<CompressState> = Box::new(unsafe { std::mem::zeroed() });
        let this = Self {
            state: Box::into_raw(state),
            _ctx: PhantomData,
        };
        let s = this.state;
        // SAFETY: `s` is the live allocation just made; the pointers stored point into it.
        guard(|| unsafe {
            (*s).cinfo.err = jpeg_std_error(&raw mut (*s).jerr);
            (*s).cinfo.client_data = (&raw mut (*s).client).cast();
            (*(*s).cinfo.err).emit_message = Some(jpeg_emit_message);
            (*(*s).cinfo.err).error_exit = Some(fatal_jpeg_error);
            jpeg_CreateCompress(
                &raw mut (*s).cinfo,
                JPEG_LIB_VERSION,
                size_of::<JpegCompressStruct>(),
            );
        })?;
        Ok(this)
    }

    fn cinfo(&self) -> *mut JpegCompressStruct {
        // SAFETY: `state` is live for the lifetime of `self`; no reference is made.
        unsafe { &raw mut (*self.state).cinfo }
    }

    /// Sets `image_width`, `image_height`, `input_components` and `in_color_space`.
    pub(crate) fn set_image(&mut self, width: u32, height: u32, components: i32, color_space: i32) {
        let cinfo = self.cinfo();
        // SAFETY: a live compressor; plain field writes, as C's.
        unsafe {
            (*cinfo).image_width = width;
            (*cinfo).image_height = height;
            (*cinfo).input_components = components;
            (*cinfo).in_color_space = color_space;
        }
    }

    pub(crate) fn set_defaults(&mut self) -> Result<(), JpegError> {
        let cinfo = self.cinfo();
        // SAFETY: a live compressor.
        guard(|| unsafe { jpeg_set_defaults(cinfo) })
    }

    /// Sets `density_unit`, `X_density` and `Y_density`.
    pub(crate) fn set_density(&mut self, unit: u8, x: u16, y: u16) {
        let cinfo = self.cinfo();
        // SAFETY: a live compressor; plain field writes.
        unsafe {
            (*cinfo).density_unit = unit;
            (*cinfo).X_density = x;
            (*cinfo).Y_density = y;
        }
    }

    pub(crate) fn set_quality(
        &mut self,
        quality: i32,
        force_baseline: bool,
    ) -> Result<(), JpegError> {
        let cinfo = self.cinfo();
        // SAFETY: a live compressor.
        guard(|| unsafe { jpeg_set_quality(cinfo, quality, Boolean::from(force_baseline)) })
    }

    /// `cinfo.comp_info[i].h_samp_factor = 1; ... v_samp_factor = 1;` for every component.
    pub(crate) fn disable_subsampling(&mut self) {
        let cinfo = self.cinfo();
        // SAFETY: after jpeg_set_defaults, comp_info holds (at least) num_components entries.
        unsafe {
            let comp_info = (*cinfo).comp_info;
            if comp_info.is_null() {
                return;
            }
            for i in 0..(*cinfo).num_components.max(0).unsigned_abs() as usize {
                let comp = comp_info.add(i);
                (*comp).h_samp_factor = 1;
                (*comp).v_samp_factor = 1;
            }
        }
    }

    pub(crate) fn simple_progression(&mut self) -> Result<(), JpegError> {
        let cinfo = self.cinfo();
        // SAFETY: a live compressor.
        guard(|| unsafe { jpeg_simple_progression(cinfo) })
    }

    /// `jpeg_gdIOCtx_dest`: installs the gdIOCtx destination manager.
    pub(crate) fn set_destination(&mut self, outfile: &'a mut dyn GdIoCtx) {
        let s = self.state;
        let slot: *mut IoSlot<'a> = Box::into_raw(Box::new(IoSlot { ctx: outfile }));
        // SAFETY: `s` is live; the slot outlives the libjpeg struct (freed in Drop after it).
        unsafe {
            free_slot((*s).io);
            (*s).io = slot.cast();
            let dest = &raw mut (*s).dest;
            (*s).cinfo.dest = dest.cast();
            (*dest).pub_.init_destination = Some(init_destination);
            (*dest).pub_.empty_output_buffer = Some(empty_output_buffer);
            (*dest).pub_.term_destination = Some(term_destination);
            (*dest).outfile = slot.cast();
        }
    }

    pub(crate) fn image_width(&self) -> u32 {
        // SAFETY: a live compressor; plain field read.
        unsafe { (*self.cinfo()).image_width }
    }

    pub(crate) fn input_components(&self) -> i32 {
        // SAFETY: as above.
        unsafe { (*self.cinfo()).input_components }
    }

    pub(crate) fn start_compress(&mut self, write_all_tables: bool) -> Result<(), JpegError> {
        let cinfo = self.cinfo();
        // SAFETY: a live compressor with its destination manager set.
        guard(|| unsafe { jpeg_start_compress(cinfo, Boolean::from(write_all_tables)) })
    }

    pub(crate) fn write_marker(&mut self, marker: i32, data: &[u8]) -> Result<(), JpegError> {
        let cinfo = self.cinfo();
        let len = c_uint::try_from(data.len()).map_err(|_| JpegError)?;
        // SAFETY: libjpeg reads `len` bytes from `data`.
        guard(|| unsafe { jpeg_write_marker(cinfo, marker, data.as_ptr(), len) })
    }

    /// `jpeg_write_scanlines(&cinfo, rowptr, 1)` from `row`, which must hold one input row
    /// (`image_width * input_components` bytes; checked).
    pub(crate) fn write_scanline(&mut self, row: &[u8]) -> Result<u32, JpegError> {
        let needed =
            u64::from(self.image_width()) * u64::from(self.input_components().unsigned_abs());
        if (row.len() as u64) < needed {
            return Err(JpegError);
        }
        let cinfo = self.cinfo();
        // libjpeg's type is non-const, but it only reads the input rows.
        let mut rowptr = [row.as_ptr().cast_mut()];
        // SAFETY: one readable row of the size libjpeg reads (checked above).
        guard(|| unsafe { jpeg_write_scanlines(cinfo, rowptr.as_mut_ptr(), 1) })
    }

    pub(crate) fn finish_compress(&mut self) -> Result<(), JpegError> {
        let cinfo = self.cinfo();
        // SAFETY: a live compressor.
        guard(|| unsafe { jpeg_finish_compress(cinfo) })
    }
}

impl Drop for JpegCompress<'_> {
    fn drop(&mut self) {
        let s = self.state;
        // SAFETY: as in JpegDecompress's Drop.
        unsafe {
            let _ = guard(|| jpeg_destroy_compress(&raw mut (*s).cinfo));
            free_slot((*s).io);
            drop(Box::from_raw(s));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_maps_only_the_marker() {
        assert_eq!(guard(|| 3), Ok(3));
        assert_eq!(
            guard(|| -> i32 { panic::resume_unwind(Box::new(JpegLongjmp)) }),
            Err(JpegError)
        );
    }

    #[test]
    fn create_and_destroy() {
        assert!(JpegDecompress::create(1).is_ok());
        assert!(JpegCompress::create().is_ok());
    }
}
