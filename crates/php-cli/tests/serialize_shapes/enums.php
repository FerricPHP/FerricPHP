<?php
// A constant expression, constant() and unserialize() make the case they
// name and no other: the object numbers show it.
enum Suit: string { case Hearts = 'H'; case Spades = 'S'; case Clubs = 'C'; const Best = self::Clubs; }
enum Plain { case A; case B; case C; }
class Holder { public $a = Suit::Spades; const B = Plain::C; }
$n = fn ($o) => spl_object_id($o);
$first = new stdClass;
echo $n($first), "\n";
$h = new Holder;
echo $n($h), ' ', $n($h->a), ' ', $n(Holder::B), "\n";
$u = unserialize('E:7:"Plain:B";');
echo $n($u), ' ', $n(new stdClass), "\n";
echo $n(constant('Suit::Hearts')), ' ', $n(Suit::Best), "\n";
$cases = array_map($n, Suit::cases());
echo implode(' ', $cases), "\n";
echo implode(' ', array_map($n, Plain::cases())), "\n";
echo $n((new ReflectionEnum('Plain'))->getCase('A')->getValue()), "\n";
echo $n(Suit::from('S')), ' ', $n(Suit::tryFrom('H')), ' ', $n(new stdClass), "\n";
var_dump(Suit::Best === Suit::Clubs, $h->a === Suit::Spades, $u === Plain::B);
