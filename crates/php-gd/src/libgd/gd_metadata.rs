// Derived from php-src ext/gd/libgd/gd_metadata.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! `gdImageMetadata`: named binary profiles (EXIF, ICC, XMP, PNG text)
//! carried between an image reader and writer, with size limits.
//!
//! C keeps the profiles in a singly linked list with new keys pushed at the
//! head; `profiles[0]` is that head here, so index order matches C's.
//! Keys are C strings: a key is cut at its first NUL byte, and an empty key
//! is invalid. A profile of size 0 has no data, so
//! [`gd_image_metadata_get_profile`] returns None for it, as C returns NULL.
//! gdImageMetadataCreate/gdImageMetadataFree are [`GdImageMetadata::new`]
//! and drop.

// Items are used by the other libgd files and the PHP binding; the casts
// are C's conversions.
#![allow(
    dead_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use super::gd_h::{
    GD_METADATA_DEFAULT_MAX_PROFILE_SIZE, GD_METADATA_DEFAULT_MAX_TOTAL_SIZE, GD_META_ERR_INVALID,
    GD_META_ERR_LIMIT, GD_META_ERR_NOMEM, GD_META_OK,
};

/// `gdImageMetadataProfile`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct GdImageMetadataProfile {
    key: Vec<u8>,
    /// None when the profile is empty (C's NULL data).
    data: Option<Vec<u8>>,
    size: usize,
}

/// `struct gdImageMetadata`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GdImageMetadata {
    profiles: Vec<GdImageMetadataProfile>,
    profile_count: usize,
    total_size: usize,
    max_profile_size: usize,
    max_total_size: usize,
}

impl Default for GdImageMetadata {
    fn default() -> Self {
        Self::new()
    }
}

impl GdImageMetadata {
    /// `gdImageMetadataCreate`.
    #[must_use]
    pub(crate) fn new() -> Self {
        GdImageMetadata {
            profiles: Vec::new(),
            profile_count: 0,
            total_size: 0,
            max_profile_size: GD_METADATA_DEFAULT_MAX_PROFILE_SIZE,
            max_total_size: GD_METADATA_DEFAULT_MAX_TOTAL_SIZE,
        }
    }
}

/// `gdImageMetadataCreate`.
#[must_use]
pub(crate) fn gd_image_metadata_create() -> GdImageMetadata {
    GdImageMetadata::new()
}

/// The key as C sees it: up to the first NUL byte.
fn c_key(key: &[u8]) -> &[u8] {
    match key.iter().position(|&c| c == 0) {
        Some(n) => &key[..n],
        None => key,
    }
}

/// `gdMetadataKeyIsValid`.
fn gd_metadata_key_is_valid(key: &[u8]) -> bool {
    !c_key(key).is_empty()
}

/// `gdMetadataFindProfile`: index of the profile named `key`.
fn gd_metadata_find_profile(metadata: &GdImageMetadata, key: &[u8]) -> Option<usize> {
    if !gd_metadata_key_is_valid(key) {
        return None;
    }
    let key = c_key(key);
    metadata.profiles.iter().position(|p| p.key == key)
}

/// `gdImageMetadataReset`: removes every profile, keeping the limits.
pub(crate) fn gd_image_metadata_reset(metadata: &mut GdImageMetadata) {
    metadata.profiles.clear();
    metadata.profile_count = 0;
    metadata.total_size = 0;
}

/// `gdImageMetadataSetLimits`: 0 means unlimited. Fails with
/// `GD_META_ERR_LIMIT` if the profiles held already exceed the new limits.
pub(crate) fn gd_image_metadata_set_limits(
    metadata: &mut GdImageMetadata,
    max_profile_size: usize,
    max_total_size: usize,
) -> i32 {
    if max_profile_size != 0 || max_total_size != 0 {
        if max_total_size != 0 && metadata.total_size > max_total_size {
            return GD_META_ERR_LIMIT;
        }
        if metadata
            .profiles
            .iter()
            .any(|p| max_profile_size != 0 && p.size > max_profile_size)
        {
            return GD_META_ERR_LIMIT;
        }
    }
    metadata.max_profile_size = max_profile_size;
    metadata.max_total_size = max_total_size;
    GD_META_OK
}

/// `gdImageMetadataGetLimits`: `(max_profile_size, max_total_size)`, both 0
/// for no metadata.
#[must_use]
pub(crate) fn gd_image_metadata_get_limits(metadata: Option<&GdImageMetadata>) -> (usize, usize) {
    match metadata {
        Some(m) => (m.max_profile_size, m.max_total_size),
        None => (0, 0),
    }
}

/// `gdImageMetadataSetProfile`: stores a copy of `data` under `key`,
/// replacing an existing profile of that name in place.
pub(crate) fn gd_image_metadata_set_profile(
    metadata: &mut GdImageMetadata,
    key: &[u8],
    data: &[u8],
) -> i32 {
    let size = data.len();
    if !gd_metadata_key_is_valid(key) {
        return GD_META_ERR_INVALID;
    }

    if metadata.max_profile_size != 0 && size > metadata.max_profile_size {
        return GD_META_ERR_LIMIT;
    }

    let found = gd_metadata_find_profile(metadata, key);
    let old_size = found.map_or(0, |i| metadata.profiles[i].size);

    // (size_t)-1 - (total_size - old_size) < size
    let base = metadata.total_size.wrapping_sub(old_size);
    if usize::MAX - base < size {
        return GD_META_ERR_LIMIT;
    }
    let new_total = base + size;
    if metadata.max_total_size != 0 && new_total > metadata.max_total_size {
        return GD_META_ERR_LIMIT;
    }

    let new_data = if size != 0 {
        let mut v = Vec::new();
        if v.try_reserve_exact(size).is_err() {
            return GD_META_ERR_NOMEM;
        }
        v.extend_from_slice(data);
        Some(v)
    } else {
        None
    };

    let idx = if let Some(i) = found {
        i
    } else {
        metadata.profiles.insert(
            0,
            GdImageMetadataProfile {
                key: c_key(key).to_vec(),
                data: None,
                size: 0,
            },
        );
        metadata.profile_count += 1;
        0
    };

    let profile = &mut metadata.profiles[idx];
    profile.data = new_data;
    profile.size = size;
    metadata.total_size = new_total;

    GD_META_OK
}

/// `gdImageMetadataGetProfile`: the data of profile `key`, or None if there
/// is no such profile or it is empty. Its size is the slice's length (0 for
/// None, as C stores it).
#[must_use]
pub(crate) fn gd_image_metadata_get_profile<'a>(
    metadata: Option<&'a GdImageMetadata>,
    key: &[u8],
) -> Option<&'a [u8]> {
    let metadata = metadata?;
    let i = gd_metadata_find_profile(metadata, key)?;
    metadata.profiles[i].data.as_deref()
}

/// `gdImageMetadataRemoveProfile`: removes profile `key` if present.
pub(crate) fn gd_image_metadata_remove_profile(metadata: &mut GdImageMetadata, key: &[u8]) -> i32 {
    if !gd_metadata_key_is_valid(key) {
        return GD_META_ERR_INVALID;
    }
    let key = c_key(key);
    if let Some(i) = metadata.profiles.iter().position(|p| p.key == key) {
        let removed = metadata.profiles.remove(i);
        metadata.profile_count -= 1;
        metadata.total_size -= removed.size;
    }
    GD_META_OK
}

/// `gdImageMetadataGetProfileCount`.
#[must_use]
pub(crate) fn gd_image_metadata_get_profile_count(metadata: Option<&GdImageMetadata>) -> usize {
    metadata.map_or(0, |m| m.profile_count)
}

/// `gdImageMetadataGetProfileAt`: the key and data of the profile at
/// `index` (newest key first), or `Err(GD_META_ERR_INVALID)`. The data is
/// None for an empty profile.
pub(crate) fn gd_image_metadata_get_profile_at(
    metadata: Option<&GdImageMetadata>,
    index: usize,
) -> Result<(&[u8], Option<&[u8]>), i32> {
    let metadata = metadata.ok_or(GD_META_ERR_INVALID)?;
    let profile = metadata.profiles.get(index).ok_or(GD_META_ERR_INVALID)?;
    Ok((profile.key.as_slice(), profile.data.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_replace_remove() {
        let mut m = gd_image_metadata_create();
        assert_eq!(
            gd_image_metadata_set_profile(&mut m, b"exif", b"abc"),
            GD_META_OK
        );
        assert_eq!(
            gd_image_metadata_set_profile(&mut m, b"icc", b"xy"),
            GD_META_OK
        );
        assert_eq!(
            gd_image_metadata_get_profile(Some(&m), b"exif"),
            Some(&b"abc"[..])
        );
        assert_eq!(gd_image_metadata_get_profile_count(Some(&m)), 2);
        // Newest key first, as C's list head.
        assert_eq!(
            gd_image_metadata_get_profile_at(Some(&m), 0),
            Ok((&b"icc"[..], Some(&b"xy"[..])))
        );
        assert_eq!(
            gd_image_metadata_set_profile(&mut m, b"exif", b"zzzz"),
            GD_META_OK
        );
        assert_eq!(gd_image_metadata_get_profile_count(Some(&m)), 2);
        assert_eq!(m.total_size, 6);
        // Replacing keeps the list position.
        assert_eq!(
            gd_image_metadata_get_profile_at(Some(&m), 1).map(|(k, _)| k),
            Ok(&b"exif"[..])
        );
        assert_eq!(
            gd_image_metadata_remove_profile(&mut m, b"exif"),
            GD_META_OK
        );
        assert_eq!(gd_image_metadata_get_profile(Some(&m), b"exif"), None);
        assert_eq!(m.total_size, 2);
        assert_eq!(
            gd_image_metadata_remove_profile(&mut m, b"nope"),
            GD_META_OK
        );
        assert_eq!(
            gd_image_metadata_remove_profile(&mut m, b""),
            GD_META_ERR_INVALID
        );
    }

    #[test]
    fn empty_profile_reads_as_null() {
        let mut m = gd_image_metadata_create();
        assert_eq!(
            gd_image_metadata_set_profile(&mut m, b"xmp", b""),
            GD_META_OK
        );
        assert_eq!(gd_image_metadata_get_profile_count(Some(&m)), 1);
        assert_eq!(gd_image_metadata_get_profile(Some(&m), b"xmp"), None);
    }

    #[test]
    fn limits() {
        let mut m = gd_image_metadata_create();
        assert_eq!(gd_image_metadata_set_limits(&mut m, 4, 6), GD_META_OK);
        assert_eq!(
            gd_image_metadata_set_profile(&mut m, b"a", b"12345"),
            GD_META_ERR_LIMIT
        );
        assert_eq!(
            gd_image_metadata_set_profile(&mut m, b"a", b"1234"),
            GD_META_OK
        );
        assert_eq!(
            gd_image_metadata_set_profile(&mut m, b"b", b"123"),
            GD_META_ERR_LIMIT
        );
        assert_eq!(
            gd_image_metadata_set_limits(&mut m, 3, 0),
            GD_META_ERR_LIMIT
        );
        assert_eq!(gd_image_metadata_get_limits(Some(&m)), (4, 6));
        assert_eq!(gd_image_metadata_get_limits(None), (0, 0));
        gd_image_metadata_reset(&mut m);
        assert_eq!(gd_image_metadata_get_profile_count(Some(&m)), 0);
        assert_eq!(gd_image_metadata_set_limits(&mut m, 0, 0), GD_META_OK);
    }

    #[test]
    fn key_stops_at_nul() {
        let mut m = gd_image_metadata_create();
        assert_eq!(
            gd_image_metadata_set_profile(&mut m, b"exif\0junk", b"1"),
            GD_META_OK
        );
        assert_eq!(
            gd_image_metadata_get_profile(Some(&m), b"exif"),
            Some(&b"1"[..])
        );
        assert_eq!(
            gd_image_metadata_set_profile(&mut m, b"\0x", b"1"),
            GD_META_ERR_INVALID
        );
    }
}
