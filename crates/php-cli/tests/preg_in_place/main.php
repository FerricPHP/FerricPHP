<?php
// preg_match() / preg_replace() on their in-place paths: what the variable
// holds after a call without a match, after one with a match, and what
// preg_last_error() says. Expected output: /usr/bin/php8.5 -n.
function show(string $label, ...$v): void {
    echo $label, ': ';
    foreach ($v as $x) { echo json_encode($x), ' '; }
    echo "\n";
}
function miss_then_append(): void {
    // The array after a miss is a new one: the next index starts at 0.
    $m = [1, 2, 3];
    unset($m[0], $m[1], $m[2]);
    $r = preg_match('/x/', 'abc', $m);
    $m[] = 'first';
    show('next index after a miss', $r, $m);
    $m = ['k' => 1];
    unset($m['k']);
    preg_match('/x/', 'abc', $m);
    $m[] = 'first';
    show('next index after a miss, string keys', $m);
    $m = [5 => 'a'];
    preg_match('/x/', 'abc', $m);
    $m[] = 'first';
    show('elements dropped by a miss', $m);
}
function kinds_of_variable(): void {
    foreach (['undef', null, 7, 'text', 1.5, true, [], [1, [2, [3]]], ['a' => 'b']] as $i => $start) {
        if ($start === 'undef') { unset($m); } else { $m = $start; }
        $r = preg_match('/(b)(c)?/', 'xyz', $m);
        show("miss over #$i", $r, $m);
        if ($start === 'undef') { unset($m); } else { $m = $start; }
        $r = preg_match('/(b)(c)?/', 'abd', $m);
        show("hit over #$i", $r, $m);
    }
    $m = new stdClass;
    show('miss over an object', preg_match('/x/', 'a', $m), $m);
}
function sequences(): void {
    $subjects = ['none', 'ab12', '', 'zz', 'cd345', 'none again', 'ef6'];
    foreach ($subjects as $s) {
        $r = preg_match('/([a-z]+)(\d+)/', $s, $m);
        show("seq '$s'", $r, $m, preg_last_error());
    }
    foreach ($subjects as $s) {
        $r = preg_match('/(?<word>[a-z]+)(?<num>\d+)/', $s, $named);
        show("named '$s'", $r, $named);
    }
    // Two variables in turn: each keeps what its own last call gave.
    preg_match('/(\d)/', 'a1', $one);
    preg_match('/(\d)/', 'none', $two);
    preg_match('/(\d)/', 'none', $one);
    preg_match('/(\d)/', 'b2', $two);
    show('two variables', $one, $two);
}
function shared_and_referenced(): void {
    $m = ['kept'];
    $copy = $m;
    preg_match('/x/', 'abc', $m);
    show('a copy keeps its elements after a miss', $m, $copy);
    $m = ['kept'];
    $copy = $m;
    preg_match('/b/', 'abc', $m);
    show('a copy keeps its elements after a hit', $m, $copy);
    $empty = [];
    $other = $empty;
    preg_match('/x/', 'abc', $empty);
    $empty[] = 1;
    show('two holders of an empty array', $empty, $other);
    $ref = ['kept'];
    $alias = &$ref;
    preg_match('/x/', 'abc', $ref);
    show('through a reference, miss', $ref, $alias);
    preg_match('/(b)/', 'abc', $alias);
    show('through a reference, hit', $ref, $alias);
    $holder = ['m' => ['kept']];
    preg_match('/x/', 'abc', $holder['m']);
    show('an element, miss', $holder);
    preg_match('/b/', 'abc', $holder['m']);
    show('an element, hit', $holder);
    $o = new stdClass;
    $o->m = ['kept'];
    preg_match('/x/', 'abc', $o->m);
    show('a property, miss', $o);
    preg_match('/b/', 'abc', $o->m);
    show('a property, hit', $o);
    static $st = ['kept'];
    preg_match('/x/', 'abc', $st);
    show('a static, miss', $st);
    global $g;
    $g = ['kept'];
    preg_match('/x/', 'abc', $g);
    show('a global, miss', $g, $GLOBALS['g']);
}
function walked_while_matching(): void {
    // A loop by reference over $m while a miss replaces it.
    $m = [1, 2, 3];
    $seen = [];
    foreach ($m as &$v) {
        $seen[] = $v;
        if ($v === 1) { preg_match('/x/', 'abc', $m); }
    }
    unset($v);
    show('by-reference loop over the variable, miss', $seen, $m);
    $m = [1, 2, 3];
    $seen = [];
    foreach ($m as $v) {
        $seen[] = $v;
        preg_match('/x/', 'abc', $m);
    }
    show('by-value loop over the variable, miss', $seen, $m);
    $m = [];
    preg_match('/x/', 'abc', $m);
    foreach ($m as &$v) { }
    unset($v);
    preg_match('/x/', 'abc', $m);
    $m[] = 'first';
    show('an emptied, walked array', $m);
}
class Loud { public function __construct(public string $n) {} public function __destruct() { echo "  destruct {$this->n}\n"; } }
function destructors(): void {
    $m = [new Loud('in array, miss')];
    echo "before\n";
    preg_match('/x/', 'abc', $m);
    echo "after\n";
    $m = [new Loud('in array, hit')];
    echo "before\n";
    preg_match('/b/', 'abc', $m);
    echo "after\n";
    $m = new Loud('object, miss');
    echo "before\n";
    preg_match('/x/', 'abc', $m);
    echo "after\n";
    show('left', $m);
}
function errors(): void {
    ini_set('pcre.jit', '0');
    ini_set('pcre.backtrack_limit', '10');
    $m = ['kept'];
    $r = @preg_match('/(?:\D+|<\d+>)*[!?]/', 'foobar foobar foobar', $m);
    show('backtrack limit, match', $r, $m, preg_last_error(), preg_last_error_msg());
    $r = preg_match('/o/', 'foo', $m);
    show('then a match', $r, $m, preg_last_error());
    $r = @preg_replace('/(?:\D+|<\d+>)*[!?]/', 'x', 'foobar foobar foobar');
    show('backtrack limit, replace', $r, preg_last_error(), preg_last_error_msg());
    $r = preg_replace('/q/', 'x', 'foo');
    show('then a replace without a match', $r, preg_last_error());
    $r = @preg_replace('/(?:\D+|<\d+>)*[!?]/', 'x', 'foobar foobar foobar');
    $r2 = preg_replace('/o/', '0', 'foo');
    show('then a replace with a match', $r, $r2, preg_last_error());
    ini_restore('pcre.backtrack_limit');
    ini_restore('pcre.jit');
    $r = preg_match("/a/u", "a\xff", $m);
    show('invalid UTF-8, match', $r, $m, preg_last_error(), preg_last_error_msg());
    $r = preg_replace("/a/u", 'b', "a\xff");
    show('invalid UTF-8, replace', $r, preg_last_error());
    $r = preg_match('/a/u', 'aé', $m);
    show('valid UTF-8 after it', $r, $m, preg_last_error());
}
function replaces(): void {
    $subjects = ['none', 'a b  c', '', "tabs\tand  spaces ", 'none again', ' x '];
    foreach ($subjects as $s) {
        show("replace '$s'", preg_replace('/\s+/', '_', $s), preg_replace('/\s+/', '', $s), preg_last_error());
    }
    foreach ($subjects as $s) {
        show("limit 1 '$s'", preg_replace('/\s+/', '-', $s, 1), preg_replace('/\s+/', '-', $s, 0));
    }
    show('references', preg_replace('/(\w+)@(\w+)/', '$2 at ${1}\\\\ \0', 'mail to admin@example now'));
    show('empty matches', preg_replace('/x*/', '-', 'abc'), preg_replace('/^/m', '> ', "a\nb"));
    $same = 'unchanged';
    $out = preg_replace('/q/', 'x', $same);
    $out .= '!';
    show('the subject of a miss is not written through', $same, $out);
    // Results of very different sizes in turn (the buffer between calls).
    $big = str_repeat('ab ', 40000);
    $r1 = preg_replace('/ /', '--', $big);
    $r2 = preg_replace('/ /', '+', 'a b c');
    $r3 = preg_replace('/b/', '', $big);
    $r4 = preg_replace('/ /', '+', 'd e f');
    show('sizes', strlen($r1), md5($r1), $r2, strlen($r3), md5($r3), $r4);
    $acc = [];
    for ($i = 0; $i < 6; $i++) {
        $acc[] = preg_replace('/\d/', '#', $i % 2 ? "n$i" : 'none');
        $acc[] = preg_match('/(\d)/', $i % 3 ? "n$i" : 'none', $mm) . ':' . json_encode($mm);
    }
    show('in turn', $acc);
}
function with_flags(): void {
    // PREG_OFFSET_CAPTURE / PREG_UNMATCHED_AS_NULL from the start of the subject.
    foreach ([PREG_OFFSET_CAPTURE, PREG_UNMATCHED_AS_NULL, PREG_OFFSET_CAPTURE | PREG_UNMATCHED_AS_NULL] as $f) {
        $m = 'before';
        $r = preg_match('/(a)(x)?(c)?/', 'abc', $m, $f);
        show("flags $f, trailing groups unset", $r, $m);
        $r = preg_match('/(x)?(b)(c)(y)?/', 'abc', $m, $f);
        show("flags $f, a middle group unset", $r, $m);
        $r = preg_match('/(?<first>\w)(?<gap>-)?(?<last>\w)(?<none>!)?/', 'abc', $m, $f);
        show("flags $f, named", $r, $m);
        $r = preg_match('/(?<w>é+)(\d)?/u', 'caféé!', $m, $f);
        show("flags $f, utf-8", $r, $m);
        $r = preg_match('/^$/', '', $m, $f);
        show("flags $f, empty match", $r, $m);
        $r = preg_match('/(b)(*MARK:here)(z)?/', 'abc', $m, $f);
        show("flags $f, mark", $r, $m);
        $m = [1, 2, 3];
        $r = preg_match('/(q)/', 'abc', $m, $f);
        $m[] = 'first';
        show("flags $f, miss", $r, $m, preg_last_error_msg());
        $r = preg_match('/(.)/u', "\xff", $m, $f);
        show("flags $f, bad utf-8", $r, $m, preg_last_error_msg());
        $copy = $m = ['kept'];
        $ref = &$m;
        $r = preg_match('/(b)/', 'abc', $m, $f);
        show("flags $f, shared and referenced", $r, $m, $copy, $ref, preg_last_error_msg());
        unset($ref);
    }
    // Long enough for the JIT, with some of the pair arrays kept.
    $kept = []; $sum = 0;
    for ($i = 0; $i < 3000; $i++) {
        $s = $i % 5 ? "id-$i-x" : 'none';
        if (preg_match('/(\d+)(-y)?/', $s, $m, PREG_OFFSET_CAPTURE)) {
            $sum += $m[1][1] + (int) $m[1][0];
            if ($i % 700 === 1) { $kept[] = $m; }
        }
        if (preg_match('/(z)?(\d+)/', $s, $m, PREG_UNMATCHED_AS_NULL) && $i === 2999) { $kept[] = $m; }
    }
    show('flag loop', $sum, $kept, $m);
}
function long_loops(): void {
    // Long enough for the JIT.
    $hits = 0; $last = null; $out = '';
    for ($i = 0; $i < 3000; $i++) {
        $s = $i % 7 ? "item-$i" : 'nothing';
        $hits += preg_match('/^(\w+)-(\d+)$/', $s, $m);
        if ($m) { $last = $m; }
        if ($i % 500 === 0) { $out .= preg_replace('/\d/', '#', $s) . ','; }
    }
    show('loop', $hits, $last, $m, $out);
}
miss_then_append();
kinds_of_variable();
sequences();
shared_and_referenced();
walked_while_matching();
destructors();
errors();
replaces();
with_flags();
long_loops();
echo "done\n";
