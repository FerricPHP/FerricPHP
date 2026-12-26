<?php
final class Loader {
    public $asked = [];
    function __construct(private string $dir) {}
    function load($class) {
        $this->asked[] = $class;
        if (is_file($file = "$this->dir/$class.php")) {
            include $file;
        }
    }
}
function site($o) {
    $r = '';
    foreach (['a', 'b'] as $ignored) {
        try { $r .= $o->a . ','; } catch (Error $e) { $r .= '<' . $e->getMessage() . '>,'; }
        try { $r .= $o->m() . ','; } catch (Error $e) { $r .= '<' . $e->getMessage() . '>,'; }
        try { $r .= $o->hid() . ','; } catch (Error $e) { $r .= '<' . $e->getMessage() . '>,'; }
        try { $r .= $o->p() . ','; } catch (Error $e) { $r .= '<' . $e->getMessage() . '>,'; }
        $r .= (isset($o->t) ? $o->t : '-') . (isset($o->low) ? $o->low : '-') . ';';
    }
    return $r;
}
function statics() {
    $r = '';
    foreach (['Plain' => 'n', 'Body' => 's', 'Kid' => 's', 'Uses' => 'seen', 'Lone' => 'made'] as $c => $p) {
        try { $r .= "$c=" . $c::$$p . ' '; } catch (Error $e) { $r .= '<' . $e->getMessage() . '> '; }
    }
    return $r . (property_exists('Plain', 'list') ? count(Plain::$list = [...Plain::$list, 1]) : '-');
}
