// NeuQuant Neural-Net Quantization Algorithm
// ------------------------------------------
//
// Copyright (c) 1994 Anthony Dekker
//
// NEUQUANT Neural-Net quantization algorithm by Anthony Dekker, 1994.
// See "Kohonen neural networks for optimal colour quantization"
// in "Network: Computation in Neural Systems" Vol. 5 (1994) pp 351-367.
// for a discussion of the algorithm.
// See also  http://members.ozemail.com.au/~dekker/NEUQUANT.HTML
//
// Any party obtaining a copy of these files from the author, directly or
// indirectly, is granted, free of charge, a full and unrestricted irrevocable,
// world-wide, paid up, royalty-free, nonexclusive right and license to deal
// in this software and documentation files (the "Software"), including without
// limitation the rights to use, copy, modify, merge, publish, distribute,
// sublicense, and/or sell copies of the Software, and to permit persons who
// receive copies from any such party to do so, with the only requirement being
// that this copyright notice remain intact.
//
//
// Modified to process 32bit RGBA images.
// Stuart Coyle 2004-2007
// From: http://pngnq.sourceforge.net/
//
// Ported to libgd by Pierre A. Joye
// (and make it thread safety by droping static and  global variables)
//
// Derived from php-src ext/gd/libgd/gd_nnquant.c and ext/gd/libgd/gd_nnquant.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! `NeuQuant`: palette quantization with a Kohonen network
//! (`gdImageNeuQuant`), used by `gd_topal` when the image's quantization
//! method is `GD_QUANT_NEUQUANT`.

// The casts mirror C's implicit int/unsigned char conversions; the short
// names are NeuQuant's.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::similar_names
)]

use super::gd::{gd_error, gd_error_ex, gd_image_create};
use super::gd_h::{
    gd_image_alpha, gd_image_blue, gd_image_green, gd_image_red, GdImage, GD_NOTICE,
};
use super::gd_security::overflow2;

// gd_nnquant.h
/// Maximum number of colours that can be used.
pub(crate) const MAXNETSIZE: usize = 256;
// Four primes near 500: assume no image has a length so large that it is
// divisible by all four primes.
pub(crate) const PRIME1: i32 = 499;
pub(crate) const PRIME2: i32 = 491;
pub(crate) const PRIME3: i32 = 487;
pub(crate) const PRIME4: i32 = 503;
// gd_nnquant.h's minpicturebytes (4 * prime4) is not used by gd_nnquant.c.

// Network definitions.
const MAXNETPOS: i32 = MAXNETSIZE as i32 - 1;
/// Bias for colour values.
const NETBIASSHIFT: i32 = 4;
/// Number of learning cycles.
const NCYCLES: i32 = 100;

// Definitions for freq and bias.
/// Bias for fractions.
const INTBIASSHIFT: i32 = 16;
const INTBIAS: i32 = 1 << INTBIASSHIFT;
/// gamma = 1024
const GAMMASHIFT: i32 = 10;
const BETASHIFT: i32 = 10;
/// beta = 1/1024
const BETA: i32 = INTBIAS >> BETASHIFT;
const BETAGAMMA: i32 = INTBIAS << (GAMMASHIFT - BETASHIFT);

// Definitions for the decreasing radius factor.
/// For 256 colours the radius starts at 32.0, biased by 6 bits, and
/// decreases by a factor of 1/30 each cycle.
const INITRAD: usize = MAXNETSIZE >> 3;
const RADIUSBIASSHIFT: i32 = 6;
const RADIUSBIAS: i32 = 1 << RADIUSBIASSHIFT;
const INITRADIUS: i32 = INITRAD as i32 * RADIUSBIAS;
const RADIUSDEC: i32 = 30;

// Definitions for the decreasing alpha factor.
/// alpha starts at 1.0
const ALPHABIASSHIFT: i32 = 10;
const INITALPHA: i32 = 1 << ALPHABIASSHIFT;

// radbias and alpharadbias, used for the radpower calculation.
const RADBIASSHIFT: i32 = 8;
const RADBIAS: i32 = 1 << RADBIASSHIFT;
const ALPHARADBSHIFT: i32 = ALPHABIASSHIFT + RADBIASSHIFT;
const ALPHARADBIAS: i32 = 1 << ALPHARADBSHIFT;

// Byte offsets of the channels in the input picture.
const ALPHA: usize = 0;
const RED: usize = 1;
const BLUE: usize = 2;
const GREEN: usize = 3;

/// One neuron: biased A, B, G, R and, after unbiasing, its colour number.
type NqPixel = [i32; 5];

/// `nn_quant`: the network and its learning state.
struct NnQuant<'a> {
    /// Biased by 10 bits.
    alphadec: i32,
    /// lengthcount = H*W*4
    lengthcount: i32,
    /// Sampling factor 1..30.
    samplefac: i32,
    /// Number of colours to use.
    netsize: i32,
    /// For network lookup - really 256.
    netindex: [i32; 256],
    /// The network itself (`ABGRc`), always MAXNETSIZE entries; entries past
    /// netsize stay zero, as C's memset leaves them.
    network: [NqPixel; MAXNETSIZE],
    /// Bias and freq arrays for learning.
    bias: [i32; MAXNETSIZE],
    freq: [i32; MAXNETSIZE],
    /// radpower for precomputation.
    radpower: [i32; INITRAD],
    /// The input image itself.
    thepicture: &'a [u8],
}

impl<'a> NnQuant<'a> {
    /// initnet: initialise the network in range (0,0,0,0) to
    /// (255,255,255,255) and set the parameters.
    fn initnet(thepic: &'a [u8], len: i32, sample: i32, colours: i32) -> Self {
        let mut nnq = NnQuant {
            alphadec: 0,
            lengthcount: len,
            samplefac: sample,
            netsize: colours,
            netindex: [0; 256],
            // Clear out the network from previous runs.
            network: [[0; 5]; MAXNETSIZE],
            bias: [0; MAXNETSIZE],
            freq: [0; MAXNETSIZE],
            radpower: [0; INITRAD],
            thepicture: thepic,
        };

        for i in 0..nnq.netsize {
            let v = (i << (NETBIASSHIFT + 8)) / nnq.netsize;
            let p = &mut nnq.network[i as usize];
            p[0] = v;
            p[1] = v;
            p[2] = v;
            p[3] = v;
            // 1/netsize
            nnq.freq[i as usize] = INTBIAS / nnq.netsize;
            nnq.bias[i as usize] = 0;
        }
        nnq
    }

    /// unbiasnet: unbias the network to byte values 0..255 and record each
    /// position to prepare for the sort.
    fn unbiasnet(&mut self) {
        for i in 0..self.netsize {
            let n = &mut self.network[i as usize];
            for v in n.iter_mut().take(4) {
                // Fix based on a bug report by Juergen Weigert.
                let temp = ((*v + (1 << (NETBIASSHIFT - 1))) >> NETBIASSHIFT).min(255);
                *v = temp;
            }
            // Record the colour number.
            n[4] = i;
        }
    }

    /// getcolormap: the colour map in RGBA order.
    fn getcolormap(&self, map: &mut [[u8; 4]; MAXNETSIZE]) {
        for (m, n) in map
            .iter_mut()
            .zip(&self.network)
            .take(self.netsize as usize)
        {
            *m = [n[3] as u8, n[2] as u8, n[1] as u8, n[0] as u8];
        }
    }

    /// inxbuild: insertion sort of the network on green and building of
    /// netindex[0..255] (after unbias).
    fn inxbuild(&mut self) {
        let mut previouscol = 0;
        let mut startpos = 0;
        for i in 0..self.netsize {
            let mut smallpos = i;
            // Index on g.
            let mut smallval = self.network[i as usize][2];
            // Find the smallest in i..netsize-1.
            for j in (i + 1)..self.netsize {
                let q = &self.network[j as usize];
                if q[2] < smallval {
                    smallpos = j;
                    smallval = q[2];
                }
            }
            // Swap the i and smallpos entries.
            if i != smallpos {
                self.network.swap(i as usize, smallpos as usize);
            }
            // The smallval entry is now in position i.
            if smallval != previouscol {
                self.netindex[previouscol as usize] = (startpos + i) >> 1;
                for j in (previouscol + 1)..smallval {
                    self.netindex[j as usize] = i;
                }
                previouscol = smallval;
                startpos = i;
            }
        }
        self.netindex[previouscol as usize] = (startpos + MAXNETPOS) >> 1;
        for j in (previouscol + 1)..256 {
            // Really 256.
            self.netindex[j as usize] = MAXNETPOS;
        }
    }

    /// inxsearch: the colour index nearest to ABGR values 0..255 (after
    /// the net is unbiased).
    fn inxsearch(&self, al: i32, b: i32, g: i32, r: i32) -> u32 {
        // The biggest possible distance is 256*3.
        let mut bestd = 1000;
        let mut best: u32 = 0;
        // Index on g: start at netindex[g] and work outwards.
        let mut i = self.netindex[g as usize];
        let mut j = i - 1;

        let neuron_dist = |p: &NqPixel, mut dist: i32, bestd: i32| -> i32 {
            dist = dist.abs();
            dist += (p[1] - b).abs();
            if dist < bestd {
                dist += (p[3] - r).abs();
            }
            if dist < bestd {
                dist += (p[0] - al).abs();
            }
            dist
        };

        while i < self.netsize || j >= 0 {
            if i < self.netsize {
                let p = &self.network[i as usize];
                // inx key
                let dist = p[2] - g;
                if dist >= bestd {
                    // Stop the iteration.
                    i = self.netsize;
                } else {
                    i += 1;
                    let dist = neuron_dist(p, dist, bestd);
                    if dist < bestd {
                        bestd = dist;
                        best = p[4] as u32;
                    }
                }
            }

            if j >= 0 {
                let p = &self.network[j as usize];
                // inx key - reverse difference
                let dist = g - p[2];
                if dist >= bestd {
                    // Stop the iteration.
                    j = -1;
                } else {
                    j -= 1;
                    let dist = neuron_dist(p, dist, bestd);
                    if dist < bestd {
                        bestd = dist;
                        best = p[4] as u32;
                    }
                }
            }
        }

        best
    }

    /// contest: find the closest neuron (min dist) and update freq; find
    /// the best neuron (min dist - bias) and return its position. For
    /// frequently chosen neurons freq[i] is high and bias[i] negative:
    /// bias[i] = gamma*((1/netsize)-freq[i]).
    fn contest(&mut self, al: i32, b: i32, g: i32, r: i32) -> i32 {
        let mut bestd = f64::from(i32::MAX);
        let mut bestbiasd = bestd;
        let mut bestpos: u32 = 0;
        let mut bestbiaspos: u32 = bestpos;

        for i in 0..self.netsize as usize {
            let n = &self.network[i];
            let mut dist = (n[0] - al).abs();
            dist += (n[1] - b).abs();
            dist += (n[2] - g).abs();
            dist += (n[3] - r).abs();
            if f64::from(dist) < bestd {
                bestd = f64::from(dist);
                bestpos = i as u32;
            }
            let biasdist = dist.wrapping_sub(self.bias[i] >> (INTBIASSHIFT - NETBIASSHIFT));
            if f64::from(biasdist) < bestbiasd {
                bestbiasd = f64::from(biasdist);
                bestbiaspos = i as u32;
            }
            let betafreq = self.freq[i] >> BETASHIFT;
            self.freq[i] = self.freq[i].wrapping_sub(betafreq);
            self.bias[i] = self.bias[i].wrapping_add(betafreq.wrapping_shl(GAMMASHIFT as u32));
        }
        self.freq[bestpos as usize] = self.freq[bestpos as usize].wrapping_add(BETA);
        self.bias[bestpos as usize] = self.bias[bestpos as usize].wrapping_sub(BETAGAMMA);
        bestbiaspos as i32
    }

    /// altersingle: move neuron i towards biased (a,b,g,r) by factor alpha.
    fn altersingle(&mut self, alpha: i32, i: i32, al: i32, b: i32, g: i32, r: i32) {
        let n = &mut self.network[i as usize];
        n[0] -= alpha.wrapping_mul(n[0] - al) / INITALPHA;
        n[1] -= alpha.wrapping_mul(n[1] - b) / INITALPHA;
        n[2] -= alpha.wrapping_mul(n[2] - g) / INITALPHA;
        n[3] -= alpha.wrapping_mul(n[3] - r) / INITALPHA;
    }

    /// alterneigh: move adjacent neurons by the precomputed
    /// alpha*(1-((i-j)^2/[r]^2)) in radpower[|i-j|].
    fn alterneigh(&mut self, rad: i32, i: i32, al: i32, b: i32, g: i32, r: i32) {
        let lo = (i - rad).max(-1);
        let hi = (i + rad).min(self.netsize);

        let mut j = i + 1;
        let mut k = i - 1;
        let mut q = 0usize;
        let alter = |p: &mut NqPixel, a: i32| {
            p[0] -= a.wrapping_mul(p[0] - al) / ALPHARADBIAS;
            p[1] -= a.wrapping_mul(p[1] - b) / ALPHARADBIAS;
            p[2] -= a.wrapping_mul(p[2] - g) / ALPHARADBIAS;
            p[3] -= a.wrapping_mul(p[3] - r) / ALPHARADBIAS;
        };
        while j < hi || k > lo {
            q += 1;
            let a = self.radpower[q];
            if j < hi {
                alter(&mut self.network[j as usize], a);
                j += 1;
            }
            if k > lo {
                alter(&mut self.network[k as usize], a);
                k -= 1;
            }
        }
    }

    /// Fill radpower[0..rad] for the current alpha.
    fn set_radpower(&mut self, alpha: i32, rad: i32) {
        for i in 0..rad {
            self.radpower[i as usize] = alpha * (((rad * rad - i * i) * RADBIAS) / (rad * rad));
        }
    }

    /// learn: the main learning loop.
    fn learn(&mut self, verbose: bool) {
        self.alphadec = 30 + ((self.samplefac - 1) / 3);
        let mut p: i64 = 0;
        let lim = i64::from(self.lengthcount);
        let samplepixels = self.lengthcount / (4 * self.samplefac);
        // A problem with small images: samplepixels < ncycles => delta = 0.
        let mut delta = samplepixels / NCYCLES;
        // Kludge to fix.
        if delta == 0 {
            delta = 1;
        }
        let mut alpha = INITALPHA;
        let mut radius = INITRADIUS;

        let mut rad = radius >> RADIUSBIASSHIFT;

        self.set_radpower(alpha, rad);

        if verbose {
            gd_error_ex(
                GD_NOTICE,
                &format!("beginning 1D learning: initial radius={rad}\n"),
            );
        }

        let step = if self.lengthcount % PRIME1 != 0 {
            4 * PRIME1
        } else if self.lengthcount % PRIME2 != 0 {
            4 * PRIME2
        } else if self.lengthcount % PRIME3 != 0 {
            4 * PRIME3
        } else {
            4 * PRIME4
        };

        let mut i = 0;
        while i < samplepixels {
            let pic = self.thepicture;
            let px = p as usize;
            let al = i32::from(pic[px + ALPHA]) << NETBIASSHIFT;
            let b = i32::from(pic[px + BLUE]) << NETBIASSHIFT;
            let g = i32::from(pic[px + GREEN]) << NETBIASSHIFT;
            let r = i32::from(pic[px + RED]) << NETBIASSHIFT;
            let j = self.contest(al, b, g, r);

            self.altersingle(alpha, j, al, b, g, r);
            if rad != 0 {
                // Alter the neighbours.
                self.alterneigh(rad, j, al, b, g, r);
            }

            p += i64::from(step);
            while p >= lim {
                p -= i64::from(self.lengthcount);
            }

            i += 1;
            if i % delta == 0 {
                alpha -= alpha / self.alphadec;
                radius -= radius / RADIUSDEC;
                rad = radius >> RADIUSBIASSHIFT;
                if rad <= 1 {
                    rad = 0;
                }
                self.set_radpower(alpha, rad);
            }
        }
        if verbose {
            // printf("%f") of a float promoted to double.
            let final_alpha = f64::from(alpha as f32 / INITALPHA as f32);
            gd_error_ex(
                GD_NOTICE,
                &format!("finished 1D learning: final alpha={final_alpha:.6} !\n"),
            );
        }
    }
}

/// `gdImageNeuQuant`: a new palette image of at most `max_color` colours
/// from a truecolor image; `sample_factor` from 1 (best) to 10 (fastest).
/// None on failure.
pub(crate) fn gd_image_neu_quant(
    im: &GdImage,
    max_color: i32,
    mut sample_factor: i32,
) -> Option<Box<GdImage>> {
    let newcolors = max_color;
    let verbose = true;

    let mut map = [[0u8; 4]; MAXNETSIZE];

    if newcolors <= 0 || newcolors > MAXNETSIZE as i32 {
        gd_error(&format!(
            "neuquant: max_color must be between 1 and {MAXNETSIZE}\n"
        ));
        return None;
    }

    // Default it to 3.
    if sample_factor < 1 {
        sample_factor = 3;
    }

    // This implementation works on the truecolor rows only (C reads
    // im->tpixels whatever the image type; its callers pass truecolor
    // images).
    if im.true_color == 0 {
        return None;
    }

    let sx = im.sx;
    let sy = im.sy;
    if overflow2(sx, sy) || overflow2(sx * sy, 4) {
        return None;
    }
    let mut rgba: Vec<u8> = Vec::with_capacity((sx * sy * 4) as usize);
    for row in 0..sy as usize {
        for &c in im.tpixels[row].iter().take(sx as usize) {
            rgba.push(gd_image_alpha(im, c) as u8);
            rgba.push(gd_image_red(im, c) as u8);
            rgba.push(gd_image_blue(im, c) as u8);
            rgba.push(gd_image_green(im, c) as u8);
        }
    }

    let mut nnq = NnQuant::initnet(&rgba, sy * sx * 4, sample_factor, newcolors);

    nnq.learn(verbose);
    nnq.unbiasnet();
    nnq.getcolormap(&mut map);
    nnq.inxbuild();

    let mut dst = gd_image_create(sx, sy)?;

    for (x, m) in map.iter().enumerate().take(newcolors as usize) {
        dst.red[x] = i32::from(m[0]);
        dst.green[x] = i32::from(m[1]);
        dst.blue[x] = i32::from(m[2]);
        dst.alpha[x] = i32::from(m[3]);
        dst.open[x] = 0;
        dst.colors_total += 1;
    }

    // Do each image row: assign the new colours.
    for (row, dst_row) in dst.pixels.iter_mut().enumerate().take(sy as usize) {
        let offset = row * sx as usize * 4;
        for (i, pixel) in dst_row[..sx as usize].iter_mut().enumerate() {
            let at = |ch: usize| i32::from(rgba[i * 4 + offset + ch]);
            *pixel = nnq.inxsearch(at(ALPHA), at(BLUE), at(GREEN), at(RED)) as u8;
        }
    }

    Some(dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_c() {
        assert_eq!(BETA, 64);
        assert_eq!(BETAGAMMA, 65536);
        assert_eq!(INITRAD, 32);
        assert_eq!(INITRADIUS, 2048);
        assert_eq!(ALPHARADBIAS, 1 << 18);
    }

    #[test]
    fn initnet_spreads_neurons() {
        let pic = [0u8; 16];
        let nnq = NnQuant::initnet(&pic, 16, 1, 4);
        // (i << 12) / 4
        assert_eq!(nnq.network[0][..4], [0, 0, 0, 0]);
        assert_eq!(nnq.network[1][..4], [1024; 4]);
        assert_eq!(nnq.network[3][..4], [3072; 4]);
        assert_eq!(nnq.freq[0], 65536 / 4);
        // Entries past netsize stay zero.
        assert_eq!(nnq.network[4], [0; 5]);
    }

    #[test]
    fn unbias_rounds_and_clamps() {
        let pic = [0u8; 16];
        let mut nnq = NnQuant::initnet(&pic, 16, 1, 2);
        nnq.network[0] = [8, 7, 4095, 5000, 0];
        nnq.unbiasnet();
        // (v + 8) >> 4, at most 255.
        assert_eq!(nnq.network[0], [1, 0, 255, 255, 0]);
        assert_eq!(nnq.network[1][4], 1);
    }

    #[test]
    fn inxbuild_then_inxsearch_finds_exact_colour() {
        let pic = [0u8; 16];
        let mut nnq = NnQuant::initnet(&pic, 16, 1, 3);
        nnq.network[0] = [0, 10, 200, 30, 0];
        nnq.network[1] = [0, 50, 20, 60, 1];
        nnq.network[2] = [0, 90, 100, 120, 2];
        nnq.inxbuild();
        // Sorted on green.
        assert_eq!(nnq.network[0][2], 20);
        assert_eq!(nnq.network[2][2], 200);
        assert_eq!(nnq.inxsearch(0, 90, 100, 120), 2);
        assert_eq!(nnq.inxsearch(0, 10, 200, 30), 0);
        assert_eq!(nnq.inxsearch(0, 50, 20, 60), 1);
    }
}
