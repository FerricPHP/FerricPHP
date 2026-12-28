<?php
// Documents with a CDATA section that is empty (or only blanks), through
// everything that reads XML.

$documents = [
    '<a><![CDATA[]]></a>',
    '<a>x<![CDATA[]]></a>',
    '<a><![CDATA[]]>x</a>',
    '<a>x<![CDATA[]]>y</a>',
    '<a><b/><![CDATA[]]><b/></a>',
    '<a> <![CDATA[]]> </a>',
    '<a><![CDATA[ ]]></a>',
    '<!DOCTYPE a [<!ENTITY e "<![CDATA[]]>">]><a>&e;<b>&e;</b></a>',
    '<!DOCTYPE a [<!ENTITY e "p<![CDATA[]]>q">]><a>x&e;y</a>',
    '<!DOCTYPE a [<!ELEMENT a (b*)><!ELEMENT b EMPTY>]><a><![CDATA[]]><b/></a>',
    '<!DOCTYPE a [<!ELEMENT a EMPTY>]><a><![CDATA[]]></a>',
];

libxml_use_internal_errors(true);

function errors(): void
{
    foreach (libxml_get_errors() as $error) {
        echo "    error $error->code: ", trim($error->message), "\n";
    }
    libxml_clear_errors();
}

function tree(DOMNode|Dom\Node $node): string
{
    $children = [];
    foreach ($node->childNodes as $child) {
        $children[] = match ($child->nodeType) {
            XML_TEXT_NODE => 'text ' . json_encode($child->data),
            XML_CDATA_SECTION_NODE => 'cdata ' . json_encode($child->data),
            XML_ELEMENT_NODE => $child->nodeName . tree($child),
            default => $child->nodeName,
        };
    }
    return '(' . implode(', ', $children) . ')';
}

$stylesheet = new DOMDocument;
$stylesheet->loadXML(<<<'XSL'
    <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
    <xsl:output omit-xml-declaration="yes"/>
    <xsl:template match="/">
    <r n="{count(//text())}"><xsl:text><![CDATA[]]></xsl:text><xsl:copy-of select="a"/><s><![CDATA[]]></s></r>
    </xsl:template>
    </xsl:stylesheet>
    XSL);
$xslt = new XSLTProcessor;
$xslt->importStylesheet($stylesheet);

foreach ($documents as $xml) {
    echo $xml, "\n";
    $options = ['' => 0, ' NOCDATA' => LIBXML_NOCDATA, ' NOENT' => LIBXML_NOENT, ' NOBLANKS' => LIBXML_NOBLANKS];
    if (str_contains($xml, 'ELEMENT')) {
        $options = [' DTDVALID' => LIBXML_DTDVALID];
    }
    foreach ($options as $name => $option) {
        $document = new DOMDocument;
        $document->loadXML($xml, $option);
        $root = $document->documentElement;
        echo "  DOM$name: ", tree($root), ' ', $document->saveXML($root), "\n";
        errors();
    }
    echo '    copy ', $document->saveXML($root->cloneNode(true)), "\n";
    if (!str_contains($xml, 'ENTITY')) {
        echo '    canonical ', $root->C14N(), "\n";
    }
    $root->normalize();
    echo '    normalized ', tree($root), "\n";

    $document = Dom\XMLDocument::createFromString($xml);
    $root = $document->documentElement;
    echo '  Dom\XMLDocument: ', tree($root), ' ', $root->innerHTML, "\n";

    foreach (['' => 0, ' NOCDATA' => LIBXML_NOCDATA] as $name => $option) {
        $element = simplexml_load_string($xml, options: $option);
        echo "  SimpleXML$name: ", json_encode((string) $element), ' ', json_encode($element), ' ',
            $element->xpath('/a')[0]->asXML() === $element->asXML() ? 'root ' : '',
            $document->saveXML($document->importLegacyNode(dom_import_simplexml($element), true)), "\n";
    }

    $reader = XMLReader::XML($xml);
    echo '  XMLReader:';
    while ($reader->read()) {
        if ($reader->nodeType !== XMLReader::DOC_TYPE) {
            echo " $reader->nodeType $reader->name", $reader->hasValue ? ' ' . json_encode($reader->value) : '',
                $reader->isEmptyElement ? ' empty;' : ';';
        }
    }
    echo "\n";

    $parser = xml_parser_create();
    echo '  ext/xml:';
    xml_set_character_data_handler($parser, function ($parser, string $text): void {
        echo ' ', json_encode($text);
    });
    xml_parse($parser, $xml, true);
    echo "\n";

    $document = new DOMDocument;
    $document->loadXML($xml);
    echo '  XSLT: ', $xslt->transformToXml($document), "\n";
}

$document = new DOMDocument;
$document->loadXML('<a/>');
$fragment = $document->createDocumentFragment();
$fragment->appendXML('x<![CDATA[]]><b><![CDATA[]]></b>');
echo 'fragment ', tree($fragment), "\n";
$document = Dom\XMLDocument::createFromString('<a/>');
$document->documentElement->innerHTML = 'x<![CDATA[]]><b><![CDATA[]]></b>';
echo 'innerHTML ', tree($document), "\n";
