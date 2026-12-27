// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause

//! `FreeType` 2 declarations and safe wrappers for gdft.rs, plus the libc
//! `access()` that gdft.c's font lookup uses (`VCWD_ACCESS`).
//!
//! The declarations follow the installed `FreeType` 2.13.2 headers
//! (`/usr/include/freetype2/freetype/{freetype,ftglyph,ftsizes,ftimage}.h`).
//! Only the leading fields gdft.c reads are declared for each record; the
//! offsets are checked against the C compiler's in the tests below.
//!
//! Every `unsafe` block here calls `FreeType` (or libc) with pointers that
//! `FreeType` itself returned and that the owning wrapper keeps alive, so the
//! wrappers outside this file stay safe.

use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr};
use std::marker::PhantomData;
use std::ptr;

/// `FREETYPE_MAJOR`, `FREETYPE_MINOR` and `FREETYPE_PATCH` of the headers
/// these declarations follow, which `phpinfo()` shows as "`FreeType` Version".
pub(crate) const FREETYPE_VERSION: (i32, i32, i32) = (2, 13, 2);

pub(crate) type FtError = c_int;
/// `FT_Pos`, `FT_Fixed` and `FT_F26Dot6` are all `signed long`.
pub(crate) type FtPos = c_long;

/// `FT_ENC_TAG(a, b, c, d)`
const fn ft_enc_tag(tag: [u8; 4]) -> u32 {
    u32::from_be_bytes(tag)
}

pub(crate) const FT_ENCODING_UNICODE: u32 = ft_enc_tag(*b"unic");
pub(crate) const FT_ENCODING_MS_SYMBOL: u32 = ft_enc_tag(*b"symb");
pub(crate) const FT_ENCODING_SJIS: u32 = ft_enc_tag(*b"sjis");
pub(crate) const FT_ENCODING_BIG5: u32 = ft_enc_tag(*b"big5");
pub(crate) const FT_ENCODING_ADOBE_STANDARD: u32 = ft_enc_tag(*b"ADOB");
pub(crate) const FT_ENCODING_ADOBE_CUSTOM: u32 = ft_enc_tag(*b"ADBC");
pub(crate) const FT_ENCODING_APPLE_ROMAN: u32 = ft_enc_tag(*b"armn");

/// `FT_GLYPH_FORMAT_BITMAP = FT_IMAGE_TAG('b', 'i', 't', 's')`
pub(crate) const FT_GLYPH_FORMAT_BITMAP: u32 = ft_enc_tag(*b"bits");

pub(crate) const FT_FACE_FLAG_FIXED_WIDTH: c_long = 1 << 2;
pub(crate) const FT_FACE_FLAG_KERNING: c_long = 1 << 6;

pub(crate) const FT_LOAD_DEFAULT: i32 = 0;
pub(crate) const FT_LOAD_MONOCHROME: i32 = 1 << 12;
/// `ft_kerning_default`
pub(crate) const FT_KERNING_DEFAULT: c_uint = 0;
/// `ft_render_mode_normal`
pub(crate) const FT_RENDER_MODE_NORMAL: c_int = 0;
/// `ft_pixel_mode_mono`
pub(crate) const FT_PIXEL_MODE_MONO: u8 = 1;
/// `ft_pixel_mode_grays`
pub(crate) const FT_PIXEL_MODE_GRAY: u8 = 2;

/// `FT_Vector`
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FtVector {
    pub(crate) x: FtPos,
    pub(crate) y: FtPos,
}

/// `FT_Matrix` (16.16 fixed point)
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FtMatrix {
    pub(crate) xx: c_long,
    pub(crate) xy: c_long,
    pub(crate) yx: c_long,
    pub(crate) yy: c_long,
}

/// `FT_Glyph_Metrics`
#[allow(dead_code)] // layout: C fields this port never reads
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FtGlyphMetrics {
    pub(crate) width: FtPos,
    pub(crate) height: FtPos,
    pub(crate) hori_bearing_x: FtPos,
    pub(crate) hori_bearing_y: FtPos,
    pub(crate) hori_advance: FtPos,
    pub(crate) vert_bearing_x: FtPos,
    pub(crate) vert_bearing_y: FtPos,
    pub(crate) vert_advance: FtPos,
}

/// `FT_Generic`
#[allow(dead_code)] // layout: C fields this port never reads
#[repr(C)]
struct FtGeneric {
    data: *mut c_void,
    finalizer: *mut c_void,
}

/// `FT_BBox`
#[allow(dead_code)] // layout: C fields this port never reads
#[repr(C)]
struct FtBBox {
    x_min: FtPos,
    y_min: FtPos,
    x_max: FtPos,
    y_max: FtPos,
}

/// The leading fields of `FT_CharMapRec`.
#[allow(dead_code)] // layout: C fields this port never reads
#[repr(C)]
struct FtCharMapRec {
    face: *mut FtFaceRec,
    encoding: u32,
    platform_id: u16,
    encoding_id: u16,
}

/// The leading fields of `FT_GlyphSlotRec`, up to `metrics`.
#[allow(dead_code)] // layout: C fields this port never reads
#[repr(C)]
struct FtGlyphSlotRec {
    library: *mut c_void,
    face: *mut FtFaceRec,
    next: *mut FtGlyphSlotRec,
    glyph_index: c_uint,
    generic: FtGeneric,
    metrics: FtGlyphMetrics,
}

/// The leading fields of `FT_FaceRec`, up to `glyph`.
#[allow(dead_code)] // layout: C fields this port never reads
#[repr(C)]
struct FtFaceRec {
    num_faces: c_long,
    face_index: c_long,
    face_flags: c_long,
    style_flags: c_long,
    num_glyphs: c_long,
    family_name: *mut c_char,
    style_name: *mut c_char,
    num_fixed_sizes: c_int,
    available_sizes: *mut c_void,
    num_charmaps: c_int,
    charmaps: *mut *mut FtCharMapRec,
    generic: FtGeneric,
    bbox: FtBBox,
    units_per_em: u16,
    ascender: i16,
    descender: i16,
    height: i16,
    max_advance_width: i16,
    max_advance_height: i16,
    underline_position: i16,
    underline_thickness: i16,
    glyph: *mut FtGlyphSlotRec,
}

/// `FT_Bitmap`
#[allow(dead_code)] // layout: C fields this port never reads
#[repr(C)]
struct FtBitmap {
    rows: c_uint,
    width: c_uint,
    pitch: c_int,
    buffer: *mut u8,
    num_grays: u16,
    pixel_mode: u8,
    palette_mode: u8,
    palette: *mut c_void,
}

/// `FT_GlyphRec`
#[allow(dead_code)] // layout: C fields this port never reads
#[repr(C)]
struct FtGlyphRec {
    library: *mut c_void,
    clazz: *const c_void,
    format: u32,
    advance: FtVector,
}

/// `FT_BitmapGlyphRec`
#[allow(dead_code)] // layout: C fields this port never reads
#[repr(C)]
struct FtBitmapGlyphRec {
    root: FtGlyphRec,
    left: c_int,
    top: c_int,
    bitmap: FtBitmap,
}

type FtLibraryRaw = *mut c_void;
type FtFaceRaw = *mut FtFaceRec;
type FtSizeRaw = *mut c_void;
type FtGlyphRaw = *mut FtGlyphRec;

// The library is bound lazily (see build.rs): the generated stubs define the
// functions declared here and load FreeType on the first call.
include!(concat!(env!("OUT_DIR"), "/lazy_freetype.rs"));

extern "C" {
    fn FT_Init_FreeType(alibrary: *mut FtLibraryRaw) -> FtError;
    fn FT_Done_FreeType(library: FtLibraryRaw) -> FtError;
    fn FT_New_Face(
        library: FtLibraryRaw,
        filepathname: *const c_char,
        face_index: c_long,
        aface: *mut FtFaceRaw,
    ) -> FtError;
    fn FT_Attach_File(face: FtFaceRaw, filepathname: *const c_char) -> FtError;
    fn FT_Done_Face(face: FtFaceRaw) -> FtError;
    fn FT_Set_Transform(face: FtFaceRaw, matrix: *mut FtMatrix, delta: *mut FtVector);
    fn FT_New_Size(face: FtFaceRaw, size: *mut FtSizeRaw) -> FtError;
    fn FT_Activate_Size(size: FtSizeRaw) -> FtError;
    fn FT_Done_Size(size: FtSizeRaw) -> FtError;
    fn FT_Set_Char_Size(
        face: FtFaceRaw,
        char_width: FtPos,
        char_height: FtPos,
        horz_resolution: c_uint,
        vert_resolution: c_uint,
    ) -> FtError;
    fn FT_Set_Charmap(face: FtFaceRaw, charmap: *mut FtCharMapRec) -> FtError;
    fn FT_Get_Char_Index(face: FtFaceRaw, charcode: c_ulong) -> c_uint;
    fn FT_Get_Kerning(
        face: FtFaceRaw,
        left_glyph: c_uint,
        right_glyph: c_uint,
        kern_mode: c_uint,
        akerning: *mut FtVector,
    ) -> FtError;
    fn FT_Load_Glyph(face: FtFaceRaw, glyph_index: c_uint, load_flags: i32) -> FtError;
    fn FT_Get_Glyph(slot: *mut FtGlyphSlotRec, aglyph: *mut FtGlyphRaw) -> FtError;
    fn FT_Glyph_To_Bitmap(
        the_glyph: *mut FtGlyphRaw,
        render_mode: c_int,
        origin: *const FtVector,
        destroy: u8,
    ) -> FtError;
    fn FT_Done_Glyph(glyph: FtGlyphRaw);
}

/// An `FT_Library`: `FT_Init_FreeType`, released by `FT_Done_FreeType` on drop.
/// Every face made from it must be dropped first.
#[derive(Debug)]
pub(crate) struct Library {
    raw: FtLibraryRaw,
}

// SAFETY: a FreeType library (and the faces made from it) may be used from
// any thread as long as no two threads use it at once. gdft.rs keeps the
// library and its faces only inside one global Mutex (gdFontCacheMutex), and
// neither type is Sync or Clone, so access is always serialized.
unsafe impl Send for Library {}

impl Library {
    /// `FT_Init_FreeType`; the `FreeType` error code on failure.
    pub(crate) fn init() -> Result<Library, FtError> {
        let mut raw: FtLibraryRaw = ptr::null_mut();
        // SAFETY: `raw` is a valid out-pointer; FreeType fills it on success.
        let err = unsafe { FT_Init_FreeType(&raw mut raw) };
        if err != 0 || raw.is_null() {
            return Err(if err != 0 { err } else { -1 });
        }
        Ok(Library { raw })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: `raw` came from FT_Init_FreeType and is released once.
        unsafe {
            FT_Done_FreeType(self.raw);
        }
    }
}

/// An `FT_Face`: `FT_New_Face`, released by `FT_Done_Face` on drop.
#[derive(Debug)]
pub(crate) struct Face {
    raw: FtFaceRaw,
}

// SAFETY: see `Library`: faces live only in the font cache, which is reached
// only through gdft.rs's global Mutex.
unsafe impl Send for Face {}

impl Face {
    /// `FT_New_Face(library, path, index)`; the `FreeType` error code on failure.
    pub(crate) fn new(library: &Library, path: &CStr, face_index: c_long) -> Result<Face, FtError> {
        let mut raw: FtFaceRaw = ptr::null_mut();
        // SAFETY: the library is live, the path is NUL-terminated and `raw`
        // is a valid out-pointer.
        let err = unsafe { FT_New_Face(library.raw, path.as_ptr(), face_index, &raw mut raw) };
        if err != 0 || raw.is_null() {
            return Err(if err != 0 { err } else { -1 });
        }
        Ok(Face { raw })
    }

    /// `FT_Attach_File`
    pub(crate) fn attach_file(&self, path: &CStr) -> FtError {
        // SAFETY: the face is live and the path is NUL-terminated.
        unsafe { FT_Attach_File(self.raw, path.as_ptr()) }
    }

    fn rec(&self) -> &FtFaceRec {
        // SAFETY: `raw` is a live face; FreeType owns the record until
        // FT_Done_Face, which only our Drop calls.
        unsafe { &*self.raw }
    }

    /// face->face_flags
    pub(crate) fn face_flags(&self) -> c_long {
        self.rec().face_flags
    }

    /// `FT_IS_FIXED_WIDTH(face)`
    pub(crate) fn is_fixed_width(&self) -> bool {
        self.face_flags() & FT_FACE_FLAG_FIXED_WIDTH != 0
    }

    /// `FT_HAS_KERNING(face)`
    pub(crate) fn has_kerning(&self) -> bool {
        self.face_flags() & FT_FACE_FLAG_KERNING != 0
    }

    /// face->num_charmaps
    pub(crate) fn num_charmaps(&self) -> i32 {
        self.rec().num_charmaps
    }

    fn charmap_ptr(&self, i: i32) -> Option<*mut FtCharMapRec> {
        let rec = self.rec();
        if i < 0 || i >= rec.num_charmaps || rec.charmaps.is_null() {
            return None;
        }
        let i = usize::try_from(i).ok()?;
        // SAFETY: FreeType keeps `num_charmaps` valid entries in `charmaps`.
        let cm = unsafe { *rec.charmaps.add(i) };
        (!cm.is_null()).then_some(cm)
    }

    /// face->charmaps[i]->encoding
    pub(crate) fn charmap_encoding(&self, i: i32) -> Option<u32> {
        // SAFETY: the pointer is one of the face's live charmaps.
        self.charmap_ptr(i).map(|cm| unsafe { (*cm).encoding })
    }

    /// `FT_Set_Charmap(face, face->charmaps[i])`
    pub(crate) fn set_charmap(&self, i: i32) -> FtError {
        match self.charmap_ptr(i) {
            // SAFETY: the face is live and `cm` is one of its charmaps.
            Some(cm) => unsafe { FT_Set_Charmap(self.raw, cm) },
            None => -1,
        }
    }

    /// `FT_Set_Transform(face, matrix, NULL)`
    pub(crate) fn set_transform(&self, matrix: Option<&FtMatrix>) {
        let mut m = matrix.copied();
        let mp = m.as_mut().map_or(ptr::null_mut(), ptr::from_mut);
        // SAFETY: the face is live; FreeType copies the matrix, so a pointer
        // to a local (or NULL) is fine.
        unsafe { FT_Set_Transform(self.raw, mp, ptr::null_mut()) }
    }

    /// `FT_New_Size`: None if `FreeType` could not make one.
    pub(crate) fn new_size(&self) -> Option<Size<'_>> {
        let mut raw: FtSizeRaw = ptr::null_mut();
        // SAFETY: the face is live and `raw` is a valid out-pointer.
        let err = unsafe { FT_New_Size(self.raw, &raw mut raw) };
        (err == 0 && !raw.is_null()).then_some(Size {
            raw,
            _face: PhantomData,
        })
    }

    /// `FT_Set_Char_Size`
    pub(crate) fn set_char_size(
        &self,
        width: FtPos,
        height: FtPos,
        hres: u32,
        vres: u32,
    ) -> FtError {
        // SAFETY: the face is live.
        unsafe { FT_Set_Char_Size(self.raw, width, height, hres, vres) }
    }

    /// `FT_Get_Char_Index`
    pub(crate) fn get_char_index(&self, charcode: u32) -> u32 {
        // SAFETY: the face is live.
        unsafe { FT_Get_Char_Index(self.raw, c_ulong::from(charcode)) }
    }

    /// `FT_Get_Kerning`: the kerning vector (`FreeType` zeroes it before any
    /// failure past argument checks, and the error is ignored in gdft.c).
    pub(crate) fn get_kerning(&self, left: u32, right: u32, mode: u32) -> FtVector {
        let mut delta = FtVector::default();
        // SAFETY: the face is live and `delta` is a valid out-pointer.
        unsafe {
            FT_Get_Kerning(self.raw, left, right, mode, &raw mut delta);
        }
        delta
    }

    /// `FT_Load_Glyph`
    pub(crate) fn load_glyph(&self, glyph_index: u32, load_flags: i32) -> FtError {
        // SAFETY: the face is live.
        unsafe { FT_Load_Glyph(self.raw, glyph_index, load_flags) }
    }

    /// face->glyph->metrics
    pub(crate) fn glyph_metrics(&self) -> FtGlyphMetrics {
        let slot = self.rec().glyph;
        if slot.is_null() {
            return FtGlyphMetrics::default();
        }
        // SAFETY: a live face always has its glyph slot.
        unsafe { (*slot).metrics }
    }

    /// FT_Get_Glyph(face->glyph, &image)
    pub(crate) fn get_glyph(&self) -> Result<Glyph<'_>, FtError> {
        let slot = self.rec().glyph;
        if slot.is_null() {
            return Err(-1);
        }
        let mut raw: FtGlyphRaw = ptr::null_mut();
        // SAFETY: the slot belongs to the live face; `raw` is an out-pointer.
        let err = unsafe { FT_Get_Glyph(slot, &raw mut raw) };
        if err != 0 || raw.is_null() {
            return Err(if err != 0 { err } else { -1 });
        }
        Ok(Glyph {
            raw,
            _face: PhantomData,
        })
    }
}

impl Drop for Face {
    fn drop(&mut self) {
        // SAFETY: `raw` came from FT_New_Face and is released once; every
        // Size and Glyph borrows the face, so none outlives this.
        unsafe {
            FT_Done_Face(self.raw);
        }
    }
}

/// An `FT_Size` of a face, released by `FT_Done_Size` on drop.
#[derive(Debug)]
pub(crate) struct Size<'f> {
    raw: FtSizeRaw,
    _face: PhantomData<&'f Face>,
}

impl Size<'_> {
    /// `FT_Activate_Size`
    pub(crate) fn activate(&self) -> FtError {
        // SAFETY: the size belongs to a face that outlives it.
        unsafe { FT_Activate_Size(self.raw) }
    }
}

impl Drop for Size<'_> {
    fn drop(&mut self) {
        // SAFETY: `raw` came from FT_New_Size and is released once, before
        // its face (the borrow guarantees that).
        unsafe {
            FT_Done_Size(self.raw);
        }
    }
}

/// A glyph image (`FT_Glyph`), released by `FT_Done_Glyph` on drop.
#[derive(Debug)]
pub(crate) struct Glyph<'f> {
    raw: FtGlyphRaw,
    _face: PhantomData<&'f Face>,
}

/// The parts of an `FT_BitmapGlyph` that `gdft_draw_bitmap` reads.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BitmapView<'g> {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) rows: u32,
    pub(crate) width: u32,
    pub(crate) pitch: i32,
    pub(crate) num_grays: u16,
    pub(crate) pixel_mode: u8,
    /// `rows * |pitch|` bytes, starting at `bitmap.buffer`.
    pub(crate) buffer: &'g [u8],
}

impl Glyph<'_> {
    /// image->format
    pub(crate) fn format(&self) -> u32 {
        // SAFETY: `raw` is a live glyph.
        unsafe { (*self.raw).format }
    }

    /// `FT_Glyph_To_Bitmap(&image, render_mode, NULL, 1)`. On success the
    /// glyph is replaced by its bitmap (`FreeType` frees the old one); on
    /// failure it is left as it was. (A conversion in place, so not `to_`.)
    pub(crate) fn convert_to_bitmap(&mut self, render_mode: i32) -> FtError {
        // SAFETY: `self.raw` is a live glyph; FreeType replaces it in place
        // and frees the old one only on success (destroy = 1).
        unsafe { FT_Glyph_To_Bitmap(&raw mut self.raw, render_mode, ptr::null(), 1) }
    }

    /// `(FT_BitmapGlyph)image`, if the glyph is a bitmap.
    pub(crate) fn bitmap(&self) -> Option<BitmapView<'_>> {
        if self.format() != FT_GLYPH_FORMAT_BITMAP {
            return None;
        }
        // SAFETY: a glyph whose format is FT_GLYPH_FORMAT_BITMAP is an
        // FT_BitmapGlyphRec.
        let bg = unsafe { &*self.raw.cast::<FtBitmapGlyphRec>() };
        let bm = &bg.bitmap;
        let len = usize::try_from(u64::from(bm.rows) * u64::from(bm.pitch.unsigned_abs())).ok()?;
        let buffer: &[u8] = if bm.buffer.is_null() || len == 0 {
            &[]
        } else {
            // SAFETY: FreeType's bitmap buffer holds `rows * |pitch|` bytes
            // and lives as long as the glyph.
            unsafe { std::slice::from_raw_parts(bm.buffer, len) }
        };
        Some(BitmapView {
            left: bg.left,
            top: bg.top,
            rows: bm.rows,
            width: bm.width,
            pitch: bm.pitch,
            num_grays: bm.num_grays,
            pixel_mode: bm.pixel_mode,
            buffer,
        })
    }
}

impl Drop for Glyph<'_> {
    fn drop(&mut self) {
        // SAFETY: `raw` came from FT_Get_Glyph (or FT_Glyph_To_Bitmap) and is
        // released once.
        unsafe { FT_Done_Glyph(self.raw) }
    }
}

/// `access(path, R_OK) == 0` (`VCWD_ACCESS` in a non-ZTS PHP build).
pub(crate) fn access_readable(path: &CStr) -> bool {
    // SAFETY: the path is NUL-terminated; access() only reads it.
    unsafe { libc::access(path.as_ptr(), libc::R_OK) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    // Offsets printed by a C program built against the installed
    // FreeType 2.13.2 headers (x86_64).
    #[test]
    #[cfg(all(target_pointer_width = "64", not(windows)))]
    fn layouts_match_freetype_2_13() {
        assert_eq!(offset_of!(FtFaceRec, face_flags), 16);
        assert_eq!(offset_of!(FtFaceRec, num_charmaps), 72);
        assert_eq!(offset_of!(FtFaceRec, charmaps), 80);
        assert_eq!(offset_of!(FtFaceRec, glyph), 152);
        assert_eq!(offset_of!(FtGlyphSlotRec, glyph_index), 24);
        assert_eq!(offset_of!(FtGlyphSlotRec, metrics), 48);
        assert_eq!(size_of::<FtGlyphMetrics>(), 64);
        assert_eq!(offset_of!(FtCharMapRec, encoding), 8);
        assert_eq!(offset_of!(FtCharMapRec, platform_id), 12);
        assert_eq!(size_of::<FtCharMapRec>(), 16);
        assert_eq!(offset_of!(FtGlyphRec, format), 16);
        assert_eq!(offset_of!(FtGlyphRec, advance), 24);
        assert_eq!(size_of::<FtGlyphRec>(), 40);
        assert_eq!(offset_of!(FtBitmapGlyphRec, left), 40);
        assert_eq!(offset_of!(FtBitmapGlyphRec, top), 44);
        assert_eq!(offset_of!(FtBitmapGlyphRec, bitmap), 48);
        assert_eq!(offset_of!(FtBitmap, pitch), 8);
        assert_eq!(offset_of!(FtBitmap, buffer), 16);
        assert_eq!(offset_of!(FtBitmap, num_grays), 24);
        assert_eq!(offset_of!(FtBitmap, pixel_mode), 26);
        assert_eq!(offset_of!(FtBitmap, palette), 32);
        assert_eq!(size_of::<FtBitmap>(), 40);
    }

    #[test]
    fn tags() {
        assert_eq!(FT_ENCODING_UNICODE, 0x756e_6963);
        assert_eq!(FT_ENCODING_MS_SYMBOL, 0x7379_6d62);
        assert_eq!(FT_ENCODING_SJIS, 0x736a_6973);
        assert_eq!(FT_ENCODING_BIG5, 0x6269_6735);
        assert_eq!(FT_ENCODING_ADOBE_STANDARD, 0x4144_4f42);
        assert_eq!(FT_ENCODING_ADOBE_CUSTOM, 0x4144_4243);
        assert_eq!(FT_ENCODING_APPLE_ROMAN, 0x6172_6d6e);
        assert_eq!(FT_GLYPH_FORMAT_BITMAP, 0x6269_7473);
    }

    #[test]
    fn library_init_and_missing_face() {
        let lib = Library::init().expect("FT_Init_FreeType");
        let missing = c"/nonexistent/font.ttf";
        assert!(Face::new(&lib, missing, 0).is_err());
        assert!(!access_readable(missing));
    }
}
