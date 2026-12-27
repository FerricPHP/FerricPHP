<?php
// __unserialize() of the builtin classes reads its elements without ZVAL_DEREF: one that something
// else in the text refers to (`R:`) is a reference, and none of the types it wants.
function t(string $what, string $text): void
{
    echo $what, ': ';
    try {
        $v = unserialize($text);
        echo is_array($v) ? implode(', ', array_map(get_debug_type(...), $v)) : get_debug_type($v), "\n";
    } catch (Throwable $e) {
        echo $e::class, ': ', $e->getMessage(), "\n";
    }
}
$parts = [
    'ArrayObject' => ['i:0;', 'a:0:{}', 'a:0:{}', 'N;'],
    'ArrayIterator' => ['i:0;', 'a:0:{}', 'a:0:{}'],
    'SplObjectStorage' => ['a:0:{}', 'a:0:{}'],
    'SplDoublyLinkedList' => ['i:0;', 'a:0:{}', 'a:0:{}'],
    'SplQueue' => ['i:4;', 'a:0:{}', 'a:0:{}'],
    'SplMinHeap' => ['a:0:{}', 'a:2:{s:5:"flags";i:0;s:13:"heap_elements";a:0:{}}'],
    'SplPriorityQueue' => ['a:0:{}', 'a:2:{s:5:"flags";i:1;s:13:"heap_elements";a:0:{}}'],
];
foreach ($parts as $class => $list) {
    $body = '';
    foreach ($list as $k => $p) {
        $body .= "i:$k;$p";
    }
    $object = 'O:' . strlen($class) . ":\"$class\":" . count($list) . ":{{$body}}";
    t($class, "a:2:{i:0;{$object}i:1;i:5;}");
    foreach ($list as $i => $_) {
        t("$class, element $i a reference", "a:2:{i:0;{$object}i:1;R:" . ($i + 3) . ';}');
    }
}
$heap = 'O:10:"SplMinHeap":2:{i:0;a:0:{}i:1;a:2:{s:5:"flags";i:0;s:13:"heap_elements";a:1:{i:0;i:7;}}}';
foreach ([5 => 'flags', 6 => 'elements', 7 => 'an element'] as $i => $what) {
    t("SplMinHeap, $what a reference", "a:2:{i:0;{$heap}i:1;R:$i;}");
}
$storage = 'O:16:"SplObjectStorage":2:{i:0;a:2:{i:0;O:8:"stdClass":0:{}i:1;i:5;}i:1;a:0:{}}';
t('SplObjectStorage, key a reference', "a:2:{i:0;{$storage}i:1;R:4;}");
t('SplObjectStorage, value a reference', "a:2:{i:0;{$storage}i:1;R:5;}");
t('SplQueue, value a reference', 'a:2:{i:0;O:8:"SplQueue":3:{i:0;i:4;i:1;a:1:{i:0;i:5;}i:2;a:0:{}}i:1;R:5;}');

$utc = new DateTimeZone('UTC');
$dates = [
    'DateTimeZone' => $utc,
    'DateTimeImmutable' => new DateTimeImmutable('2024-01-02', $utc),
    'DateTime' => new DateTime('2024-01-02', $utc),
    'DatePeriod' => new DatePeriod(new DateTime('2024-01-02', $utc), new DateInterval('P1D'), 2),
    'Random\Engine\Mt19937' => new Random\Engine\Mt19937(3),
    'Random\Engine\PcgOneseq128XslRr64' => new Random\Engine\PcgOneseq128XslRr64(3),
    'Random\Randomizer' => new Random\Randomizer(new Random\Engine\Mt19937(3)),
];
$values = ['DateTimeZone' => 2, 'DateTimeImmutable' => 3, 'DateTime' => 3, 'DatePeriod' => 14, 'Random\Randomizer' => 5];
foreach ($dates as $class => $o) {
    $text = substr(serialize([$o, 1]), 0, -strlen('i:1;i:1;}'));
    for ($i = 3; $i < 3 + ($values[$class] ?? 4); $i++) {
        t("$class, value $i a reference", "{$text}i:1;R:$i;}");
    }
}
