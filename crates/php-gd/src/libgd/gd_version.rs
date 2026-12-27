// Derived from php-src ext/gd/libgd/gd_version.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! The version information functions.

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
    GD_EXTRA_VERSION, GD_MAJOR_VERSION, GD_MINOR_VERSION, GD_RELEASE_VERSION, GD_VERSION_STRING,
};

/// `gdMajorVersion`.
#[must_use]
pub(crate) fn gd_major_version() -> i32 {
    GD_MAJOR_VERSION
}

/// `gdMinorVersion`.
#[must_use]
pub(crate) fn gd_minor_version() -> i32 {
    GD_MINOR_VERSION
}

/// `gdReleaseVersion`.
#[must_use]
pub(crate) fn gd_release_version() -> i32 {
    GD_RELEASE_VERSION
}

/// `gdExtraVersion`.
#[must_use]
pub(crate) fn gd_extra_version() -> &'static str {
    GD_EXTRA_VERSION
}

/// `gdVersionString`.
#[must_use]
pub(crate) fn gd_version_string() -> &'static str {
    GD_VERSION_STRING
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version() {
        assert_eq!(gd_version_string(), "2.4.0");
        assert_eq!(
            (gd_major_version(), gd_minor_version(), gd_release_version()),
            (2, 4, 0)
        );
        assert_eq!(gd_extra_version(), "");
    }
}
