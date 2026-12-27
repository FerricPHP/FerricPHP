<?php
class OnlyGet extends DateInterval { function __get($n) { echo "__get($n) "; return $n === 'null' ? null : "got $n"; } }
class GetIsset extends DateInterval { function __get($n) { echo "__get($n) "; return $n === 'null' ? null : "got $n"; } function __isset($n) { echo "__isset($n) "; return $n !== 'no'; } }
class OnlyIsset extends DateInterval { function __isset($n) { echo "__isset($n) "; return $n !== 'no'; } }
class PlainGet { function __get($n) { echo "__get($n) "; return "got $n"; } }
foreach ([new OnlyGet('P1D'), new GetIsset('P1D'), new OnlyIsset('P1D'), new PlainGet] as $o) {
    echo get_class($o), "\n";
    foreach (['years', 'null', 'no', 'd'] as $n) {
        echo "  isset $n: "; var_dump(isset($o->$n));
        echo "  empty $n: "; var_dump(empty($o->$n));
        echo "  ?? $n: "; var_dump($o->$n ?? 'default');
    }
    echo "  literal: "; var_dump(isset($o->years), isset($o->years), empty($o->years), $o->years ?? 'default', property_exists($o, 'years'));
}
