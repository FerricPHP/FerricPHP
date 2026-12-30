<?php
// xml_parse(): what the handlers get (names, attributes, character data in
// pieces, entities, namespaces), the reference counts they see, parsers and
// handlers in cycles, and handlers that throw, change handlers or call back.
class H { public $a=[];
 function s($p,$n,$a){ debug_zval_dump($this); debug_zval_dump($p); debug_zval_dump($n,$a); }
 function e($p,$n){ debug_zval_dump($n); }
 function c($p,$d){ debug_zval_dump($d);} }
$h=new H;
// (Names and texts of more than seven bytes: shorter strings have no count here.)
$p=xml_parser_create();
xml_set_element_handler($p,[$h,'s'],[$h,'e']); xml_set_character_data_handler($p,[$h,'c']);
var_dump(xml_parse($p,'<longer_than_seven attribute="cc and more" another_one="d and more">xx and more<the_second_one/>y and more</longer_than_seven>',true));
$p=xml_parser_create();
xml_set_object($p,$h);
xml_set_element_handler($p,'s','e');
xml_parse($p,'<the_only_one/>',true);
$p=null;
class P { public $p; function __construct(){ $this->p=xml_parser_create(); xml_set_element_handler($this->p,[$this,'s'],null);} function s(){} function __destruct(){echo "d\n";} }
$x=new P; unset($x); echo "a\n"; var_dump(gc_collect_cycles()); echo "b\n";

echo "-- events\n";
$xml = '<?xml version="1.0"?><!DOCTYPE r [<!ENTITY e "ent"><!ENTITY f "<z>zz</z>">]><r xmlns:p="urn:p" A="1" b="&lt;&#233;x"><p:c p:d="2"/>text &amp; &e;&f;<![CDATA[cd]]><!--c--><?pi data?><longer_than_seven longer_attribute="a longer value">' . str_repeat('0123456789', 40) . "</longer_than_seven>\n</r>";
function events(string $xml, int $chunk, array $options = [], ?string $enc = null, bool $ns = false): string {
    $out = '';
    $p = $ns ? xml_parser_create_ns($enc, '|') : xml_parser_create($enc);
    foreach ($options as $k => $v) xml_parser_set_option($p, $k, $v);
    xml_set_element_handler($p, function ($p, $n, $a) use (&$out) { $out .= "<$n " . json_encode($a) . '>'; }, function ($p, $n) use (&$out) { $out .= "</$n>"; });
    xml_set_character_data_handler($p, function ($p, $d) use (&$out) { $out .= "[$d]"; });
    xml_set_processing_instruction_handler($p, function ($p, $t, $d) use (&$out) { $out .= "?$t $d?"; });
    xml_set_default_handler($p, function ($p, $d) use (&$out) { $out .= '{' . $d . '}'; });
    if ($ns) { xml_set_start_namespace_decl_handler($p, function ($p, $x, $u) use (&$out) { $out .= "+$x=$u;"; }); }
    foreach (str_split($xml, $chunk) as $part) if (!xml_parse($p, $part)) return $out . ' error ' . xml_get_error_code($p);
    xml_parse($p, '', true);
    return $out . ' ' . xml_get_current_line_number($p) . ':' . xml_get_current_byte_index($p);
}
echo events($xml, 100000), "\n", events($xml, 100000, [XML_OPTION_CASE_FOLDING => 0]), "\n", events($xml, 100000, [XML_OPTION_CASE_FOLDING => 0], null, true), "\n",
    events($xml, 100000, [XML_OPTION_SKIP_WHITE => 1, XML_OPTION_SKIP_TAGSTART => 2, XML_OPTION_TARGET_ENCODING => 'ISO-8859-1']), "\n";
foreach ([64, 200] as $n) echo md5(preg_replace('/\]\[/', '', events($xml, $n))), "\n";
echo md5(preg_replace('/\]\[/', '', events($xml, 100000))), "\n";
echo "-- into a table\n";
$p = xml_parser_create(); xml_parser_set_option($p, XML_OPTION_SKIP_WHITE, 1); xml_parse_into_struct($p, '<a x="1"> <b>t<c/>u</b><b y="2" z=""/><b>  </b></a>', $v, $i); print_r($v); print_r($i);
echo "-- handlers that fail\n";
$p = xml_parser_create(); xml_set_element_handler($p, function ($p, $n) { echo $n, ' '; if ($n === 'B') throw new Exception('stop'); }, function ($p, $n) { echo "/$n "; });
try { xml_parse($p, '<a><b><c/></b><d/></a>', true); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
$p = xml_parser_create(); xml_set_element_handler($p, function ($p, $n) { echo $n, ' '; try { var_dump(xml_parse($p, '<x/>')); } catch (Error $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; } try { xml_parser_free($p); } catch (Error $e) { echo $e->getMessage(), "\n"; } }, null); xml_parse($p, '<a/>', true);
class Q { public $n = 0; function s($p, $n, $a) { $this->n++; $a['new'] = 1; try { xml_set_character_data_handler($p, [$this, 'd']); } catch (Error $e) { echo $e->getMessage(), ' '; } } function e($p, $n) { try { xml_set_element_handler($p, null, null); } catch (Error $e) { echo $e->getMessage(), ' '; } echo "$n$this->n "; } function d($p, $d) { echo "($d)"; } function __call($m, $a) { echo "$m "; } function __destruct() { echo "~Q\n"; } }
$q = new Q; $p = xml_parser_create(); xml_set_element_handler($p, [$q, 's'], [$q, 'e']); xml_parse($p, '<a>1<b>2</b><c>3</c></a>', true); $q = null; echo "held\n"; $p = null; echo "free\n";
$q = new Q; $p = xml_parser_create(); xml_set_element_handler($p, [$q, 'magic'], [$q, 'also']); xml_parse($p, '<a/>', true); $p = $q = null;
function named($p, $n, &$a = null) { echo $n; $a = 5; } $p = xml_parser_create(); xml_set_element_handler($p, 'named', 'named'); xml_parse($p, '<a b="c"/>', true); echo "\n";
echo "-- strings\n";
$keep = []; $p = xml_parser_create(); xml_parser_set_option($p, XML_OPTION_CASE_FOLDING, 0);
xml_set_element_handler($p, function ($p, $n, $a) use (&$keep) { $keep[] = [$n, $a]; }, function ($p, $n) use (&$keep) { $keep[] = $n; }); xml_set_character_data_handler($p, function ($p, $d) use (&$keep) { $keep[] = $d; });
xml_parse($p, '<some_element attribute="value number 1">character data<some_element attribute="value number 2"/>more text</some_element>', true); $p = null; $keep[0][0][0] = 'S'; debug_zval_dump($keep);
