<?php
// document() of documents that were loaded from strings and of files, a
// result tree fragment beside a node-set, and generate-id().
$dir = sys_get_temp_dir() . '/xsl_exslt_' . getmypid();
mkdir($dir);
file_put_contents("$dir/a.xml", "<a> <b id='1'>x</b> <c xml:space='preserve'> </c><b id='2'>y</b></a>");
chdir($dir);
function kinds(...$arguments): string
{
    return implode(',', array_map(fn ($a) => is_array($a) ? implode('+', array_map('get_class', $a)) : gettype($a) . " $a", $arguments));
}
set_error_handler(function ($no, $msg) {
    echo '  ', trim(preg_replace('/^\S+\(\): |file \S+ /', '', $msg)), "\n";
    return true;
});
foreach ([
    "<xsl:copy-of select=\"document('')\"/>",
    "<xsl:value-of select=\"count(document('')//xsl:template)\"/>",
    "<xsl:copy-of select=\"document('a.xml')\"/>",
    "<xsl:value-of select=\"count(document('a.xml') | document('a.xml'))\"/>",
    "<xsl:value-of select=\"count(document('a b.xml'))\"/>",
    "<xsl:value-of select='generate-id(//v[1])'/>,<xsl:value-of select='generate-id(//v[2])'/>,<xsl:value-of select='generate-id(//v[1])'/>",
    "<xsl:value-of select='generate-id(1)'/>",
    "<xsl:value-of select=\"php:function('kinds', /, //v, \$f, 'x')\"/>",
    "<xsl:value-of select=\"concat(\$f, '|', exsl:object-type(\$f), '|', count(exsl:node-set(\$f)/i))\"/>",
    "<xsl:value-of select='count(\$f/i)'/>",
    "<xsl:for-each select='\$f'>x</xsl:for-each>",
] as $content) {
    foreach (['', "<xsl:strip-space elements='a'/>"] as $top) {
        $sheet = new DOMDocument;
        $sheet->loadXML("<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:exsl='http://exslt.org/common' xmlns:php='http://php.net/xsl' exclude-result-prefixes='exsl php'><xsl:output omit-xml-declaration='yes'/>$top<xsl:template match='/'><xsl:variable name='f'><i>1</i><i>2</i></xsl:variable><o>$content</o></xsl:template></xsl:stylesheet>");
        $source = new DOMDocument;
        $source->loadXML('<r><v>3</v><v>10</v></r>');
        $processor = new XSLTProcessor;
        $processor->registerPHPFunctions();
        $processor->importStylesheet($sheet);
        echo trim((string) $processor->transformToXml($source)), "\n";
    }
}
unlink("$dir/a.xml");
chdir('/');
rmdir($dir);
