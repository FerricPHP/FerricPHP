<?php
// Each document against each schema: the verdict, then what libxml reports.
libxml_use_internal_errors(true);

function check(string $name, string $schema, array $documents, string $attributes = ''): void
{
    echo "$name\n";
    foreach ($documents as $xml) {
        $dom = new DOMDocument;
        $dom->loadXML($xml);
        $valid = $dom->schemaValidateSource(
            "<xs:schema xmlns:xs=\"http://www.w3.org/2001/XMLSchema\" $attributes>$schema</xs:schema>"
        );
        echo '  ', $valid ? 'valid  ' : 'invalid', " $xml\n";
        foreach (libxml_get_errors() as $error) {
            echo '    ', trim($error->message), "\n";
        }
        libxml_clear_errors();
    }
}

function complex(string $content): string
{
    return "<xs:element name=\"r\"><xs:complexType>$content</xs:complexType></xs:element>";
}

// As in PHPUnit's phpunit.xsd.
check(
    'an abstract head in a group with xs:all',
    '<xs:group name="config"><xs:all>
        <xs:element ref="facet" minOccurs="0"/><xs:element name="php" minOccurs="0"/>
    </xs:all></xs:group>
    <xs:element name="facet" abstract="true"/>
    <xs:element name="suite" type="Suite" substitutionGroup="facet"/>
    <xs:element name="suites" type="Suites" substitutionGroup="facet"/>
    <xs:complexType name="Suites"><xs:sequence>
        <xs:element name="suite" type="Suite" maxOccurs="unbounded"/>
    </xs:sequence></xs:complexType>
    <xs:complexType name="Suite"><xs:sequence>
        <xs:element name="directory" type="xs:string"/>
    </xs:sequence></xs:complexType>' . complex('<xs:group ref="config"/>'),
    [
        '<r><php/><suites><suite><directory>t</directory></suite></suites></r>',
        '<r><suite><directory>t</directory></suite><php/></r>',
        '<r><php/></r>',
        '<r><suites><suite/></suites></r>',
        '<r><suite><directory>t</directory></suite><suites/></r>',
        '<r><facet/></r>',
    ]
);

$head = '<xs:element name="h" type="xs:int"/>';
$members = '<xs:element name="m2" substitutionGroup="m1"/>
    <xs:element name="m3" type="xs:byte" substitutionGroup="h"/>
    <xs:element name="m1" substitutionGroup="h"/>';
$sequence = complex('<xs:sequence>
    <xs:element ref="h" maxOccurs="2"/><xs:element name="z"/>
</xs:sequence>');
check('a member of a member, types of the head', $sequence . $members . $head, [
    '<r><h>1</h><z/></r>',
    '<r><m2>1</m2><m3>2</m3><z/></r>',
    '<r><m2>x</m2><z/></r>',
    '<r><m3>1000</m3><z/></r>',
    '<r><m1>1</m1><m1>1</m1><m1>1</m1><z/></r>',
    '<r><z/></r>',
    '<r/>',
]);
check('xs:choice', $head . $members . complex('<xs:choice maxOccurs="unbounded">
    <xs:element ref="m1"/><xs:element name="z"/>
</xs:choice>'), [
    '<r><m2>1</m2><z/><m1>1</m1></r>',
    '<r><h>1</h></r>',
]);
check('a local declaration of the same name', $head . $members . complex('<xs:sequence>
    <xs:element name="h"/>
</xs:sequence>'), ['<r><h/></r>', '<r><m1>1</m1></r>']);
check('an abstract member', '<xs:element name="h" type="xs:int"/>
    <xs:element name="m1" abstract="true" substitutionGroup="h"/>
    <xs:element name="m2" substitutionGroup="m1"/>' . $sequence, [
    '<r><m1>1</m1><z/></r>',
    '<r><m2>1</m2><z/></r>',
]);

$documents = ['<r><h>1</h><z/></r>', '<r><m1>1</m1><z/></r>', '<r><m2>1</m2><z/></r>'];
foreach (['substitution', '#all', 'extension restriction'] as $block) {
    check(
        "block=\"$block\"",
        "<xs:element name=\"h\" type=\"xs:int\" block=\"$block\"/>" . $members . $sequence,
        $documents
    );
}
check('blockDefault', $head . $members . $sequence, $documents, 'blockDefault="#all"');
check(
    'blockDefault, and a block of its own',
    '<xs:element name="h" type="xs:int" block=""/>' . $members . $sequence,
    $documents,
    'blockDefault="#all"'
);
check('final, which is about other types only', '<xs:element name="h" type="xs:int" final="#all"/>
    <xs:element name="m1" substitutionGroup="h"/><xs:element name="m2" type="xs:int" substitutionGroup="m1"/>'
    . $sequence, $documents);

// `block` can also name ways to derive the member's type from the head's.
$derived = '<xs:complexType name="Base"><xs:sequence><xs:element name="a"/></xs:sequence></xs:complexType>
    <xs:complexType name="Longer"><xs:complexContent><xs:extension base="Base">
        <xs:sequence><xs:element name="b"/></xs:sequence>
    </xs:extension></xs:complexContent></xs:complexType>
    <xs:complexType name="Same"><xs:complexContent><xs:restriction base="Base">
        <xs:sequence><xs:element name="a"/></xs:sequence>
    </xs:restriction></xs:complexContent></xs:complexType>
    <xs:element name="longer" type="Longer" substitutionGroup="h"/>
    <xs:element name="same" type="Same" substitutionGroup="h"/>
    <xs:element name="untyped" substitutionGroup="longer"/>';
foreach (['', 'extension', 'restriction', 'extension restriction'] as $block) {
    check("block=\"$block\" and derived types", "<xs:element name=\"h\" type=\"Base\" block=\"$block\"/>"
        . $derived . complex('<xs:sequence><xs:element ref="h"/></xs:sequence>'), [
            '<r><h><a/></h></r>',
            '<r><longer><a/><b/></longer></r>',
            '<r><untyped><a/><b/></untyped></r>',
            '<r><same><a/></same></r>',
        ]);
}
check('the root', '<xs:element name="h" abstract="true"/><xs:element name="m" type="xs:int" substitutionGroup="h"/>', [
    '<h/>',
    '<m>1</m>',
]);
check(
    'namespaces',
    '<xs:element name="h" type="xs:int"/><xs:element name="m" substitutionGroup="t:h"/>'
        . complex('<xs:sequence><xs:element ref="t:h"/></xs:sequence>'),
    [
        '<r xmlns="urn:t"><m>1</m></r>',
        '<a:r xmlns:a="urn:t"><a:m>1</a:m></a:r>',
    ],
    'xmlns:t="urn:t" targetNamespace="urn:t" elementFormDefault="qualified"'
);

$dom = new DOMDocument;
$dom->loadXML('<t:h xmlns:t="urn:t"/>');
$dom->schemaValidateSource('<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="urn:t">
    <xs:element name="h" abstract="true"/></xs:schema>');
foreach (libxml_get_errors() as $error) {
    echo $error->code, ' ', $error->message;
}
