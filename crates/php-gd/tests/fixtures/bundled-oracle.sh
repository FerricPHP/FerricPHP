#!/bin/sh
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
#
# Writes the fixtures of the formats php-src master's bundled libgd writes
# differently from the system libgd the other fixtures came from (Ubuntu's
# 2.3.3, through PHP 8.3's ext/gd): the palette BMPs (gd_bmp.c picks 1, 4
# or 8 bits from the number of colours) and the GD format (gd_gd.c, which the
# system libgd leaves out). The bundled C sources in modules/php-src are
# compiled as they are, with a stand-in for the php.h they include, and draw
# the images of roundtrip.rs's `truecolor()` and `palette()`.
#
# Usage: crates/php-gd/tests/fixtures/bundled-oracle.sh (from the repository root)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
src=$(cd "$here/../../../../modules/php-src/ext/gd/libgd" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/shim"
: > "$work/shim/config.h"
: > "$work/shim/php_compat.h"
cat > "$work/shim/php.h" <<'EOF'
#ifndef SHIM_PHP_H
#define SHIM_PHP_H
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
static inline void *femalloc(size_t n, bool f) { (void)f; return malloc(n); }
static inline void *fecalloc(size_t a, size_t b, bool f) { (void)f; return calloc(a, b); }
static inline void *safe_ferealloc(void *p, size_t a, size_t b, size_t c, bool f) { (void)f; return realloc(p, a * b + c); }
#define estrdup(p) strdup(p)
#define efree(p) free(p)
#define emalloc(n) malloc(n)
#define ecalloc(a, b) calloc(a, b)
#define erealloc(p, n) realloc(p, n)
#define safe_emalloc(a, b, c) malloc((a) * (b) + (c))
#define pemalloc(n, p) malloc(n)
#define pefree(p, q) free(p)
#define pestrdup(p, q) strdup(p)
#endif
EOF
cat > "$work/oracle.c" <<'EOF'
#include "gd.h"
#include "gdfonts.h"
#include <stdio.h>

static gdImagePtr truecolor(void)
{
    gdImagePtr im = gdImageCreateTrueColor(32, 24);
    int red = gdImageColorAllocate(im, 255, 0, 0);
    int blue = gdImageColorAllocateAlpha(im, 0, 0, 255, 64);
    gdImageFilledRectangle(im, 2, 2, 20, 12, red);
    gdImageLine(im, 0, 23, 31, 0, blue);
    gdImageEllipse(im, 16, 12, 20, 10, 0x00ff00);
    gdImageString(im, gdFontGetSmall(), 1, 10, (unsigned char *)"Hi", 0xffffff);
    return im;
}

static gdImagePtr palette(void)
{
    gdImagePtr im = gdImageCreate(16, 16);
    gdImageColorAllocate(im, 255, 255, 255);
    int black = gdImageColorAllocate(im, 0, 0, 0);
    int green = gdImageColorAllocate(im, 0, 200, 0);
    gdImageFilledRectangle(im, 3, 3, 12, 12, green);
    gdImageRectangle(im, 0, 0, 15, 15, black);
    gdImageLine(im, 0, 0, 15, 15, black);
    return im;
}

static void put(const char *name, void *data, int size)
{
    FILE *f = fopen(name, "wb");
    if (!f || fwrite(data, 1, size, f) != (size_t)size || fclose(f)) {
        perror(name);
        exit(1);
    }
}

int main(void)
{
    int size;
    void *data;
    data = gdImageBmpPtr(truecolor(), &size, 1);
    put("tc.bmp", data, size);
    data = gdImageBmpPtr(palette(), &size, 1);
    put("pal_rle.bmp", data, size);
    data = gdImageBmpPtr(palette(), &size, 0);
    put("pal_raw.bmp", data, size);
    data = gdImageGdPtr(palette(), &size);
    put("pal.gd", data, size);
    data = gdImageGdPtr(truecolor(), &size);
    put("tc.gd", data, size);
    return 0;
}
EOF
cd "$work"
# ccache 4.9.1 aborts on this machine; call gcc itself.
for f in gd.c gd_bmp.c gd_gd.c gd_io.c gd_io_dp.c gdhelpers.c gd_security.c gd_color.c \
    gd_color_map.c gd_draw.c gd_draw_blend.c gd_surface.c gdfonts.c gdtables.c; do
    CCACHE_DISABLE=1 /usr/bin/gcc -c -O1 -w -Ishim -I"$src" -DHAVE_CONFIG_H "$src/$f" -o "${f%.c}.o"
done
# What gd.c reaches that the images never call (PHP's error hook, the other
# formats) stays unresolved.
CCACHE_DISABLE=1 /usr/bin/gcc -no-pie -O1 -w -Ishim -I"$src" -DHAVE_CONFIG_H oracle.c ./*.o \
    -o oracle -lm -Wl,--unresolved-symbols=ignore-all
./oracle
cp tc.bmp pal_rle.bmp pal_raw.bmp pal.gd tc.gd "$here/"
