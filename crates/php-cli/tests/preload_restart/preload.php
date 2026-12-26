<?php
namespace Preloaded\Things;

interface HasConstants {
    const INTERFACE_CONSTANT = "interface constant value";
    const FROM_ANOTHER = ConcreteThing::class . "::" . self::INTERFACE_CONSTANT;
}
enum Colours: string {
    case FirstColour = "first colour";
    case SecondColour = "second colour";
    const DEFAULT_COLOUR = self::SecondColour;
    static function fromLabel(string $label): ?self { return self::tryFrom(strtolower($label)); }
    function label(): string { return ucwords($this->value); }
}
#[\Attribute]
final class Described {
    function __construct(public string $description = "no description", public array $options = ["an option" => "its value"]) {}
}
trait CountsCalls {
    private static array $callCounts = ["the trait's entry" => 10];
    private string $traitProperty = "trait property value";
    /** Counts a call. */
    function countCall(string $whichCall = "default call"): array {
        static $staticVariable = "a static variable";
        self::$callCounts[$whichCall] = (self::$callCounts[$whichCall] ?? 0) + 1;
        return [$whichCall, self::$callCounts, $staticVariable, __TRAIT__, __CLASS__, __METHOD__, __FUNCTION__, $this->traitProperty];
    }
    abstract function describeItself(): string;
}
abstract class AbstractThing implements HasConstants, \JsonSerializable, \Countable {
    protected $protectedDefault = [self::INTERFACE_CONSTANT => ["nested key" => Colours::DEFAULT_COLOUR]];
    static function createInstance(mixed ...$variadicArguments): static { return new static(...$variadicArguments); }
    function jsonSerialize(): mixed { return get_object_vars($this); }
    function count(): int { return array_sum(array_map("strlen", array_keys($this->protectedDefault))); }
}
#[Described("a described class", options: ["another option" => 2])]
class ConcreteThing extends AbstractThing {
    use CountsCalls { countCall as protected countUnderAnotherName; }
    public readonly string $readonlyProperty;
    function __construct(string $namedArgument = "constructor default") { $this->readonlyProperty = $namedArgument; }
    function __get($undefinedName) { return "magic {$undefinedName} of " . static::class; }
    function __call($undefinedMethod, $methodArguments) { return [$undefinedMethod, ...$methodArguments]; }
    static function __callStatic($undefinedMethod, $methodArguments) { return "static {$undefinedMethod}"; }
    function describeItself(): string {
        return sprintf("%s with %s", static::class, implode(", ", array_map(fn($number) => str_pad((string)$number, 4, "-", STR_PAD_LEFT), [1, 22, 333])));
    }
    function useAlias() { return $this->countUnderAnotherName("by its alias"); }
    function closureResult() {
        $capturedValue = "captured value";
        return (function ($closureArgument) use ($capturedValue) { return array_merge([$capturedValue], array_reverse($closureArgument)); })(["closure argument", "second argument"]);
    }
    function generatedValues() { foreach (["first yielded", "second yielded"] as $keyName => $valueName) { yield "key {$keyName}" => $valueName; } }
    function caughtException() {
        try { throw new \InvalidArgumentException("the exception's message", 42, new \LogicException("previous message")); }
        catch (\RuntimeException | \InvalidArgumentException $exception) { return [$exception->getMessage(), $exception->getPrevious()->getMessage(), get_class($exception), $exception->getLine()]; }
    }
}
function string_switch($subjectValue) {
    switch ($subjectValue) { case "first case value": return "the first case"; case "second case value": return "the second case"; case "third case value": return "the third case"; }
    return match ($subjectValue) { "first match value" => "matched the first", "second match value" => "matched the second", default => "matched nothing" };
}
function default_arguments(array $arrayOption = ["default key" => HasConstants::INTERFACE_CONSTANT, 7 => PHP_INT_SIZE], $objectOption = new Described("made in an initializer")) {
    return [$arrayOption, $objectOption];
}
if (PHP_VERSION_ID > 80000) {
    function declared_late() { return namespace\string_switch("second match value") . " by " . __FUNCTION__; }
}
class_alias(ConcreteThing::class, "Preloaded\\AliasOfThing");
