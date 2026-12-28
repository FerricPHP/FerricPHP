<?php
require __DIR__ . '/lib.inc';
$xml = "<r xmlns='urn:d' xmlns:p='urn:p' p:o='0'><p:a p:x='1' y='2' xmlns:p='urn:p'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text</r>";
$each = fn($what) => "<xsl:for-each select='$what'><xsl:copy>content</xsl:copy></xsl:for-each>";
run('identity', "<xsl:template match='@*|node()'><xsl:copy><xsl:apply-templates select='@*|node()'/></xsl:copy></xsl:template>", $xml);
out('xsl:copy of elements', $each('//*'), '', $xml);
out('of attributes', $each('//@*'), '', $xml);
out('of text, comments and instructions', $each('//text()|//comment()|//processing-instruction()'), '', $xml);
out('of namespace nodes', $each('/*/namespace::*'), '', $xml);
out('of namespace nodes, on an element in one', "<n:in xmlns:n='urn:n'>" . $each('/*/namespace::*') . '</n:in>', '', $xml);
out('xsl:copy-of namespace nodes', "<n:in xmlns:n='urn:n' xmlns:p='urn:other'><xsl:copy-of select='/*/namespace::*'/></n:in>", '', $xml);
out('attributes that come too late', "<k/><xsl:copy-of select='//@y'/>", '', $xml);
out('namespace nodes that come too late', "<k/><xsl:copy-of select='/*/namespace::p'/>", '', $xml);
out('an entity in a text and in an attribute', "<xsl:copy-of select='/*'/>", '', "<!DOCTYPE r [<!ENTITY e 'ent'>]><r a='x&e;y'>1&e;2</r>");
