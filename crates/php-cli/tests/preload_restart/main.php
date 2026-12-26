<?php
use Preloaded\Things\{AbstractThing, Colours, ConcreteThing, Described, HasConstants};
require __DIR__ . "/lib.php";
if ($_SERVER["QUERY_STRING"] === "none") { echo "none"; return; }
if ($_SERVER["QUERY_STRING"] === "reset") { echo json_encode(opcache_reset()); return; }
$show = function (string $what, mixed $value) { echo $what, ": ", json_encode($value), "\n"; };
foreach (["thing" => ConcreteThing::createInstance(), "child" => NotPreloadedChild::createInstance(namedArgument: "a named argument"), "alias" => new Preloaded\AliasOfThing("by alias")] as $name => $thing) {
    $show("$name class", [get_class($thing), get_parent_class($thing), array_values(class_implements($thing)), class_uses($thing)]);
    $show("$name properties", $thing);
    $show("$name count", count($thing));
    $show("$name describe", $thing->describeItself());
    $show("$name trait", [$thing->countCall(), $thing->countCall("another call"), $thing->useAlias()]);
    $show("$name magic", [$thing->undefinedProperty, $thing->undefinedMethod("an argument"), $thing::undefinedStatic()]);
    $show("$name closure", $thing->closureResult());
    $show("$name generator", iterator_to_array($thing->generatedValues()));
    $show("$name exception", $thing->caughtException());
    $show("$name constants", (new ReflectionClass($thing))->getConstants());
}
$show("child method", (new NotPreloadedChild)->childMethod());
$show("enum", [Colours::cases(), Colours::fromLabel("FIRST COLOUR")?->label(), Colours::DEFAULT_COLOUR->name, Colours::fromLabel("no colour")]);
$show("switch", array_map('Preloaded\Things\string_switch', ["first case value", "third case value", "first match value", "something else"]));
$show("defaults", Preloaded\Things\default_arguments());
$show("late", Preloaded\Things\declared_late());
$show("not preloaded", not_preloaded_function());
$show("attributes", (new ReflectionClass(ConcreteThing::class))->getAttributes()[0]->newInstance());
foreach (["countCall", "describeItself", "__construct", "createInstance"] as $method) { echo new ReflectionMethod(ConcreteThing::class, $method); }
$show("doc comment", (new ReflectionMethod(ConcreteThing::class, "countCall"))->getDocComment());
$show("functions", array_values(array_filter(get_defined_functions()["user"], fn($f) => str_starts_with($f, "preloaded"))));
$show("classes", array_values(array_filter(get_declared_classes(), fn($c) => str_starts_with($c, "Preloaded"))));
try { $thing = new ConcreteThing; $thing->readonlyProperty = "changed"; } catch (Error $e) { $show("error", [$e->getMessage(), $e->getLine()]); }
try { Preloaded\Things\default_arguments("no array"); } catch (TypeError $e) { $show("type error", str_replace(__DIR__, "", $e->getMessage())); }
