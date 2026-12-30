<?php
// XMLReader: every property, attribute access and move over every kind of
// node; next(), expand() and the read*() methods; what the values share.
// Left out: documents that are not well-formed (their errors and the nodes
// delivered before them differ between libxml2's versions), and the warning
// of 2.9 that readString() of an attribute is not implemented.
$P=['attributeCount','baseURI','depth','hasAttributes','hasValue','isDefault','isEmptyElement','localName','name','namespaceURI','nodeType','prefix','value','xmlLang'];
function show($r,$t){ global $P; $o=[]; foreach($P as $p){ if($p=='baseURI') continue; try { $v=$r->$p; } catch(Error $e) { $v="!".$e->getMessage(); } $o[]=is_bool($v)?($v?'T':'F'):(is_int($v)?$v:json_encode($v)); } echo $t,' ',implode(' ',$o),"\n"; }
$docs=[
 'plain'=>['<a><b id="1" k="">t</b><c/><d></d> <!--c--><?pi x y?><![CDATA[cd]]><e>
 </e></a>',0],
 'ns'=>['<x:a xmlns:x="u" xmlns="d" x:id="1" id="2" xml:lang="en" xml:id="q"><b x:id="3" xml:space="preserve">t</b><c xml:lang="de"><d/></c></x:a>',0],
 'ent'=>['<!DOCTYPE a [<!ENTITY e "ee"><!ENTITY f "<z>zz</z>"><!ATTLIST a dd CDATA "def">]><a p="1&e;2" q="&lt;&#65;">x&e;y&f;w</a>',0],
 'entsub'=>['<!DOCTYPE a [<!ENTITY e "ee"><!ENTITY f "<z>zz</z>"><!ATTLIST a dd CDATA "def">]><a p="1&e;2" q="&lt;&#65;">x&e;y&f;w</a>',LIBXML_NOENT],
 'dtdattr'=>['<!DOCTYPE a [<!ELEMENT a ANY><!ATTLIST a dd CDATA "def">]><a z="1"/>',LIBXML_DTDATTR],
 'blank'=>["<a>\n <b> </b>\n</a>",LIBXML_NOBLANKS],
 'cdata'=>["<a><![CDATA[x]]>y<![CDATA[ ]]></a>",LIBXML_NOCDATA],
];
foreach($docs as $n=>[$x,$f]){ echo "== $n\n"; $r=new XMLReader; var_dump($r->XML($x,null,$f)); show($r,'pre');
 while(@$r->read()){ show($r,'node'); 
  foreach(['id','k','x:id','xml:lang','xmlns','xmlns:x','p','q','dd','lang','zzz'] as $a){ $v=$r->getAttribute($a); if($v!==null) echo "  get $a=",json_encode($v),"\n"; }
  foreach([['id','u'],['lang','http://www.w3.org/XML/1998/namespace'],['x','http://www.w3.org/2000/xmlns/'],['xmlns','http://www.w3.org/2000/xmlns/'],['id','d']] as [$a,$u]) {$v=$r->getAttributeNs($a,$u); if($v!==null) echo "  getns $a $u=",json_encode($v),"\n"; }
  for($i=-1;$i<7;$i++){ $v=$r->getAttributeNo($i); if($v!==null) echo "  no $i=",json_encode($v),"\n"; }
  foreach(['x','xml','q'] as $a){ $v=$r->lookupNamespace($a); if($v!==null) echo "  look $a=",json_encode($v),"\n"; }
  while($r->moveToNextAttribute()) { show($r,'  attr'); echo '   ',json_encode([$r->getAttribute('id'),$r->getAttributeNo(0),@$r->readString()]),"\n"; }
  var_dump($r->moveToElement()); show($r,'back');
  foreach(['id','x:id','xml:lang','xmlns','xmlns:x','lang'] as $a) if($r->moveToAttribute($a)) show($r,"  to $a");
  foreach([['id','u'],['lang','http://www.w3.org/XML/1998/namespace'],['x','http://www.w3.org/2000/xmlns/'],['xmlns','http://www.w3.org/2000/xmlns/'],['id','d']] as [$a,$u]) if($r->moveToAttributeNs($a,$u)) show($r,"  tons $a $u");
  if($r->moveToFirstAttribute()) show($r,'  first'); if($r->moveToAttributeNo(1)) show($r,'  no1');
  echo '  ',json_encode([@$r->readString(),$r->readInnerXml(),$r->readOuterXml()]),"\n";
 }
 show($r,'post'); var_dump(@$r->read()); @$r->next(); show($r,'post2'); $r->close(); }
function t($r){ return $r->nodeType.':'.$r->name.':'.$r->depth.':'.json_encode($r->value).($r->isEmptyElement?'E':''); }
$docs=['<a><b/><c>t<d>u</d></c></a>','<a><b/><c>t<d>u</d></c><!--x--><e></e><f/>z</a>','<a><b><c/></b><b/></a><!--p-->','<?xml version="1.0"?><!-- q --><!DOCTYPE a [<!ENTITY e "x<y/>z">]><a>1&e;2<b>&e;</b></a>'];
foreach($docs as $x) for($skip=1;$skip<9;$skip++){ $r=new XMLReader; $r->XML($x); $o=[]; for($i=0;$i<$skip;$i++) if($r->read()) $o[]=t($r); else break; $o[]='|'; $n=0; while($r->next() && $n++<20) $o[]=t($r); echo implode(' ',$o),"\n"; 
 $r->XML($x); $o=[]; for($i=0;$i<$skip;$i++) if($r->read()) $o[]=t($r); else break; $o[]='N'; $n=0; while($r->next('b') && $n++<20) $o[]=t($r); echo implode(' ',$o),"\n"; 
 $r->XML($x); while($r->read()){ $e=@$r->expand(); if(!$e) {echo "noexp "; continue;} $d=new DOMDocument; $e=$d->importNode($e,true); if($e) echo $d->saveXML($e),' '; } echo "\n";
 $r->XML($x); while($r->read()){ echo json_encode([$r->readString(),$r->readInnerXml(),$r->readOuterXml()]),' '; } echo "\n";
}
$r=new XMLReader; $r->XML('<a xml:base="http://x/y/"><b xml:base="z"><c/></b><d xml:space="default"> <e xml:space="preserve"> </e></d></a>'); while($r->read()) echo t($r),$r->baseURI==getcwd().'/'?'CWD':$r->baseURI,"\n";

echo "== properties\n";
class R extends XMLReader { public $mine = 1; public function __destruct() { echo "~R\n"; } }
$r = new R; var_dump($r->name, $r->nodeType, $r->mine, isset($r->name), isset($r->value), empty($r->depth), $r->nothing ?? 'default');
try { $r->name = 'x'; } catch (Error $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; }
try { var_dump($r->read()); } catch (Error $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; }
$r->XML('<element_name longer_than_seven="value of some length">text of some length</element_name>'); $r->read();
$n = 'name'; $s = $r->$n; $t = $r->name; debug_zval_dump($s, $r->localName, $r->getAttribute('longer_than_seven')); $r->read(); debug_zval_dump($r->value, $r->name); $v = $r->value; $r->read(); var_dump($v, $r->nodeType === XMLReader::END_ELEMENT);
foreach (['getAttribute', 'getAttributeNo', 'moveToAttribute', 'moveToAttributeNo', 'lookupNamespace'] as $m) foreach (['', 1, null, []] as $w) { try { echo $m, ' ', json_encode($w), ' '; var_dump(@$r->$m($w)); } catch (Error $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; } }
$r = null; echo "gone\n";
$r = XMLReader::fromString('<l><i n="1">a</i><i n="2">b</i></l>'); $sum = 0; while ($r->read()) if ($r->nodeType == XMLReader::ELEMENT && $r->name === 'i') { $x = simplexml_import_dom($r->expand(new DOMDocument)); $sum += (int)$x['n']; echo $x, ' '; $keep[] = $x; } echo $sum, "\n"; $r->close(); foreach ($keep as $x) echo $x->asXML(); echo "\n";
// A longer document, read in more than one piece.
$x = '<list>'; for ($i = 0; $i < 700; $i++) $x .= "<item id=\"$i\" name=\"item number $i\"><t>text $i &lt;&amp;</t><!--$i--></item>\n"; $x .= '</list>';
$r = XMLReader::fromString($x); $h = hash_init('crc32b'); $c = 0;
while ($r->read()) { $c++; hash_update($h, "$r->nodeType $r->name $r->depth $r->value $r->attributeCount " . $r->getAttribute('name') . "\n"); } echo $c, ' ', hash_final($h), "\n";
$f = tempnam(sys_get_temp_dir(), 'c27'); file_put_contents($f, $x); $r = new XMLReader; $r->open($f); $c = 0; while ($r->read()) if ($r->nodeType === 3) $c += strlen($r->value); echo $c, "\n"; $r->close(); unlink($f);
