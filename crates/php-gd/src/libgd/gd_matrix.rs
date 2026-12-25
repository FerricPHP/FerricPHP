// Derived from php-src ext/gd/libgd/gd_matrix.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! Affine matrices: initialisation, transformation and queries.
//!
//! A matrix is a 6-element `f64` array:
//! `[0] == xx`, `[1] == yx`, `[2] == xy`, `[3] == yy`, `[4] == x0`, `[5] == y0`,
//! where a point `(x, y)` maps to
//! `x_new = xx * x + xy * y + x0` and `y_new = yx * x + yy * y + y0`.
//!
//! The C functions return `GD_TRUE`/`GD_FALSE`; here they return `bool`.

use std::f64::consts::PI;

use super::gd_h::{GdPointF, GD_EPSILON};

/// `gdAffineApplyToPointF`: applies an affine transformation to a point.
pub(crate) fn gd_affine_apply_to_point_f(
    dst: &mut GdPointF,
    src: &GdPointF,
    affine: &[f64; 6],
) -> bool {
    let x = src.x;
    let y = src.y;
    dst.x = x * affine[0] + y * affine[2] + affine[4];
    dst.y = x * affine[1] + y * affine[3] + affine[5];
    true
}

/// `gdAffineInvert`: the inverse of an affine transformation.
///
/// Returns false, leaving `dst` untouched, when the determinant is zero or
/// not finite.
pub(crate) fn gd_affine_invert(dst: &mut [f64; 6], src: &[f64; 6]) -> bool {
    let mut r_det = src[0] * src[3] - src[1] * src[2];

    if !r_det.is_finite() {
        return false;
    }
    if r_det == 0.0 {
        return false;
    }

    r_det = 1.0 / r_det;
    dst[0] = src[3] * r_det;
    dst[1] = -src[1] * r_det;
    dst[2] = -src[2] * r_det;
    dst[3] = src[0] * r_det;
    dst[4] = -src[4] * dst[0] - src[5] * dst[2];
    dst[5] = -src[4] * dst[1] - src[5] * dst[3];
    true
}

/// `gdAffineFlip`: flips an affine transformation horizontally and/or
/// vertically.
pub(crate) fn gd_affine_flip(
    dst: &mut [f64; 6],
    src: &[f64; 6],
    flip_h: bool,
    flip_v: bool,
) -> bool {
    dst[0] = if flip_h { -src[0] } else { src[0] };
    dst[1] = if flip_h { -src[1] } else { src[1] };
    dst[2] = if flip_v { -src[2] } else { src[2] };
    dst[3] = if flip_v { -src[3] } else { src[3] };
    dst[4] = if flip_h { -src[4] } else { src[4] };
    dst[5] = if flip_v { -src[5] } else { src[5] };
    true
}

/// `gdAffineConcat`: concatenates (multiplies) two affine matrices: the result
/// does `m1` first, then `m2`.
///
/// C allows `dst` to alias `m1` or `m2`; Rust's borrows forbid that, so a
/// caller that wants it copies the operand first. The result is computed in
/// full before `dst` is written, as in C.
pub(crate) fn gd_affine_concat(dst: &mut [f64; 6], m1: &[f64; 6], m2: &[f64; 6]) -> bool {
    let dst0 = m1[0] * m2[0] + m1[1] * m2[2];
    let dst1 = m1[0] * m2[1] + m1[1] * m2[3];
    let dst2 = m1[2] * m2[0] + m1[3] * m2[2];
    let dst3 = m1[2] * m2[1] + m1[3] * m2[3];
    let dst4 = m1[4] * m2[0] + m1[5] * m2[2] + m2[4];
    let dst5 = m1[4] * m2[1] + m1[5] * m2[3] + m2[5];
    dst[0] = dst0;
    dst[1] = dst1;
    dst[2] = dst2;
    dst[3] = dst3;
    dst[4] = dst4;
    dst[5] = dst5;
    true
}

/// `gdAffineIdentity`: the identity matrix.
pub(crate) fn gd_affine_identity(dst: &mut [f64; 6]) -> bool {
    *dst = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    true
}

/// `gdAffineScale`: a scaling matrix.
pub(crate) fn gd_affine_scale(dst: &mut [f64; 6], scale_x: f64, scale_y: f64) -> bool {
    *dst = [scale_x, 0.0, 0.0, scale_y, 0.0, 0.0];
    true
}

/// `gdAffineRotate`: a rotation matrix; `angle` is in degrees and, with y
/// growing downwards, turns counterclockwise.
pub(crate) fn gd_affine_rotate(dst: &mut [f64; 6], angle: f64) -> bool {
    let sin_t = (angle * PI / 180.0).sin();
    let cos_t = (angle * PI / 180.0).cos();

    *dst = [cos_t, sin_t, -sin_t, cos_t, 0.0, 0.0];
    true
}

/// `gdAffineShearHorizontal`: a horizontal shearing matrix (angle in degrees).
pub(crate) fn gd_affine_shear_horizontal(dst: &mut [f64; 6], angle: f64) -> bool {
    *dst = [1.0, 0.0, (angle * PI / 180.0).tan(), 1.0, 0.0, 0.0];
    true
}

/// `gdAffineShearVertical`: a vertical shearing matrix (angle in degrees).
pub(crate) fn gd_affine_shear_vertical(dst: &mut [f64; 6], angle: f64) -> bool {
    *dst = [1.0, (angle * PI / 180.0).tan(), 0.0, 1.0, 0.0, 0.0];
    true
}

/// `gdAffineTranslate`: a translation matrix.
pub(crate) fn gd_affine_translate(dst: &mut [f64; 6], offset_x: f64, offset_y: f64) -> bool {
    *dst = [1.0, 0.0, 0.0, 1.0, offset_x, offset_y];
    true
}

/// `gdAffineExpansion`: the square root of the factor by which the transform
/// scales area.
pub(crate) fn gd_affine_expansion(src: &[f64; 6]) -> f64 {
    (src[0] * src[3] - src[1] * src[2]).abs().sqrt()
}

/// `gdAffineRectilinear`: whether the transformation is axis aligned, within
/// `GD_EPSILON`.
pub(crate) fn gd_affine_rectilinear(m: &[f64; 6]) -> bool {
    (m[1].abs() < GD_EPSILON && m[2].abs() < GD_EPSILON)
        || (m[0].abs() < GD_EPSILON && m[3].abs() < GD_EPSILON)
}

/// `gdAffineEqual`: whether two transformations are equal, within
/// `GD_EPSILON`.
pub(crate) fn gd_affine_equal(m1: &[f64; 6], m2: &[f64; 6]) -> bool {
    (m1[0] - m2[0]).abs() < GD_EPSILON
        && (m1[1] - m2[1]).abs() < GD_EPSILON
        && (m1[2] - m2[2]).abs() < GD_EPSILON
        && (m1[3] - m2[3]).abs() < GD_EPSILON
        && (m1[4] - m2[4]).abs() < GD_EPSILON
        && (m1[5] - m2[5]).abs() < GD_EPSILON
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_to_point() {
        let m = [2.0, 0.5, -1.0, 3.0, 10.0, 20.0];
        let src = GdPointF { x: 1.0, y: 2.0 };
        let mut dst = GdPointF { x: 0.0, y: 0.0 };
        assert!(gd_affine_apply_to_point_f(&mut dst, &src, &m));
        assert_eq!(dst.x, 1.0 * 2.0 + 2.0 * -1.0 + 10.0);
        assert_eq!(dst.y, 1.0 * 0.5 + 2.0 * 3.0 + 20.0);
    }

    #[test]
    fn invert() {
        let m = [2.0, 0.0, 0.0, 4.0, 6.0, 8.0];
        let mut inv = [0.0; 6];
        assert!(gd_affine_invert(&mut inv, &m));
        assert_eq!(inv, [0.5, -0.0, -0.0, 0.25, -3.0, -2.0]);

        let singular = [1.0, 2.0, 2.0, 4.0, 0.0, 0.0];
        let mut out = [7.0; 6];
        assert!(!gd_affine_invert(&mut out, &singular));
        assert_eq!(out, [7.0; 6]);

        let inf = [f64::INFINITY, 0.0, 0.0, 1.0, 0.0, 0.0];
        assert!(!gd_affine_invert(&mut out, &inf));
    }

    #[test]
    fn flip_and_concat() {
        let m = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let mut f = [0.0; 6];
        gd_affine_flip(&mut f, &m, true, false);
        assert_eq!(f, [-1.0, -2.0, 3.0, 4.0, -5.0, 6.0]);
        gd_affine_flip(&mut f, &m, false, true);
        assert_eq!(f, [1.0, 2.0, -3.0, -4.0, 5.0, -6.0]);

        let mut id = [0.0; 6];
        gd_affine_identity(&mut id);
        let mut c = [0.0; 6];
        gd_affine_concat(&mut c, &m, &id);
        assert_eq!(c, m);

        let mut t = [0.0; 6];
        gd_affine_translate(&mut t, 10.0, 20.0);
        let mut s = [0.0; 6];
        gd_affine_scale(&mut s, 2.0, 3.0);
        gd_affine_concat(&mut c, &t, &s);
        assert_eq!(c, [2.0, 0.0, 0.0, 3.0, 20.0, 60.0]);
    }

    #[test]
    fn rotate_and_shear() {
        let mut r = [0.0; 6];
        gd_affine_rotate(&mut r, 90.0);
        let a = 90.0 * PI / 180.0;
        assert_eq!(r, [a.cos(), a.sin(), -a.sin(), a.cos(), 0.0, 0.0]);

        let mut h = [0.0; 6];
        gd_affine_shear_horizontal(&mut h, 45.0);
        assert_eq!(h[2], (45.0 * PI / 180.0).tan());
        let mut v = [0.0; 6];
        gd_affine_shear_vertical(&mut v, 45.0);
        assert_eq!(v[1], (45.0 * PI / 180.0).tan());
    }

    #[test]
    fn queries() {
        assert_eq!(gd_affine_expansion(&[2.0, 0.0, 0.0, 8.0, 0.0, 0.0]), 4.0);
        assert!(gd_affine_rectilinear(&[2.0, 0.0, 0.0, 3.0, 1.0, 1.0]));
        assert!(gd_affine_rectilinear(&[0.0, 1.0, 1.0, 0.0, 0.0, 0.0]));
        assert!(!gd_affine_rectilinear(&[1.0, 1.0, 1.0, 1.0, 0.0, 0.0]));
        assert!(gd_affine_equal(
            &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            &[1.0 + 1e-7, 0.0, 0.0, 1.0, 0.0, 0.0]
        ));
        assert!(!gd_affine_equal(
            &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            &[1.0 + 1e-5, 0.0, 0.0, 1.0, 0.0, 0.0]
        ));
    }
}
