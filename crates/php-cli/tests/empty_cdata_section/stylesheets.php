<?php
// Texts of a stylesheet: blanks go, each text node by itself, a CDATA section
// stays whatever it holds. `xml:space` counts from the root on.

$source = new DOMDocument;
$source->loadXML('<a/>');

function transform(string $template, string $attributes = ''): void
{
    global $source;
    $stylesheet = new DOMDocument;
    $stylesheet->loadXML(<<<XSL
        <!DOCTYPE xsl:stylesheet [<!ENTITY e "entity">]>
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"$attributes>
        <xsl:output omit-xml-declaration="yes"/>
        <xsl:template match="/">$template</xsl:template>
        </xsl:stylesheet>
        XSL);
    $xslt = new XSLTProcessor;
    $xslt->importStylesheet($stylesheet);
    echo $template, ' => ', json_encode($xslt->transformToXml($source), JSON_UNESCAPED_SLASHES), "\n";
}

foreach ([
    '<![CDATA[]]>', '<![CDATA[ ]]>', ' <![CDATA[]]> ', ' <![CDATA[y]]>', '<![CDATA[y]]> ',
    '<b/> <![CDATA[ ]]> <b/>', ' <!--c--> ', 'x<!--c--> <?p i?>y', ' x <!--c--><![CDATA[ ]]>',
    '&e;', 'x&e;y', ' &e; ', ' <xsl:text> <![CDATA[]]></xsl:text> ',
] as $content) {
    transform("<s>$content</s>");
    transform("<s xml:space=\"preserve\">$content</s>");
}
transform('<xsl:comment><![CDATA[]]></xsl:comment>');
transform('<s> <t xml:space="default"> <u/> </t> </s>', ' xml:space="preserve"');
transform('<s> <t xml:space="preserve"> <u/> </t> </s>', ' xml:space="default"');
