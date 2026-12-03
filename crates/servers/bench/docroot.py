#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Generates the document root the server benchmarks use.

    docroot.py DIR [--large] [--suite]

- the three-page site (`index.html`, `hello.php`, `page.php`), as
  `compare.py` has always measured it; `--large` adds `big.bin` (4 MiB) and
  `huge.bin` (32 MiB);
- `app/*.php`: small application-like pages (a JSON API answer, a template
  with a view class, text processing with `preg_*`), every one deterministic
  so C's PHP and ours must answer byte for byte alike;
- `--suite`: the CPU-bound scripts of `perf/bench/suite` as `suite/NAME.php`
  (whole scripts, each takes seconds: they measure the engine under the
  server, not the server).

`SITE_PAGES`, `LARGE`, `APP_PAGES` and `make_docroot()` are what
`compare.py` and `compare_apps.py` import.
"""

import argparse
import os
import random
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
SUITE = os.path.join(ROOT, "perf", "bench", "suite")

SITE_PAGES = {
    "index.html": "<!doctype html>\n<html><head><title>Static</title></head><body>\n"
    + "".join(f"<p>Paragraph {i}: the quick brown fox jumps over the lazy dog.</p>\n" for i in range(150))
    + "</body></html>\n",
    "hello.php": '<?php echo "Hello, world!\\n";\n',
    "page.php": """<?php
$rows = [];
for ($i = 1; $i <= 200; $i++) {
    $rows[] = ['id' => $i, 'name' => "Item <$i> & co", 'price' => $i * 1.25,
               'tags' => ['a' . $i % 7, 'b' . $i % 11]];
}
usort($rows, fn($a, $b) => $b['price'] <=> $a['price']);
?><!doctype html>
<html><head><title>Catalogue</title></head><body>
<h1>Catalogue</h1>
<table>
<?php foreach ($rows as $r): ?>
<tr><td><?= $r['id'] ?></td><td><?= htmlspecialchars($r['name']) ?></td><td><?= number_format($r['price'], 2) ?></td><td><?= implode(', ', $r['tags']) ?></td></tr>
<?php endforeach; ?>
</table>
<p><?= count($rows) ?> items, total <?= number_format(array_sum(array_column($rows, 'price')), 2) ?></p>
</body></html>
""",
}

LARGE = {"big.bin": 4 << 20, "huge.bin": 32 << 20}

# Pages with the work of a request in an application: a JSON API answer, a
# template rendered through classes, and text processing.
APP_PAGES = {
    "app/json.php": """<?php
header('Content-Type: application/json');
$items = [];
for ($i = 0; $i < 300; $i++) {
    $items[] = ['id' => $i, 'title' => "Post number $i", 'author' => ['id' => $i % 17, 'name' => "user" . $i % 17],
                'tags' => ['t' . $i % 5, 't' . $i % 9], 'score' => $i / 7, 'draft' => $i % 4 === 0];
}
$q = json_decode(json_encode(['page' => (int)($_GET['page'] ?? 1), 'items' => $items]), true);
$q['count'] = count($q['items']);
echo json_encode($q, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES);
""",
    "app/template.php": """<?php
interface Renderable { public function render(): string; }
abstract class Widget implements Renderable {
    public function __construct(protected string $title, protected array $children = []) {}
    protected function e(string $s): string { return htmlspecialchars($s, ENT_QUOTES); }
    public function add(Widget $w): static { $this->children[] = $w; return $this; }
}
final class Card extends Widget {
    public function render(): string {
        $inner = implode('', array_map(fn(Widget $c) => $c->render(), $this->children));
        return sprintf('<div class="card"><h3>%s</h3>%s</div>', $this->e($this->title), $inner);
    }
}
final class Item extends Widget {
    public function render(): string {
        return '<li>' . $this->e($this->title) . ' <small>' . strlen($this->title) . '</small></li>';
    }
}
$page = new Card('Dashboard');
for ($i = 0; $i < 40; $i++) {
    $card = new Card("Section $i & <more>");
    for ($j = 0; $j < 12; $j++) {
        $card->add(new Item("Entry $i.$j"));
    }
    $page->add($card);
}
echo "<!doctype html><html><body>", $page->render(), "</body></html>\\n";
""",
    "app/text.php": """<?php
$text = str_repeat("The Quick brown fox, 12 times; jumps over 3 lazy dogs at 10:45 on 2026-11-30. ", 120);
$words = preg_split('/\\W+/', $text, -1, PREG_SPLIT_NO_EMPTY);
$freq = array_count_values(array_map('strtolower', $words));
arsort($freq);
$dates = preg_match_all('/(\\d{4})-(\\d{2})-(\\d{2})/', $text, $m, PREG_SET_ORDER);
$slug = trim(preg_replace('/[^a-z0-9]+/', '-', strtolower(substr($text, 0, 200))), '-');
echo json_encode(['words' => count($words), 'top' => array_slice($freq, 0, 5, true), 'dates' => $dates,
    'slug' => $slug, 'ucw' => ucwords(substr($text, 0, 60)), 'md5' => md5($text), 'len' => strlen(wordwrap($text, 60))]), "\\n";
""",
}


def make_docroot(dest, large=False, suite=False):
    """Writes the site (and the optional parts) under `dest`; returns the
    list of page paths (relative, `/`-separated) it contains."""
    os.makedirs(dest, exist_ok=True)
    pages = []

    def write(rel, body):
        path = os.path.join(dest, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(body)
        pages.append(rel)

    for rel, body in {**SITE_PAGES, **APP_PAGES}.items():
        write(rel, body)
    if large:
        rng = random.Random(1)
        for name, size in LARGE.items():
            with open(os.path.join(dest, name), "wb") as f:
                f.write(rng.randbytes(size))
            pages.append(name)
    if suite:
        os.makedirs(os.path.join(dest, "suite"), exist_ok=True)
        for f in sorted(os.listdir(SUITE)):
            if f.endswith(".php"):
                shutil.copyfile(os.path.join(SUITE, f), os.path.join(dest, "suite", f))
                pages.append(f"suite/{f}")
    return pages


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("dir")
    ap.add_argument("--large", action="store_true", help="add big.bin and huge.bin")
    ap.add_argument("--suite", action="store_true", help="add perf/bench/suite as suite/*.php")
    a = ap.parse_args()
    for p in make_docroot(a.dir, a.large, a.suite):
        print(p)
    return 0


if __name__ == "__main__":
    sys.exit(main())
