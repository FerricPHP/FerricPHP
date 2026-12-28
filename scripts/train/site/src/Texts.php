<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

/** The string and array functions, by the chapters of the manual. */
final class Texts
{
    private const TEXT = "The quick brown fox, Jumps over: the lazy dog; \"Zoë\" isn't 42 & <b>bold</b>!\n";

    public function show(Request $request): Response
    {
        $results = [];
        foreach (['strings', 'encodings', 'multibyte', 'patterns', 'arrays', 'callbacks', 'sorting', 'numbers', 'variables'] as $part) {
            $results[$part] = md5(serialize($this->$part($request->integer('n', 3))));
        }
        return Response::json($results);
    }

    private function strings(int $n): array
    {
        $s = self::TEXT;
        $words = explode(' ', trim($s));
        return [
            strtoupper($s), strtolower($s), ucfirst('abc'), lcfirst('ABC'), ucwords('one two-three', ' -'), strrev($s), str_pad('x', 9, '-=', STR_PAD_BOTH), str_repeat('ab', $n),
            substr($s, 4, 5), substr($s, -8), substr_count($s, 'o'), substr_replace($s, 'slow', 4, 5), strpos($s, 'fox'), stripos($s, 'JUMPS'), strrpos($s, 'o'), strstr($s, 'over'), strrchr($s, ' '),
            trim("  x \n"), ltrim('0012', '0'), rtrim('1.500', '0'), chop("line\n"), nl2br("a\nb"), wordwrap($s, 20, "\n", true), chunk_split('abcdefgh', 3, '.'), str_split('abcdefgh', 3),
            strcmp('a', 'b'), strcasecmp('HELLO', 'hello'), strncmp('abcd', 'abef', 2), strncasecmp('ABcd', 'abEF', 2), strnatcmp('img12', 'img10'), similar_text('World', 'Word', $percent), $percent, levenshtein('kitten', 'sitting'), soundex('Robert'),
            str_contains($s, 'dog'), str_starts_with($s, 'The'), str_ends_with($s, "\n"), strtr($s, 'abc', 'xyz'), strtr($s, ['quick' => 'slow', 'lazy' => 'awake']), str_replace(['a', 'e'], ['4', '3'], $s, $count), $count, str_ireplace('THE', 'a', $s),
            sprintf('%05d|%-8s|%08.3f|%x|%X|%o|%b|%c|%e|%%|%+d|%2$s|%u', 42, 'left', 3.14159, 255, 255, 8, 5, 65, 12345.678, 7, 3), vsprintf('%04d-%02d', [2026, 7]), number_format(1234567.891, 2), number_format(1234.5, 1, ',', '.'), implode(',', $words),
            sscanf('age: 25 name: Bob', 'age: %d name: %s'), count_chars('abca', 3), ucwords(strtolower('SOME TITLE HERE')), addslashes("a'b\"c"), stripslashes("a\\'b"), quotemeta('1+1=2?'), nl2br($s, false), lcfirst(implode('', array_map(ucfirst(...), ['some', 'name']))), strspn('42 apples', '0123456789'), strcspn('hello', 'l'), ctype_digit('123'), ctype_alpha('abC'), ctype_space(" \n"), ctype_upper('AB'), ctype_alnum('a1'), ctype_punct('*&'), ctype_xdigit('ff0'), "{$words[0]} and {$words[$n]}", <<<TEXT
                Dear {$words[1]},
                  $words[2] is $n.
                TEXT,
        ];
    }

    private function encodings(int $n): array
    {
        $s = self::TEXT;
        $packed = pack('nvc3N', 0x1234, 0x5678, 65, 66, 67, $n);
        return [
            htmlspecialchars($s), htmlspecialchars_decode('&lt;b&gt; &amp;amp;'), htmlentities($s, ENT_QUOTES, 'UTF-8'), html_entity_decode('&eacute;&hellip;&#39;&#x41;&euro;'), strip_tags($s, '<b>'), strip_tags('<p>a<br/>b</p><!-- c -->'),
            urlencode($s), rawurlencode($s), urldecode('a%20b+c'), http_build_query(['a' => 1, 'b' => [1, 2], 'c' => ['x' => 'y z']]), parse_url('https://user:pw@example.org:8080/p/a?q=1#top'), base64_encode($s), base64_decode('SGVsbG8='), bin2hex('abc'), hex2bin('616263'), dechex(255), hexdec('ff'), bindec('101'), octdec('17'), base_convert('zz', 36, 2),
            md5($s), sha1($s), crc32($s), hash('sha256', $s), hash('xxh128', $s), hash_hmac('sha256', $s, 'key'), substr(password_hash('x', PASSWORD_BCRYPT, ['cost' => 4]), 0, 7), strlen(uniqid('', true)), strlen(random_bytes(8)), random_int(1, 1), quoted_printable_encode("ü=\n"), convert_uuencode('test'), str_rot13('Hello'), bin2hex($packed), unpack('nbig/vsmall/c3letters/Nn', $packed), gzuncompress(gzcompress($s)), gzinflate(gzdeflate($s, 9)), strlen(gzencode($s)), iconv('UTF-8', 'ISO-8859-1//TRANSLIT', 'Zoë'), serialize([1, 1.5, true, null, 'x' => ['y' => new \ArrayObject([1])]]), unserialize('a:2:{i:0;s:1:"a";s:1:"k";d:0.5;}'), escapeshellarg("it's"), long2ip(ip2long('192.168.1.10')), nl2br(e($s)),
        ];
    }

    private function multibyte(int $n): array
    {
        $s = 'Zoë mag Äpfel, 日本語 und naïve Cafés – «ja»';
        return [
            mb_strlen($s), mb_substr($s, 4, 9), mb_substr($s, -5, null, 'UTF-8'), mb_strpos($s, 'mag'), mb_stripos($s, 'ÄPFEL'), mb_strrpos($s, 'é'), mb_strtoupper($s), mb_strtolower($s), mb_convert_case($s, MB_CASE_TITLE), mb_str_split('日本語'), mb_strwidth('日本語'), mb_strimwidth($s, 0, 12, '…'), mb_substr_count($s, 'a'), mb_check_encoding($s, 'UTF-8'),
            mb_detect_encoding($s, ['ASCII', 'UTF-8', 'ISO-8859-1'], true), mb_convert_encoding($s, 'UTF-16LE', 'UTF-8') !== $s, mb_convert_encoding("Zo\xEB", 'UTF-8', 'ISO-8859-1'), mb_internal_encoding(), mb_ord('語'), mb_chr(8364), mb_encode_mimeheader('Grüße'), mb_str_pad('ä', 5, '*'), mb_trim(' ä '), mb_ucfirst('ärger'), mb_scrub("a\xFFb"), preg_match('/\p{Lu}\p{L}+/u', $s, $m), $m, preg_split('//u', '日本', -1, PREG_SPLIT_NO_EMPTY),
        ];
    }

    private function patterns(int $n): array
    {
        $s = self::TEXT;
        $log = "2026-01-02 12:30:01 [error] disk: full (95%)\n2026-01-03 08:00:59 [info] user=ada ip=10.0.0.$n\n2026-02-10 23:59:00 [warn] slow query 1.25s\n";
        preg_match('/(\w+)\s(?<colour>brown)\s(\w+)/', $s, $named);
        preg_match_all('/^(\d{4})-(\d\d)-(\d\d) ([\d:]+) \[(\w+)\] (.*)$/m', $log, $lines, PREG_SET_ORDER);
        preg_match_all('/\b[a-z]{4,}\b/i', $s, $long, PREG_OFFSET_CAPTURE);
        return [
            $named, $lines, $long, preg_match('/^\s*$/', ''), preg_match('/(a)?(b)/', 'b', $m, PREG_UNMATCHED_AS_NULL), $m, preg_replace('/\s+/', ' ', "a  b \n c"), preg_replace('/(\w+) (\w+)/', '$2 ${1}', 'hello world', 1, $count), $count,
            preg_replace_callback('/\d+/', static fn (array $m): string => (string) ($m[0] * 2), 'a1 b22 c333'), preg_replace_callback_array(['/a/' => fn () => 'b', '/b/' => fn () => 'c'], 'aabb'), preg_split('/[\s,;:]+/', $s, -1, PREG_SPLIT_NO_EMPTY), preg_quote('a.b*c?[d]'), preg_grep('/^\d+$/', ['1', 'a', '22']), preg_last_error_msg(),
            preg_match('/^(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)(?:\.(?!$)|$)){4}$/', '192.168.1.1'), preg_match('/^(?=.*\d)(?=.*[a-z]).{4,}$/', 'abc1'), preg_replace('~/\*.*?\*/~s', '', 'a /* b */ c'), preg_match('/(["\'])(.*?)\1/', $s, $quoted), $quoted, preg_replace('/(?<=\d)(?=(\d{3})+$)/', ',', '1234567'), preg_replace('/([a-z])([A-Z])/', '$1_$2', 'someCamelCase'), preg_match('/^[^@\s]+@[^@\s]+\.[a-z]{2,}$/i', 'ada@example.org'),
        ];
    }

    private function arrays(int $n): array
    {
        $a = ['x' => 1, 'y' => 2, 'z' => 3];
        $l = [5, 3, 8, 1, 9, 2];
        $rows = [['id' => 3, 'name' => 'c'], ['id' => 1, 'name' => 'a'], ['id' => 2, 'name' => 'b']];
        $stack = $l;
        array_push($stack, 7, 8);
        $popped = array_pop($stack);
        array_unshift($stack, 0);
        $shifted = array_shift($stack);
        $removed = array_splice($stack, 1, 2, ['new', 'er', 'est']);
        [$first, , $third] = $l;
        ['x' => $x, 'z' => $z] = $a;
        [$x, $z] = [$z, $x];
        array_walk($a, function (int &$v, string $k, string $suffix): void { $v = "$k$v$suffix"; }, '!');
        $deep = ['a' => ['b' => ['c' => 1]], 'd' => [1, 2]];
        array_walk_recursive($deep, function (mixed &$v): void { $v++; });
        return [
            $popped, $shifted, $removed, $stack, $first, $third, $x, $z, $a, $deep, array_keys($a), array_values($a), array_keys([1, 2, 1], 1), array_flip(['a', 'b']), array_fill(5, 3, 'x'), array_fill_keys(['a', 'b'], 0), array_pad([1], 3, 0), array_pad([1], -3, 0), range('a', 'e'), range(0, 1, 0.25), range(10, 0, -5), array_combine(['a', 'b'], [1, 2]), array_merge($a, ['x' => 9], $l), array_merge_recursive(['a' => [1]], ['a' => [2], 'b' => 3]), array_replace([1, 2], [1 => 'b', 3 => 'd']), array_replace_recursive(['a' => [1, 2]], ['a' => [1 => 'x']]), $a + ['w' => 0], [...$l, ...[1, 2]], [...$a, 'x' => 0],
            array_slice($l, 1, 3), array_slice($a, 1, 2, true), array_slice($l, -2), array_chunk($l, 4), array_chunk($a, 2, true), array_diff($l, [1, 2]), array_diff_key($a, ['x' => 0]), array_diff_assoc(['a' => 1, 0 => 2], ['a' => 1]), array_intersect($l, [1, 9, 10]), array_intersect_key($a, ['x' => 0, 'q' => 0]), array_intersect_assoc(['a' => 1], ['a' => 1]), array_unique([1, '1', 2, 2.0, 'a', 'A']), array_reverse($l), array_reverse($a, true), array_sum($l), array_product([2, 3, 4]), array_count_values(['a', 'b', 'a']), array_column($rows, 'name', 'id'), array_column($rows, null, 'id'), in_array('8', $l), in_array(8, $l, true), array_search(8, $l, true), array_key_first($a), array_key_last($a), array_is_list($l), count($deep, COUNT_RECURSIVE), min($l), max(1, 2.5, 2), max('apple', 'pear'), compact('first', 'third'), array_rand([1 => 'a'], 1), current($l), next($l), key($l), end($l), reset($l), array_change_key_case(['Ab' => 1], CASE_UPPER), array_find($l, fn (int $v): bool => $v > 5), array_any($l, fn (int $v): bool => $v > 8), array_all($l, fn (int $v): bool => $v > 0), iterator_to_array(new \ArrayIterator($a)), implode(',', array_map(null, [1, 2], [3, 4])[0]),
        ];
    }

    private function callbacks(int $n): array
    {
        $l = [1, 2, 3, 4, 5, 6];
        $times = fn (int $by): \Closure => fn (int $x): int => $x * $by;
        $compose = static fn (callable ...$all): \Closure => static fn (mixed $x): mixed => array_reduce($all, static fn (mixed $x, callable $f): mixed => $f($x), $x);
        $counter = function (): int { static $calls = 0; return ++$calls; };
        $bound = \Closure::bind(fn (): string => $this->title, new Article(1, 'bound', '', new \DateTimeImmutable('@0')), Article::class);
        $counter();
        return [
            array_map(fn (int $x): int => $x ** 2, $l), array_map('strval', $l), array_map([$this, 'double'], $l), array_map(self::class . '::triple', $l), array_map($this->double(...), $l), array_map(self::triple(...), $l), array_map($times($n), $l), array_map(fn (int $a, int $b): int => $a + $b, $l, array_reverse($l)), array_map(null, $l, $l), array_map(fn ($v) => $v, ['k' => 1]),
            array_filter($l, fn (int $x): bool => $x % 2 === 0), array_filter([0, 1, '', null, 'a', []]), array_filter(['a' => 1, 'b' => 2], fn (string $k): bool => $k === 'b', ARRAY_FILTER_USE_KEY), array_filter(['a' => 1, 'b' => 2], fn (int $v, string $k): bool => $v > 1 && $k !== '', ARRAY_FILTER_USE_BOTH), array_reduce($l, fn (int $c, int $x): int => $c + $x, 0), $compose('trim', 'strrev', ucfirst(...), fn (string $s): string => "$s!")('  abc '), $counter(), $bound(), is_callable([$this, 'double']), is_callable('no_such'), array_udiff([1, 5], [5], fn (int $a, int $b): int => $a <=> $b), array_uintersect(['A', 'b'], ['a'], 'strcasecmp'), array_diff_ukey(['a' => 1], ['A' => 1], 'strcasecmp'), call_user_func_array([$this, 'named'], ['b' => 2, 'a' => 1]), $this->named(b: 5, a: 4), iterator_count(new \ArrayIterator($l)), (new class { public function __invoke(int $x): int { return $x + 1; } })(4),
        ];
    }

    public function double(int $x): int
    {
        return $x * 2;
    }

    public static function triple(int $x): int
    {
        return $x * 3;
    }

    private function named(int $a, int $b = 0, int ...$rest): string
    {
        return "$a-$b-" . count($rest);
    }

    private function sorting(int $n): array
    {
        $out = [];
        $mixed = ['banana' => 3, 'apple' => 10, 'cherry' => 1, 'Date' => 7, 'elder10' => 2, 'elder9' => 2];
        foreach (['sort', 'rsort', 'asort', 'arsort', 'ksort', 'krsort', 'natsort', 'natcasesort'] as $function) {
            $copy = $mixed;
            $function($copy);
            $out[$function] = $copy;
            $names = array_keys($mixed);
            $function($names);
            $out[] = $names;
        }
        sort($names, SORT_STRING | SORT_FLAG_CASE);
        ksort($mixed, SORT_NATURAL);
        $people = [];
        for ($i = 0; $i < 40; $i++) {
            $people[] = ['name' => chr(97 + $i * 7 % 26) . $i, 'age' => $i * 13 % 50, 'score' => $i * 7 % 10 / 3];
        }
        usort($people, fn (array $a, array $b): int => [$a['age'], $a['name']] <=> [$b['age'], $b['name']]);
        uasort($people, static fn (array $a, array $b): int => strcmp($a['name'], $b['name']));
        uksort($people, fn (int $a, int $b): int => $b - $a);
        usort($people, compare_by('-score', 'name'));
        $numbers = array_map(fn (int $i): float => sin($i) * 100, range(1, 30));
        sort($numbers);
        rsort($numbers, SORT_NUMERIC);
        $heap = new \SplMinHeap();
        $queue = new \SplPriorityQueue();
        foreach ($people as $i => $person) {
            $heap->insert($person['age']);
            $queue->insert($person['name'], $person['score']);
        }
        return [$out, $names, $mixed, $people, array_map(intval(...), $numbers), $heap->extract(), $heap->top(), $queue->extract(), count($queue)];
    }

    private function numbers(int $n): array
    {
        $f = $n / 7;
        return [
            abs(-5), ceil(4.2), floor(-4.2), round(3.14159, 3), round(1234.5, -2), sqrt(16), pow(2, 10), 2 ** -1, fmod(10, 3), intdiv(17, 5), 17 % 5, -17 % 5, pi(), M_E, exp(1), log(100, 10), log10(1000), log(8, 2), sin($f), cos($f), tan($f), atan2(1, 2), hypot(3, 4), deg2rad(180), is_nan(NAN), is_infinite(INF), max($f, 1), min($f, 1), mt_srand(42), mt_rand(1, 100), mt_rand(), rand(5, 5), mt_getrandmax(), 0.1 + 0.2 == 0.3, abs(0.1 + 0.2 - 0.3) < PHP_FLOAT_EPSILON, PHP_INT_MAX + 1, 0b101 | 0x0F, 5 & 3, 5 ^ 3, ~5, 1 << 4, 256 >> 2, 1_000_000, '5' + '5.5', '1e3' * 1, 7 <=> 7.0, (int) '12abc', (int) 12.9, (float) '1.5', is_numeric('1e5'), is_numeric('abc'), intval('0x1A', 16), intval('012', 0), floatval('1.5kg'), number_format(0.5), array_sum([0.1, 0.2]), bcadd('1.234', '5', 4), bcmul('2', '3.5', 2), filter_var('12', FILTER_VALIDATE_INT, ['options' => ['min_range' => 1, 'max_range' => 20]]), filter_var('yes', FILTER_VALIDATE_BOOLEAN), filter_var('1.5', FILTER_VALIDATE_FLOAT), filter_var('http://example.org', FILTER_VALIDATE_URL), filter_var('10.0.0.1', FILTER_VALIDATE_IP, FILTER_FLAG_IPV4),
        ];
    }

    private function variables(int $n): array
    {
        $o = new \stdClass();
        $o->a = 1;
        $o->{'b c'} = [1, 'x' => null];
        ob_start();
        var_dump([1, 1.5, 'a', true, null, $o]);
        print_r($o);
        echo var_export(['a' => 1, 'o' => $o, 'f' => 1.0, 'n' => null], true);
        $text = ob_get_clean();
        $copy = clone $o;
        $copy->a = 2;
        settype($n, 'string');
        return [strlen($text), gettype($n), get_debug_type($o), get_object_vars($copy), (array) $o, (object) ['x' => 1], $o == $copy, $o != $copy, isset($o->a, $o->none), property_exists($o, 'a'), is_scalar(1), is_iterable([1]), is_countable([]), boolval('0'), spl_object_id($o) > 0, get_class($this), get_parent_class($this), method_exists($this, 'double'), get_class_methods(Token::class), function_exists('slug'), class_implements(Config::class), is_a($o, 'stdClass'), is_subclass_of(NotFound::class, \Exception::class), constant('PHP_VERSION_ID') > 80000, defined('TRAIN_START'), PHP_EOL, php_sapi_name() !== '', ini_get('memory_limit') !== false, version_compare(PHP_VERSION, '8.0', '>='), getenv('PATH') !== false, sys_get_temp_dir() !== ''];
    }
}
