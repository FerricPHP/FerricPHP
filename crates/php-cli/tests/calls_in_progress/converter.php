<?php
class Conv extends UConverter {
    public $by;
    function toUCallback(int $reason, string $source, string $codeUnits, &$error): string|int|array|null {
        if ($reason > UConverter::REASON_IRREGULAR) return null;
        if (Fiber::getCurrent()) Fiber::suspend();
        $error = U_ZERO_ERROR;
        return $this->by;
    }
}
$mk = fn($by) => new Fiber(function () use ($by) { $c = new Conv('utf-8', 'utf-8'); $c->by = $by; echo $c->convert("1\x802\x803"), ' ', $c->convert("4\x80"), "\n"; });
foreach (['000111', '111000', '010101', '011010', '100110'] as $order) {
    echo "== fibers end $order\n";
    $fs = [$mk('a'), $mk('b')];
    foreach ($fs as $f) $f->start();
    $c = new Conv('utf-8', 'utf-8'); $c->by = 'm'; echo $c->convert("1\x80"), "\n";
    // (A conversion runs twice: the first time for its length.)
    foreach (str_split(str_repeat($order, 2)) as $k) if ($fs[$k]->isSuspended()) $fs[$k]->resume();
}
