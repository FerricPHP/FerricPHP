<?php
// Includes itself once while it runs.
static $depth = 0;
$depth++;
$mine = $depth;
if (!isset($GLOBALS['inside'])) {
    $GLOBALS['inside'] = true;
    $inner = include __FILE__;
    return "outer $mine/$depth, inner $inner";
}
return "$mine/$depth";
