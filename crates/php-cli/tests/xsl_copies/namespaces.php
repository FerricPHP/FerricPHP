<?php
require __DIR__ . '/lib.inc';
$tree = "<a:n a:x='1' y='2' xmlns:b='urn:b'><b:m b:z='3'/><plain/></a:n><a:n2/>text";
$var = "<xsl:variable name='v'>$tree</xsl:variable>";
$copy = "<xsl:copy-of select='\$v'/>";
$xml = "<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>";
out('global variable', $copy, $var);
out('local variable', "$var$copy");
out('parameter', $copy, str_replace('variable', 'param', $var));
out('variable of a variable', "<xsl:copy-of select='\$w'/>", "$var<xsl:variable name='w'><w>$copy</w></xsl:variable>");
out('exsl:node-set()', "<xsl:copy-of select='exsl:node-set(\$v)'/><xsl:copy-of select='exsl:node-set(\$v)/*/*'/>", $var);
out('attributes of a variable', "<xsl:copy-of select='exsl:node-set(\$v)//@*'/>", $var);
out('the root', "<xsl:copy-of select='/*'/>", '', $xml);
out('an element below it', "<xsl:copy-of select='/*/*'/>", '', $xml);
out('other namespaces around it', "<in xmlns='urn:o' xmlns:p='urn:q'><xsl:copy-of select='/*/*'/></in>", '', $xml);
out('document()', "<xsl:copy-of select='document(\"source.xml\")'/>");
out('below a document()', "<xsl:copy-of select='document(\"source.xml\")//@*[name() = \"f:b\"]'/><xsl:copy-of select='document(\"source.xml\")/*/*'/>");
out('document() in a variable', $copy, "<xsl:variable name='v'><xsl:copy-of select='document(\"source.xml\")/*/*'/></xsl:variable>");
out('key()', "<xsl:copy-of select='key(\"k\", \"1\")'/>", "<xsl:key name='k' match='*' use='@y'/>", str_replace("y='2'", "y='1'", $xml));
function whole() { return doc("<h:a xmlns:h='urn:h' h:b='1'><h:c/><d xmlns='urn:i'/></h:a>"); }
function element() { return whole()->documentElement; }
function inner() { return element()->firstChild; }
function same($nodes) { return $nodes[0]; }
foreach (['whole()', 'element()', 'inner()', 'same(/*/*)', 'same(exsl:node-set($v)/*)'] as $f)
    out("a function: $f", "<xsl:copy-of select='php:function(\"" . strtr($f, ['()' => '")', 'same(' => 'same", ']) . "'/>", $var, $xml);
