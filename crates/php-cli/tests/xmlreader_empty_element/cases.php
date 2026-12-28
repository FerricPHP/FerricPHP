<?php
// XMLReader::$isEmptyElement is about the tag: `<a/>` is empty, `<a></a>` isn't.
$xml = '<!DOCTYPE list [<!ENTITY e "<x/><y></y>"><!ELEMENT z EMPTY>]>
<list><a/><b></b><c k="1"/><d k="1"></d><e >  </e><f><!--c--></f><g><![CDATA[x]]></g><h />&e;<z/><z></z><i><j/></i></list>';

function show(string $what, XMLReader $reader): void {
    echo "$what:";
    while (@$reader->read()) {
        $kind = match ($reader->nodeType) {
            XMLReader::ELEMENT => '',
            XMLReader::END_ELEMENT => '/',
            default => null,
        };
        if ($kind === null) {
            continue;
        }
        echo " $kind$reader->name", $reader->isEmptyElement ? ' empty' : '';
        while ($reader->moveToNextAttribute()) {
            echo " @$reader->name", $reader->isEmptyElement ? ' empty' : '';
        }
        if ($reader->moveToElement()) {
            echo ' again', $reader->isEmptyElement ? ' empty' : '';
        }
    }
    echo "\n";
}

$file = tempnam(sys_get_temp_dir(), 'xml');
file_put_contents($file, $xml);
show('XML()', XMLReader::XML($xml));
show('open()', XMLReader::open($file));
show('entities replaced', XMLReader::XML($xml, null, LIBXML_NOENT));
show('without blanks', XMLReader::XML($xml, null, LIBXML_NOBLANKS));
show('from a stream', XMLReader::fromStream(fopen($file, 'r')));
show('cut off', XMLReader::XML('<list><a></a><b/><c>'));
show('cut off in a tag', XMLReader::XML('<list><a></a><b/><c'));
unlink($file);

// A usual loop that counts how deep it is.
$reader = XMLReader::XML('<list><a></a><b>text</b><c/></list>');
$depth = 0;
while ($reader->read()) {
    if ($reader->nodeType === XMLReader::ELEMENT && !$reader->isEmptyElement) {
        $depth++;
    } elseif ($reader->nodeType === XMLReader::END_ELEMENT) {
        $depth--;
    }
}
echo "depth at the end: $depth\n";

// next(), expand() and the written forms keep what was said.
$reader = XMLReader::XML('<list><a></a><a/><a></a></list>');
$reader->read();
$reader->read();
do {
    echo $reader->nodeType, ' ', var_export($reader->isEmptyElement, true), ' ', $reader->readOuterXml(), ' ';
    $reader->expand();
    echo var_export($reader->isEmptyElement, true), "\n";
} while ($reader->next('a'));
