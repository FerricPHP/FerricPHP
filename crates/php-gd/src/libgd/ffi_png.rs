// gd_png.c                 Copyright 1999 Greg Roelofs and Thomas Boutell
// Derived from php-src ext/gd/libgd/gd_png.c (the libgd copy PHP bundles): its libpng callbacks
// (gdPngErrorHandler, gdPngWarningHandler, gdPngReadData, gdPngWriteData, gdPngFlushData) and
// the libpng 1.6.43 declarations it uses (/usr/include/png.h).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! libpng, for `gd_png.rs`: the declarations libgd's PNG codec uses, and a safe wrapper over a
//! read struct ([`PngRead`]) and a write struct ([`PngWrite`]).
//!
//! # Errors without `setjmp`
//!
//! C libgd hands libpng an error callback that `longjmp`s back to a `setjmp` in the codec.
//! Rust cannot call `setjmp`, so here the error callback reports the message exactly as C's
//! does (`gd-png: fatal libpng error: ...`) and then unwinds with a private payload through
//! `std::panic::resume_unwind`, which skips the panic hook (nothing is printed). Every libpng
//! entry point is declared `extern "C-unwind"`, and every call is made inside [`guard`], which
//! catches that payload and turns it into `Err(PngError)`: the point where C's `setjmp` returns
//! non-zero. Any other panic keeps unwinding.
//!
//! Unwinding through libpng's frames is sound: libpng is built to be left by `longjmp` from its
//! error callback (png.h: the callback "should not return"), so its C frames hold nothing that
//! needs running when they are skipped, and on this target its frames carry unwind tables, so
//! the unwinder can pass them. The png struct is then in the state C's `longjmp` leaves it in
//! and is destroyed the same way. This needs `panic = "unwind"` (the workspace default; only the
//! wasm profile aborts, and wasm builds have no libpng).

use std::ffi::{c_char, c_int, c_void, CStr};
use std::panic::{self, AssertUnwindSafe};
use std::ptr;

use super::gd::{gd_error_ex, GD_WARNING};
use super::gd_io::{gd_get_buf, gd_put_buf};
use super::gd_io_h::GdIoCtx;

/// `PNG_LIBPNG_VER_STRING` of the png.h this was written against (libpng 1.6.43).
pub(crate) const PNG_LIBPNG_VER_STRING: &str = "1.6.43";
const PNG_LIBPNG_VER_CSTR: &CStr = c"1.6.43";

pub(crate) const PNG_COLOR_TYPE_GRAY: i32 = 0;
pub(crate) const PNG_COLOR_TYPE_PALETTE: i32 = 3;
pub(crate) const PNG_COLOR_TYPE_RGB: i32 = 2;
pub(crate) const PNG_COLOR_TYPE_RGB_ALPHA: i32 = 6;
pub(crate) const PNG_COLOR_TYPE_GRAY_ALPHA: i32 = 4;
pub(crate) const PNG_COMPRESSION_TYPE_DEFAULT: i32 = 0;
pub(crate) const PNG_FILTER_TYPE_BASE: i32 = 0;
pub(crate) const PNG_FILTER_TYPE_DEFAULT: i32 = PNG_FILTER_TYPE_BASE;
pub(crate) const PNG_INTERLACE_NONE: i32 = 0;
pub(crate) const PNG_INTERLACE_ADAM7: i32 = 1;
pub(crate) const PNG_RESOLUTION_METER: i32 = 1;
pub(crate) const PNG_INFO_TRNS: u32 = 0x0010;
pub(crate) const PNG_INFO_PHYS: u32 = 0x0080;
pub(crate) const PNG_FILTER_NONE: i32 = 0x08;
pub(crate) const PNG_FILTER_SUB: i32 = 0x10;
pub(crate) const PNG_FILTER_UP: i32 = 0x20;
pub(crate) const PNG_FILTER_AVG: i32 = 0x40;
pub(crate) const PNG_FILTER_PAETH: i32 = 0x80;

/// zlib.h's strategies, which `png_set_compression_strategy` takes.
pub(crate) const Z_DEFAULT_STRATEGY: i32 = 0;
pub(crate) const Z_FILTERED: i32 = 1;
pub(crate) const Z_HUFFMAN_ONLY: i32 = 2;
pub(crate) const Z_RLE: i32 = 3;
pub(crate) const Z_FIXED: i32 = 4;

/// `png_struct` (opaque).
#[repr(C)]
pub(crate) struct PngStruct {
    _opaque: [u8; 0],
}

/// `png_info` (opaque).
#[repr(C)]
pub(crate) struct PngInfo {
    _opaque: [u8; 0],
}

/// `png_color`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct PngColor {
    pub(crate) red: u8,
    pub(crate) green: u8,
    pub(crate) blue: u8,
}

/// `png_color_16`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct PngColor16 {
    pub(crate) index: u8,
    pub(crate) red: u16,
    pub(crate) green: u16,
    pub(crate) blue: u16,
    pub(crate) gray: u16,
}

type PngErrorFn = unsafe extern "C-unwind" fn(*mut PngStruct, *const c_char);
type PngRwFn = unsafe extern "C-unwind" fn(*mut PngStruct, *mut u8, usize);
type PngFlushFn = unsafe extern "C-unwind" fn(*mut PngStruct);

// "C-unwind": libpng's calls may unwind (see the module documentation).
// The library is bound lazily (see build.rs): the generated stubs define the
// functions declared here and load libpng on the first call.
include!(concat!(env!("OUT_DIR"), "/lazy_png.rs"));

unsafe extern "C-unwind" {
    fn png_create_read_struct(
        user_png_ver: *const c_char,
        error_ptr: *mut c_void,
        error_fn: Option<PngErrorFn>,
        warn_fn: Option<PngErrorFn>,
    ) -> *mut PngStruct;
    fn png_create_write_struct(
        user_png_ver: *const c_char,
        error_ptr: *mut c_void,
        error_fn: Option<PngErrorFn>,
        warn_fn: Option<PngErrorFn>,
    ) -> *mut PngStruct;
    fn png_create_info_struct(png_ptr: *const PngStruct) -> *mut PngInfo;
    fn png_destroy_read_struct(
        png_ptr_ptr: *mut *mut PngStruct,
        info_ptr_ptr: *mut *mut PngInfo,
        end_info_ptr_ptr: *mut *mut PngInfo,
    );
    fn png_destroy_write_struct(png_ptr_ptr: *mut *mut PngStruct, info_ptr_ptr: *mut *mut PngInfo);
    fn png_sig_cmp(sig: *const u8, start: usize, num_to_check: usize) -> c_int;
    fn png_set_sig_bytes(png_ptr: *mut PngStruct, num_bytes: c_int);
    fn png_set_read_fn(png_ptr: *mut PngStruct, io_ptr: *mut c_void, read_data_fn: Option<PngRwFn>);
    fn png_set_write_fn(
        png_ptr: *mut PngStruct,
        io_ptr: *mut c_void,
        write_data_fn: Option<PngRwFn>,
        output_flush_fn: Option<PngFlushFn>,
    );
    fn png_get_io_ptr(png_ptr: *const PngStruct) -> *mut c_void;
    fn png_error(png_ptr: *const PngStruct, error_message: *const c_char) -> !;
    fn png_set_user_limits(png_ptr: *mut PngStruct, user_width_max: u32, user_height_max: u32);
    fn png_read_info(png_ptr: *mut PngStruct, info_ptr: *mut PngInfo);
    fn png_get_IHDR(
        png_ptr: *const PngStruct,
        info_ptr: *const PngInfo,
        width: *mut u32,
        height: *mut u32,
        bit_depth: *mut c_int,
        color_type: *mut c_int,
        interlace_method: *mut c_int,
        compression_method: *mut c_int,
        filter_method: *mut c_int,
    ) -> u32;
    fn png_get_image_height(png_ptr: *const PngStruct, info_ptr: *const PngInfo) -> u32;
    fn png_set_strip_16(png_ptr: *mut PngStruct);
    fn png_set_packing(png_ptr: *mut PngStruct);
    fn png_get_valid(png_ptr: *const PngStruct, info_ptr: *const PngInfo, flag: u32) -> u32;
    fn png_get_pHYs(
        png_ptr: *const PngStruct,
        info_ptr: *const PngInfo,
        res_x: *mut u32,
        res_y: *mut u32,
        unit_type: *mut c_int,
    ) -> u32;
    fn png_get_PLTE(
        png_ptr: *const PngStruct,
        info_ptr: *mut PngInfo,
        palette: *mut *mut PngColor,
        num_palette: *mut c_int,
    ) -> u32;
    fn png_get_tRNS(
        png_ptr: *const PngStruct,
        info_ptr: *mut PngInfo,
        trans_alpha: *mut *mut u8,
        num_trans: *mut c_int,
        trans_color: *mut *mut PngColor16,
    ) -> u32;
    fn png_set_gray_to_rgb(png_ptr: *mut PngStruct);
    fn png_set_interlace_handling(png_ptr: *mut PngStruct) -> c_int;
    fn png_read_update_info(png_ptr: *mut PngStruct, info_ptr: *mut PngInfo);
    fn png_get_rowbytes(png_ptr: *const PngStruct, info_ptr: *const PngInfo) -> usize;
    fn png_read_image(png_ptr: *mut PngStruct, image: *mut *mut u8);
    fn png_read_end(png_ptr: *mut PngStruct, info_ptr: *mut PngInfo);
    fn png_set_compression_level(png_ptr: *mut PngStruct, level: c_int);
    fn png_set_filter(png_ptr: *mut PngStruct, method: c_int, filters: c_int);
    fn png_set_compression_strategy(png_ptr: *mut PngStruct, strategy: c_int);
    fn png_set_pHYs(
        png_ptr: *const PngStruct,
        info_ptr: *mut PngInfo,
        res_x: u32,
        res_y: u32,
        unit_type: c_int,
    );
    fn png_set_IHDR(
        png_ptr: *const PngStruct,
        info_ptr: *mut PngInfo,
        width: u32,
        height: u32,
        bit_depth: c_int,
        color_type: c_int,
        interlace_method: c_int,
        compression_method: c_int,
        filter_method: c_int,
    );
    fn png_set_tRNS(
        png_ptr: *mut PngStruct,
        info_ptr: *mut PngInfo,
        trans_alpha: *const u8,
        num_trans: c_int,
        trans_color: *const PngColor16,
    );
    fn png_set_PLTE(
        png_ptr: *mut PngStruct,
        info_ptr: *mut PngInfo,
        palette: *const PngColor,
        num_palette: c_int,
    );
    fn png_write_info(png_ptr: *mut PngStruct, info_ptr: *const PngInfo);
    fn png_write_image(png_ptr: *mut PngStruct, image: *mut *mut u8);
    fn png_write_end(png_ptr: *mut PngStruct, info_ptr: *mut PngInfo);
}

/// The unwind payload the error callback raises: C's `longjmp(jbw.jmpbuf, 1)`.
struct PngLongjmp;

/// A libpng error was reported (its message already went to `gd_error_ex`): C's `setjmp`
/// returning non-zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PngError;

/// Which allocation of [`PngRead::create`] / [`PngWrite::create`] failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PngCreateError {
    /// `png_create_*_struct` returned NULL.
    MainStruct,
    /// `png_create_info_struct` returned NULL.
    InfoStruct,
}

/// Runs one libpng call; `Err` when libpng reported an error through [`gd_png_error_handler`].
fn guard<R>(f: impl FnOnce() -> R) -> Result<R, PngError> {
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(value) => Ok(value),
        Err(payload) if payload.is::<PngLongjmp>() => Err(PngError),
        Err(payload) => panic::resume_unwind(payload),
    }
}

/// A C string from libpng as text; glibc's printf prints NULL as "(null)".
fn message(msg: *const c_char) -> String {
    if msg.is_null() {
        return "(null)".to_owned();
    }
    // SAFETY: libpng passes a NUL-terminated message that lives for the duration of the call.
    unsafe { CStr::from_ptr(msg) }
        .to_string_lossy()
        .into_owned()
}

/// gdPngErrorHandler: reports the error, then unwinds to the [`guard`] around the libpng call.
unsafe extern "C-unwind" fn gd_png_error_handler(_png_ptr: *mut PngStruct, msg: *const c_char) {
    gd_error_ex(
        GD_WARNING,
        &format!("gd-png: fatal libpng error: {}\n", message(msg)),
    );
    panic::resume_unwind(Box::new(PngLongjmp));
}

/// gdPngWarningHandler.
unsafe extern "C-unwind" fn gd_png_warning_handler(_png_ptr: *mut PngStruct, msg: *const c_char) {
    gd_error_ex(
        GD_WARNING,
        &format!("gd-png: libpng warning: {}", message(msg)),
    );
}

/// The I/O pointer libpng hands back to the read/write callbacks.
struct IoSlot<'a> {
    ctx: &'a mut dyn GdIoCtx,
}

/// The [`IoSlot`] behind a png struct's io pointer.
///
/// # Safety
/// `png_ptr`'s io pointer must have been set by [`PngRead::set_read_fn`] or
/// [`PngWrite::set_write_fn`], whose slot outlives the png struct.
unsafe fn io_slot<'a>(png_ptr: *mut PngStruct) -> &'a mut IoSlot<'a> {
    // SAFETY: per this function's contract the io pointer is a live, exclusively used IoSlot
    // (libpng calls one callback at a time, from inside a call the wrapper makes).
    unsafe { &mut *png_get_io_ptr(png_ptr).cast::<IoSlot<'a>>() }
}

/// Stores a new io slot for `ctx` in `slot` (freeing any previous one) and returns it.
fn replace_slot<'a>(slot: &mut *mut IoSlot<'a>, ctx: &'a mut dyn GdIoCtx) -> *mut IoSlot<'a> {
    free_slot(slot);
    *slot = Box::into_raw(Box::new(IoSlot { ctx }));
    *slot
}

/// Frees an io slot made by [`replace_slot`]; libpng must no longer use it.
fn free_slot(slot: &mut *mut IoSlot<'_>) {
    if !slot.is_null() {
        // SAFETY: a non-null slot came from Box::into_raw in replace_slot and is freed once.
        drop(unsafe { Box::from_raw(*slot) });
        *slot = ptr::null_mut();
    }
}

/// gdPngReadData.
unsafe extern "C-unwind" fn gd_png_read_data(
    png_ptr: *mut PngStruct,
    data: *mut u8,
    length: usize,
) {
    // SAFETY: this callback is only installed by PngRead::set_read_fn, which sets the slot.
    let slot = unsafe { io_slot(png_ptr) };
    // SAFETY: libpng passes a writable buffer of `length` bytes.
    let buf = unsafe { std::slice::from_raw_parts_mut(data, length) };
    let check = gd_get_buf(buf, &mut *slot.ctx);
    // C compares with `(int)length`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    let length_int = length as c_int;
    if check != length_int {
        // SAFETY: png_ptr is the live struct libpng called us with; png_error does not return.
        unsafe { png_error(png_ptr, c"Read Error: truncated data".as_ptr()) };
    }
}

/// gdPngWriteData.
unsafe extern "C-unwind" fn gd_png_write_data(
    png_ptr: *mut PngStruct,
    data: *mut u8,
    length: usize,
) {
    // SAFETY: this callback is only installed by PngWrite::set_write_fn, which sets the slot.
    let slot = unsafe { io_slot(png_ptr) };
    // SAFETY: libpng passes a readable buffer of `length` bytes.
    let buf = unsafe { std::slice::from_raw_parts(data.cast_const(), length) };
    gd_put_buf(buf, &mut *slot.ctx);
}

/// gdPngFlushData.
unsafe extern "C-unwind" fn gd_png_flush_data(_png_ptr: *mut PngStruct) {}

/// `png_sig_cmp(sig, 0, 8)`.
pub(crate) fn sig_cmp(sig: &[u8; 8]) -> i32 {
    // SAFETY: `sig` holds the 8 bytes png_sig_cmp reads.
    unsafe { png_sig_cmp(sig.as_ptr(), 0, 8) }
}

/// The IHDR fields `png_get_IHDR` returns that libgd reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PngIhdr {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) bit_depth: i32,
    pub(crate) color_type: i32,
    pub(crate) interlace_type: i32,
}

/// A libpng read struct with its info struct (`png_create_read_struct` +
/// `png_create_info_struct`); dropping it is `png_destroy_read_struct(&png_ptr, &info_ptr, NULL)`.
pub(crate) struct PngRead<'a> {
    png: *mut PngStruct,
    info: *mut PngInfo,
    /// The io pointer handed to libpng: a `Box::into_raw` allocation freed by `Drop`, after
    /// the png struct.
    io: *mut IoSlot<'a>,
}

impl std::fmt::Debug for PngRead<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PngRead").finish_non_exhaustive()
    }
}

impl<'a> PngRead<'a> {
    /// `png_create_read_struct(PNG_LIBPNG_VER_STRING, &jbw, gdPngErrorHandler,
    /// gdPngWarningHandler)` then `png_create_info_struct`.
    pub(crate) fn create() -> Result<Self, PngCreateError> {
        let mut png = guard(|| {
            // SAFETY: a NUL-terminated version string and callbacks of the right type.
            unsafe {
                png_create_read_struct(
                    PNG_LIBPNG_VER_CSTR.as_ptr(),
                    ptr::null_mut(),
                    Some(gd_png_error_handler),
                    Some(gd_png_warning_handler),
                )
            }
        })
        .unwrap_or(ptr::null_mut());
        if png.is_null() {
            return Err(PngCreateError::MainStruct);
        }
        // SAFETY: `png` is a live read struct.
        let info = guard(|| unsafe { png_create_info_struct(png) }).unwrap_or(ptr::null_mut());
        if info.is_null() {
            // SAFETY: `png` is a live read struct, destroyed once here.
            unsafe { png_destroy_read_struct(&raw mut png, ptr::null_mut(), ptr::null_mut()) };
            return Err(PngCreateError::InfoStruct);
        }
        Ok(Self {
            png,
            info,
            io: ptr::null_mut(),
        })
    }

    pub(crate) fn set_sig_bytes(&mut self, num_bytes: i32) -> Result<(), PngError> {
        // SAFETY: `self.png` is live for the lifetime of `self`.
        guard(|| unsafe { png_set_sig_bytes(self.png, num_bytes) })
    }

    /// `png_set_read_fn(png_ptr, infile, gdPngReadData)`.
    pub(crate) fn set_read_fn(&mut self, ctx: &'a mut dyn GdIoCtx) -> Result<(), PngError> {
        let io_ptr = replace_slot(&mut self.io, ctx);
        // SAFETY: the slot is owned by `self` and freed only after the png struct is destroyed.
        guard(|| unsafe { png_set_read_fn(self.png, io_ptr.cast(), Some(gd_png_read_data)) })
    }

    pub(crate) fn set_user_limits(
        &mut self,
        width_max: u32,
        height_max: u32,
    ) -> Result<(), PngError> {
        // SAFETY: `self.png` is live.
        guard(|| unsafe { png_set_user_limits(self.png, width_max, height_max) })
    }

    pub(crate) fn read_info(&mut self) -> Result<(), PngError> {
        // SAFETY: `self.png`/`self.info` are live; the read callback's slot is set or libpng
        // reports "Call to NULL read function" through the error callback.
        guard(|| unsafe { png_read_info(self.png, self.info) })
    }

    /// `png_get_IHDR(png_ptr, info_ptr, &width, &height, &bit_depth, &color_type,
    /// &interlace_type, NULL, NULL)`.
    pub(crate) fn get_ihdr(&mut self) -> Result<PngIhdr, PngError> {
        let mut ihdr = PngIhdr::default();
        // SAFETY: live structs and valid out pointers; NULL is allowed for the last two.
        guard(|| unsafe {
            png_get_IHDR(
                self.png,
                self.info,
                &raw mut ihdr.width,
                &raw mut ihdr.height,
                &raw mut ihdr.bit_depth,
                &raw mut ihdr.color_type,
                &raw mut ihdr.interlace_type,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        })?;
        Ok(ihdr)
    }

    pub(crate) fn set_strip_16(&mut self) -> Result<(), PngError> {
        // SAFETY: `self.png` is live.
        guard(|| unsafe { png_set_strip_16(self.png) })
    }

    pub(crate) fn set_packing(&mut self) -> Result<(), PngError> {
        // SAFETY: `self.png` is live.
        guard(|| unsafe { png_set_packing(self.png) })
    }

    pub(crate) fn get_valid(&mut self, flag: u32) -> Result<u32, PngError> {
        // SAFETY: live structs.
        guard(|| unsafe { png_get_valid(self.png, self.info, flag) })
    }

    /// `png_get_pHYs`: `Some((res_x, res_y, unit_type))` when it returns non-zero.
    pub(crate) fn get_phys(&mut self) -> Result<Option<(u32, u32, i32)>, PngError> {
        let (mut res_x, mut res_y) = (0u32, 0u32);
        let mut unit_type: c_int = 0;
        // SAFETY: live structs and valid out pointers.
        let ret = guard(|| unsafe {
            png_get_pHYs(
                self.png,
                self.info,
                &raw mut res_x,
                &raw mut res_y,
                &raw mut unit_type,
            )
        })?;
        Ok((ret != 0).then_some((res_x, res_y, unit_type)))
    }

    /// `png_get_PLTE`: a copy of the palette (empty when there is none).
    pub(crate) fn get_plte(&mut self) -> Result<Vec<PngColor>, PngError> {
        let mut palette: *mut PngColor = ptr::null_mut();
        let mut num_palette: c_int = 0;
        // SAFETY: live structs and valid out pointers.
        let ret = guard(|| unsafe {
            png_get_PLTE(self.png, self.info, &raw mut palette, &raw mut num_palette)
        })?;
        if ret == 0 || palette.is_null() || num_palette <= 0 {
            return Ok(Vec::new());
        }
        // SAFETY: libpng's palette holds `num_palette` entries while the info struct lives.
        let entries =
            unsafe { std::slice::from_raw_parts(palette, num_palette.unsigned_abs() as usize) };
        Ok(entries.to_vec())
    }

    /// `png_get_tRNS(png_ptr, info_ptr, &trans, &num_trans, NULL)`: a copy of the palette's
    /// alpha entries.
    pub(crate) fn get_trns_alpha(&mut self) -> Result<Vec<u8>, PngError> {
        let mut trans: *mut u8 = ptr::null_mut();
        let mut num_trans: c_int = 0;
        // SAFETY: live structs and valid out pointers; NULL is allowed for trans_color.
        let ret = guard(|| unsafe {
            png_get_tRNS(
                self.png,
                self.info,
                &raw mut trans,
                &raw mut num_trans,
                ptr::null_mut(),
            )
        })?;
        if ret == 0 || trans.is_null() || num_trans <= 0 {
            return Ok(Vec::new());
        }
        // SAFETY: libpng's trans_alpha holds `num_trans` entries while the info struct lives.
        let entries =
            unsafe { std::slice::from_raw_parts(trans, num_trans.unsigned_abs() as usize) };
        Ok(entries.to_vec())
    }

    /// `png_get_tRNS(png_ptr, info_ptr, NULL, NULL, &trans_color)`: a copy of the colour.
    pub(crate) fn get_trns_color(&mut self) -> Result<PngColor16, PngError> {
        let mut color: *mut PngColor16 = ptr::null_mut();
        // SAFETY: live structs and a valid out pointer; NULL is allowed for the others.
        guard(|| unsafe {
            png_get_tRNS(
                self.png,
                self.info,
                ptr::null_mut(),
                ptr::null_mut(),
                &raw mut color,
            )
        })?;
        if color.is_null() {
            return Ok(PngColor16::default());
        }
        // SAFETY: libpng points into the live info struct.
        Ok(unsafe { *color })
    }

    pub(crate) fn set_gray_to_rgb(&mut self) -> Result<(), PngError> {
        // SAFETY: `self.png` is live.
        guard(|| unsafe { png_set_gray_to_rgb(self.png) })
    }

    pub(crate) fn set_interlace_handling(&mut self) -> Result<i32, PngError> {
        // SAFETY: `self.png` is live.
        guard(|| unsafe { png_set_interlace_handling(self.png) })
    }

    pub(crate) fn read_update_info(&mut self) -> Result<(), PngError> {
        // SAFETY: live structs.
        guard(|| unsafe { png_read_update_info(self.png, self.info) })
    }

    pub(crate) fn get_rowbytes(&mut self) -> Result<usize, PngError> {
        // SAFETY: live structs.
        guard(|| unsafe { png_get_rowbytes(self.png, self.info) })
    }

    /// `png_read_image(png_ptr, row_pointers)` over `rows`, which must hold the image's height
    /// in rows of at least `png_get_rowbytes` bytes each (checked: libpng writes that much).
    pub(crate) fn read_image(&mut self, rows: &mut [&mut [u8]]) -> Result<(), PngError> {
        let rowbytes = self.get_rowbytes()?;
        // SAFETY: live structs.
        let height = guard(|| unsafe { png_get_image_height(self.png, self.info) })?;
        if (rows.len() as u64) < u64::from(height) || rows.iter().any(|r| r.len() < rowbytes) {
            return Err(PngError);
        }
        let mut pointers: Vec<*mut u8> = rows.iter_mut().map(|r| r.as_mut_ptr()).collect();
        // SAFETY: `pointers` holds `height` rows of `rowbytes` writable bytes each (checked
        // above), which is what png_read_image writes.
        guard(|| unsafe { png_read_image(self.png, pointers.as_mut_ptr()) })
    }

    /// `png_read_end(png_ptr, NULL)`.
    pub(crate) fn read_end(&mut self) -> Result<(), PngError> {
        // SAFETY: `self.png` is live; NULL is allowed for the end info.
        guard(|| unsafe { png_read_end(self.png, ptr::null_mut()) })
    }
}

impl Drop for PngRead<'_> {
    fn drop(&mut self) {
        // SAFETY: both structs are live and destroyed exactly once, before `self.io`.
        let _ = guard(|| unsafe {
            png_destroy_read_struct(&raw mut self.png, &raw mut self.info, ptr::null_mut());
        });
        free_slot(&mut self.io);
    }
}

/// A libpng write struct with its info struct (`png_create_write_struct` +
/// `png_create_info_struct`); dropping it is `png_destroy_write_struct(&png_ptr, &info_ptr)`.
pub(crate) struct PngWrite<'a> {
    png: *mut PngStruct,
    info: *mut PngInfo,
    /// The io pointer handed to libpng: a `Box::into_raw` allocation freed by `Drop`, after
    /// the png struct.
    io: *mut IoSlot<'a>,
    /// (width, height, bit depth, colour type) from `set_ihdr`, for `write_image`'s check.
    ihdr: Option<(u32, u32, i32, i32)>,
    packing: bool,
}

impl std::fmt::Debug for PngWrite<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PngWrite").finish_non_exhaustive()
    }
}

impl<'a> PngWrite<'a> {
    /// `png_create_write_struct(PNG_LIBPNG_VER_STRING, &jbw, gdPngErrorHandler,
    /// gdPngWarningHandler)` then `png_create_info_struct`.
    pub(crate) fn create() -> Result<Self, PngCreateError> {
        let mut png = guard(|| {
            // SAFETY: a NUL-terminated version string and callbacks of the right type.
            unsafe {
                png_create_write_struct(
                    PNG_LIBPNG_VER_CSTR.as_ptr(),
                    ptr::null_mut(),
                    Some(gd_png_error_handler),
                    Some(gd_png_warning_handler),
                )
            }
        })
        .unwrap_or(ptr::null_mut());
        if png.is_null() {
            return Err(PngCreateError::MainStruct);
        }
        // SAFETY: `png` is a live write struct.
        let info = guard(|| unsafe { png_create_info_struct(png) }).unwrap_or(ptr::null_mut());
        if info.is_null() {
            // SAFETY: `png` is a live write struct, destroyed once here.
            unsafe { png_destroy_write_struct(&raw mut png, ptr::null_mut()) };
            return Err(PngCreateError::InfoStruct);
        }
        Ok(Self {
            png,
            info,
            io: ptr::null_mut(),
            ihdr: None,
            packing: false,
        })
    }

    /// `png_set_write_fn(png_ptr, outfile, gdPngWriteData, gdPngFlushData)`.
    pub(crate) fn set_write_fn(&mut self, ctx: &'a mut dyn GdIoCtx) -> Result<(), PngError> {
        let io_ptr = replace_slot(&mut self.io, ctx);
        // SAFETY: the slot is owned by `self` and freed only after the png struct is destroyed.
        guard(|| unsafe {
            png_set_write_fn(
                self.png,
                io_ptr.cast(),
                Some(gd_png_write_data),
                Some(gd_png_flush_data),
            );
        })
    }

    pub(crate) fn set_user_limits(
        &mut self,
        width_max: u32,
        height_max: u32,
    ) -> Result<(), PngError> {
        // SAFETY: `self.png` is live.
        guard(|| unsafe { png_set_user_limits(self.png, width_max, height_max) })
    }

    pub(crate) fn set_compression_level(&mut self, level: i32) -> Result<(), PngError> {
        // SAFETY: `self.png` is live.
        guard(|| unsafe { png_set_compression_level(self.png, level) })
    }

    pub(crate) fn set_filter(&mut self, method: i32, filters: i32) -> Result<(), PngError> {
        // SAFETY: `self.png` is live.
        guard(|| unsafe { png_set_filter(self.png, method, filters) })
    }

    pub(crate) fn set_compression_strategy(&mut self, strategy: i32) -> Result<(), PngError> {
        // SAFETY: `self.png` is live.
        guard(|| unsafe { png_set_compression_strategy(self.png, strategy) })
    }

    pub(crate) fn set_phys(
        &mut self,
        res_x: u32,
        res_y: u32,
        unit_type: i32,
    ) -> Result<(), PngError> {
        // SAFETY: live structs.
        guard(|| unsafe { png_set_pHYs(self.png, self.info, res_x, res_y, unit_type) })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn set_ihdr(
        &mut self,
        width: u32,
        height: u32,
        bit_depth: i32,
        color_type: i32,
        interlace_method: i32,
        compression_method: i32,
        filter_method: i32,
    ) -> Result<(), PngError> {
        // SAFETY: live structs.
        guard(|| unsafe {
            png_set_IHDR(
                self.png,
                self.info,
                width,
                height,
                bit_depth,
                color_type,
                interlace_method,
                compression_method,
                filter_method,
            );
        })?;
        self.ihdr = Some((width, height, bit_depth, color_type));
        Ok(())
    }

    /// `png_set_tRNS(png_ptr, info_ptr, trans_values, trans_values.len(), NULL)`.
    pub(crate) fn set_trns_alpha(&mut self, trans_values: &[u8]) -> Result<(), PngError> {
        let num = c_int::try_from(trans_values.len()).map_err(|_| PngError)?;
        // SAFETY: live structs; libpng copies `num` bytes from `trans_values`.
        guard(|| unsafe {
            png_set_tRNS(self.png, self.info, trans_values.as_ptr(), num, ptr::null());
        })
    }

    /// `png_set_tRNS(png_ptr, info_ptr, 0, 0, &trans_rgb_value)`.
    pub(crate) fn set_trns_color(&mut self, color: &PngColor16) -> Result<(), PngError> {
        // SAFETY: live structs; libpng copies the colour.
        guard(|| unsafe { png_set_tRNS(self.png, self.info, ptr::null(), 0, color) })
    }

    /// `png_set_PLTE(png_ptr, info_ptr, palette, palette.len())`.
    pub(crate) fn set_plte(&mut self, palette: &[PngColor]) -> Result<(), PngError> {
        let num = c_int::try_from(palette.len()).map_err(|_| PngError)?;
        // SAFETY: live structs; libpng copies `num` entries from `palette`.
        guard(|| unsafe { png_set_PLTE(self.png, self.info, palette.as_ptr(), num) })
    }

    pub(crate) fn write_info(&mut self) -> Result<(), PngError> {
        // SAFETY: live structs; the write callback's slot is set or libpng reports an error.
        guard(|| unsafe { png_write_info(self.png, self.info) })
    }

    pub(crate) fn set_packing(&mut self) -> Result<(), PngError> {
        // SAFETY: `self.png` is live.
        guard(|| unsafe { png_set_packing(self.png) })?;
        self.packing = true;
        Ok(())
    }

    /// `png_write_image(png_ptr, row_pointers)` over `rows`, which must hold the image's height
    /// in rows of at least the bytes one row of the IHDR's format takes (checked).
    pub(crate) fn write_image<R: AsRef<[u8]>>(&mut self, rows: &[R]) -> Result<(), PngError> {
        let Some((width, height, bit_depth, color_type)) = self.ihdr else {
            return Err(PngError);
        };
        let channels: u64 = match color_type {
            PNG_COLOR_TYPE_RGB => 3,
            PNG_COLOR_TYPE_RGB_ALPHA => 4,
            PNG_COLOR_TYPE_GRAY_ALPHA => 2,
            _ => 1,
        };
        // png_set_packing makes libpng take one byte per pixel below 8 bits.
        let depth = if self.packing && bit_depth < 8 {
            8
        } else {
            u64::from(bit_depth.unsigned_abs())
        };
        let row_len = (u64::from(width) * channels * depth).div_ceil(8);
        if (rows.len() as u64) < u64::from(height)
            || rows.iter().any(|r| (r.as_ref().len() as u64) < row_len)
        {
            return Err(PngError);
        }
        // libpng's type is non-const, but png_write_row only copies each row (into its own
        // row buffer) and never writes through these pointers.
        let mut pointers: Vec<*mut u8> = rows
            .iter()
            .map(|r| r.as_ref().as_ptr().cast_mut())
            .collect();
        // SAFETY: `pointers` holds `height` readable rows of `row_len` bytes each (checked
        // above), which is what png_write_image reads; libpng does not write to them.
        guard(|| unsafe { png_write_image(self.png, pointers.as_mut_ptr()) })
    }

    pub(crate) fn write_end(&mut self) -> Result<(), PngError> {
        // SAFETY: live structs.
        guard(|| unsafe { png_write_end(self.png, self.info) })
    }
}

impl Drop for PngWrite<'_> {
    fn drop(&mut self) {
        // SAFETY: both structs are live and destroyed exactly once, before `self.io`.
        let _ =
            guard(|| unsafe { png_destroy_write_struct(&raw mut self.png, &raw mut self.info) });
        free_slot(&mut self.io);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_check() {
        assert_eq!(sig_cmp(&[137, 80, 78, 71, 13, 10, 26, 10]), 0);
        assert_ne!(sig_cmp(&[137, 80, 78, 71, 13, 10, 26, 11]), 0);
    }

    #[test]
    fn guard_maps_only_the_marker() {
        assert_eq!(guard(|| 7), Ok(7));
        assert_eq!(
            guard(|| -> i32 { panic::resume_unwind(Box::new(PngLongjmp)) }),
            Err(PngError)
        );
        let other =
            panic::catch_unwind(|| guard(|| -> i32 { panic::resume_unwind(Box::new(5u8)) }));
        assert!(other.is_err());
    }

    #[test]
    fn null_message_prints_as_glibc_does() {
        assert_eq!(message(ptr::null()), "(null)");
        assert_eq!(message(c"x".as_ptr()), "x");
    }
}
