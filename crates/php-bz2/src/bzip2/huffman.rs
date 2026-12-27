// Derived from bzip2 1.0.8 huffman.c.
//   Copyright (C) 1996-2019 Julian Seward <jseward@acm.org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: bzip2-1.0.6
//! Huffman code lengths, code assignment and decoding tables.

#![allow(
    clippy::needless_range_loop,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use super::{assert_h, MAX_ALPHA_SIZE, MAX_CODE_LEN};

/// `WEIGHTOF`.
fn weight_of(z: i32) -> i32 {
    z & !0xff
}

/// `DEPTHOF`.
fn depth_of(z: i32) -> i32 {
    z & 0xff
}

/// `ADDWEIGHTS`.
fn add_weights(a: i32, b: i32) -> i32 {
    (weight_of(a) + weight_of(b)) | (1 + depth_of(a).max(depth_of(b)))
}

/// `UPHEAP`.
fn upheap(heap: &mut [i32], weight: &[i32], z: usize) {
    let mut zz = z;
    let tmp = heap[zz];
    while weight[tmp as usize] < weight[heap[zz >> 1] as usize] {
        heap[zz] = heap[zz >> 1];
        zz >>= 1;
    }
    heap[zz] = tmp;
}

/// `DOWNHEAP`.
fn downheap(heap: &mut [i32], weight: &[i32], n_heap: usize, z: usize) {
    let mut zz = z;
    let tmp = heap[zz];
    loop {
        let mut yy = zz << 1;
        if yy > n_heap {
            break;
        }
        if yy < n_heap && weight[heap[yy + 1] as usize] < weight[heap[yy] as usize] {
            yy += 1;
        }
        if weight[tmp as usize] < weight[heap[yy] as usize] {
            break;
        }
        heap[zz] = heap[yy];
        zz = yy;
    }
    heap[zz] = tmp;
}

/// `BZ2_hbMakeCodeLengths()`: code lengths for `freq`, none longer than
/// `max_len` (frequencies are halved until that holds).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
pub(super) fn make_code_lengths(len: &mut [u8], freq: &[i32], alpha_size: usize, max_len: i32) {
    // Nodes and heap entries run from 1; entry 0 of both is a sentinel.
    let mut heap = [0i32; MAX_ALPHA_SIZE + 2];
    let mut weight = [0i32; MAX_ALPHA_SIZE * 2];
    let mut parent = [0i32; MAX_ALPHA_SIZE * 2];

    for i in 0..alpha_size {
        weight[i + 1] = (if freq[i] == 0 { 1 } else { freq[i] }) << 8;
    }

    loop {
        let mut n_nodes = alpha_size;
        let mut n_heap = 0usize;

        heap[0] = 0;
        weight[0] = 0;
        parent[0] = -2;

        for i in 1..=alpha_size {
            parent[i] = -1;
            n_heap += 1;
            heap[n_heap] = i as i32;
            upheap(&mut heap, &weight, n_heap);
        }

        assert_h(n_heap < MAX_ALPHA_SIZE + 2, 2001);

        while n_heap > 1 {
            let n1 = heap[1] as usize;
            heap[1] = heap[n_heap];
            n_heap -= 1;
            downheap(&mut heap, &weight, n_heap, 1);
            let n2 = heap[1] as usize;
            heap[1] = heap[n_heap];
            n_heap -= 1;
            downheap(&mut heap, &weight, n_heap, 1);
            n_nodes += 1;
            parent[n1] = n_nodes as i32;
            parent[n2] = n_nodes as i32;
            weight[n_nodes] = add_weights(weight[n1], weight[n2]);
            parent[n_nodes] = -1;
            n_heap += 1;
            heap[n_heap] = n_nodes as i32;
            upheap(&mut heap, &weight, n_heap);
        }

        assert_h(n_nodes < MAX_ALPHA_SIZE * 2, 2002);

        let mut too_long = false;
        for i in 1..=alpha_size {
            let mut j = 0;
            let mut k = i;
            while parent[k] >= 0 {
                k = parent[k] as usize;
                j += 1;
            }
            len[i - 1] = j as u8;
            if j > max_len {
                too_long = true;
            }
        }

        if !too_long {
            break;
        }

        // Since 1.0.3 the longest code is 17 bits, so this scaling runs
        // now and then (huffman.c's comment of 17 Oct 2004).
        for w in &mut weight[1..=alpha_size] {
            let j = 1 + ((*w >> 8) / 2);
            *w = j << 8;
        }
    }
}

/// `BZ2_hbAssignCodes()`: canonical codes for the lengths.
pub(super) fn assign_codes(
    code: &mut [i32],
    length: &[u8],
    min_len: i32,
    max_len: i32,
    alpha_size: usize,
) {
    let mut vec = 0;
    for n in min_len..=max_len {
        for i in 0..alpha_size {
            if i32::from(length[i]) == n {
                code[i] = vec;
                vec += 1;
            }
        }
        vec <<= 1;
    }
}

/// `BZ2_hbCreateDecodeTables()`.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
pub(super) fn create_decode_tables(
    limit: &mut [i32],
    base: &mut [i32],
    perm: &mut [i32],
    length: &[u8],
    min_len: i32,
    max_len: i32,
    alpha_size: usize,
) {
    let mut pp = 0;
    for i in min_len..=max_len {
        for j in 0..alpha_size {
            if i32::from(length[j]) == i {
                perm[pp] = j as i32;
                pp += 1;
            }
        }
    }

    base[..MAX_CODE_LEN].fill(0);
    for &l in &length[..alpha_size] {
        base[usize::from(l) + 1] += 1;
    }

    for i in 1..MAX_CODE_LEN {
        base[i] += base[i - 1];
    }

    limit[..MAX_CODE_LEN].fill(0);
    let mut vec = 0;

    for i in min_len as usize..=max_len as usize {
        vec += base[i + 1] - base[i];
        limit[i] = vec - 1;
        vec <<= 1;
    }
    for i in min_len as usize + 1..=max_len as usize {
        base[i] = ((limit[i - 1] + 1) << 1) - base[i];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_codes_and_tables_round_trip() {
        let freq = [10, 1, 1, 5, 0, 30, 2];
        let mut len = [0u8; 7];
        make_code_lengths(&mut len, &freq, 7, 17);
        // A zero frequency counts as one.
        assert!(len.iter().all(|&l| l >= 1));
        assert!(len[5] <= len[0] && len[0] <= len[1]);
        let (min, max) = (
            i32::from(*len.iter().min().unwrap()),
            i32::from(*len.iter().max().unwrap()),
        );
        let mut code = [0i32; 7];
        assign_codes(&mut code, &len, min, max, 7);
        let (mut limit, mut base, mut perm) = ([0i32; 258], [0i32; 258], [0i32; 258]);
        create_decode_tables(&mut limit, &mut base, &mut perm, &len, min, max, 7);
        // Decode every code the way decompress.c's GET_MTF_VAL does.
        for (sym, (&c, &l)) in code.iter().zip(&len).enumerate() {
            let mut zn = min;
            let mut zvec = c >> (i32::from(l) - zn);
            while zvec > limit[zn as usize] {
                zn += 1;
                zvec = c >> (i32::from(l) - zn);
            }
            assert_eq!(zn, i32::from(l));
            assert_eq!(perm[(zvec - base[zn as usize]) as usize], sym as i32);
        }
    }

    #[test]
    fn lengths_are_capped() {
        // Fibonacci frequencies give the deepest tree.
        let mut freq = [0i32; 30];
        let (mut a, mut b) = (1, 1);
        for f in &mut freq {
            *f = a;
            (a, b) = (b, a + b);
        }
        let mut len = [0u8; 30];
        make_code_lengths(&mut len, &freq, 30, 17);
        assert!(len.iter().all(|&l| (1..=17).contains(&l)));
    }
}
