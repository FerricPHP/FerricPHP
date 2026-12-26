<?php
// Not preloaded: its strings fill the place a restart emptied.
function not_preloaded_function($notPreloadedArgument = "not preloaded default") { return str_replace("not preloaded", "from the segment", $notPreloadedArgument); }
class NotPreloadedChild extends Preloaded\Things\ConcreteThing {
    const CHILD_CONSTANT = parent::FROM_ANOTHER . " and more";
    public $childProperty = "child property value";
    function describeItself(): string { return "child of " . parent::describeItself(); }
    function childMethod() { return array_filter(["kept value", "", "another kept value"], "strlen"); }
}
