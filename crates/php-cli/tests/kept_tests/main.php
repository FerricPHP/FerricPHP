<?php
$v = (int) $_GET['v'];
spl_autoload_register(function ($c) { echo "<load $c>"; });
require __DIR__ . '/sites.php';
if ($v === 1) { class K extends MyError { } }
elseif ($v === 2) { class_alias('MyError', 'K'); }
elseif ($v === 3) { interface K { } class Both extends MyError implements K { } }
elseif ($v === 5) { class_alias('Plain', 'K'); }
elseif ($v === 6) { class_alias('RuntimeException', 'K'); }
elseif ($v === 7) { class_alias('ArrayObject', 'K'); }
$show = function () {
    $made = [new Plain, new SubPlain, new ArrayObject, new MyError('m'), new SubError('s'), new UnexpectedValueException('u'), new LogicException('l'), new Error('e')];
    if (class_exists('K', false) && !(new ReflectionClass('K'))->isInterface()) { $made[] = new K; }
    if (class_exists('Both', false)) { $made[] = new Both('b'); }
    foreach ($made as $o) {
        echo get_class($o), ': ', json_encode(tests($o)), ' ', branch($o), ' ', json_encode(Plain::self($o)), json_encode(SubPlain::self($o));
        if ($o instanceof Throwable) {
            $f = fn () => throw $o;
            try { echo ' ', caught($f); } catch (Error $e) { echo ' passed'; }
            echo ' ', last($f);
            try { echo ' ', either($f); } catch (Throwable $e) { echo ' passed'; }
        }
        echo "\n";
    }
    echo json_encode([tests(null), tests(1), tests('K')]), branch(null), caught(fn () => 1), last(fn () => 1), "\n";
};
$show();
if ($v === 4) { echo "then\n"; class_alias('SubError', 'K'); $show(); }
