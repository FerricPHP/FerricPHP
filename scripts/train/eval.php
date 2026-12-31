<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//
// Code made at run time: `eval()` of text not seen before, as template engines, containers,
// mocking libraries and rule engines write it. The parser, the compiler and the making of
// classes run here as often as what they compile. Part of the training of the build's layout
// (scripts/bolt-build.sh); written from the language reference, not from an application.
//
// Usage: php scripts/train/eval.php [rounds]
declare(strict_types=1);

interface Shape { public function area(): float; }
abstract class Base implements Shape
{
    protected array $seen = [];
    public function note(string $what): static { $this->seen[] = $what; return $this; }
    public function seen(): string { return implode(',', $this->seen); }
}

$rounds = (int) ($argv[1] ?? 400);
$sum = 0;
$rows = [['id' => 1, 'name' => 'a & b', 'tags' => ['x', 'y']], ['id' => 2, 'name' => '<c>', 'tags' => []]];
for ($i = 0; $i < $rounds; $i++) {
    // Values and expressions: a rule, a setting, a cached array.
    $sum += eval("return $i * 2;");
    $sum += eval("return \$i > " . ($i % 7) . " && count(\$rows) === 2 ? $i : -1;");
    $sum += count(eval("return ['a' => $i, 'b' => [1, 2.5, 'three', null, true], 'c$i' => 'v$i'];"));
    eval("\$total = \$i + $i; \$label = 'n' . \$total . \"-{\$i}\"; if (\$total > 9) { \$sum += strlen(\$label); }");
    $sum += eval("return max($i, strlen(trim(' x$i ')), abs(-$i));");

    // Functions and closures.
    eval("function made_$i(int \$n, string \$s = 'd') { static \$calls = 0; \$calls++; return \$s . (\$n + $i) . \$calls; }");
    $sum += strlen("made_$i"(3));
    $add = eval("return function (int \$n) use (\$i): int { return \$n + \$i + $i; };");
    $mul = eval("return fn (int \$n): int => \$n * $i;");
    $sum += $add(1) + $mul(2);
    $sum += array_sum(array_map(eval("return static fn (\$r) => \$r['id'] + $i;"), $rows));

    // Classes: a value object, one with a parent and an interface, an enumeration's likeness.
    eval("final class Point_$i { const ORIGIN = [$i, 0]; public function __construct(public readonly int \$x = $i, private ?string \$tag = null) {}\n"
        . "public function tag(): string { return \$this->tag ?? 'none'; } public static function at(int \$x): self { return new self(\$x, 't$i'); } }");
    $sum += "Point_$i"::at($i)->x + strlen((new ("Point_$i"))->tag());
    eval("class Square_$i extends Base { private float \$side = $i.5;\n    /** The area. */\n    public function area(): float { return \$this->side ** 2; }\n"
        . "    public function __get(string \$n): mixed { return \$this->seen[\$n] ?? null; }\n}");
    $sum += strlen((new ("Square_$i"))->note('made')->note("n$i")->seen()) + (new ("Square_$i"))->area();

    // A page: loops, conditions, output and escaping, as a template is compiled to.
    if ($i % 4 === 0) {
        $page = "class Page_$i extends Base {\n    public function area(): float { return 0.0; }\n";
        foreach (['head', 'body', 'side', 'foot'] as $at => $part) {
            $page .= "    // Part $part, line $at of the source.\n    protected function $part(array \$data, array \$parts = []): \\Generator {\n"
                . "        yield \"<section id=\\\"$part-$i\\\">\\n\";\n"
                . "        foreach (\$data['rows'] as \$key => \$row) {\n"
                . "            if (!empty(\$row['tags']) && \$row['id'] !== $at) { yield '<li>' . htmlspecialchars(\$row['name']) . '</li>'; }\n"
                . "            elseif (isset(\$row['none']) || \$key > 5) { continue; }\n            else { yield (string) (\$row['id'] + \$key); }\n        }\n"
                . "        switch (\$data['kind'] ?? '$part') { case 'head': yield 'H'; break; case 'foot': yield 'F'; break; default: yield strtoupper('$part'); }\n"
                . "        try { yield from \$this->more(\$parts, '$part'); } finally { \$this->note('$part'); }\n    }\n";
        }
        $page .= "    private function more(array \$parts, string \$name) { yield \$parts[\$name] ?? ''; }\n"
            . "    public function show(array \$data): string { \$out = ''; foreach (['head', 'body', 'side', 'foot'] as \$p) { foreach (\$this->{\$p}(\$data) as \$s) { \$out .= \$s; } } return \$out; }\n}\n";
        eval($page);
        $sum += strlen((new ("Page_$i"))->show(['rows' => $rows]));
    }

    // A script of plain statements.
    if ($i % 5 === 0) {
        $script = '';
        for ($k = 0; $k < 25; $k++) {
            $script .= "\$item_$k = \$rows[$k % 2]['id'] ?? $k;\nif (\$item_$k >= $k) { \$out[] = 'item ' . \$item_$k; } else { \$sum += \$item_$k * $k - 1; }\n";
        }
        eval("\$out = []; for (\$j = 0; \$j < 2; \$j++) {\n$script}\n\$sum += count(\$out) + $i;");
    }
}
echo $sum, "\n";
