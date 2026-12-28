<?php
set_error_handler(function ($n, $m) { echo '  warning: ', preg_replace('/file \S+ line/', 'line', $m), "\n"; return true; });
function doc($xml) { $d = new DOMDocument; $d->loadXML($xml); return $d; }
function xsl($body) {
    $s = doc("<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a' exclude-result-prefixes='php exsl a'><xsl:output omit-xml-declaration='yes'/>$body</xsl:stylesheet>");
    $s->documentURI = __DIR__ . '/sheet.xsl';
    $q = new XSLTProcessor; $q->registerPHPFunctions(); $q->importStylesheet($s);
    return $q;
}
// The result as text, and the names in the one that is a document.
function run($name, $body, $xml = '<r/>') {
    echo "== $name\n";
    $text = xsl($body)->transformToXml(doc($xml));
    echo is_string($text) ? trim($text) : var_export($text, true), "\n";
    $d = xsl($body)->transformToDoc(doc($xml));
    if (!$d) {
        var_dump($d);
        return;
    }
    $junk = [];
    for ($i = 0; $i < 50; $i++) $junk[] = doc("<j$i xmlns:j='urn:junk$i'/>");
    unset($junk);
    foreach ((new DOMXPath($d))->query('//* | //@*') as $n) echo $n->nodeName, '{', $n->namespaceURI, '} ';
    echo "\n";
}
// ... of a template for the document node.
function out($name, $content, $top = '', $xml = '<r/>') { run($name, "$top<xsl:template match='/'><out>$content</out></xsl:template>", $xml); }
