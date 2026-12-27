<?php
// The code `main.php` runs, compiled once for all requests.

function dims(array $names, array $ints): array
{
    $a = $list = [];
    foreach ($names as $i => $n) {
        $a[$n] = $i;
        $list[] = $n;
    }
    foreach ($ints as $i => $k) {
        $a[$k] = -$i;
    }
    $sum = $hits = 0;
    foreach ([$names, $ints] as $keys) {
        foreach ($keys as $k) {
            $sum += $a[$k] + ($a[$k] ?? 1000);
            $hits += isset($a[$k]) + empty($a[$k]) + array_key_exists($k, $a);
        }
    }
    foreach ($names as $n) {
        // Another string of the same text, one that isn't there, integers.
        $m = strrev(strrev($n));
        $sum += $a[$m];
        $hits += isset($a[$n . 'x']) + isset($a[substr($n, 1)]) + array_key_exists($n . 'x', $a);
    }
    $hits += isset($a[7 << 40]) + isset($a['7']) + isset($a['21474836480']) + ($a[-1] ?? 0);
    $sum += $a['hhhhhhhhhhhhhhhhhhhhhhhh'] + $a['olloohnmjllhhhhhhhhhhhhh'] + $a[21474836480] + $a['21474836480'];
    [$first, , $third] = [$names[0], $names[1], $names[2]];
    ['olloohnmjllhhhhhhhhhhhhh' => $x, $first => $y, $third => $z] = $a;
    $b = $a;
    $b[$first] = 'other';
    $a['new'] = 1;
    return [$a, $sum, $hits, $x, $y, $z, $b, count($list), array_key_last($a)];
}

function in_place(array $names, array $ints): array
{
    $a = array_fill_keys($names, 1) + array_fill_keys($ints, 2);
    foreach ($names as $i => $n) {
        $a[$n] += $i;
        $a[$n]++;
        --$a[$n];
        $a[$n] .= 'x';
        $a[$n] ??= 'never';
    }
    foreach ($ints as $k) {
        $a[$k] *= 3;
        $a[$k]--;
        $a[$k] = [$k => $a[$k]];
        $a[$k][] = 'pushed';
        $a[$k]['sub']['hhhhhhhhhhhhhhhhhhhhhhhh'] = $k;
        $a[$k]['sub']['hhhhhhhhhhhhhhhhhhhhhhhh'] += 1;
    }
    $n = 0;
    foreach ($ints as $k) {
        $n += isset($a[$k]['sub']) + isset($a[$k]['hhhhhhhhhhhhhhhhhhhhhhhh']) + isset($a[$k][$k]) + isset($a[$k + 1]['sub']);
    }
    $a['hhhhhhhhhhhhhhhhhhhhhhhh'] = [];
    $a['hhhhhhhhhhhhhhhhhhhhhhhh'][] = 5;
    $a['olloohnmjllhhhhhhhhhhhhh'] .= 'y';
    $a[21474836480]['sub'] = null;
    // References in the table, seen through a copy of it too.
    $kept = &$a['nkmnljjonohihhhhhhhhhhhh'];
    foreach ($names as $i => $name) {
        if ($i % 3 == 0) {
            $r = &$a[$name];
            $r = "r$i";
            unset($r);
        }
    }
    $copy = $a;
    $a['nkmnljjonohihhhhhhhhhhhh'] = 'through';
    $kept .= ' the reference';
    return [$a, $n, $copy, $kept];
}

function to_empty(array $names, array $ints): array
{
    $a = array_fill_keys($names, 1);
    foreach ($ints as $k) {
        $a[$k] = $k;
    }
    // Holes, a copy that leaves them out, and appends after them.
    foreach ($names as $i => $n) {
        if ($i % 2) {
            unset($a[$n]);
        }
    }
    $b = $a;
    foreach ($names as $n) {
        $b[$n] = "again $n";
    }
    $left = [];
    while ($a) {
        $k = array_key_last($a);
        if (count($a) % 50 == 0) {
            $left[] = $k;
        }
        unset($a[$k]);
    }
    foreach ($names as $n) {
        $a[$n] = 1;
    }
    foreach ($names as $n) {
        unset($a[$n]);
    }
    $empty = count($a);
    $a[] = 'next';
    foreach (array_reverse($names) as $i => $n) {
        $a[$n] = $i;
    }
    return [$a, $b, $left, $empty];
}

class Literals
{
    const OWN = ['x' => MAP, 'olloohnmjllhhhhhhhhhhhhh' => [21474836480 => 'deep']] + MAP;
    public static $shared = MAP + INTS;
    public $each = INTS;
    public $names = self::OWN;
}

function literals(array $names, array $ints): array
{
    static $seen = MAP;
    static $calls = [];
    $sum = 0;
    foreach (array_slice($names, 0, 3) as $n) {
        $sum += MAP[$n] + ($calls[$n] ?? 0) + isset(Literals::OWN[$n]) + isset(Literals::OWN['x'][$n]);
        $calls[$n] = ($calls[$n] ?? 0) + 1;
        $seen[$n]++;
        Literals::$shared[$n] += 10;
    }
    foreach ($ints as $k) {
        $sum += (INTS[$k] ?? 1) + isset(Literals::$shared[$k]);
        Literals::$shared[$k] = ($calls[$k] ?? 0) + 1;
        $calls[$k] = $k;
    }
    $o = new Literals();
    $o->each[21474836480] = 'five';
    $o->each[$ints[9]] = ['here'];
    $o->names['olloohnmjllhhhhhhhhhhhhh'][21474836480] .= 'er';
    unset($o->names['hhhhhhhhhhhhhhhhhhhhhhhh']);
    return [$sum, $seen, $calls, Literals::$shared, $o->each, $o->names, new Literals()->names['olloohnmjllhhhhhhhhhhhhh'], MAP['nkmnljjonohihhhhhhhhhhhh']];
}

function builtins(array $names, array $ints): array
{
    $a = array_flip($names);
    $b = array_combine($ints, $names);
    $c = array_fill_keys(array_reverse($names), ['hhhhhhhhhhhhhhhhhhhhhhhh' => 1, 'n' => []]);
    $merged = array_merge($a, $b, ['hhhhhhhhhhhhhhhhhhhhhhhh' => 'merged'], $a);
    $rows = [];
    foreach ($names as $i => $n) {
        $rows[] = [$n => $i, 'id' => $n, 'v' => $i];
    }
    $popped = $a;
    $ends = [array_pop($popped), array_shift($popped), array_unshift($popped, 'front')];
    $spliced = $merged;
    $out = array_splice($spliced, 5, 20, ['in', 'between']);
    return [
        $merged, $a + $b, $b + $a, [...$a, ...$b, ...$a], array_replace($a, $b, [$names[1] => 'r']),
        array_merge_recursive($c, $c), array_replace_recursive($c, [$names[0] => ['n' => $a]], $c),
        array_intersect_key($a, $c), array_diff_key($a + $b, $b), array_intersect($a, [1, 2, 3]), array_diff_assoc($a, $merged),
        array_column($rows, null, 'id'), array_column($rows, 'v', 'id'), array_unique([...$names, ...$names]),
        array_count_values([...$names, ...$ints, ...$names]), array_change_key_case($a, CASE_UPPER),
        array_slice($merged, 3, 200, true), array_slice($merged, -100), array_reverse($merged, true), array_chunk($a, 70, true),
        array_keys($merged), array_values($merged), array_pad($a, 310, 0), array_keys($merged, 5), $popped, $ends, $spliced, $out,
        array_search($names[2], $b, true), in_array($names[1], $b), in_array('none', $b), in_array($names[1], $names, true),
        array_key_first($merged), array_is_list($b), array_sum($a), array_product(array_slice($a, 1, 5)), max($a), min($b),
    ];
}

class Callbacks
{
    public $seen = [];

    function each($x, $k = null)
    {
        $this->seen[$x] = ($this->seen[$x] ?? 0) + 1;
        return "$x";
    }

    static function keep($x, $k)
    {
        return $k !== 'olloohnmjllhhhhhhhhhhhhh' && $x !== 7;
    }
}

function callbacks(array $names, array $ints): array
{
    $a = array_flip($names) + array_flip($ints);
    $o = new Callbacks();
    $seen = [];
    $r = [
        array_map(fn($x) => $x + 1, $a),
        array_map(function ($n) use (&$seen, $a) {
            $seen[$n] = $a[$n];
            return $a[$n] * 2;
        }, $names),
        array_map([$o, 'each'], $a),
        array_map('strval', $a),
        array_map(null, $a, $names),
        array_filter($a, fn($x) => $x % 2 == 1),
        array_filter($a, 'Callbacks::keep', ARRAY_FILTER_USE_BOTH),
        array_filter($a, fn($k) => is_int($k), ARRAY_FILTER_USE_KEY),
        array_reduce($names, function ($all, $n) {
            $all[$n] = count($all);
            return $all;
        }, []),
        iterator_to_array((function () use ($a) {
            yield from $a;
            foreach ($a as $k => $x) {
                yield $k => [$k => $x];
            }
        })()),
        array_find_key($a, fn($x, $k) => $k === 'nkmnljjonohihhhhhhhhhhhh'),
        array_all($a, fn($x, $k) => is_int($x)),
    ];
    array_walk($a, function (&$x, $k, $by) use (&$a) {
        $x = [$k => $x + $by];
    }, 100);
    array_walk_recursive($a, function (&$x, $k) {
        $x = "$k=$x";
    });
    return [...$r, $o->seen, $seen, $a];
}

function sorts(array $names, array $ints): array
{
    $out = [];
    foreach (['ksort', 'krsort', 'asort', 'arsort', 'sort', 'natsort'] as $f) {
        $a = array_flip($names) + array_combine($ints, array_map(fn($k) => $k % 97, $ints));
        $f($a, ...($f == 'natsort' ? [] : [SORT_STRING]));
        $out[] = $a;
        foreach ($names as $n) {
            $a[$n] = isset($a[$n]);
        }
        $out[] = $a;
    }
    $a = array_flip($names);
    $looked = 0;
    // The callback reads the array that is being sorted.
    uasort($a, function ($x, $y) use (&$a, &$looked) {
        $looked += isset($a['hhhhhhhhhhhhhhhhhhhhhhhh']);
        return $y <=> $x;
    });
    $out[] = $a;
    uksort($a, fn($x, $y) => strcmp($x, $y));
    $out[] = $a;
    usort($a, fn($x, $y) => $x <=> $y);
    $out[] = $a;
    $two = ['hhhhhhhhhhhhhhhhhhhhhhhh' => 2, 'olloohnmjllhhhhhhhhhhhhh' => 1];
    asort($two);
    $two['nkmnljjonohihhhhhhhhhhhh'] = $two['hhhhhhhhhhhhhhhhhhhhhhhh'] + $two['olloohnmjllhhhhhhhhhhhhh'];
    $o = new ArrayObject(array_flip($names));
    $o->ksort();
    foreach ($names as $i => $n) {
        $o[$n] = $o[$n] + (isset($o[$n]) ? $i : 1000);
        if ($i % 5 == 0) {
            unset($o[$n]);
        }
    }
    $sum = 0;
    foreach ($o as $k => $x) {
        $sum += $x + ($o[$k] == $x);
    }
    return [...$out, $looked > 0, $two, $o->getArrayCopy(), $sum, count($o)];
}

function walks(array $names, array $ints): array
{
    $a = array_flip($names);
    $n = 0;
    foreach ($a as $k => &$x) {
        // The table grows, shrinks and is copied while it is walked.
        $x = [$k];
        if ($n < 100) {
            $a[$ints[$n % count($ints)]] = $n;
            $a["$k+"] = 1;
        }
        if ($n % 4 == 1) {
            unset($a[$k]);
        }
        if ($n++ == 50) {
            $copy = $a;
        }
        if ($n > 600) {
            break;
        }
    }
    unset($x);
    $order = [];
    foreach ($a as $k => $x) {
        $order[] = $k;
        if (count($order) % 3) {
            unset($a[$k]);
        }
    }
    reset($a);
    next($a);
    $second = key($a);
    end($a);
    prev($a);
    foreach (new ArrayIterator($a) as $k => $x) {
        $order[] = $k;
    }
    return [$a, $copy ?? null, $order, $n, $second, key($a), current($a)];
}

function rest(...$rest)
{
    return $rest;
}

function takes($olloohnmjllhhhhhhhhhhhhh = 'default', ...$rest)
{
    $rest['got'] = $olloohnmjllhhhhhhhhhhhhh;
    return $rest;
}

class Named
{
    public $made;

    function __construct(...$all)
    {
        $this->made = $all;
    }

    function __call($name, $arguments)
    {
        return [$name => $arguments];
    }

    static function __callStatic($name, $arguments)
    {
        return [$name => $arguments];
    }
}

function named_arguments(array $names): array
{
    $map = array_flip($names);
    $f = fn(...$all) => rest(...$all);
    $g = takes(...);
    $made = new Named(...$map);
    return [
        rest(...$map), call_user_func_array('rest', $map), takes(...$map), $f(...$map), $g(...$map),
        call_user_func_array($f, $map), $made->made, $made->{$names[2]}(...$map), Named::other(...$map),
        (new ReflectionFunction('takes'))->invokeArgs($map), array_map($g, $names),
    ];
}

#[AllowDynamicProperties]
class Dynamic
{
    public $declared = 1;
}

class Magic
{
    private $all = [];

    function __get($n)
    {
        return $this->all[$n] ?? null;
    }

    function __set($n, $x)
    {
        $this->all[$n] = $x;
    }

    function __isset($n)
    {
        return isset($this->all[$n]);
    }

    function __unset($n)
    {
        unset($this->all[$n]);
    }
}

function objects(array $names): array
{
    $out = [];
    foreach ([new stdClass(), new Dynamic(), new Magic()] as $o) {
        $sum = 0;
        foreach ($names as $i => $n) {
            $o->$n = $i;
            // Sites with the name in the code, before and after it moved.
            $sum += ($o->hhhhhhhhhhhhhhhhhhhhhhhh ?? 0) + isset($o->olloohnmjllhhhhhhhhhhhhh) + isset($o->nkmnljjonohihhhhhhhhhhhh);
            if ($i > 2) {
                $o->hhhhhhhhhhhhhhhhhhhhhhhh += 1;
                $o->olloohnmjllhhhhhhhhhhhhh = "b$i";
            }
        }
        foreach ($names as $i => $n) {
            $sum += isset($o->$n) + (int) empty($o->$n) + property_exists($o, $n);
            if ($i % 3 == 1) {
                unset($o->$n);
            }
        }
        $o->nkmnljjonohihhhhhhhhhhhh .= 'c';
        $o->olloohnmjllhhhhhhhhhhhhh = [];
        if (!$o instanceof Magic) {
            $o->olloohnmjllhhhhhhhhhhhhh[] = 'again';
        }
        $copy = clone $o;
        $copy->hhhhhhhhhhhhhhhhhhhhhhhh = 'copy';
        $walked = [];
        foreach ($o as $k => $x) {
            $walked[] = $k;
        }
        array_push($out, $sum, (array) $o, get_object_vars($copy), $walked, $o->hhhhhhhhhhhhhhhhhhhhhhhh, $o->olloohnmjllhhhhhhhhhhhhh, $o == $copy);
    }
    $o = (object) array_flip($names);
    $o->hhhhhhhhhhhhhhhhhhhhhhhh .= 'one';
    $back = (array) $o;
    $back['hhhhhhhhhhhhhhhhhhhhhhhh'] .= 'two';
    return [...$out, get_object_vars($o), $back];
}

class Shared
{
    static $map = [];
    static $made;

    static function put($k, $x)
    {
        self::$map[$k] ??= [];
        static::$map[$k][] = $x;
        self::$made->{$k} = isset(self::$map[$k]);
        return count(self::$map);
    }
}

function statics(array $names, array $ints): array
{
    static $counts = [];
    Shared::$made ??= new stdClass();
    $n = 0;
    foreach ([...$names, ...$ints] as $k) {
        $counts[$k] = ($counts[$k] ?? 0) + 1;
        $n += Shared::put($k, $counts[$k]);
    }
    return [$counts, Shared::$map, (array) Shared::$made, $n, Shared::$map['hhhhhhhhhhhhhhhhhhhhhhhh'], Shared::$map[21474836480]];
}

function symbols(array $names): array
{
    global $hhhhhhhhhhhhhhhhhhhhhhhh;
    foreach ($names as $i => $n) {
        $$n = $i;
        $GLOBALS["g$n"] = $i;
    }
    $sum = $hhhhhhhhhhhhhhhhhhhhhhhh + $olloohnmjllhhhhhhhhhhhhh + $nkmnljjonohihhhhhhhhhhhh;
    $olloohnmjllhhhhhhhhhhhhh = 'set';
    unset($nkmnljjonohihhhhhhhhhhhh);
    $all = get_defined_vars();
    $more = (function () use ($names) {
        $n = extract(array_flip($names), EXTR_PREFIX_ALL, 'p');
        return [$n, compact(array_map(fn($n) => "p_$n", $names)), $p_olloohnmjllhhhhhhhhhhhhh];
    })();
    foreach ($names as $n) {
        $sum += $GLOBALS["g$n"];
        unset($GLOBALS["g$n"]);
    }
    $global = $GLOBALS['hhhhhhhhhhhhhhhhhhhhhhhh'];
    unset($GLOBALS['hhhhhhhhhhhhhhhhhhhhhhhh']);
    return [$sum, $all, ...$more, $global, isset($GLOBALS['ghhhhhhhhhhhhhhhhhhhhhhhh'])];
}

function texts(array $names, array $ints): array
{
    $a = array_flip($names) + array_flip($ints);
    $json = json_encode($a);
    parse_str(http_build_query($a), $query);
    return [
        md5($json), json_decode($json, true), (array) json_decode($json), unserialize(serialize($a)),
        unserialize(serialize((object) $a)) == (object) $a, eval('return ' . var_export($a, true) . ';'), $query,
        md5(print_r($a, true)), $a == array_reverse($a, true), $a === array_reverse($a, true),
        strlen(strtr(implode(' ', $names), array_combine($names, array_map('strrev', $names)))),
        array_diff_key($a, json_decode($json, true)),
    ];
}

function cycles(array $names, array $ints): array
{
    gc_collect_cycles();
    $a = [];
    foreach ($names as $i => $n) {
        $o = new stdClass();
        $o->$n = $o;
        $a[$n] = $o;
        $a[$ints[$i]] = [$n => $o];
    }
    $a['all'] = &$a;
    $kept = $a['olloohnmjllhhhhhhhhhhhhh'];
    unset($o);
    $before = gc_collect_cycles();
    unset($a);
    return [$before, gc_collect_cycles(), (array) $kept === ['olloohnmjllhhhhhhhhhhhhh' => $kept]];
}
