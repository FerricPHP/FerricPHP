<?php
// Comments and processing instructions with characters or hyphens they may not
// have, in content, before the root and in the document type. Left out: what
// LIBXML_RECOVER keeps of a document type with bytes that are not UTF-8.
libxml_use_internal_errors(true);
$cs = ['a--b', '--b', 'a---', 'a--b--c-d---e', "a\r\nb\rc", "a\x01b", "a\x01b--c", "é--b", "x\xffy", '-', '-a', "\n--\n--", '>', "a--é--b", str_repeat('0123456789', 7) . '--z'];
foreach ($cs as $i => $c) foreach (["<a><!--$c--></a>", "<!--$c--><a/>", "<!DOCTYPE a [<!--$c-->]><a/>", "<!DOCTYPE a [<!ENTITY x 'y'><?p $c?>]><a/>", "<a><?p $c?></a>"] as $j => $x) {
  foreach ([0, LIBXML_RECOVER] as $o) { if ("$i.$j.$o" == '8.2.1' || "$i.$j.$o" == '8.3.1') continue;
  $d = new DOMDocument; echo "$i.$j.$o ", (int)$d->loadXML($x, $o), " ", json_encode($d->saveXML(), JSON_PARTIAL_OUTPUT_ON_ERROR), "\n";
  foreach (libxml_get_errors() as $e) echo "  $e->level $e->code l$e->line c$e->column ", json_encode($e->message, JSON_PARTIAL_OUTPUT_ON_ERROR), "\n"; libxml_clear_errors(); }
}
