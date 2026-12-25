// Derived from php-src ext/gd/libgd/gd_webp.c (the libgd copy PHP bundles): the libwebp 1.3.2
// calls it makes (/usr/include/webp/decode.h, encode.h, demux.h, mux_types.h, types.h), and
// WebpDecodeFirstImage's use of the animation decoder.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! libwebp and libwebpdemux, for `gd_webp.rs`: safe wrappers that copy libwebp's output into
//! Rust buffers and free libwebp's own. libwebp reports errors by return value (no `longjmp`),
//! so these are plain `extern "C"` calls.

use std::ffi::{c_int, c_void};
use std::ptr;

/// `WEBP_DEMUX_ABI_VERSION` of the installed demux.h.
const WEBP_DEMUX_ABI_VERSION: c_int = 0x0107;
/// `MODE_RGBA` of `WEBP_CSP_MODE`.
const MODE_RGBA: c_int = 1;

/// `WebPData`.
#[repr(C)]
struct WebPData {
    bytes: *const u8,
    size: usize,
}

/// `WebPAnimDecoderOptions`.
#[repr(C)]
struct WebPAnimDecoderOptions {
    color_mode: c_int,
    use_threads: c_int,
    padding: [u32; 7],
}

/// `WebPAnimInfo`.
#[repr(C)]
#[derive(Default)]
struct WebPAnimInfo {
    canvas_width: u32,
    canvas_height: u32,
    loop_count: u32,
    bgcolor: u32,
    frame_count: u32,
    pad: [u32; 4],
}

/// `WebPAnimDecoder` (opaque).
#[repr(C)]
struct WebPAnimDecoder {
    _opaque: [u8; 0],
}

// The library is bound lazily (see build.rs): the generated stubs define the
// functions declared here and load libwebp and libwebpdemux on the first call.
include!(concat!(env!("OUT_DIR"), "/lazy_webp.rs"));
include!(concat!(env!("OUT_DIR"), "/lazy_webpdemux.rs"));

unsafe extern "C" {
    fn WebPGetInfo(
        data: *const u8,
        data_size: usize,
        width: *mut c_int,
        height: *mut c_int,
    ) -> c_int;
    fn WebPDecodeARGB(
        data: *const u8,
        data_size: usize,
        width: *mut c_int,
        height: *mut c_int,
    ) -> *mut u8;
    fn WebPFree(ptr: *mut c_void);
    fn WebPEncodeRGBA(
        rgba: *const u8,
        width: c_int,
        height: c_int,
        stride: c_int,
        quality_factor: f32,
        output: *mut *mut u8,
    ) -> usize;
    fn WebPEncodeLosslessRGBA(
        rgba: *const u8,
        width: c_int,
        height: c_int,
        stride: c_int,
        output: *mut *mut u8,
    ) -> usize;
    fn WebPAnimDecoderOptionsInitInternal(
        dec_options: *mut WebPAnimDecoderOptions,
        abi: c_int,
    ) -> c_int;
    fn WebPAnimDecoderNewInternal(
        webp_data: *const WebPData,
        dec_options: *const WebPAnimDecoderOptions,
        abi: c_int,
    ) -> *mut WebPAnimDecoder;
    fn WebPAnimDecoderGetInfo(dec: *const WebPAnimDecoder, info: *mut WebPAnimInfo) -> c_int;
    fn WebPAnimDecoderGetNext(
        dec: *mut WebPAnimDecoder,
        buf: *mut *mut u8,
        timestamp: *mut c_int,
    ) -> c_int;
    fn WebPAnimDecoderDelete(dec: *mut WebPAnimDecoder);
}

/// `WebPGetInfo(data, size, &width, &height)`: `Some((width, height))` when it returns non-zero.
pub(crate) fn webp_get_info(data: &[u8]) -> Option<(i32, i32)> {
    let (mut width, mut height) = (0, 0);
    // SAFETY: libwebp reads `data.len()` bytes and writes the two ints.
    let ok = unsafe { WebPGetInfo(data.as_ptr(), data.len(), &raw mut width, &raw mut height) };
    (ok != 0).then_some((width, height))
}

/// `WebPDecodeARGB(data, size, &width, &height)`: the A, R, G, B bytes (copied, libwebp's buffer
/// freed with `WebPFree`) and the size, or `None` when libwebp returns NULL.
pub(crate) fn webp_decode_argb(data: &[u8]) -> Option<(Vec<u8>, i32, i32)> {
    let (mut width, mut height): (c_int, c_int) = (0, 0);
    // SAFETY: libwebp reads `data.len()` bytes and writes the two ints.
    let argb =
        unsafe { WebPDecodeARGB(data.as_ptr(), data.len(), &raw mut width, &raw mut height) };
    if argb.is_null() {
        return None;
    }
    let len = width.max(0).unsigned_abs() as usize * height.max(0).unsigned_abs() as usize * 4;
    // SAFETY: a successful WebPDecodeARGB returns width * height * 4 bytes, which we copy and
    // then free exactly once with WebPFree.
    let pixels = unsafe {
        let copy = std::slice::from_raw_parts(argb, len).to_vec();
        WebPFree(argb.cast());
        copy
    };
    Some((pixels, width, height))
}

/// The libwebpdemux part of `WebpDecodeFirstImage`: `WebPAnimDecoderOptionsInit`, color mode
/// RGBA, `WebPAnimDecoderNew`, `WebPAnimDecoderGetNext`, `WebPAnimDecoderGetInfo`. Returns the
/// first frame's RGBA canvas (copied) and the canvas size, or `None` where C returns NULL.
pub(crate) fn webp_anim_decode_first_rgba(data: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut options = WebPAnimDecoderOptions {
        color_mode: 0,
        use_threads: 0,
        padding: [0; 7],
    };
    // SAFETY: `options` is a valid struct for the version-checked initialiser.
    if unsafe { WebPAnimDecoderOptionsInitInternal(&raw mut options, WEBP_DEMUX_ABI_VERSION) } == 0
    {
        return None;
    }
    options.color_mode = MODE_RGBA;
    let webp_data = WebPData {
        bytes: data.as_ptr(),
        size: data.len(),
    };
    // SAFETY: `webp_data` describes `data`, which outlives the decoder (deleted below).
    let decoder = unsafe {
        WebPAnimDecoderNewInternal(
            &raw const webp_data,
            &raw const options,
            WEBP_DEMUX_ABI_VERSION,
        )
    };
    if decoder.is_null() {
        return None;
    }
    let mut rgba: *mut u8 = ptr::null_mut();
    let mut timestamp: c_int = 0;
    let mut info = WebPAnimInfo::default();
    // SAFETY: `decoder` is live until WebPAnimDecoderDelete; the frame buffer it returns holds
    // canvas_width * canvas_height * 4 bytes and stays valid until the decoder is deleted, so it
    // is copied first.
    let result = unsafe {
        if WebPAnimDecoderGetNext(decoder, &raw mut rgba, &raw mut timestamp) == 0
            || WebPAnimDecoderGetInfo(decoder, &raw mut info) == 0
            || rgba.is_null()
        {
            None
        } else {
            let len = info.canvas_width as usize * info.canvas_height as usize * 4;
            Some((
                std::slice::from_raw_parts(rgba, len).to_vec(),
                info.canvas_width,
                info.canvas_height,
            ))
        }
    };
    // SAFETY: deleted exactly once; `rgba` is not used after this.
    unsafe { WebPAnimDecoderDelete(decoder) };
    result
}

/// Copies libwebp's encoder output and frees it; `None` when the encoder returned 0.
///
/// # Safety
/// `out` must be the buffer an encoder stored for a returned size of `out_size`.
unsafe fn take_output(out: *mut u8, out_size: usize) -> Option<Vec<u8>> {
    if out_size == 0 {
        if !out.is_null() {
            // SAFETY: an encoder buffer is freed once.
            unsafe { WebPFree(out.cast()) };
        }
        return None;
    }
    // SAFETY: per the contract, `out` holds `out_size` bytes; freed once after the copy.
    unsafe {
        let copy = std::slice::from_raw_parts(out, out_size).to_vec();
        WebPFree(out.cast());
        Some(copy)
    }
}

/// `true` when `rgba` holds `height` rows of `stride` bytes, each at least `width * 4`.
fn rgba_fits(rgba: &[u8], width: i32, height: i32, stride: i32) -> bool {
    if width <= 0 || height <= 0 || stride < width.saturating_mul(4) {
        return false;
    }
    (rgba.len() as u64) >= u64::from(stride.unsigned_abs()) * u64::from(height.unsigned_abs())
}

/// `WebPEncodeRGBA(rgba, width, height, stride, quality, &out)`; `None` when it returns 0.
pub(crate) fn webp_encode_rgba(
    rgba: &[u8],
    width: i32,
    height: i32,
    stride: i32,
    quality_factor: f32,
) -> Option<Vec<u8>> {
    if !rgba_fits(rgba, width, height, stride) {
        return None;
    }
    let mut out: *mut u8 = ptr::null_mut();
    // SAFETY: `rgba` holds the rows libwebp reads (checked above).
    unsafe {
        let out_size = WebPEncodeRGBA(
            rgba.as_ptr(),
            width,
            height,
            stride,
            quality_factor,
            &raw mut out,
        );
        take_output(out, out_size)
    }
}

/// `WebPEncodeLosslessRGBA(rgba, width, height, stride, &out)`; `None` when it returns 0.
pub(crate) fn webp_encode_lossless_rgba(
    rgba: &[u8],
    width: i32,
    height: i32,
    stride: i32,
) -> Option<Vec<u8>> {
    if !rgba_fits(rgba, width, height, stride) {
        return None;
    }
    let mut out: *mut u8 = ptr::null_mut();
    // SAFETY: `rgba` holds the rows libwebp reads (checked above).
    unsafe {
        let out_size = WebPEncodeLosslessRGBA(rgba.as_ptr(), width, height, stride, &raw mut out);
        take_output(out, out_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lossless_round_trip() {
        let rgba = [10u8, 20, 30, 255, 40, 50, 60, 0];
        let webp = webp_encode_lossless_rgba(&rgba, 2, 1, 8).expect("encoded");
        assert_eq!(webp_get_info(&webp), Some((2, 1)));
        let (argb, w, h) = webp_decode_argb(&webp).expect("decoded");
        assert_eq!((w, h), (2, 1));
        assert_eq!(&argb[..4], &[255, 10, 20, 30]);
        assert_eq!(argb[4], 0);
        let (first, cw, ch) = webp_anim_decode_first_rgba(&webp).expect("first frame");
        assert_eq!((cw, ch), (2, 1));
        assert_eq!(&first[..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn rejects_short_buffers_and_garbage() {
        assert!(webp_encode_rgba(&[0; 7], 2, 1, 8, 80.0).is_none());
        assert!(webp_get_info(b"RIFF....WEBP").is_none());
        assert!(webp_decode_argb(b"nope").is_none());
    }
}
