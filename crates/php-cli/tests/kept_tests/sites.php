<?php
class MyError extends Exception { } class SubError extends MyError { }
class Plain { static function self($o) { return [$o instanceof self, $o instanceof static]; } }
class SubPlain extends Plain { }
function tests($o) { return [$o instanceof K, !($o instanceof K), $o instanceof K ? 'yes' : 'no', $o instanceof Plain, $o instanceof Countable, $o instanceof Throwable, $o instanceof \Nowhere\Atall]; }
function branch($o) { if ($o instanceof K) { return 'K'; } if (!$o instanceof Plain) { return 'neither'; } return 'Plain'; }
function caught($f) { try { $f(); return 'none'; } catch (K $e) { return 'K ' . get_class($e); } catch (MyError $e) { return 'MyError ' . get_class($e); } catch (\Nowhere\Error | Exception) { return 'Exception'; } }
function last($f) { try { try { $f(); } catch (K $e) { return 'K ' . $e->getMessage(); } finally { echo '[finally]'; } } catch (Throwable $t) { return 'out ' . get_class($t); } return 'none'; }
function either($f) { try { return $f(); } catch (\Nowhere\Error | K | LogicException $e) { return 'either ' . get_class($e); } }
