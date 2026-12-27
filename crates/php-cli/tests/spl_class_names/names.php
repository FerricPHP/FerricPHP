<?php
// The class names SPL takes are looked up with the autoloader (zend_lookup_class()).
spl_autoload_register(function ($c) {
    echo "  load $c\n";
    if (str_starts_with($c, 'Throws')) {
        throw new LogicException("no $c");
    }
    if (str_starts_with($c, 'Iter')) {
        eval("class $c extends ArrayIterator {}");
    } elseif (str_starts_with($c, 'Info')) {
        eval("class $c extends SplFileInfo {}");
    } elseif (str_starts_with($c, 'File')) {
        eval("class $c extends SplFileObject {}");
    } elseif (str_starts_with($c, 'Agg')) {
        eval("class $c implements IteratorAggregate { function getIterator(): Iterator { return new ArrayIterator([1]); } }");
    } elseif (str_starts_with($c, 'Other')) {
        eval("class $c {}");
    }
});

function t(string $what, callable $f): void
{
    echo $what, "\n";
    try {
        $r = $f();
        echo '  ', is_object($r) ? get_class($r) : var_export($r, true), "\n";
    } catch (Throwable $e) {
        do {
            echo '  ', get_class($e), ': ', $e->getMessage(), "\n";
        } while ($e = $e->getPrevious());
    }
}

foreach (['', 'Other', 'Missing', 'Throws'] as $kind) {
    $n = $kind === '' ? 'fits' : $kind;
    t("setInfoClass $n", function () use ($kind) {
        $i = new SplFileInfo(__FILE__);
        $i->setInfoClass(($kind ?: 'Info') . 'A');
        return $i->getFileInfo();
    });
    t("setFileClass $n", function () use ($kind) {
        $i = new SplFileInfo(__FILE__);
        $i->setFileClass(($kind ?: 'File') . 'B');
        return $i->openFile();
    });
    t("getFileInfo $n", fn() => (new SplFileInfo(__FILE__))->getFileInfo(($kind ?: 'Info') . 'C'));
    t("getPathInfo $n", fn() => (new SplFileInfo(__FILE__))->getPathInfo(($kind ?: 'Info') . 'D'));
}

// Only an aggregate is cast down, so only then is the name looked up.
foreach (['OtherE', 'MissingE', 'ThrowsE', 'AggE'] as $c) {
    t("IteratorIterator of an iterator, $c", fn() => new IteratorIterator(new ArrayIterator([1]), $c));
}
foreach (['OtherF', 'MissingF', 'ThrowsF', 'AggF', 'ArrayObject'] as $c) {
    t("IteratorIterator of an aggregate, $c", fn() => new IteratorIterator(new ArrayObject([1]), $c));
}

// The iterator class of an ArrayObject, also in its serialized form.
foreach (['IterG', 'OtherG', 'MissingG', 'ThrowsG'] as $c) {
    t("new ArrayObject, $c", fn() => (new ArrayObject([], 0, $c))->getIterator());
    t("setIteratorClass, $c", function () use ($c) {
        $o = new ArrayObject;
        $o->setIteratorClass($c . 'H');
        return $o->getIterator();
    });
    $data = [0, [], [], $c . 'I'];
    t("unserialize, $c", fn() => unserialize('O:11:"ArrayObject":' . substr(serialize($data), 2))->getIterator());
    $data[3] = $c . 'J';
    t("__unserialize, $c", function () use ($data) {
        $o = new ArrayObject;
        $o->__unserialize($data);
        return $o->getIterator();
    });
}
