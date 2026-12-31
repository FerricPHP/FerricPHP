<?php // the handles of new objects, and what is left of preload.php's; then leaves objects of its own
$a = new stdClass; $b = new Box; $gc = gc_status();
echo json_encode([spl_object_id($a), spl_object_id($b), spl_object_id($b->suit), spl_object_id(Box::memo()), Box::$one, Small::$list, Box::$f, Box::$fiber,
    counter(), defined('KEPT'), count(spl_autoload_functions()), $gc['runs'], $gc['roots']]);
$b->self = $b; Box::$one = new Small; Box::$list[] = $a; counter(); unset($a, $b);
