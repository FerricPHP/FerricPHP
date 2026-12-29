<?php
// A generator that was delegated to ends inside a fiber, and the destructor
// of what its frame held suspends that fiber. The generator that delegated
// to it goes on in the main program meanwhile.
class Waits
{
    function __construct(public string $name) {}
    function __destruct()
    {
        echo "  closing {$this->name}\n";
        if (Fiber::getCurrent()) {
            Fiber::suspend();
        }
        echo "  closed {$this->name}\n";
    }
}

function inner(string $name)
{
    $waits = new Waits($name);
    yield 1;
    return $name;
}

function outer(iterable $from, int $more = 0)
{
    try {
        echo '  got ', yield from $from, "\n";
        for ($i = 0; $i < $more; $i++) {
            yield "more $i";
        }
    } finally {
        echo "  outer is left\n";
    }
}

function trace(): void
{
    foreach (debug_backtrace(DEBUG_BACKTRACE_IGNORE_ARGS) as $f) {
        echo '  ', str_replace(__DIR__ . '/', '', $f['function']), ':', $f['line'] ?? '-', "\n";
    }
}

// Takes the memory of the frames that were freed.
function others(): array
{
    $all = [];
    for ($i = 0; $i < 20; $i++) {
        $all[$i] = (function ($a) { yield $a; })(str_repeat('x', 50));
        $all[$i]->current();
    }
    return $all;
}

echo "it ends\n";
(function () {
    $outer = outer(inner('a'));
    $outer->current();
    $fiber = new Fiber(fn() => $outer->next());
    $fiber->start();
    $outer->next();
    $others = others();
    gc_collect_cycles();
    $fiber->resume();
    var_dump($fiber->isTerminated(), $outer->valid(), count($others));
})();

echo "it yields again, and what the main program holds stays\n";
(function () {
    $outer = outer(inner('b'), 3);
    $outer->current();
    $held = new stdClass;
    $held->self = $held;
    $held->text = str_repeat('held', 3);
    $fiber = new Fiber(function () use ($outer) {
        $outer->next();
        echo '  the fiber sees ', $outer->current(), "\n";
    });
    $fiber->start();
    $outer->next();
    for ($i = 0; $i < 3; $i++) {
        gc_collect_cycles();
        $others = others();
    }
    echo '  ', $held->self->self->text, ' ', $outer->current(), "\n";
    $fiber->resume();
    var_dump($fiber->isTerminated());
    $outer->next();
    echo '  ', $outer->current(), "\n";
})();

echo "both use foreach\n";
(function () {
    $outer = outer(inner('c'), 2);
    $fiber = new Fiber(function () use ($outer) {
        foreach ($outer as $v) {
            echo "  fiber $v\n";
        }
    });
    $fiber->start();
    foreach ((function () use ($outer) { yield from $outer; })() as $v) {
        echo "  main $v\n";
        gc_collect_cycles();
    }
    $others = others();
    gc_collect_cycles();
    $fiber->resume();
    var_dump($fiber->isTerminated());
})();

echo "it throws\n";
(function () {
    $outer = outer((function () {
        $waits = new Waits('d');
        yield 1;
        throw new Exception('thrown');
    })(), 1);
    $outer->current();
    $fiber = new Fiber(function () use ($outer) {
        try {
            $outer->next();
        } catch (Exception $e) {
            echo '  ', $e->getMessage(), "\n";
        }
    });
    $fiber->start();
    $others = others();
    gc_collect_cycles();
    $fiber->resume();
    var_dump($fiber->isTerminated(), $outer->valid());
})();

echo "a chain of three: the callers of the one in the middle\n";
(function () {
    $middle = (function ($from) {
        yield from $from;
        trace();
        yield 'middle';
    })(inner('e'));
    $outer = outer($middle);
    $outer->current();
    $fiber = new Fiber(fn() => $outer->next());
    $fiber->start();
    $outer->next();
    echo '  ', $outer->current(), "\n";
})();

echo "the destructor resumes it\n";
class Again
{
    static ?Generator $outer;
    function __destruct()
    {
        echo "  again\n";
        self::$outer->next();
        echo '  ', self::$outer->current(), "\n";
    }
}
(function () {
    $last = (function () {
        $again = new Again;
        yield 1;
    })();
    Again::$outer = outer((function ($from) { yield from $from; yield 'middle'; yield 'last'; })($last));
    Again::$outer->current();
    Again::$outer->next();
    echo '  ', Again::$outer->current(), "\n";
    gc_collect_cycles();
    Again::$outer = null;
})();

echo "the fiber is never resumed\n";
$outer = outer(inner('f'), 2);
$outer->current();
$fiber = new Fiber(fn() => $outer->next());
$fiber->start();
$outer->next();
gc_collect_cycles();
echo '  ', $outer->current(), "\n";
echo "end\n";
