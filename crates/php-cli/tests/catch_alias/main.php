<?php
// `catch` names a class: by an alias too, of the exception's class, an ancestor or an interface.
class Real extends Exception {}
class Sub extends Real {}
interface Marker {}
class Marked extends Exception implements Marker {}
class_alias('Real', 'Alias');
class_alias('Marker', 'MarkerAlias');
class_alias('Alias', 'Lib\Second');
spl_autoload_register(function ($c) { echo "(autoload $c)"; });

function run($what, $f) {
    for ($i = 0; $i < 2; $i++) {
        try { echo $what, ': ', $f(), "\n"; } catch (Throwable $e) { echo 'not caught, ', get_class($e), "\n"; }
    }
}
foreach (['Real', 'Sub', 'Alias', 'Lib\Second', 'Marked'] as $c) {
    run("$c by alias", function () use ($c) { try { throw new $c; } catch (Alias $e) { return get_class($e); } });
    run("$c by an alias of the alias", function () use ($c) { try { throw new $c; } catch (\Lib\Second $e) { return get_class($e); } });
    run("$c by an interface's alias", function () use ($c) { try { throw new $c; } catch (MARKERALIAS) { return 'yes'; } });
    run("$c in a list", function () use ($c) { try { throw new $c; } catch (LogicException | Alias | MarkerAlias $e) { return get_class($e); } });
    run("$c by its name after others", function () use ($c) { try { throw new $c; } catch (Missing $e) { return 'missing'; } catch (Sub $e) { return 'sub'; } catch (Real | Marked $e) { return 'real'; } });
}
// An alias made after the site ran once.
function late() { try { throw new Marked; } catch (Later $e) { return get_class($e); } }
run('before the alias', 'late');
class_alias('Marked', 'Later');
run('after the alias', 'late');
// From a function called, with a finally on the way, and in a generator.
function thrower() { try { throw new Sub('deep'); } finally { echo '[finally]'; } }
run('from a call', function () { try { thrower(); } catch (Alias $e) { return $e->getMessage(); } });
run('in a generator', function () { $g = (function () { try { yield 1; } catch (Alias $e) { yield get_class($e); } })(); $g->current(); return $g->throw(new Sub); });
