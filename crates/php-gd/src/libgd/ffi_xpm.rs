// Add ability to load xpm files to gd, requires the xpm
// library.
// Caolan.McNamara@ul.ie
// http://www.csn.ul.ie/~caolan
//
// Derived from php-src ext/gd/libgd/gdxpm.c (the libgd copy PHP bundles): the libXpm 3.5.17
// calls it makes (/usr/include/X11/xpm.h).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! libXpm, for `gdxpm.rs`: [`XpmFile`] reads a file with `XpmReadFileToXpmImage` and frees it
//! with `XpmFreeXpmImage` / `XpmFreeXpmInfo` on drop. libXpm reports errors by return value.

use std::ffi::{c_char, c_int, c_uint, c_ulong, CStr, CString};
use std::mem::{offset_of, size_of};
use std::ptr;

/// `XpmSuccess`.
const XPM_SUCCESS: c_int = 0;

/// `XpmColor`.
#[repr(C)]
struct XpmColor {
    string: *mut c_char,
    symbolic: *mut c_char,
    m_color: *mut c_char,
    g4_color: *mut c_char,
    g_color: *mut c_char,
    c_color: *mut c_char,
}

/// `XpmImage`.
#[repr(C)]
#[allow(non_snake_case)]
struct XpmImage {
    width: c_uint,
    height: c_uint,
    cpp: c_uint,
    ncolors: c_uint,
    colorTable: *mut XpmColor,
    data: *mut c_uint,
}

/// `XpmInfo`.
#[repr(C)]
struct XpmInfo {
    valuemask: c_ulong,
    hints_cmt: *mut c_char,
    colors_cmt: *mut c_char,
    pixels_cmt: *mut c_char,
    x_hotspot: c_uint,
    y_hotspot: c_uint,
    nextensions: c_uint,
    extensions: *mut std::ffi::c_void,
}

// The layouts above, checked against what gcc reports for the installed xpm.h.
const _: () = {
    assert!(size_of::<XpmImage>() == 32);
    assert!(size_of::<XpmColor>() == 48);
    assert!(size_of::<XpmInfo>() == 56);
    assert!(offset_of!(XpmImage, ncolors) == 12);
    assert!(offset_of!(XpmImage, colorTable) == 16);
    assert!(offset_of!(XpmImage, data) == 24);
    assert!(offset_of!(XpmColor, c_color) == 40);
};

// The library is bound lazily (see build.rs): the generated stubs define the
// functions declared here and load libXpm on the first call.
include!(concat!(env!("OUT_DIR"), "/lazy_xpm.rs"));

unsafe extern "C" {
    fn XpmReadFileToXpmImage(
        filename: *const c_char,
        image: *mut XpmImage,
        info: *mut XpmInfo,
    ) -> c_int;
    fn XpmFreeXpmImage(image: *mut XpmImage);
    fn XpmFreeXpmInfo(info: *mut XpmInfo);
    fn XpmLibraryVersion() -> c_int;
}

/// `XpmLibraryVersion()`: libXpm's `XpmIncludeVersion`, which `phpinfo()`
/// shows as "libXpm Version".
pub(crate) fn xpm_library_version() -> i32 {
    // SAFETY: takes nothing and returns an int.
    unsafe { XpmLibraryVersion() }
}

/// An XPM file read by `XpmReadFileToXpmImage`, freed on drop.
pub(crate) struct XpmFile {
    image: XpmImage,
    info: XpmInfo,
}

impl std::fmt::Debug for XpmFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XpmFile")
            .field("width", &self.image.width)
            .field("height", &self.image.height)
            .field("ncolors", &self.image.ncolors)
            .finish_non_exhaustive()
    }
}

impl XpmFile {
    /// `XpmReadFileToXpmImage(filename, &image, &info)` with `XpmInfo info = {0}`; `None` unless
    /// it returns `XpmSuccess`. `filename` ends at its first NUL, as a C string does.
    pub(crate) fn read(filename: &[u8]) -> Option<Self> {
        let end = filename
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(filename.len());
        let name = CString::new(&filename[..end]).ok()?;
        let mut image = XpmImage {
            width: 0,
            height: 0,
            cpp: 0,
            ncolors: 0,
            colorTable: ptr::null_mut(),
            data: ptr::null_mut(),
        };
        let mut info = XpmInfo {
            valuemask: 0,
            hints_cmt: ptr::null_mut(),
            colors_cmt: ptr::null_mut(),
            pixels_cmt: ptr::null_mut(),
            x_hotspot: 0,
            y_hotspot: 0,
            nextensions: 0,
            extensions: ptr::null_mut(),
        };
        // SAFETY: a NUL-terminated file name and valid out structs.
        let ret = unsafe { XpmReadFileToXpmImage(name.as_ptr(), &raw mut image, &raw mut info) };
        if ret != XPM_SUCCESS {
            return None;
        }
        Some(Self { image, info })
    }

    pub(crate) fn width(&self) -> u32 {
        self.image.width
    }

    pub(crate) fn height(&self) -> u32 {
        self.image.height
    }

    pub(crate) fn ncolors(&self) -> u32 {
        self.image.ncolors
    }

    /// `colorTable[i].c_color`: `None` for NULL or an index past `ncolors`.
    pub(crate) fn c_color(&self, i: u32) -> Option<&[u8]> {
        if i >= self.image.ncolors || self.image.colorTable.is_null() {
            return None;
        }
        // SAFETY: colorTable holds ncolors entries (i is in range); c_color is NULL or a
        // NUL-terminated string owned by the image until drop.
        unsafe {
            let c_color = (*self.image.colorTable.add(i as usize)).c_color;
            if c_color.is_null() {
                None
            } else {
                Some(CStr::from_ptr(c_color).to_bytes())
            }
        }
    }

    /// `image.data`: `width * height` colour indexes, row by row.
    pub(crate) fn data(&self) -> &[u32] {
        if self.image.data.is_null() {
            return &[];
        }
        let len = self.image.width as usize * self.image.height as usize;
        // SAFETY: a successful read stores width * height indexes at `data`, owned by the image
        // until drop.
        unsafe { std::slice::from_raw_parts(self.image.data, len) }
    }
}

impl Drop for XpmFile {
    fn drop(&mut self) {
        // SAFETY: both structs were filled by a successful XpmReadFileToXpmImage and are freed
        // exactly once.
        unsafe {
            XpmFreeXpmImage(&raw mut self.image);
            XpmFreeXpmInfo(&raw mut self.info);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_none() {
        assert!(XpmFile::read(b"/nonexistent/phprust-gd-test.xpm").is_none());
    }

    #[test]
    fn reads_a_small_file() {
        let dir = std::env::temp_dir().join(format!("phprust-gdxpm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("t.xpm");
        std::fs::write(
            &path,
            "/* XPM */\nstatic char *t[] = {\n\"2 1 2 1\",\n\"a c #FF0000\",\n\"b c None\",\n\"ab\"\n};\n",
        )
        .expect("write");
        let xpm = XpmFile::read(path.to_string_lossy().as_bytes()).expect("read");
        assert_eq!((xpm.width(), xpm.height(), xpm.ncolors()), (2, 1, 2));
        assert_eq!(xpm.c_color(0), Some(&b"#FF0000"[..]));
        assert_eq!(xpm.c_color(1), Some(&b"None"[..]));
        assert_eq!(xpm.data(), &[0, 1]);
        drop(xpm);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
