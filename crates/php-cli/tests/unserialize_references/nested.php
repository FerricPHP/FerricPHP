<?php
// Builtin objects inside the texts that unserialize() of the older SPL methods, `C:` and a session's data
// read piece by piece: the elements of their data are no references there either.
$object = 'O:11:"ArrayObject":4:{i:0;i:0;i:1;a:1:{i:0;i:7;}i:2;a:0:{}i:3;N;}';
$texts = [
    'ArrayObject' => ["x:i:0;a:1:{i:0;{$object}};m:a:0:{}", "x:i:0;a:2:{i:0;{$object}i:1;R:7;};m:a:0:{}"],
    'SplObjectStorage' => ["x:i:1;{$object},N;;m:a:0:{}", "x:i:1;{$object},{$object};m:a:0:{}"],
    'SplQueue' => ["i:4;:{$object}", "i:4;:{$object}:{$object}"],
];
foreach ($texts as $class => $list) {
    foreach ($list as $text) {
        $o = new $class;
        try {
            $o->unserialize($text);
            foreach ($o as $v) {
                echo $class, ': ', get_debug_type($v), ' ', json_encode($v), "\n";
            }
        } catch (Exception $e) {
            echo $class, ': ', $e::class, ': ', $e->getMessage(), "\n";
        }
    }
}
class Old implements Serializable
{
    public $value;
    function serialize() { return serialize($this->value); }
    function unserialize($text) { $this->value = unserialize($text); }
    function __serialize(): array { return [$this->value]; }
    function __unserialize(array $data): void { [$this->value] = $data; }
}
$c = unserialize('C:3:"Old":' . strlen($object) . ":{{$object}}");
echo 'C: ', get_debug_type($c->value), ' ', json_encode($c->value), "\n";
