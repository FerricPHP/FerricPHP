<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//
// Writes a PHP program to standard output that uses every operation of the language on
// every kind of operand: the interpreter has a handler of its own for a constant, for a
// variable of the function and for the result of an expression, on either side of an
// operator, and which of them a program needs is chance. Part of the training of the
// build's layout (scripts/train/serve.py); written from the language reference, by crossing
// lists, so that no operation is there because some application uses it.
//
// Usage: php scripts/train/operands.php > FILE      FILE defines `Operands::run(): string`.
declare(strict_types=1);

/** Every text with each placeholder (a capital letter by itself) replaced by each of its values. */
function cross(array $texts, array $places): array
{
    foreach ($places as $place => $values) {
        $next = [];
        foreach ($texts as $text) {
            if (!preg_match("/\\b$place\\b/", $text)) {
                $next[] = $text;
                continue;
            }
            foreach ($values as $value) {
                $next[] = preg_replace_callback("/\\b$place\\b/", fn () => $value, $text);
            }
        }
        $texts = $next;
    }
    return array_values(array_unique($texts));
}

// The kinds of operands: a constant, a variable, an expression, a call's result.
$key = ["'k'", '$k', "(\$k . '')", 'same($k)'];
$index = ['1', '$i', '($i + 0)', 'same($i)'];
$value = ["'v'", '$v', "(\$v . 'x')", 'same($v)', '7', 'null', '[1, $i]'];
$number = ['3', '$n', '($n + 1)', 'same($n)', '2.5', '$f'];

// What an element is taken from, for reading and for writing.
$from = ['$a', 'same($a)', '$o->list', '$this->list', 'Box::$shared', "\$a['in']", '$map', 'self::TABLE'];
$into = ['$a', '$o->list', '$this->list', 'Box::$shared', "\$a['in']", '$map', '$new', '$this->bare', '$ref'];
$object = ['$o', '$this', 'same($o)', '$o->next', '$magic', '$bare'];
$target = ['$o', '$this', '$o->next', '$magic', '$bare'];

$groups = [
    'read' => cross([
        '$r = C[K];', '$r = C[K] ?? null;', '$r = C[K] ?? $v;', '$r = isset(C[K]);', '$r = empty(C[K]);',
        '$r = isset(C[K]) ? 1 : 2;', 'if (isset(C[K])) { $r = 3; }', 'if (!isset(C[K])) { $r = 4; }',
        'if (empty(C[K])) { $r = 5; }', 'if (!empty(C[K])) { $r = 6; }', 'if (C[K]) { $r = 7; }',
        "\$r = isset(C[K]['x']);", "\$r = C[K]['x'] ?? 8;", '$r = isset(C[K], C[\'none\']);', '$r = same(C[K]);', '$r = "a{$k}b" . C[K];',
        'echo C[K];',
    ], ['C' => $from, 'K' => $key]),
    'list' => cross([
        '$r = L[I];', '$r = L[I] ?? 0;', '$r = isset(L[I]);', 'if (isset(L[I])) { $r = 1; }', '$r = empty(L[I]);',
        '[$x, $y] = L;', '[1 => $x, 0 => $y] = L;', '[, $x] = L;', '$r = L[I] + 1;',
    ], ['L' => ['$l', 'same($l)', '$o->numbers', '$this->numbers', '[4, 5, 6]'], 'I' => $index]),
    'text' => cross([
        '$r = S[I];', '$r = S[I] ?? 0;', '$r = isset(S[I]);', "\$r = S[I] === 'b';", '$r = empty(S[I]);',
    ], ['S' => ['$s', 'same($s)', "'abcd'", '$o->name'], 'I' => $index]),
    'write' => cross([
        'D[K] = V;', '$r = D[K] = V;', 'D[] = V;', "D['two'][K] = V;", "D['more'][] = V;",
    ], ['D' => $into, 'K' => $key, 'V' => $value]),
    'change' => cross([
        'D[K] = 1; D[K] += N; D[K]++; --D[K]; $r = D[K]++;', "D[K] = 'a'; D[K] .= V; \$r = D[K];", 'D[K] = null; D[K] ??= V;', 'D[K] ??= V;',
        '$p = &D[K]; $p = 1; unset($p);', 'unset(D[K]);', "unset(D['two'][K]);", 'unset(D[K], D[1]);', 'by_reference(D[K]);',
        'foreach (D as $x => $y) { $r = $x; }',
    ], ['D' => $into, 'K' => $key, 'V' => ["'v'", '$v', "(\$v . 'x')", 'same($v)'], 'N' => $number]),
    'reference' => cross([
        'D[K] = &$v2; unset(D[K]);', 'D[] = &$v2;', 'foreach (D as &$y) { $r = 1; } unset($y);', '$x = [&D[K]];', '[K => &$y] = D; unset($y);',
    ], ['D' => array_values(array_diff($into, ['$map'])), 'K' => $key]),
    'property' => cross([
        '$r = O->name;', '$r = O->{P};', '$r = O->name ?? null;', '$r = O->{P} ?? $v;', '$r = isset(O->name);', '$r = isset(O->{P});',
        'if (isset(O->name)) { $r = 1; }', '$r = empty(O->name);', 'if (!empty(O->{P})) { $r = 2; }', '$r = O?->name;', "\$r = O->list['k'] ?? 3;",
        "\$r = isset(O->list['k']);", "if (!empty(O->list[\$k])) { \$r = 4; }", '$r = same(O->name);', '$r = "x{$o->name}y{$this->name}";', '$r = isset(O->next->name);',
        '$r = O->next->name ?? 5;', '$r = O->next?->name;', 'echo O->name;', '$r = O instanceof Box;', '$r = O instanceof $class;', '$r = O::class;',
    ], ['O' => $object, 'P' => ["'name'", '$p1', "('na' . \$me)", 'same($p1)']]),
    'set' => cross([
        'O->name = V;', '$r = O->name = V;', 'O->{P} = V;', 'O->loose = V;', 'O->list[K] = V;', 'O->list[] = V;', 'O->next->name = V;',
    ], ['O' => $target, 'P' => ['$p1', "('na' . \$me)"], 'V' => ["'v'", '$v', "(\$v . 'x')", 'same($v)'], 'K' => $key]),
    'alter' => cross([
        'O->count = 1; O->count += N; O->count++; --O->count; $r = O->count++;', "O->name .= V; \$r = O->name;", 'O->loose = null; O->loose ??= V;',
        'unset(O->loose); O->loose = 1;', 'unset(O->list[K]);', 'O->name = \'n\';', "O->{'co' . 'unt'} = N; \$r = O->{'co' . 'unt'};",
    ], ['O' => $target, 'V' => ["'v'", '$v', "(\$v . 'x')", 'same($v)'], 'N' => ['3', '$n', '($n + 1)', 'same($n)'], 'K' => $key]),
    'static' => cross([
        '$r = T::$shared;', '$r = T::$shared[K] ?? null;', '$r = isset(T::$shared[K]);', 'if (!isset(T::$shared[K])) { $r = 1; }', '$r = isset(T::$none);', '$r = T::$none ?? V;',
        'T::$total = N;', 'T::$total += N; T::$total++; --T::$total; $r = T::$total++;', 'T::$shared[K] = V;', 'T::$shared[] = V;', 'T::$shared[K] ??= V;', 'unset(T::$shared[K]);',
        '$p = &T::$shared; unset($p);', '$r = T::KEY;', '$r = T::TABLE[K] ?? 0;', '$r = T::made(V);', '$r = T::{$method}(V);', '$r = T::{\'made\'}(N);',
    ], ['T' => ['Box', 'self', 'static', '$class', '$o'], 'K' => $key, 'V' => ["'v'", '$v', "(\$v . 'x')", 'same($v)'], 'N' => ['3', '$n', '($n + 1)', 'same($n)']]),
    'arithmetic' => cross([
        '$r = A + B;', '$r = A - B;', '$r = A * B;', '$r = A / B;', '$r = A < B;', '$r = A <= B;', '$r = A == B;', '$r = A != B;', '$r = A === B;', '$r = A !== B;', '$r = A <=> B;',
        'if (A < B) { $r = 1; }', 'if (A <= B) { $r = 2; }', 'if (A > B) { $r = 3; }', 'if (A == B) { $r = 4; }', 'if (A != B) { $r = 5; }', 'if (A === B) { $r = 6; }', 'if (A !== B) { $r = 7; }',
        '$r = A < B ? A : B;', '$n2 = A; $n2 += B; $n2 -= B; $n2 *= B;', '$r = max(A, B);',
    ], ['A' => $number, 'B' => $number]),
    'integer' => cross([
        '$r = A % B;', '$r = A | B;', '$r = A & B;', '$r = A ^ B;', '$r = A << B;', '$r = A >> B;', '$r = ~A;', '$r = -A;', '$r = A ** B;', 'if (A % B === 0) { $r = 1; }', 'if (A & B) { $r = 2; }',
        '$n2 = A; $n2 %= B; $n2 |= B; $n2 &= B; $n2 ^= B; $n2 <<= B; $n2 >>= B;', '$r = intdiv(A, B);',
    ], ['A' => ['3', '$n', '($n + 1)', 'same($n)'], 'B' => ['2', '$i', '($i + 1)', 'same($i)']]),
    'string' => cross([
        '$r = A . B;', '$s2 = A; $s2 .= B; $s2 .= $s2;', '$r = A . B . A;', '$r = A === B;', '$r = A !== B;', '$r = A == B;', 'if (A === B) { $r = 1; }', 'if (A !== B) { $r = 2; }', 'if (A == B) { $r = 3; }',
        '$r = A < B;', '$r = [A => B];', '$r = [A, B, \'z\' => A];', '$r = strcmp(A, B);', '$r = in_array(A, [\'v\', \'w\', B], true);', '$r = in_array(A, self::WORDS, true);', '$r = strlen(A);',
        'if (str_starts_with(A, B)) { $r = 1; }', '$r = str_contains(A, B);', '$r = array_key_exists(A, $a);', 'if (array_key_exists(A, $this->list)) { $r = 1; }',
        'if (strpos(A, B) !== false) { $r = 1; }', 'if (strlen(A) > 2) { $r = 1; }', '$r = str_replace(A, B, $s);', '$r = trim(A) . substr(B, 0, 1);', 'echo A, B;',
    ], ['A' => ["'k'", '$k', "(\$k . 'y')", 'same($k)', '$n', '$o->name'], 'B' => ["'k'", '$k', "(\$k . 'y')", 'same($k)', '$n', '$a[\'k\']']]),
    'logic' => cross([
        '$r = !X;', '$r = X && Y;', '$r = X || Y;', '$r = X xor Y;', 'if (X) { $r = 1; } else { $r = 2; }', 'if (!X) { $r = 3; }', 'if (X && Y) { $r = 4; }', 'if (X || Y) { $r = 5; }',
        '$r = X ? 1 : $v;', '$r = X ?: Y;', '$r = X ?? Y;', '$r = (bool) X;', '$r = X === null;', 'if (X === null) { $r = 6; }', 'if (X !== null) { $r = 7; }', '$r = X === true;',
        'if (X === false) { $r = 8; }', '$r = is_array(X);', 'if (is_string(X)) { $r = 9; }', '$r = is_int(X) || is_object(X);', 'if (is_null(X)) { $r = 10; }', '$r = is_callable(X);',
        'while (X) { break; }', '$i2 = 0; do { $i2++; } while (X && $i2 < 2);', 'for ($i2 = 0; X && $i2 < 2; $i2++) { }', '$r = match (true) { X => 1, default => 2 };',
    ], ['X' => ['$yes', '$no', '$zero', '$k', '$empty', '$a', '$o', 'same($yes)', 'same($a)', '$this->yes', '($n > 2)', '$nothing'], 'Y' => ['$yes', '$no', 'same($no)', '($n > 5)']]),
    'assign' => cross([
        '$r = V;', '$x = $y = V;', '$r = [V];', "\$r = ['a' => V, 'b' => [V]];", '$r = [...$l, V];', '$x = V; $x = V;', '$$name = V;', '$q = &$x; $q = V; unset($q);', '$r = (array) V;', '$r = same(V);',
        '$r = two(V, V);', '$r = many(V, V, V);', '$r = standard(V);', '$r = named(b: V, a: V);', '$r = many(...[V, V]);', '$r = same(...)(V);', "\$r = 'same'(V);", '$r = $function(V);', '$r = $closure(V);',
        '$r = $arrow(V);', '$r = $o->give(V);', '$r = $this->give(V);', '$r = $o->$method(V);', '$r = [$o, \'give\'](V);', '$r = $pair(V);', '$r = $o(V);', '$r = $magic->unknown(V);', '$r = Magic::unknown(V);',
        '$r = call_user_func($closure, V);', "\$r = call_user_func('same', V);", '$r = call_user_func([$o, \'give\'], V);', '$r = call_user_func_array($pair, [V]);', "\$r = call_user_func_array('two', [V, V]);",
        '$r = new Box(V);', '$r = new $class(V);', '$r = (new Box(V))->give(1);', '$r = return_of(V);', 'by_reference($x);', '$r = [\'k\' => V] + $a;', '$r = $this->fluent(V)->fluent(V);',
    ], ['V' => [...$value, '$a', '$o', '$n', '$this->name', '1.5', 'true', 'same($a)', "\$a['k']"]]),
    'convert' => cross([
        '$r = (string) X;', '$r = (int) X;', '$r = (float) X;', '$r = "<X>";', '$r = X . \'\';', '$r = intval(X);', '$r = strval(X);', 'echo X;', '$r = (bool) X;', '$r = json_encode(X);',
    ], ['X' => ['$n', '$f', '$digits', '$yes', '$zero', '$l[1]', '$o->count']]),
    'count' => cross([
        '$x = X; $x++; $x--; ++$x; --$x;', '$x = X; $r = $x++; $r = ++$x; $r = $x--; $r = --$x;', '$x = X; while ($x++ < 9) { $r = $x; }', 'for ($x = X; $x > 0; $x--) { $r = $x; }',
    ], ['X' => ['$n', '$f', '$digits', '$zero', '$o->count']]),
];

$bodies = $calls = '';
$made = 0;
foreach ($groups as $name => $statements) {
    foreach (array_chunk($statements, 40) as $chunk) {
        $made++;
        $code = '';
        foreach ($chunk as $statement) {
            $code .= "        $statement\n";
        }
        $calls .= "        \$this->$name$made(\$k, \$i, \$n, \$v);\n";
        $bodies .= <<<PHP

    private function $name$made(string \$k, int \$i, int \$n, string \$v): void
    {
        [\$a, \$l, \$o, \$map, \$magic, \$bare, \$new, \$ref, \$v2] = \$this->fresh();
        [\$s, \$f, \$me, \$p1, \$class, \$method, \$name, \$function, \$digits] = ['abcd', 1.25, 'me', 'name', 'Box', 'made', 'x', 'same', '42'];
        [\$yes, \$no, \$zero, \$empty, \$nothing, \$x, \$y, \$r, \$pair] = [true, false, 0, '', null, 1, 2, 0, [\$o, 'give']];
        \$closure = function (mixed \$x) use (\$n): mixed { return \$x; };
        \$arrow = fn (mixed \$x): array => [\$x, \$n];

$code    }

PHP;
    }
}

echo <<<PHP
<?php
// Written by scripts/train/operands.php: $made functions.

function same(mixed \$x): mixed { return \$x; }
function two(mixed \$a, mixed \$b = null): mixed { return \$b ?? \$a; }
function many(mixed ...\$all): int { return count(\$all) + func_num_args(); }
function standard(mixed \$a, int \$b = 1, ?array \$c = null, string \$d = 'd'): string { return \$d . \$b; }
function named(mixed \$a, mixed \$b): array { return ['a' => \$a, 'b' => \$b]; }
function by_reference(mixed &\$x): void { \$x = \$x ?? 1; }
function return_of(mixed \$x): string|int|float|bool|array|object|null { return is_array(\$x) ? \$x : (\$x ?: null); }

class Box
{
    public const KEY = 'k';
    public const TABLE = ['k' => 'v', 'n' => 1, 'in' => ['k' => 2]];
    public const WORDS = ['k', 'ky', 'v', 'word'];
    public static array \$shared = ['k' => 1, 1 => 2];
    public static int \$total = 0;
    public static ?string \$none = null;
    public string \$name = 'name';
    public int \$count = 1;
    public array \$list = ['k' => 'v', 1 => 2];
    public array \$numbers = [1, 2, 3];
    public ?self \$next = null;
    public bool \$yes = true;
    public mixed \$loose = 1;
    public \$bare;
    public function __construct(protected mixed \$given = null) {}
    public function give(mixed \$x): mixed { return \$x; }
    public function fluent(mixed \$x): static { \$this->given = \$x; return \$this; }
    public static function made(mixed \$x): mixed { return \$x; }
    public function __invoke(mixed \$x): mixed { return \$this->give(\$x); }
}

/** An object that answers for what it has not. */
#[AllowDynamicProperties]
final class Magic extends Box
{
    private array \$has = ['name' => 'n', 'more' => 1];
    public function __construct() { unset(\$this->name, \$this->loose, \$this->count); }
    public function __get(string \$name): mixed { return \$this->has[\$name] ?? null; }
    public function __set(string \$name, mixed \$value): void { \$this->has[\$name] = \$value; }
    public function __isset(string \$name): bool { return isset(\$this->has[\$name]); }
    public function __unset(string \$name): void { unset(\$this->has[\$name]); }
    public function __call(string \$name, array \$arguments): mixed { return \$arguments[0]; }
    public static function __callStatic(string \$name, array \$arguments): mixed { return \$arguments[0]; }
}

/** An object used as an array. */
final class Map implements ArrayAccess, IteratorAggregate, Countable
{
    public function __construct(private array \$items) {}
    public function offsetExists(mixed \$offset): bool { return isset(\$this->items[\$offset]); }
    public function &offsetGet(mixed \$offset): mixed { return \$this->items[\$offset]; }
    public function offsetSet(mixed \$offset, mixed \$value): void { if (\$offset === null) { \$this->items[] = \$value; } else { \$this->items[\$offset] = \$value; } }
    public function offsetUnset(mixed \$offset): void { unset(\$this->items[\$offset]); }
    public function getIterator(): Iterator { yield from \$this->items; }
    public function count(): int { return count(\$this->items); }
}

final class Operands extends Box
{
    public static function run(): string
    {
        ob_start();
        (new self('x'))->all('k', 1, 5, 'v');
        return md5((string) ob_get_clean());
    }

    /** What the functions work on. */
    private function fresh(): array
    {
        \$this->list = ['k' => 'v', 1 => 2, 'two' => ['k' => 1]];
        \$this->next = new Box();
        \$this->bare = ['k' => 0];
        self::\$shared = ['k' => 'v', 1 => 2];
        \$o = new Box('o');
        \$o->next = new Box('next');
        \$o->next->next = new Box();
        \$magic = new Magic();
        \$magic->next = new Box();
        \$bare = new stdClass();
        foreach (['name' => 'b', 'count' => 1, 'list' => ['k' => 1], 'next' => new Box()] as \$name => \$x) {
            \$bare->\$name = \$x;
        }
        \$v2 = 'v2';
        \$ref = ['k' => &\$v2, 1 => 1];
        return [['k' => 'v', 1 => 2, 'in' => ['k' => 'i', 1 => 1]], [10, 20, 30], \$o, new Map(['k' => 'm', 'two' => []]), \$magic, \$bare, [], \$ref, \$v2];
    }

    private function all(string \$k, int \$i, int \$n, string \$v): void
    {
$calls    }
$bodies}

PHP;
