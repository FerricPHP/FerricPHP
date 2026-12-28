<?php
$x = new DOMDocument; $x->loadXML("<r>\n\n<a\nb='1'>\n<c/></a>\n<!--k-->\n<?p i?></r>");
$s = new DOMDocument; $s->loadXML("<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>
<xsl:template match='/'><out>
<lre/><xsl:copy-of select='//a'/><xsl:for-each select='//a'><xsl:copy/></xsl:for-each>

<xsl:element name='e'/><xsl:copy-of select='//comment()|//processing-instruction()'/></out></xsl:template></xsl:stylesheet>");
$q = new XSLTProcessor; $q->importStylesheet($s); $d = $q->transformToDoc($x);
foreach ((new DOMXPath($d))->query('//node()') as $n) echo $n->nodeName, ' ', $n->getLineNo(), "\n";
