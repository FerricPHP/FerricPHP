<?php
// Each document against each schema: the verdict, then what libxml reports.
libxml_use_internal_errors(true);

function report(bool $valid, string $xml): void
{
    echo '  ', $valid ? 'valid  ' : 'invalid', " $xml\n";
    foreach (libxml_get_errors() as $error) {
        echo "    $error->code ", trim($error->message), "\n";
    }
    libxml_clear_errors();
}

function check(string $name, string $schema, array $documents): void
{
    echo "$name\n";
    foreach ($documents as $xml) {
        $dom = new DOMDocument;
        $dom->loadXML(str_replace('xsi:', 'xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:', $xml));
        report($dom->schemaValidateSource(
            "<xs:schema xmlns:xs=\"http://www.w3.org/2001/XMLSchema\">$schema</xs:schema>"
        ), $xml);
    }
}

$base = '<xs:complexType name="Base">
    <xs:sequence><xs:element name="a" type="xs:int"/><xs:element name="b" minOccurs="0"/></xs:sequence>
    <xs:attribute name="id" type="xs:int" use="required"/><xs:attribute name="note"/>
</xs:complexType>';

check('an extension goes on after its base', $base . '<xs:complexType name="More"><xs:complexContent><xs:extension base="Base">
    <xs:choice maxOccurs="2"><xs:element name="c"/><xs:element name="d" type="xs:date"/></xs:choice>
    <xs:attribute name="more" type="xs:boolean"/>
</xs:extension></xs:complexContent></xs:complexType>
<xs:complexType name="Last"><xs:complexContent><xs:extension base="More"/></xs:complexContent></xs:complexType>
<xs:element name="r" type="Last"/>', [
    '<r id="1"><a>1</a><c/></r>',
    '<r id="1" more="true"><a>1</a><b/><d>2024-02-29</d><c/></r>',
    '<r id="1"><c/></r>',
    '<r id="1"><a>1</a></r>',
    '<r id="1"><a>x</a><d>2023-02-29</d></r>',
    '<r id="1"><a>1</a><c/><c/><c/></r>',
    '<r more="maybe" other=""><a>1</a><c/></r>',
    '<r id="1">text<a>1</a><c/></r>',
]);

check('a restriction has its own content and inherits attributes', $base . '<xs:complexType name="Less"><xs:complexContent><xs:restriction base="Base">
    <xs:sequence><xs:element name="a" type="xs:byte"/></xs:sequence>
    <xs:attribute name="note" use="prohibited"/>
</xs:restriction></xs:complexContent></xs:complexType>
<xs:element name="r" type="Less"/>', [
    '<r id="1"><a>1</a></r>',
    '<r id="1"><a>1</a><b/></r>',
    '<r id="1"><a>1000</a></r>',
    '<r id="1" note=""><a>1</a></r>',
    '<r><a>1</a></r>',
]);

check('empty and mixed content', '<xs:complexType name="Empty"><xs:attribute name="x"/></xs:complexType>
<xs:complexType name="Mixed" mixed="true"><xs:sequence><xs:element name="i" minOccurs="0" maxOccurs="unbounded"/></xs:sequence></xs:complexType>
<xs:complexType name="FromEmpty"><xs:complexContent><xs:extension base="Empty"><xs:sequence><xs:element name="i"/></xs:sequence></xs:extension></xs:complexContent></xs:complexType>
<xs:complexType name="FromMixed"><xs:complexContent mixed="true"><xs:extension base="Mixed"><xs:sequence><xs:element name="j"/></xs:sequence></xs:extension></xs:complexContent></xs:complexType>
<xs:complexType name="StillEmpty"><xs:complexContent><xs:extension base="Empty"><xs:attribute name="y"/></xs:extension></xs:complexContent></xs:complexType>
<xs:element name="r"><xs:complexType><xs:choice maxOccurs="unbounded">
    <xs:element name="e" type="FromEmpty"/><xs:element name="m" type="FromMixed"/><xs:element name="n" type="StillEmpty"/>
</xs:choice></xs:complexType></xs:element>', [
    '<r><e x=""><i/></e><m>a<i/>b<j/>c</m><n x="" y=""/></r>',
    '<r><e/><m>a</m><n> </n><n><i/></n></r>',
    '<r><e>a<i/></e></r>',
]);

check('simple content', '<xs:simpleType name="Percent"><xs:restriction base="xs:decimal"><xs:minInclusive value="0"/><xs:maxInclusive value="100"/></xs:restriction></xs:simpleType>
<xs:complexType name="Rate"><xs:simpleContent><xs:extension base="Percent"><xs:attribute name="unit" type="xs:NMTOKEN" use="required"/></xs:extension></xs:simpleContent></xs:complexType>
<xs:complexType name="LowRate"><xs:simpleContent><xs:restriction base="Rate"><xs:maxExclusive value="10"/><xs:fractionDigits value="1"/></xs:restriction></xs:simpleContent></xs:complexType>
<xs:element name="r" type="LowRate"/>', [
    '<r unit="p.a."> 1.50 </r>',
    '<r unit="p.a.">10</r>',
    '<r unit="p.a.">-1.25</r>',
    '<r unit="p a">1</r>',
    '<r>many</r>',
    '<r unit="x">1<b/></r>',
]);

check('attributes: groups, wildcards, fixed values', '<xs:attributeGroup name="Common"><xs:attribute name="lang" type="xs:language"/><xs:anyAttribute namespace="##other" processContents="lax"/></xs:attributeGroup>
<xs:complexType name="A"><xs:attributeGroup ref="Common"/><xs:attribute name="version" type="xs:decimal" fixed="1.0"/></xs:complexType>
<xs:complexType name="B"><xs:complexContent><xs:extension base="A"><xs:attribute name="kind"><xs:simpleType><xs:restriction base="xs:string"><xs:enumeration value="one"/><xs:enumeration value="two"/></xs:restriction></xs:simpleType></xs:attribute></xs:extension></xs:complexContent></xs:complexType>
<xs:complexType name="C"><xs:complexContent><xs:restriction base="A"/></xs:complexContent></xs:complexType>
<xs:element name="r"><xs:complexType><xs:sequence><xs:element name="b" type="B" minOccurs="0"/><xs:element name="c" type="C" minOccurs="0"/></xs:sequence></xs:complexType></xs:element>', [
    '<r><b version="1" lang="de-CH" kind="two" xmlns:x="urn:x" x:y=""/><c lang="en"/></r>',
    '<r><b version="1.1" lang="de_CH" kind="three" z=""/></r>',
    '<r><c xmlns:x="urn:x" x:y="" version="1.00"/></r>',
]);

check('xsi:type, abstract types, xsi:nil', '<xs:complexType name="Shape" abstract="true"><xs:attribute name="name"/></xs:complexType>
<xs:complexType name="Circle"><xs:complexContent><xs:extension base="Shape"><xs:attribute name="radius" type="xs:double" use="required"/></xs:extension></xs:complexContent></xs:complexType>
<xs:complexType name="Dot"><xs:complexContent><xs:restriction base="Shape"/></xs:complexContent></xs:complexType>
<xs:complexType name="Alien"/>
<xs:element name="r"><xs:complexType><xs:sequence>
    <xs:element name="s" type="Shape" block="restriction" nillable="true" maxOccurs="unbounded"/>
</xs:sequence></xs:complexType></xs:element>', [
    '<r><s xsi:type="Circle" radius="1"/></r>',
    '<r><s xsi:type="Circle"/></r>',
    '<r><s/></r>',
    '<r><s xsi:type="Dot"/></r>',
    '<r><s xsi:type="Alien"/></r>',
    '<r><s xsi:type="Nobody"/></r>',
    '<r xsi:nil="true"><s xsi:type="Circle" radius="1"/></r>',
]);

check('lists, unions, white space', '<xs:simpleType name="Sizes"><xs:list itemType="Size"/></xs:simpleType>
<xs:simpleType name="Size"><xs:union memberTypes="xs:positiveInteger Name"/></xs:simpleType>
<xs:simpleType name="Name"><xs:restriction base="xs:token"><xs:enumeration value="small"/><xs:enumeration value="very large"/></xs:restriction></xs:simpleType>
<xs:element name="r"><xs:complexType><xs:sequence><xs:element name="l" type="Sizes" minOccurs="0"/><xs:element name="u" type="Size" minOccurs="0"/></xs:sequence></xs:complexType></xs:element>', [
    "<r><l> 1  small 3 </l><u>\n very   large </u></r>",
    '<r><l>1 big</l><u>0</u></r>',
]);

check('a document of a wildcard', '<xs:element name="known" type="xs:int"/>
<xs:complexType name="Open"><xs:sequence><xs:any processContents="lax" minOccurs="0"/></xs:sequence></xs:complexType>
<xs:complexType name="Wider"><xs:complexContent><xs:extension base="Open"><xs:sequence><xs:any namespace="##other" processContents="strict"/></xs:sequence></xs:extension></xs:complexContent></xs:complexType>
<xs:element name="r"><xs:complexType><xs:choice><xs:element name="o" type="Open"/><xs:element name="w" type="Wider"/></xs:choice></xs:complexType></xs:element>', [
    '<r><o><known>1</known></o></r>',
    '<r><o><known>x</known></o></r>',
    '<r><o><unknown><known>x</known></unknown></o></r>',
    '<r><w><unknown/><x xmlns="urn:x"/></w></r>',
]);

check('an element that may not occur: a declaration here is not the same as a reference', '<xs:element name="ref"/><xs:element name="r"><xs:complexType><xs:choice maxOccurs="unbounded">
    <xs:element name="choices"><xs:complexType><xs:choice minOccurs="0" maxOccurs="unbounded">
        <xs:element name="not" minOccurs="0" maxOccurs="0"/><xs:element ref="ref" minOccurs="0" maxOccurs="0"/><xs:element name="b"/>
    </xs:choice></xs:complexType></xs:element>
    <xs:element name="sequence"><xs:complexType><xs:sequence>
        <xs:element name="not" minOccurs="0" maxOccurs="0"/><xs:element ref="ref" minOccurs="0" maxOccurs="0"/><xs:element name="b"/>
    </xs:sequence></xs:complexType></xs:element>
    <xs:element name="all"><xs:complexType><xs:all>
        <xs:element name="not" minOccurs="0" maxOccurs="0"/><xs:element name="b"/>
    </xs:all></xs:complexType></xs:element>
</xs:choice></xs:complexType></xs:element>', [
    '<r><choices><not/><b/><not/></choices></r>',
    '<r><choices><b/><ref/></choices></r>',
    '<r><sequence><b/></sequence><all><b/></all></r>',
    '<r><sequence><not/><b/></sequence></r>',
    '<r><sequence/></r>',
    '<r><all><not/><b/></all></r>',
]);

check('a number too large to be read is the largest one', '<xs:element name="r"><xs:complexType><xs:sequence>
    <xs:element name="a" minOccurs="99999999999999999999" maxOccurs="unbounded"/>
</xs:sequence></xs:complexType></xs:element>', ['<r><a/><a/></r>']);

check('a group with nothing in it is no content', '<xs:group name="G"><xs:sequence><xs:choice minOccurs="0" maxOccurs="0"><xs:element name="a"/></xs:choice></xs:sequence></xs:group>
<xs:element name="r"><xs:complexType><xs:group ref="G"/></xs:complexType></xs:element>', ['<r/>', '<r> <a/></r>']);

echo "a document made in memory, with more names than are remembered at a time\n";
$dom = new DOMDocument;
$root = $dom->appendChild($dom->createElement('r'));
$names = $uses = '';
for ($i = 0; $i < 600; $i++) {
    $names .= "<xs:element name=\"e$i\" type=\"T\" minOccurs=\"0\"/>";
    $uses .= "<xs:attribute name=\"a$i\" type=\"xs:int\"/>";
    $element = $root->appendChild($dom->createElement("e$i"));
    $element->setAttribute("a$i", $i === 555 ? 'x' : $i);
    $element->setAttributeNS($i === 444 ? 'urn:b' : 'urn:a', 'p:any', '1');
}
$schema = '<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
<xs:complexType name="T">' . $uses . '<xs:anyAttribute namespace="urn:a" processContents="lax"/></xs:complexType>
<xs:element name="r"><xs:complexType><xs:sequence>' . $names . '</xs:sequence></xs:complexType></xs:element></xs:schema>';
report($dom->schemaValidateSource($schema), 'as it was made');
$root->appendChild($root->firstChild);
$root->firstChild->setAttribute('b1', '');
report($dom->schemaValidateSource($schema), 'changed since');

echo "include, import and redefine\n";
foreach ([
    '<order xmlns="urn:main" id="7"><date xmlns="">2024-01-31</date><by><name>A</name><mail>a@b</mail></by><size>XL</size></order>',
    '<order xmlns="urn:main" id="0"><date xmlns="">31.1.2024</date><by><name>A</name></by><size>XXL</size><size>10</size></order>',
] as $xml) {
    $dom = new DOMDocument;
    $dom->loadXML($xml);
    libxml_clear_errors();
    report($dom->schemaValidate(__DIR__ . '/schemas/main.xsd'), $xml);
}

echo "default values are put in\n";
$dom = new DOMDocument;
$dom->loadXML('<r><e/></r>');
$dom->schemaValidateSource('<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
<xs:complexType name="A"><xs:attribute name="a" type="xs:int" default=" 1 "/></xs:complexType>
<xs:complexType name="B"><xs:complexContent><xs:extension base="A"><xs:sequence><xs:element name="e" default="text"/></xs:sequence><xs:attribute name="b" fixed="2"/></xs:extension></xs:complexContent></xs:complexType>
<xs:element name="r" type="B"/></xs:schema>', LIBXML_SCHEMA_CREATE);
echo $dom->saveXML($dom->documentElement), "\n";
