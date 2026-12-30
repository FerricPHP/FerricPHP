<?php
// Where an element's reference is handed on although only the array holds it
// (left by a foreach by reference): array_pad() of a list, and the values of
// an array a generator yields from. A write to the result is one to the array.
function from($a)
{
    yield from $a;
}
function made(): array
{
    $b = [3, 1, 2];
    foreach ($b as &$v) {
        $v += 0;
    }
    return $b;
}
function show(string $what, array $source, array $result): void
{
    echo $what, ': ', json_encode($source), ' ', json_encode($result), "\n";
}

foreach ([5, -5, 3, 2] as $size) {
    $b = made();
    $c = array_pad($b, $size, 0);
    $c[$size < 0 ? 2 : 0] = 'x';
    show("array_pad to $size", $b, $c);
}
$b = made();
unset($b[1]);
$c = array_pad($b, 5, 0);
$c[0] = 'x';
show('array_pad with a hole', $b, $c);
$b = ['k' => 1] + made();
$r = &$b['k'];
unset($r);
$c = array_pad($b, 6, 0);
$c['k'] = 'x';
show('array_pad of a hash', $b, $c);
$b = made();
$v = [1];
$c = array_pad($b, 4, $v);
$c[3][] = 2;
show('array_pad with an array', $v, $c);

$b = made();
$c = iterator_to_array(from($b));
$c[0] = 'x';
show('iterator_to_array', $b, $c);
$b = made();
$c = iterator_to_array(from($b), false);
$c[1] = 'x';
show('iterator_to_array without keys', $b, $c);
$b = made();
$c = iterator_to_array((function () use ($b) { yield 'before' => 0; yield from $b; })());
$c[1] = 'x';
show('after a yield', $b, $c);
$b = made();
$c = iterator_to_array((function () use ($b) { yield from from($b); })());
$c[0] = 'x';
show('through two generators', $b, $c);
$b = made();
$c = iterator_to_array(new IteratorIterator(from($b)));
$c[0] = 'x';
show('IteratorIterator', $b, $c);
$b = made();
$c = [...from($b)];
$c[0] = 'x';
show('unpacked', $b, $c);
$b = made();
$c = [];
foreach (from($b) as $k => $v) {
    $c[$k] = $v;
    $v = 'y';
}
$c[0] = 'x';
show('foreach', $b, $c);
$b = made();
$g = from($b);
$c = [$g->current()];
$c[0] = 'x';
$g->next();
$c[] = $g->current();
$c[1] .= 'x';
show('current', $b, $c);
$b = made();
(function (...$x) { $x[0] = 'x'; })(...from($b));
show('arguments', $b, []);
$b = made();
foreach (new LimitIterator(new IteratorIterator(from($b)), 0, 2) as $v) {
    $v .= '!';
    echo $v, ' ';
}
show('LimitIterator', $b, []);
$b = made();
$i = new CachingIterator(from($b), CachingIterator::FULL_CACHE);
foreach ($i as $v);
$c = $i->getCache();
$c[0] = 'x';
show('CachingIterator', $b, $c);
