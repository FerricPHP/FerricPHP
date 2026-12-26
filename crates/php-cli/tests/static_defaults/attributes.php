<?php
// An attribute is instantiated as if from where it stands: errors there have its line.
#[Attribute] class At { function __construct($a) {} }
#[Attribute] class Ex extends Exception { function __construct($a) { parent::__construct(); throw $this; } }
class K { const
  V = UNDEF; }
#[At(UNDEF)] class W {}
#[At([UNDEF])] class X {}
#[At(
  1,
  UNDEF)] class Y {}
#[Ex(1)] class Z {}
#[At(K::V)] class V {}
#[Deprecated] const OLD = 5;
#[At(OLD)] class D {}
#[At()] class F {}
set_error_handler(function ($n, $m, $f, $l) { echo "[$n] $m @$l\n"; return true; });
foreach (str_split('WXYZVDF') as $c) foreach (['newInstance', 'getArguments', '__toString'] as $m) try {
  $r = (new ReflectionClass($c))->getAttributes()[0]->$m(); if (!is_object($r)) var_dump($r); } catch (Throwable $e) { echo $c, $m, ' ', str_replace(__DIR__, '', $e->getMessage()), ' @', $e->getLine(), "\n", str_replace(__DIR__, "", $e->getTraceAsString()), "\n"; }
