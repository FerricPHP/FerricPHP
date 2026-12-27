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
function with_offsets(): void {
    // A tokenizer's calls: named groups, PREG_OFFSET_CAPTURE, a moving offset.
    $doc = "<p>intro</p>\n<!-- wp:paragraph {\"align\":\"center\"} -->\n<p>Hello</p>\n<!-- /wp:paragraph -->\n<!-- wp:core/image {\"id\":12} /-->\n";
    $re = '/<!--\s+(?P<closer>\/)?wp:(?P<namespace>[a-z][a-z0-9_-]*\/)?(?P<name>[a-z][a-z0-9_-]*)\s+(?P<attrs>{(?:(?:[^}]+|}+(?=})|(?!}\s+\/?-->).)*+)?}\s+)?(?P<void>\/)?-->/s';
    $at = 0; $n = 0;
    while (preg_match($re, $doc, $m, PREG_OFFSET_CAPTURE, $at)) {
        show('block token ' . $n++, $m);
        $at = $m[0][1] + strlen($m[0][0]);
    }
    show('after the last token', $m, $at);
    foreach ([0, PREG_OFFSET_CAPTURE, PREG_UNMATCHED_AS_NULL, PREG_OFFSET_CAPTURE | PREG_UNMATCHED_AS_NULL] as $f) {
        foreach ([1, 3, 6, 7, -1, -3, -6, -100, 100] as $o) {
            $m = 'before';
            $r = preg_match('/(?<l>[a-c])(\d)?(?<t>x)?/', 'a1xb2c', $m, $f, $o);
            show("flags $f, offset $o", $r, $m, preg_last_error_msg());
        }
        $r = preg_match('/(é)(x)?/u', 'aéé', $m, $f, 2);
        show("flags $f, offset inside a character", $r, $m, preg_last_error_msg());
        $r = preg_match('/(é)(x)?/u', 'aéé', $m, $f, 3);
        show("flags $f, offset at a character", $r, $m, preg_last_error_msg());
        $r = preg_match('/^b/', 'ab', $m, $f, 1);
        show("flags $f, ^ at an offset", $r, $m);
        $r = preg_match('/\Gb/', 'ab', $m, $f, 1);
        show("flags $f, \\G at an offset", $r, $m);
        $r = preg_match('/(?<=a)b/', 'ab', $m, $f, 1);
        show("flags $f, lookbehind before the offset", $r, $m);
        preg_match('/(?J)(?<n>a)|(?<n>b)/', 'b', $m, $f);
        show("flags $f, one name twice, the second matched", $m);
        preg_match('/(?J)(?<n>a)(?<n>b)?/', 'a', $m, $f);
        show("flags $f, one name twice, the first matched", $m);
        preg_match('/(?J)(?<n>a)(?<n>b)/', 'ab', $m, $f);
        show("flags $f, one name twice, both matched", $m);
    }
    try {
        preg_match('/a/', 'a', $m, 0, PHP_INT_MIN);
    } catch (\Throwable $e) {
        show('PHP_INT_MIN', get_class($e), $e->getMessage());
    }
    $bad = "a\xff" . str_repeat('b', 3);
    show('a match from an offset does not vouch for the subject', preg_match('/b/u', $bad, $m, 0, 2), preg_last_error_msg(), preg_match('/b/u', $bad, $m), preg_last_error_msg());
    // The next index after named groups, and writes to the pairs.
    preg_match('/(?<a>x)(?<b>y)/', 'xy', $m);
    $m[] = 'next';
    show('appended after named groups', $m, array_keys($m));
    preg_match('/(?<a>x)(?<b>y)?/', 'x', $m, PREG_OFFSET_CAPTURE);
    $m[0][] = 'third'; $m['a'][0] = 'changed'; $m[1][1] = new stdClass;
    show('pairs written to', $m);
    preg_match('/(\d)/', 'a1', $m, PREG_OFFSET_CAPTURE, 1);
    $copy = $m; $copy[1][1]++; $m[1][0] .= '!';
    show('pairs copied and written to', $m, $copy);
    // Long enough for the JIT.
    $sum = 0; $last = null;
    for ($i = 0; $i < 3000; $i++) {
        $s = "k$i=v$i;";
        if (preg_match('/(?<key>\w+)=(?<val>\w+)/', "skip;$s", $m, PREG_OFFSET_CAPTURE, 5)) { $sum += $m['val'][1] + strlen($m['key'][0]); $last = $m; }
        if (preg_match('/=(\w)(z)?/', $s, $m, 0, -4)) { $sum += ord($m[1]); }
    }
    show('offset loop', $sum, $last, $m);
}
function replace_args(): void {
    // preg_replace() of three operands that are not three plain strings.
    $p = '/b+/'; $r = '<$0>'; $s = 'abbbc';
    $rp = &$p; $rr = &$r; $rs = &$s;
    show('references', preg_replace($p, $r, $s), preg_replace($rp, $rr, $rs));
    show('other types', preg_replace('/1/', 2, 113), preg_replace('/\d/', true, 5.5));
    show('array subject', preg_replace('/a/', 'b', ['xa', 'k' => 'aa']));
    $o = new class { function __toString(): string { return 'a-a'; } };
    show('object operands', preg_replace('/a/', 'b', $o), preg_replace('/-/', $o, 'x-y'));
    $long = str_repeat('ab', 2000);
    show('long subject', strlen(preg_replace('/b/', 'ccc', $long)), md5(preg_replace('/a(b)/', '$1$1', $long)));
    show('bad pattern', @preg_replace('/(/', 'x', 'y'), preg_last_error_msg());
    show('bad utf-8', preg_replace('/./u', 'x', "\xff"), preg_last_error_msg(), preg_replace('/./u', 'x', 'é'), preg_last_error_msg());
    // Long enough for the JIT, with and without a match.
    $acc = ''; $n = 0;
    for ($i = 0; $i < 3000; $i++) {
        $acc = preg_replace('/x+$/', '', "v{$i}xx");
        $n += strlen(preg_replace('/q/', '', $acc));
    }
    show('replace loop', $acc, $n);
}
function shout(array $m): string { echo '[called with ', $m[0], ']'; return strtoupper($m[0]); }
class Shouter {
    static function stat(array $m): string { return '<' . $m[0] . '>'; }
    function inst(array $m): string { return '{' . $m[0] . '}'; }
    function __invoke(array $m): string { return '(' . $m[0] . ')'; }
}
function callbacks_without_a_match(): void {
    // preg_replace_callback() gives the subject back when nothing matches, but
    // only after the callback was found to be one.
    $s = 'plain text';
    $closure = function (array $m): string { echo '[closure called]'; return '!'; };
    $all = [
        'function name' => 'shout', 'other case' => 'SHOUT', 'leading backslash' => '\shout', 'builtin' => 'strrev',
        'closure' => $closure, 'first-class callable' => shout(...), 'first-class method' => Shouter::stat(...), 'arrow function' => fn ($m) => '?',
        'static method string' => 'Shouter::stat', 'static method pair' => ['Shouter', 'stat'],
        'object method' => [new Shouter, 'inst'], 'invokable' => new Shouter,
    ];
    foreach ($all as $label => $cb) {
        @preg_match('/(/', 'x');
        $before = preg_last_error();
        $r = preg_replace_callback('/[<>&]/', $cb, $s);
        show("no match, $label", $r, $r === $s, $before, preg_last_error());
        if (is_string($cb) && $cb === 'strrev') { continue; }
        show("match, $label", preg_replace_callback('/t/', is_string($cb) && strtolower(ltrim($cb, '\\')) === 'shout' ? 'shout' : $cb, $s));
    }
    foreach (['no_such_function', 'Shouter::nope', ['Shouter', 'nope'], 7, null, 'shout::x', ''] as $bad) {
        try {
            show('not a callback', preg_replace_callback('/[<>&]/', $bad, $s));
        } catch (\Throwable $e) {
            show('not a callback', get_class($e), $e->getMessage());
        }
    }
    // The other operands.
    show('count', preg_replace_callback('/[<>&]/', 'shout', $s, -1, $count), $count);
    show('limit', preg_replace_callback('/[<>&]/', 'shout', $s, 0), preg_replace_callback('/t/', 'shout', $s, 1));
    show('flags', preg_replace_callback('/[<>&]/', 'shout', $s, -1, $count, PREG_OFFSET_CAPTURE));
    show('subject kinds', preg_replace_callback('/x/', 'shout', 12), preg_replace_callback('/x/', 'shout', ['a', 'k' => 'b']), preg_replace_callback('/x/', 'shout', new Shouter instanceof Stringable ? 'n' : 'y'));
    show('pattern array', preg_replace_callback(['/x/', '/y/'], 'shout', $s));
    $rs = &$s; $rp = '/[<>&]/'; $ref = &$rp;
    show('references', preg_replace_callback($rp, 'shout', $rs));
    unset($rs, $ref);
    show('bad pattern', @preg_replace_callback('/(/', 'shout', $s), preg_last_error_msg());
    show('bad utf-8', preg_replace_callback('/x/u', 'shout', "\xff"), preg_last_error_msg(), preg_replace_callback('/x/u', 'shout', 'é'), preg_last_error_msg());
    show('empty match is a match', preg_replace_callback('/^/', fn ($m) => '>', $s), preg_replace_callback('/$/', 'shout', ''));
    // The subject comes back as it is, and the closure is released.
    $weak = WeakReference::create($closure);
    unset($closure, $all);
    show('closure released', $weak->get() === null);
    $made = 0;
    $out = preg_replace_callback('/[<>&]/', (function () use (&$made) { $made++; return fn ($m) => ''; })(), $s);
    show('operands are evaluated', $out, $made);
    // Long enough for the JIT: mostly without a match.
    $n = 0; $acc = '';
    for ($i = 0; $i < 3000; $i++) {
        $t = $i % 250 ? "item $i" : "<item $i>";
        $r = preg_replace_callback('/[<>&]/', fn ($m) => '#', $t);
        $n += strlen($r);
        if ($r !== $t) { $acc .= $r . ','; }
    }
    show('callback loop', $n, $acc);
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
with_offsets();
replace_args();
callbacks_without_a_match();
long_loops();
echo "done\n";
