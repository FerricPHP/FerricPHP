// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

// The xsl:number cases of comp.rs with /usr/bin/php8.5's results: each
// stylesheet (HEAD, the body, `</xsl:stylesheet>`) run on its source
// through XSLTProcessor, and the libxslt messages it gave, without their
// context lines. php8.5 has libxslt 1.1.39, whose numbers.c gives an
// attribute no siblings to count, where 1.1.45's counts the attributes
// before it; the port follows 1.1.39 there.

const TABLE: &[(&str, &str, Want, &[&str])] = &[
    // single
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number /></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1</n><n>2</n><n>1</n><n>2</n><n>1</n>\n"), &[]),
    // any
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"any\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1</n><n>2</n><n>3</n><n>4</n><n>5</n>\n"), &[]),
    // multiple
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"multiple\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1</n><n>2</n><n>1</n><n>2</n><n>2.1</n>\n"), &[]),
    // multiple-count
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"multiple\" count=\"s|i\" format=\"1.1\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1.1</n><n>1.2</n><n>2.1</n><n>2.2</n><n>2.2.1</n>\n"), &[]),
    // single-count
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number count=\"i|j\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1</n><n>3</n><n>1</n><n>2</n><n>1</n>\n"), &[]),
    // single-count-ancestor
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number count=\"s\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1</n><n>1</n><n>2</n><n>2</n><n>2</n>\n"), &[]),
    // single-from
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number from=\"s\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1</n><n>2</n><n>1</n><n>2</n><n>1</n>\n"), &[]),
    // any-from
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"any\" from=\"s\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1</n><n>2</n><n>1</n><n>2</n><n>3</n>\n"), &[]),
    // any-count
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"any\" count=\"i|x\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1</n><n>2</n><n>3</n><n>5</n><n>6</n>\n"), &[]),
    // multiple-from
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"multiple\" count=\"s|i\" from=\"r/s[2]\" format=\"1.1\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1.1</n><n>1.2</n><n>1</n><n>2</n><n>2.1</n>\n"), &[]),
    // count-nothing
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number count=\"zz\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n></n><n></n><n></n><n></n><n></n>\n"), &[]),
    // count-variable
    ("><xsl:variable name=\"v\" select=\"'b'\"/><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"any\" count=\"i[@t=$v]\"/></n></xsl:template>", "<r><i t=\"a\"/><i t=\"b\"/><i t=\"b\"/><i/></r>", Want::Out("<n>0</n><n>1</n><n>2</n><n>2</n>\n"), &[]),
    // count-predicate-pos
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"any\" count=\"i[2]\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>0</n><n>1</n><n>1</n><n>2</n><n>2</n>\n"), &[]),
    // attributes
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"/\"><xsl:for-each select=\"//@*\"><n><xsl:number/>/<xsl:number level=\"any\"/></n></xsl:for-each></xsl:template>", "<r a=\"1\" b=\"2\"><i a=\"3\"/><i a=\"4\"/></r>", Want::Out("<n>1/1</n><n>1/1</n><n>1/1</n><n>1/1</n>\n"), &[]),
    // attributes-count
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"/\"><xsl:for-each select=\"//@*\"><n><xsl:number count=\"@*\"/>/<xsl:number level=\"multiple\" count=\"*|@*\"/></n></xsl:for-each></xsl:template>", "<r a=\"1\" b=\"2\"><i a=\"3\" c=\"5\"/><i a=\"4\"/></r>", Want::Out("<n>1/1.1</n><n>1/1.1</n><n>1/1.1.1</n><n>1/1.1.1</n><n>1/1.2.1</n>\n"), &[]),
    // texts
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"><n><xsl:number/>/<xsl:number level=\"any\"/></n></xsl:template>", "<r>a<b/>b<b>c</b>d</r>", Want::Out("<n>1/1</n><n>2/2</n><n>1/3</n><n>3/4</n>\n"), &[]),
    // comments-pis
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"comment()|processing-instruction()\"><n><xsl:number/>/<xsl:number level=\"any\"/></n></xsl:template>", "<r><!--a--><?p x?><!--b--><?q y?><?p z?></r>", Want::Out("<n>1/1</n><n>1/1</n><n>2/2</n><n>1/1</n><n>2/2</n>\n"), &[]),
    // namespaced
    (" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*\"><n><xsl:number level=\"any\"/></n><xsl:apply-templates/></xsl:template>", "<r xmlns:p=\"urn:p\" xmlns:q=\"urn:p\"><p:i/><i/><q:i/><p:i/></r>", Want::Out("<n xmlns:p=\"urn:p\">1</n><n xmlns:p=\"urn:p\">1</n><n xmlns:p=\"urn:p\">1</n><n xmlns:p=\"urn:p\">2</n><n xmlns:p=\"urn:p\">3</n>\n"), &[]),
    // root
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number /></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n></n>\n"), &[]),
    // root-any
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number level=\"any\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1</n>\n"), &[]),
    // value
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"3\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>3</n>\n"), &[]),
    // value-round
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:for-each select=\"r/v\"><n><xsl:number value=\".\"/></n></xsl:for-each></xsl:template>", "<r><v>1.5</v><v>2.5</v><v>2.4999</v><v>0</v><v>0.4</v><v>x</v><v>-0.4</v><v>-1</v><v>1e3</v><v>100000000000000000000</v><v>12345678901234567890123</v></r>", Want::Out("<n>2</n><n>3</n><n>2</n><n>0</n><n>0</n><n>NaN</n><n>0</n><n>0</n><n>1000</n><n>100000000000000000000</n><n>12345678901234570646840</n>\n"), &["xsl-number : negative value"]),
    // value-infinity
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1 div 0\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>Infinity</n>\n"), &[]),
    // value-minus-infinity
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"-1 div 0\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>0</n>\n"), &["xsl-number : negative value"]),
    // value-nan
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"0 div 0\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>NaN</n>\n"), &[]),
    // value-and-level
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"7\" level=\"any\" count=\"i\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>7</n>\n"), &[]),
    // value-nodes
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"count(//i)\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>5</n>\n"), &[]),
    // format-tokens
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:for-each select=\"r/f\"><n f=\"{.}\"><xsl:number value=\"5\" format=\"{.}\"/></n></xsl:for-each></xsl:template>", "<r><f>1</f><f>01</f><f>001</f><f>a</f><f>A</f><f>i</f><f>I</f><f>(1)</f><f>#1.</f><f>x</f><f>b</f><f>w</f><f>Z</f><f></f><f>.</f><f>1a</f><f>a1</f><f>-</f><f>١</f><f>०१</f><f>一</f><f>α</f><f>Ⅰ</f></r>", Want::Out("<n f=\"1\">5</n><n f=\"01\">05</n><n f=\"001\">005</n><n f=\"a\">e</n><n f=\"A\">E</n><n f=\"i\">v</n><n f=\"I\">V</n><n f=\"(1)\">(5)</n><n f=\"#1.\">#5.</n><n f=\"x\">5</n><n f=\"b\">5</n><n f=\"w\">5</n><n f=\"Z\">5</n><n f=\"\">5</n><n f=\".\">.5</n><n f=\"1a\">5</n><n f=\"a1\">e</n><n f=\"-\">-5</n><n f=\"&#x661;\">٥</n><n f=\"&#x966;&#x967;\">०५</n><n f=\"&#x4E00;\">5</n><n f=\"&#x3B1;\">5</n><n f=\"&#x2160;\">Ⅰ5</n>\n"), &[]),
    // format-multiple
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"multiple\" count=\"s|i\" format=\"(A-i-01)\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>(A-i)</n><n>(A-ii)</n><n>(B-i)</n><n>(B-ii)</n><n>(B-ii-01)</n>\n"), &[]),
    // format-more-numbers
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"multiple\" count=\"r|s|i\" format=\"1\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1.1.1</n><n>1.1.2</n><n>1.2.1</n><n>1.2.2</n><n>1.2.2.1</n>\n"), &[]),
    // format-fewer-numbers
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"multiple\" count=\"s|i\" format=\"a.1.i.A\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>a.1</n><n>a.2</n><n>b.1</n><n>b.2</n><n>b.2.i</n>\n"), &[]),
    // format-separators
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"multiple\" count=\"s|i\" format=\"[1] [a]\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>[1] [a]</n><n>[1] [b]</n><n>[2] [a]</n><n>[2] [b]</n><n>[2] [b] [a]</n>\n"), &[]),
    // format-avt
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:variable name=\"f\" select=\"'i'\"/><xsl:template match=\"i\"><n><xsl:number format=\"{$f}-{name()}\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>i</n><n>ii</n><n>i</n><n>ii</n>\n"), &[]),
    // format-avt-escape
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"2\" format=\"{{1}}\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>{2}</n>\n"), &[]),
    // alpha
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:for-each select=\"r/v\"><n><xsl:number value=\".\" format=\"a\"/>,<xsl:number value=\".\" format=\"A\"/></n></xsl:for-each></xsl:template>", "<r><v>0</v><v>1</v><v>26</v><v>27</v><v>52</v><v>702</v><v>703</v><v>18278</v><v>18279</v><v>1e15</v></r>", Want::Out("<n>0,0</n><n>a,A</n><n>z,Z</n><n>aa,AA</n><n>az,AZ</n><n>zz,ZZ</n><n>aaa,AAA</n><n>zzz,ZZZ</n><n>aaaa,AAAA</n><n>gbdpxgrzxjl,GBDPXGRZXJL</n>\n"), &[]),
    // roman
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:for-each select=\"r/v\"><n><xsl:number value=\".\" format=\"i\"/>,<xsl:number value=\".\" format=\"I\"/></n></xsl:for-each></xsl:template>", "<r><v>0</v><v>1</v><v>4</v><v>9</v><v>14</v><v>40</v><v>90</v><v>400</v><v>900</v><v>1994</v><v>3999</v><v>4999</v><v>5000</v><v>5001</v></r>", Want::Out("<n>0,0</n><n>i,I</n><n>iv,IV</n><n>ix,IX</n><n>xiv,XIV</n><n>xl,XL</n><n>xc,XC</n><n>cd,CD</n><n>cm,CM</n><n>mcmxciv,MCMXCIV</n><n>mmmcmxcix,MMMCMXCIX</n><n>mmmmcmxcix,MMMMCMXCIX</n><n>mmmmm,MMMMM</n><n>5001,5001</n>\n"), &[]),
    // width
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:for-each select=\"r/v\"><n><xsl:number value=\".\" format=\"0001\"/></n></xsl:for-each></xsl:template>", "<r><v>1</v><v>12</v><v>12345</v></r>", Want::Out("<n>0001</n><n>0012</n><n>12345</n>\n"), &[]),
    // grouping
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1234567\" grouping-separator=\",\" grouping-size=\"3\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1,234,567</n>\n"), &[]),
    // grouping-width
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"12\" format=\"000001\" grouping-separator=\",\" grouping-size=\"2\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>00,00,12</n>\n"), &[]),
    // grouping-no-size
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1234567\" grouping-separator=\",\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1234567</n>\n"), &[]),
    // grouping-no-separator
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1234567\" grouping-size=\"3\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1234567</n>\n"), &[]),
    // grouping-utf8
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1234567\" grouping-separator=\"·\" grouping-size=\"3\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1·234·567</n>\n"), &[]),
    // grouping-long-separator
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1234567\" grouping-separator=\"ab\" grouping-size=\"2\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1a23a45a67</n>\n"), &[]),
    // grouping-empty-separator
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1234567\" grouping-separator=\"\" grouping-size=\"2\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1234567</n>\n"), &[]),
    // grouping-size-0
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1234567\" grouping-separator=\",\" grouping-size=\"0\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1234567</n>\n"), &[]),
    // grouping-size-junk
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1234567\" grouping-separator=\",\" grouping-size=\" 2x\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1,23,45,67</n>\n"), &[]),
    // grouping-size-bad
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1234567\" grouping-separator=\",\" grouping-size=\"x\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1234567</n>\n"), &[]),
    // grouping-alpha
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1234567\" format=\"a\" grouping-separator=\",\" grouping-size=\"3\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>brfgi</n>\n"), &[]),
    // in-global-variable
    ("><xsl:variable name=\"g\"><xsl:number value=\"5\" format=\"i\"/></xsl:variable><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:value-of select=\"$g\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>v</n>\n"), &[]),
    // in-attribute-set
    ("><xsl:attribute-set name=\"a\"><xsl:attribute name=\"n\"><xsl:number level=\"any\"/></xsl:attribute></xsl:attribute-set><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n xsl:use-attribute-sets=\"a\"/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n n=\"1\"/><n n=\"2\"/><n n=\"3\"/><n n=\"4\"/>\n"), &[]),
    // in-attribute
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:attribute name=\"v\"><xsl:number format=\"a\"/></xsl:attribute></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n v=\"a\"/><n v=\"b\"/><n v=\"a\"/><n v=\"b\"/>\n"), &[]),
    // in-sort
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:for-each select=\"r/i\"><xsl:sort select=\"@k\"/><n><xsl:number/></n></xsl:for-each></xsl:template>", "<r><i k=\"b\"/><i k=\"a\"/><i k=\"c\"/></r>", Want::Out("<n>2</n><n>1</n><n>3</n>\n"), &[]),
    // in-param-default
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:call-template name=\"t\"/></xsl:template><xsl:template name=\"t\"><xsl:param name=\"p\"><xsl:number value=\"9\" format=\"I\"/></xsl:param><n><xsl:value-of select=\"$p\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>IX</n>\n"), &[]),
    // lang
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number lang=\"en\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n></n>\n"), &["xsl:number : lang attribute not implemented", "Unimplemented block at preproc.c:1459"]),
    // letter-value-alphabetic
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number letter-value=\"alphabetic\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n></n>\n"), &["xsl:number : letter-value 'alphabetic' not implemented", "Unimplemented block at preproc.c:1468"]),
    // letter-value-traditional
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number letter-value=\"traditional\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n></n>\n"), &["xsl:number : letter-value 'traditional' not implemented", "Unimplemented block at preproc.c:1473"]),
    // letter-value-bad
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number letter-value=\"x\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n></n>\n"), &["xsl:number : invalid value x for letter-value"]),
    // level-bad
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number level=\"x\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>1</n><n>2</n><n>1</n><n>2</n><n>1</n>\n"), &["xsl:number : invalid value x for level"]),
    // level-bad-value
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number level=\"x\" value=\"4\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>4</n>\n"), &["xsl:number : invalid value x for level"]),
    // count-bad
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number count=\"i[\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Import, &["xsltCompileStepPattern : ']' expected", "xsltCompilePattern : failed to compile 'i['"]),
    // from-bad
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><n><xsl:number from=\"foo()\"/></n><xsl:apply-templates/></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Import, &["xsltCompileIdKeyPattern : expecting 'key' or 'id' or node type", "xsltCompilePattern : failed to compile 'foo()'"]),
    // value-bad
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"1+\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n></n>\n"), &["Invalid expression"]),
    // negative
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"-3\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>0</n>\n"), &["xsl-number : negative value"]),
    // negative-multiple
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><n><xsl:number value=\"-3\" format=\"a\"/></n></xsl:template>", "<r><s><i/><j/><i/></s><s><i/><x/><i><i/></i></s></r>", Want::Out("<n>0</n>\n"), &["xsl-number : negative value"]),
];
