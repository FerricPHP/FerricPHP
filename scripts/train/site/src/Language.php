<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
declare(strict_types=1);

namespace Train;

use ArrayIterator;
use Closure;
use Generator;

/** What the chapters of the language reference have beside operators: control structures, functions, classes, generators, exceptions, references. */
final class Language
{
    private static array $log = [];

    public function show(Request $request): Response
    {
        $rounds = $request->integer('rounds', 3, 1, 50);
        for ($i = 0; $i < $rounds; $i++) {
            self::$log = [];
            $result = [$this->control($i + 4), $this->functions($i), $this->classes($i), $this->generators(6), $this->exceptions($i), $this->references(), $this->iterators(), $this->reflection()];
        }
        return Response::json(['result' => $result, 'log' => count(self::$log)]);
    }

    private function control(int $n): array
    {
        $out = [];
        for ($i = 0, $j = 10; $i < $j; $i++, $j--) {
            if ($i === 1) {
                continue;
            } elseif ($i > 6) {
                break;
            } else {
                $out[] = $i * $j;
            }
        }
        while (true) {
            foreach ([1, 2, 3] as $x) {
                if ($x === 2) {
                    continue;
                }
                if (--$n < 0) {
                    break 2;
                }
            }
        }
        do {
            $n++;
        } while ($n < 5);
        foreach (['add', 'b', 'remove', 'list', '', 'edit'] as $word) {
            switch ($word) {
                case 'add':
                case 'edit':
                    $out[] = 1;
                    break;
                case 'remove':
                    $out[] = 2;
                    // no break
                case 'list':
                    $out[] = 3;
                    break;
                default:
                    $out[] = 0;
            }
            $out[] = match ($word) {
                'add', 'edit' => 'change',
                'remove' => 'less',
                default => strlen($word) ?: 'none',
            };
        }
        for ($i = 0; $i < 8; $i++) {
            switch ($i) {
                case 1: $out[] = 'one'; break;
                case 2: $out[] = 'two'; break;
                case 3: $out[] = 'three'; break;
                case 4: $out[] = 'four'; break;
                case 5: $out[] = 'five'; break;
            }
            $out[] = match (true) { $i < 2 => 'few', $i < 5 => 'some', default => 'many' };
        }
        $a = ['x' => ['y' => ['z' => 1], 'w' => ['v' => '']]];
        $out[] = $a['x']['y']['z'] ?? $a['q']['r'] ?? 'none';
        $out[] = $a['q']['y']['z'] ?? null;
        $out[] = isset($a['x']['y'], $a['x']['y']['z']) && !isset($a['x']['q']['z']);
        unset($a['x']['y']['z'], $a['none']['at']['all']);
        $name = 'dynamic';
        $$name = 5;
        $out[] = "$dynamic {$a['x']['w']['v']}" === '5 ' ? 1 : 2;
        if ($n > 100): $out[] = 'high'; elseif ($n > 50): $out[] = 'middle'; else: $out[] = 'low'; endif;
        list('a' => $p, 'b' => list(, $q)) = ['a' => 1, 'b' => [2, 3]];
        foreach ([['id' => 1, 'at' => [2, 3]], ['id' => 4, 'at' => [5, 6]]] as ['id' => $id, 'at' => [$u, $v]]) {
            $out[] = $id + $u + $v + $p + $q;
        }
        goto end;
        end:
        return $out;
    }

    private function functions(int $n): array
    {
        $sum = 0;
        $add = function (int ...$x) use (&$sum): int { foreach ($x as $y) { $sum += $y; } return $sum; };
        $add(1, 2, 3);
        $add(...[4, 5]);
        $fibonacci = function (int $n) use (&$fibonacci): int { return $n < 2 ? $n : $fibonacci($n - 1) + $fibonacci($n - 2); };
        $partial = fn (string $a): Closure => fn (string $b): string => $a . $b . $n;
        $optional = static function (?string $a = null, int|string $b = 5, self|null $c = null, iterable $d = [], float $e = 1): string { return ($a ?? 'none') . $b . ($c === null ? '' : 'c') . count([...$d]) . $e; };
        return [$sum, $fibonacci(8), $partial('a')('b'), $optional(), $optional('x', 'y', d: [1, 2]), $optional(b: 7, a: 'z'), self::depth(12), self::pair()[1], strlen(...)('four'), (fn () => func_get_args())(1, 2), $this->defaults(['b' => 2])];
    }

    private static function depth(int $n): int
    {
        return $n === 0 ? 0 : 1 + static::depth($n - 1);
    }

    private static function pair(): array
    {
        return [__FUNCTION__, __METHOD__, __CLASS__, __LINE__, __NAMESPACE__];
    }

    private function defaults(array $given, array $defaults = ['a' => 1, 'b' => self::TWO, 'c' => State::DEFAULT]): array
    {
        return $given + $defaults;
    }

    private const TWO = 1 + 1;

    private function classes(int $n): array
    {
        $shapes = [new Shapes\Circle(1.5), new Shapes\Square(2.0), new Shapes\Square(3.0, 'red')];
        $areas = [];
        foreach ($shapes as $shape) {
            $areas[$shape::class][] = round($shape->area(), 2) . $shape->describe();
            $shape->colour = 'blue';
            $areas[] = $shape instanceof Shapes\Shape && !$shape instanceof Shapes\Circle;
        }
        $copy = clone $shapes[0];
        $copy->tag('copy')->tag('again');
        $stack = Shapes\Shape::made();
        $anonymous = new class($n) extends Shapes\Shape {
            public function __construct(private int $n) { parent::__construct('none'); }
            public function area(): float { return $this->n; }
        };
        $point = new Shapes\Point(1, 2);
        $moved = $point->withX(5);
        $static = Shapes\Circle::unit();
        return [$areas, $copy->tags(), count($shapes[0]->tags()), $stack, $anonymous->area(), (string) $anonymous, $point->x + $moved->x + $moved->y, $static->area() > 3, $static::NAME, Shapes\Shape::$count > 0, $point == new Shapes\Point(1, 2), $moved?->label()?->x ?? 'nothing', unserialize(serialize($point))->y, json_encode($point), State::from(1)->name, State::tryFrom(9)?->label(), State::Shown instanceof State, $copy->area];
    }

    private function generators(int $n): array
    {
        $numbers = (function () use ($n): Generator { for ($i = 1; $i <= $n; $i++) { $got = yield $i => $i * $i; if ($got === 'stop') { return 'stopped'; } } return 'done'; })();
        $sum = 0;
        foreach ($numbers as $i => $square) {
            $sum += $i * $square;
        }
        $talk = self::echoing();
        $talk->current();
        $answers = [$talk->send('a'), $talk->send('b')];
        $talk->next();
        $lines = [];
        foreach (self::outer() as $key => $value) {
            $lines[] = "$key:$value";
        }
        $lazy = self::take(self::map(fn (int $x): int => $x * 3, self::count()), 5);
        return [$sum, $numbers->getReturn(), $answers, $lines, iterator_to_array($lazy, false), $talk->valid()];
    }

    private static function count(): Generator
    {
        $i = 0;
        while (true) {
            yield $i++;
        }
    }

    private static function map(callable $f, iterable $items): Generator
    {
        foreach ($items as $key => $item) {
            yield $key => $f($item);
        }
    }

    private static function take(iterable $items, int $n): Generator
    {
        foreach ($items as $item) {
            if ($n-- <= 0) {
                return;
            }
            yield $item;
        }
    }

    private static function echoing(): Generator
    {
        $last = 'start';
        try {
            while ($last !== null) {
                $last = yield "got $last";
            }
        } finally {
            self::$log[] = 'closed';
        }
    }

    private static function outer(): Generator
    {
        yield 'a' => 1;
        $result = yield from self::inner();
        yield 'result' => $result;
        yield from ['x' => 9, 'y' => 8];
    }

    private static function inner(): Generator
    {
        yield 'b' => 2;
        return 3;
    }

    private function exceptions(int $n): array
    {
        $out = [];
        foreach ([0, 1, 2, 3] as $kind) {
            try {
                $out[] = $this->risky($kind);
            } catch (NotFound | \LogicException $e) {
                $out[] = get_class($e) . $e->getCode() . $e->getMessage() . ($e->getPrevious()?->getMessage() ?? '');
            } catch (\Throwable $e) {
                $out[] = $e::class . count($e->getTrace());
            } finally {
                $out[] = "finally $kind";
            }
        }
        $out[] = (function (): string { try { return 'try'; } finally { self::$log[] = 'after return'; } })();
        return $out;
    }

    private function risky(int $kind): string
    {
        try {
            return match ($kind) {
                0 => 'fine',
                1 => throw new \InvalidArgumentException('bad', 7),
                2 => (string) intdiv(1, 0),
                default => throw new \DomainException('domain'),
            };
        } catch (\InvalidArgumentException $e) {
            throw new NotFound('wrapped', $e);
        }
    }

    private function references(): array
    {
        $a = [1, 2, 3];
        $b = $a;
        $c = &$b[1];
        $c = 9;
        foreach ($a as $i => &$v) {
            $v *= 2;
        }
        unset($v);
        $swap = function (mixed &$x, mixed &$y): void { [$x, $y] = [$y, $x]; };
        $swap($a[0], $b[0]);
        $tree = [];
        foreach (['a.b.c' => 1, 'a.b.d' => 2, 'e' => 3] as $path => $value) {
            path_set($tree, $path, $value);
        }
        $o = new \stdClass();
        $o->list = [];
        $list = &$o->list;
        $list[] = 1;
        $same = $o;
        $same->list[] = 2;
        $all = ['x' => &$a, 'y' => $b];
        $all['x'][] = 7;
        global $trainGlobal;
        $trainGlobal = ($trainGlobal ?? 0) + 1;
        $GLOBALS['trainOther'] = $trainGlobal;
        return [$a, $b, $tree, $o, count($all), path_get($tree, 'a.b.d'), path_get($tree, 'a.x.d', fn (): string => 'made')];
    }

    private function iterators(): array
    {
        $list = new \SplDoublyLinkedList();
        $stack = new \SplStack();
        $queue = new \SplQueue();
        $fixed = new \SplFixedArray(4);
        $objects = new \SplObjectStorage();
        $map = new \WeakMap();
        foreach ([3, 1, 2, 0] as $i => $x) {
            $list->push($x);
            $stack->push($x);
            $queue->enqueue($x);
            $fixed[$i] = $x;
            $object = new \stdClass();
            $objects[$object] = $x;
            $map[$object] = $x;
        }
        $config = new Config(['a' => 1, 'b' => ['c' => 2]]);
        $config['b.d'] = 4;
        unset($config['a']);
        $config->e = 5;
        $seen = [];
        foreach ($config as $key => $value) {
            $seen[$key] = $value;
        }
        $tree = new \RecursiveIteratorIterator(new \RecursiveArrayIterator([1, [2, [3, 4]], 5]));
        $limited = new \LimitIterator(new \InfiniteIterator(new ArrayIterator(['r', 'g', 'b'])), 2, 5);
        $filtered = new \CallbackFilterIterator(new ArrayIterator(range(1, 10)), fn (int $x): bool => $x % 3 === 0);
        $both = new \MultipleIterator(\MultipleIterator::MIT_KEYS_ASSOC);
        $both->attachIterator(new ArrayIterator([1, 2]), 'l');
        $both->attachIterator(new ArrayIterator([3, 4]), 'r');
        $appended = new \AppendIterator();
        $appended->append(new ArrayIterator([1]));
        $appended->append(new ArrayIterator([2]));
        $array = new \ArrayObject(['b' => 1, 'a' => 2], \ArrayObject::ARRAY_AS_PROPS);
        $array->ksort();
        $array['c'] = $array->a;
        $cached = [];
        foreach ($c = new \CachingIterator(new ArrayIterator(['x', 'y'])) as $value) {
            $cached[] = $value . ($c->hasNext() ? ',' : '');
        }
        return [$list->pop(), $stack->top(), $queue->dequeue(), $fixed->toArray(), count($objects), count($map), $seen, isset($config->e), empty($config['none']), iterator_to_array($tree, false), iterator_to_array($limited, false), iterator_to_array($filtered, false), iterator_to_array($both, false), iterator_to_array($appended, false), $array->getArrayCopy(), count($array), $cached];
    }

    #[Mark('reflected', times: 2)]
    private function reflection(): array
    {
        $method = new \ReflectionMethod($this, 'reflection');
        $mark = $method->getAttributes(Mark::class)[0]->newInstance();
        $class = new \ReflectionClass(Article::class);
        $properties = array_map(static fn (\ReflectionProperty $p): string => $p->getName() . ':' . $p->getType(), $class->getProperties(\ReflectionProperty::IS_PUBLIC));
        $function = new \ReflectionFunction('options');
        $parameters = [];
        foreach ($function->getParameters() as $parameter) {
            $parameters[$parameter->getPosition()] = $parameter->getName() . ($parameter->allowsNull() ? '?' : '');
        }
        $hidden = new \ReflectionProperty(self::class, 'log');
        return [$mark->label, $mark->times, $properties, $parameters, $class->implementsInterface(\JsonSerializable::class), $class->getShortName(), count($class->getMethods()), $class->hasMethod('words'), is_array($hidden->getValue()), (string) (new \ReflectionFunction('slug'))->getReturnType()];
    }
}
