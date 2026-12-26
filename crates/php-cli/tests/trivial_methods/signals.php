<?php
// A signal sent while the arguments of a call are evaluated, between calls
// of methods that only return a property or a literal: its handler runs
// where it ran with their frames, and what it changes is seen by the next.
class S
{
    public $v = 'start';
    public ?S $next = null;
    public function v() { return $this->v; }
    public function next(): ?S { return $this->next; }
    public function lit() { return 'lit'; }
    public function raise() { return posix_kill(getmypid(), SIGUSR1); }
}
function three($a, $b, $c) { return "$a $b $c"; }

$s = new S;
$s->next = new S;
$n = 0;
pcntl_signal(SIGUSR1, function (int $no) use ($s, &$n) {
    $n++;
    $s->v = "signal $n";
    $s->next->v = $s->v() . ' ' . $s->lit();
    $f = [];
    foreach (debug_backtrace() as $t) $f[] = ($t['class'] ?? '') . ($t['type'] ?? '') . preg_replace('/closure:.*:/', 'closure:', $t['function']) . ':' . ($t['line'] ?? '-');
    echo '[', implode(' ', $f), ']';
});
foreach ([true, false, true] as $async) {
    pcntl_async_signals($async);
    for ($i = 0; $i < 3; $i++) {
        echo three($s->v(), posix_kill(getmypid(), SIGUSR1), $s->v()), "\n";
        echo three($s->raise(), $s->next()->v(), $s->lit()), "\n";
        echo three($s->lit(), $s->next()->raise() ? $s->next()->v() : '', $s->v()), "\n";
        if (!$async) { pcntl_signal_dispatch(); echo $s->v(), ' ', $s->next()->v(), "\n"; }
    }
}
// A handler that throws: out of the arguments, before the method.
pcntl_async_signals(true);
pcntl_signal(SIGUSR1, function () { throw new Exception('from the handler'); });
for ($i = 0; $i < 2; $i++) {
    try {
        echo three($s->v(), posix_kill(getmypid(), SIGUSR1), $s->v()), "\n";
    } catch (Exception $e) {
        echo $e->getMessage(), ' at ', $e->getLine(), ', ', count($e->getTrace()), " frames\n";
    }
}
