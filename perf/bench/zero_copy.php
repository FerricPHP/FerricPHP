<?php
// The operations of candidates #8-#27 of zero_copy_with_tests_perf_todo.md,
// one short loop each. Prints "candidate name nanoseconds-per-iteration", the
// fastest of ROUNDS; zero_copy.py runs it with both binaries and compares.
//
// usage: php zero_copy.php [<regex on the name>]

const ROUNDS = 5;
const TARGET_NS = 20_000_000;
$only = $argv[1] ?? '';
$bench = [];
$b = function (int $n, string $name, Closure $f, string ...$needs) use (&$bench, $only) {
    foreach ($needs as $x) {
        if (!function_exists($x) && !class_exists($x)) {
            return;
        }
    }
    if ($only === '' || preg_match("~$only~", "#$n $name")) {
        $bench[] = [$n, $name, $f];
    }
};

$words = [];
for ($i = 0; $i < 200; $i++) {
    $words[] = 'word_' . md5((string) $i);
}
$ints = range(1, 200);
$text = str_repeat('The quick brown fox jumps over the lazy dog. ', 40);
$html = str_repeat('<p class="a">Tom & Jerry\'s "show"</p> plain text without anything special in it ', 20);
$utf = str_repeat('Zażółć gęślą jaźń, naïve café – ', 30);
$rows = [];
for ($i = 0; $i < 50; $i++) {
    $rows[] = ['id' => $i, 'name' => "name $i", 'price' => $i * 1.5, 'tags' => ['a', 'b', "t$i"], 'ok' => true];
}

$b(8, 'in_array string', function ($n) use ($words) { $x = $words[150]; while ($n--) { in_array($x, $words, true); } });
$b(8, 'in_array int loose', function ($n) use ($ints) { while ($n--) { in_array(150, $ints); } });
$b(8, 'array_search string', function ($n) use ($words) { $x = $words[150]; while ($n--) { array_search($x, $words); } });
$b(9, 'json_encode rows', function ($n) use ($rows) { while ($n--) { json_encode($rows); } });
$b(9, 'json_encode text', function ($n) use ($text) { while ($n--) { json_encode($text); } });
$b(10, 'htmlspecialchars markup', function ($n) use ($html) { while ($n--) { htmlspecialchars($html); } });
$b(10, 'htmlspecialchars plain', function ($n) use ($text) { while ($n--) { htmlspecialchars($text); } });
$b(10, 'html_entity_decode', function ($n) use ($html) { $s = htmlspecialchars($html); while ($n--) { html_entity_decode($s); } });
$b(11, 'sprintf %s %d', function ($n) { while ($n--) { sprintf('<li id="%d" class="%s">%s</li>', $n, 'item', 'some text'); } });
$b(11, 'sprintf %05.2f', function ($n) { while ($n--) { sprintf('%05.2f %1$s', $n / 7); } });
$b(11, 'number_format', function ($n) { while ($n--) { number_format($n * 1234.567, 2); } });
$b(11, 'interpolation', function ($n) { $a = 'alpha'; $c = 'a somewhat longer string'; while ($n--) { $s = "x $a y $n z $c"; } });
$b(12, 'serialize rows', function ($n) use ($rows) { while ($n--) { serialize($rows); } });
$b(12, 'unserialize rows', function ($n) use ($rows) { $s = serialize($rows); while ($n--) { unserialize($s); } });
$b(13, 'mb_check_encoding', function ($n) use ($utf) { while ($n--) { mb_check_encoding($utf . $n, 'UTF-8'); } }, 'mb_strlen');
$b(13, 'mb_strtolower ascii', function ($n) use ($text) { while ($n--) { mb_strtolower($text); } }, 'mb_strlen');
$b(13, 'mb_strtolower utf8', function ($n) use ($utf) { while ($n--) { mb_strtolower($utf); } }, 'mb_strlen');
$b(13, 'mb_substr', function ($n) use ($utf) { while ($n--) { mb_substr($utf, 100, 50); } }, 'mb_strlen');
$b(13, 'mb_strlen', function ($n) use ($utf) { while ($n--) { mb_strlen($utf); } }, 'mb_strlen');
$b(14, 'ob_start echo get_clean', function ($n) { while ($n--) { ob_start(); echo 'one', $n, 'two three four'; ob_get_clean(); } });
$b(15, 'str_replace', function ($n) use ($text) { while ($n--) { str_replace('fox', 'cat', $text); } });
$b(15, 'str_replace array', function ($n) use ($text) { while ($n--) { str_replace(['fox', 'dog', 'zebra'], ['cat', 'cow', 'x'], $text); } });
$b(15, 'strtr pairs', function ($n) use ($text) { while ($n--) { strtr($text, ['fox' => 'cat', 'lazy' => 'busy']); } });
$b(15, 'strcspn', function ($n) use ($text) { while ($n--) { strcspn($text, '<>&"'); } });
$b(15, 'wordwrap', function ($n) use ($text) { while ($n--) { wordwrap($text, 60, "\n", true); } });
$b(15, 'parse_url', function ($n) { while ($n--) { parse_url('https://user:pw@example.com:8080/a/b.php?x=1&y=2#frag'); } });
$b(15, 'strip_tags', function ($n) use ($html) { while ($n--) { strip_tags($html); } });
$b(16, 'array_filter', function ($n) use ($ints) { while ($n--) { array_filter($ints); } });
$b(16, 'array_unique strings', function ($n) use ($words) { while ($n--) { array_unique($words); } });
$b(16, 'array_merge', function ($n) use ($rows, $words) { while ($n--) { array_merge($rows[1], $rows[2], $words); } });
$b(16, 'array_count_values', function ($n) use ($words) { while ($n--) { array_count_values($words); } });
$b(16, 'sort strings', function ($n) use ($words) { while ($n--) { $w = $words; sort($w); } });
$b(17, 'date', function ($n) { while ($n--) { date('Y-m-d H:i:s', 1_700_000_000 + $n); } });
$b(17, 'DateTime format', function ($n) { $d = new DateTimeImmutable('2024-05-06 07:08:09 UTC'); while ($n--) { $d->format('D, d M Y H:i:s'); } });
$b(17, 'new DateTime iso', function ($n) { while ($n--) { new DateTimeImmutable('2024-05-06 07:08:09'); } });
$b(17, 'createFromFormat', function ($n) { while ($n--) { DateTimeImmutable::createFromFormat('Y-m-d H:i:s', '2024-05-06 07:08:09'); } });
$b(18, 'hash sha256', function ($n) use ($text) { while ($n--) { hash('sha256', $text); } });
$b(18, 'hash_hmac sha1 short', function ($n) { while ($n--) { hash_hmac('sha1', 'message', 'key'); } });
$b(18, 'md5 short', function ($n) { while ($n--) { md5('a short string'); } });
$b(18, 'sha1', function ($n) use ($text) { while ($n--) { sha1($text); } });
$b(19, 'normalizer_normalize', function ($n) use ($utf) { while ($n--) { normalizer_normalize($utf); } }, 'normalizer_normalize');
$b(19, 'grapheme_strlen', function ($n) use ($utf) { while ($n--) { grapheme_strlen($utf); } }, 'grapheme_strlen');
$b(20, 'parse_str', function ($n) { while ($n--) { parse_str('a=1&b[]=2&b[]=3&c[x]=y%20z&action=edit&title=Main+Page', $r); } });
$b(21, 'SplStack push pop', function ($n) { $s = new SplStack; while ($n--) { $s->push($n); $s->push($n); $s->pop(); $s->pop(); } });
$b(21, 'SplQueue', function ($n) { $s = new SplQueue; while ($n--) { $s->enqueue($n); $s->dequeue(); } });
$b(21, 'SplFileInfo string', function ($n) { $f = new SplFileInfo('/a/path/to/file.txt'); while ($n--) { (string) $f; } });
$b(22, 'token_get_all', function ($n) { $c = file_get_contents(__FILE__); while ($n--) { token_get_all($c); } }, 'token_get_all');
$b(22, 'eval', function ($n) { while ($n--) { eval('$x = 1 + 2; $y = "a$x"; return strlen($y);'); } });
$b(23, 'gzdeflate', function ($n) use ($html) { while ($n--) { gzdeflate($html); } }, 'gzdeflate');
$b(23, 'gzinflate', function ($n) use ($html) { $z = gzdeflate($html); while ($n--) { gzinflate($z); } }, 'gzdeflate');
// (The test database of CLAUDE.md, "Test services"; left out without it.)
$db = null;
if (class_exists('mysqli')) {
    mysqli_report(MYSQLI_REPORT_OFF);
    $db = @new mysqli('127.0.0.1', 'phptest', 'phptest', 'test');
}
if ($db && !$db->connect_errno) {
    $sql = 'SELECT seq AS id, CONCAT("name ", seq) AS name, seq * 1.5 AS price, "some longer text column" AS body FROM seq_1_to_200';
    $b(24, 'mysqli fetch_assoc', function ($n) use ($db, $sql) { while ($n--) { $r = $db->query($sql); while ($r->fetch_assoc()); } });
    $b(24, 'mysqli fetch_object', function ($n) use ($db, $sql) { while ($n--) { $r = $db->query($sql); while ($r->fetch_object()); } });
    $b(24, 'mysqli fetch_all', function ($n) use ($db, $sql) { while ($n--) { $db->query($sql)->fetch_all(MYSQLI_ASSOC); } });
}
$b(25, 'is_file file_exists', function ($n) { while ($n--) { is_file(__FILE__); file_exists(__DIR__); clearstatcache(); } });
$b(25, 'realpath', function ($n) { while ($n--) { realpath(__DIR__ . '/../bench/zero_copy.php'); } });
$b(25, 'file_get_contents', function ($n) { while ($n--) { file_get_contents(__FILE__); } });
$b(25, 'fopen fgets loop', function ($n) { while ($n--) { $f = fopen(__FILE__, 'r'); while (fgets($f) !== false); fclose($f); } });
$b(26, 'foreach rows', function ($n) use ($rows) { while ($n--) { foreach ($rows as $r) { $r['id']; $r['name']; } } });
$b(26, 'nested dim', function ($n) use ($rows) { while ($n--) { $rows[3]['tags'][1]; $rows[4]['name']; } });
$b(26, 'nested dim offset', function ($n) use ($rows) { while ($n--) { $rows[3]['name'][0]; } });
$b(26, 'copy and write', function ($n) use ($ints) { while ($n--) { $a = $ints; $a[] = 1; } });

$xml = '<?xml version="1.0"?><root>' . str_repeat('<item id="1" k="value"><name>some name</name><v>12 &amp; 3</v><!--c--></item>', 60) . '</root>';
$b(27, 'DOM load', function ($n) use ($xml) { while ($n--) { $d = new DOMDocument; $d->loadXML($xml); } }, 'DOMDocument');
$b(27, 'DOM save', function ($n) use ($xml) { $d = new DOMDocument; $d->loadXML($xml); while ($n--) { $d->saveXML(); } }, 'DOMDocument');
$b(27, 'DOM build', function ($n) { while ($n--) { $d = new DOMDocument; $r = $d->appendChild($d->createElement('r')); for ($i = 0; $i < 20; $i++) { $e = $r->appendChild($d->createElement('e')); $e->setAttribute('a', 'b'); $e->appendChild($d->createTextNode('t')); } } }, 'DOMDocument');
$b(27, 'DOM walk', function ($n) use ($xml) { $d = new DOMDocument; $d->loadXML($xml); while ($n--) { for ($e = $d->documentElement->firstChild; $e; $e = $e->nextSibling) { $e->nodeName; $e->getAttribute('id'); } } }, 'DOMDocument');
$b(27, 'DOMXPath query', function ($n) use ($xml) { $d = new DOMDocument; $d->loadXML($xml); $x = new DOMXPath($d); while ($n--) { $x->query('//item[@id="1"]/name')->length; } }, 'DOMXPath');
$b(27, 'SimpleXML read', function ($n) use ($xml) { $s = simplexml_load_string($xml); while ($n--) { foreach ($s->item as $i) { (string) $i->name; (string) $i['id']; } } }, 'simplexml_load_string');
$b(27, 'XMLReader', function ($n) use ($xml) { while ($n--) { $r = XMLReader::XML($xml); while ($r->read()) { $r->nodeType; $r->name; } } }, 'XMLReader');
$b(27, 'xml_parse', function ($n) use ($xml) { while ($n--) { $p = xml_parser_create(); $c = 0; xml_set_element_handler($p, function () use (&$c) { $c++; }, function () {}); xml_set_character_data_handler($p, function () {}); xml_parse($p, $xml, true); } }, 'xml_parse');
$b(27, 'XSLT', function ($n) use ($xml) {
    $s = new DOMDocument;
    $s->loadXML('<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:template match="/"><ul><xsl:for-each select="root/item"><xsl:if test="@id = 1"><li class="{@k}"><xsl:value-of select="name"/></li></xsl:if></xsl:for-each></ul></xsl:template></xsl:stylesheet>');
    $p = new XSLTProcessor;
    $p->importStylesheet($s);
    $d = new DOMDocument;
    $d->loadXML($xml);
    while ($n--) {
        $p->transformToXml($d);
    }
}, 'XSLTProcessor');

foreach ($bench as [$n, $name, $f]) {
    // As many iterations as take about TARGET_NS.
    $count = 1;
    while (true) {
        $t = hrtime(true);
        $f($count);
        $t = hrtime(true) - $t;
        if ($t > TARGET_NS / 4) {
            break;
        }
        $count *= $t < TARGET_NS / 64 ? 8 : 2;
    }
    $count = max(1, (int) ($count * TARGET_NS / $t));
    $best = INF;
    for ($r = 0; $r < ROUNDS; $r++) {
        $t = hrtime(true);
        $f($count);
        $best = min($best, (hrtime(true) - $t) / $count);
    }
    printf("%d\t%s\t%.1f\n", $n, $name, $best);
}
