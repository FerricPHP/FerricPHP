<?php
// A generator's frame is closed at its return, and with it its variables are
// released. What a destructor throws then goes to who resumed the generator.
class Lock {
    function __construct(public string $name) {}
    function __destruct() {
        echo "~$this->name\n";
        throw new Exception("lost $this->name");
    }
}

function ends() {
    $lock = new Lock('a');
    yield 1;
}

function returns() {
    $lock = new Lock('b');
    try {
        yield 1;
        return 2;
    } catch (Exception $e) {
        echo 'inside: ', $e->getMessage(), "\n";
        yield 3;
    } finally {
        echo "finally\n";
    }
}

function two() {
    $lock = new Lock('c');
    $other = new Lock('d');
    try {
        yield 1;
        return;
    } catch (Exception $e) {
        echo 'inside: ', $e->getMessage(), "\n";
    }
}

function returnsOne() {
    try {
        yield 1;
        return new Lock('e');
    } catch (Exception $e) {
        echo 'inside: ', $e->getMessage(), "\n";
    }
}

function throws() {
    $lock = new Lock('f');
    yield 1;
    throw new LogicException('thrown');
}

function atOnce() {
    $lock = new Lock('g');
    try {
        return 1;
        yield;
    } catch (Exception $e) {
        echo 'inside: ', $e->getMessage(), "\n";
    }
}

function outer(iterable $inner) {
    try {
        $r = yield from $inner;
        echo 'returned ', get_debug_type($r), "\n";
    } catch (Exception $e) {
        tell('outer', $e);
        yield 'after';
    }
}

function tell(string $where, Throwable $e): void {
    for (; $e; $e = $e->getPrevious()) {
        echo $where, ': ', $e::class, ' ', $e->getMessage(), "\n";
        $where = '  previous';
    }
}

$make = $argv[1];
switch ($argv[2]) {
    case 'foreach':
        try {
            foreach ($make() as $value) {
                echo $value, "\n";
            }
        } catch (Exception $e) {
            tell('loop', $e);
        }
        break;
    case 'next':
        $g = $make();
        try {
            echo $g->current(), "\n";
            $g->next();
        } catch (Exception $e) {
            tell('next', $e);
        }
        var_dump($g->valid());
        try {
            var_dump(is_object($g->getReturn()));
        } catch (Exception $e) {
            tell('getReturn', $e);
        }
        break;
    case 'send':
        $g = $make();
        try {
            $g->current();
            var_dump($g->send('x'));
        } catch (Exception $e) {
            tell('send', $e);
        }
        break;
    case 'from':
        try {
            foreach (outer($make()) as $value) {
                echo $value, "\n";
            }
        } catch (Exception $e) {
            tell('loop', $e);
        }
        break;
    case 'deep':
        try {
            foreach (outer((fn() => yield from $make())()) as $value) {
                echo $value, "\n";
            }
        } catch (Exception $e) {
            tell('loop', $e);
        }
        break;
    case 'uncaught':
        foreach ($make() as $value) {
            echo $value, "\n";
        }
}
unset($g, $e);
echo "end\n";
