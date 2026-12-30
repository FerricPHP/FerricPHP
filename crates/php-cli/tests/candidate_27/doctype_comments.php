<?php
// Comments and processing instructions of a document type, through DOM,
// SimpleXML, Dom\XMLDocument, XMLReader and xml_parser (whole, in chunks of 7
// bytes, byte by byte). Left out: a comment the document ends in, whose errors
// depend on the chunk size.
$ps = [
 "<!DOCTYPE a [<!--c--><?p d?><!ELEMENT a ANY>\n<!--e\nf--><!--a--b--><?q?><!---->]><a><!--in--></a>",
 "<!DOCTYPE a [<!--c-->]><a/>",
 "<!DOCTYPE a [<!--c--><?p d?><!ENTITY e 'x'><!--e\nf--><?q?><!---->]><a>&e;</a>",
 "<!DOCTYPE a [<!ENTITY % pe '<!--in pe--><?r s?><!ELEMENT b ANY>'> %pe; <!--after-->]><a/>",
 "<!DOCTYPE a [\n<!--x--y-->\n]><a/>",
 "<!DOCTYPE a [\n<!--x--->\n]><a/>",
 "<!DOCTYPE a [\n<?xml version='1.0'?>\n]><a/>",
 "<!DOCTYPE a [\n<?b:c d?><!--é\x01-->\n]><a/>",
];
libxml_use_internal_errors(true);
function errs() { foreach (libxml_get_errors() as $e) echo "  err $e->code l$e->line c$e->column ", trim($e->message), "\n"; libxml_clear_errors(); }
foreach ($ps as $i => $x) {
  echo "== $i\n";
  foreach ([0, LIBXML_NOENT, LIBXML_DTDLOAD] as $o) {
    $d = new DOMDocument; var_dump($d->loadXML($x, $o)); errs();
    if ($o == 0 && $d->documentElement) { echo $d->saveXML(); echo "int: "; var_dump($d->doctype->internalSubset);
      $c = clone $d; unset($d); echo "clone: ", $c->saveXML(); unset($c); }
  }
  $s = simplexml_load_string($x); errs(); if ($s) echo $s->asXML();
  try { $m = Dom\XMLDocument::createFromString($x); echo $m->saveXml(), "\n"; $c = clone $m; echo $c->saveXml(), "\n"; } catch (Throwable $e) { echo $e->getMessage(), "\n"; } errs();
  $r = new XMLReader; $r->XML($x); while ($r->read()) { echo "$r->nodeType:$r->name:$r->value\n"; if ($r->nodeType == 10) echo $r->readOuterXml(), "\n"; } errs();
  foreach ([strlen($x), 7, 1] as $n) {
  $p = xml_parser_create();
  $pos = fn() => xml_get_current_line_number($p) . '/' . xml_get_current_column_number($p) . '/' . xml_get_current_byte_index($p);
  $log = '';
  xml_set_processing_instruction_handler($p, function ($q, $t, $d) use (&$log, $pos) { $log .= "PI[$t|$d]@" . $pos() . "\n"; });
  xml_set_default_handler($p, function ($q, $d) use (&$log, $pos) { $log .= "DEF[$d]@" . $pos() . "\n"; });
  xml_set_element_handler($p, function ($q, $t) use (&$log) { $log .= "<$t>"; }, function ($q, $t) use (&$log) { $log .= "</$t>\n"; });
  $ok = 1; foreach (str_split($x, $n) as $c) $ok = $ok && xml_parse($p, $c); $ok = $ok && xml_parse($p, '', true);
  echo "sax n", $n > 7 ? 'all' : $n, " $ok ", xml_get_error_code($p), " ", $pos(), "\n$log"; unset($p, $pos);
  }
}
