<?php
// Which possible roots the sorts of an ArrayObject leave: the object, let go
// of after the call, and its array if there was something to sort.
function values(int $n): array { $list = []; while ($n > 0) { $list[] = $n--; } return $list; }
function compare($a, $b) { return $a <=> $b; }
function refuse($a, $b) { throw new Exception('no'); }
class Compare { function by($a, $b) { return $a <=> $b; } }

function sorted(string $what, ArrayObject $list, string $sort, ...$with): void {
    gc_collect_cycles();
    $before = gc_status()['roots'];
    try { $list->$sort(...$with); } catch (Exception $e) { echo $e->getMessage(), ' '; unset($e); }
    $after = gc_status()['roots'];
    unset($list);
    echo "$what, $sort: ", $after - $before, ' ', json_encode(gc_status()['roots'] - $before), "\n";
}

foreach ([0, 1, 2, 5] as $n) {
    foreach (['uasort', 'uksort', 'asort', 'ksort', 'natsort', 'natcasesort'] as $sort) {
        $with = $sort[0] === 'u' ? ['compare'] : [];
        sorted("$n values", new ArrayObject(values($n)), $sort, ...$with);
        $list = values($n);
        sorted("$n values, a variable has them too", new ArrayObject($list), $sort, ...$with);
        $all = &$list;
        sorted("$n values of a reference", new ArrayObject($list), $sort, ...$with);
        unset($all, $list);
    }
}
$object = new Compare;
sorted('a method', new ArrayObject(values(3)), 'uasort', [$object, 'by']);
sorted('an exception', new ArrayObject(values(3)), 'uasort', 'refuse');
$inner = new ArrayObject(values(3));
sorted('one in another', @new ArrayObject($inner), 'uasort', 'compare');
