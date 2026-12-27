// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

// The cases of tests.rs with /usr/bin/php8.5's results: each stylesheet
// (HEAD, the body, `</xsl:stylesheet>`) run on its source through
// XSLTProcessor (libxslt 1.1.39, whose pattern.c is 1.1.45's unchanged),
// and the libxslt messages it gave, without their context lines.

const TABLE: &[(&str, &str, Want, &[&str])] = &[
    // prio-name
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*\"><S/><xsl:apply-templates/></xsl:template><xsl:template match=\"i\"><I/><xsl:apply-templates/></xsl:template><xsl:template match=\"node()\"><N/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<N/><I/><N/><N/><N/><N/><N/><I/><N/><I/><N/><N/><N/>\n"), &[]),
    // prio-path
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"j/i\"><JI/></xsl:template><xsl:template match=\"i\"><I/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<I/><JI/><I/>\n"), &[]),
    // prio-tie-later
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\"><FIRST/></xsl:template><xsl:template match=\"i\"><SECOND/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<SECOND/><SECOND/><SECOND/>\n"), &[]),
    // prio-explicit
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\" priority=\"-1\"><LOW/></xsl:template><xsl:template match=\"*\"><ANY/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<ANY/><ANY/><ANY/><ANY/><ANY/><ANY/><ANY/><ANY/><ANY/>\n"), &[]),
    // prio-nan
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\" priority=\"x\"><NAN/></xsl:template><xsl:template match=\"*\"><ANY/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<ANY/><NAN/><ANY/><NAN/><ANY/><NAN/>\n"), &[]),
    // prio-union
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i | j/i | *\"><U/><xsl:apply-templates/></xsl:template><xsl:template match=\"i\" priority=\"0.25\"><I/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<U/><I/><U/><U/><U/><I/>\n"), &[]),
    // prio-union-explicit
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"r | i\" priority=\"2\"><U/><xsl:apply-templates/></xsl:template><xsl:template match=\"j/i\"><JI/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<U/><U/><U/><U/>\n"), &[]),
    // pos-c2
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i/c[2]\"><SECOND/></xsl:template><xsl:template match=\"c\"><C/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<C/><SECOND/><C/><C/>\n"), &[]),
    // pos-i2
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i[2]\"><I2/></xsl:template><xsl:template match=\"i\"><I/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<I/><I/><I2/>\n"), &[]),
    // pos-last
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*[last()]\"><L n=\"{name()}\"/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<L n=\"r\"/><L n=\"c\"/><L n=\"c\"/><L n=\"i\"/><L n=\"c\"/>\n"), &[]),
    // pos-node
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"node()[3]\"><N3 n=\"{name()}\"/></xsl:template><xsl:template match=\"*\"><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<N3 n=\"i\"/>\n"), &[]),
    // pos-text
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()[1]\"><T1><xsl:value-of select=\".\"/></T1></xsl:template><xsl:template match=\"text()\"/>", "<r>a<b/>b<b/>c</r>", Want::Out("<T1>a</T1>\n"), &[]),
    // pos-attr
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*\"><xsl:apply-templates select=\"@*\"/><xsl:apply-templates/></xsl:template><xsl:template match=\"@*[2]\"><A n=\"{name()}\" p=\"{position()}\"/></xsl:template><xsl:template match=\"@*\"/>", "<r a=\"1\" b=\"2\" c=\"3\"><i x=\"1\" y=\"2\"/></r>", Want::Out("<A n=\"b\" p=\"2\"/><A n=\"y\" p=\"2\"/>\n"), &[]),
    // pos-attr-last
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*\"><xsl:apply-templates select=\"@*\"/></xsl:template><xsl:template match=\"@*[position()=last()]\"><A n=\"{name()}\"/></xsl:template><xsl:template match=\"@*\"/>", "<r a=\"1\" b=\"2\" c=\"3\"/>", Want::Out("<A n=\"c\"/>\n"), &[]),
    // pred-attr
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i[@n='3']\"><THREE/></xsl:template><xsl:template match=\"i\"><I/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<I/><THREE/><I/>\n"), &[]),
    // pred-nested
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i[c[2]]\"><HAS2/></xsl:template><xsl:template match=\"i\"><I/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<HAS2/><I/><I/>\n"), &[]),
    // pred-string
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i[@n=']']\"><Q/></xsl:template><xsl:template match=\"i\"><I/></xsl:template>", "<r><i n=\"]\"/><i n=\"x\"/></r>", Want::Out("<Q/><I/>\n"), &[]),
    // pred-current
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i[current()/@n &gt; 2]\"><BIG/></xsl:template><xsl:template match=\"i\"><I/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<I/><BIG/><BIG/>\n"), &[]),
    // pred-lang
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i[lang('en')]\"><EN/></xsl:template><xsl:template match=\"i\"><I/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<I/><I/><EN/>\n"), &[]),
    // direct
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i[@n][2]\"><D n=\"{@n}\"/></xsl:template><xsl:template match=\"i\"><I/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<I/><I/><D n=\"4\"/>\n"), &[]),
    // direct-abs
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"/r/i[@n][1]\"><D n=\"{@n}\"/></xsl:template><xsl:template match=\"i\"><I/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<D n=\"1\"/><I/><I/>\n"), &[]),
    // direct-pos-first
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"c[1][.='y']\"><D/></xsl:template><xsl:template match=\"c\"><C/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<C/><C/><C/><C/>\n"), &[]),
    // path-root
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"/\"><ROOT><xsl:apply-templates/></ROOT></xsl:template><xsl:template match=\"/r\"><R><xsl:apply-templates/></R></xsl:template><xsl:template match=\"/*/i\"><TOPI/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<ROOT><R><TOPI/><TOPI/></R></ROOT>\n"), &[]),
    // path-ancestor
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"r//c\"><RC/></xsl:template><xsl:template match=\"j//*\"><JA n=\"{name()}\"/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<RC/><RC/><JA n=\"i\"/><JA n=\"c\"/><RC/>\n"), &[]),
    // path-star-ancestor
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*//b\"><SB/></xsl:template><xsl:template match=\"b\"><B/><xsl:apply-templates/></xsl:template>", "<b><b/></b>", Want::Out("<SB/>\n"), &[]),
    // path-dslash
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"//c\"><DC/></xsl:template><xsl:template match=\"c\"><C/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<DC/><DC/><DC/><DC/>\n"), &[]),
    // path-attr
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*\"><xsl:apply-templates select=\"@*|node()\"/></xsl:template><xsl:template match=\"j/@n\"><JN/></xsl:template><xsl:template match=\"@n\"><N v=\"{.}\"/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<N v=\"1\"/><JN/><N v=\"3\"/><N v=\"4\"/>en\n"), &[]),
    // path-pred-ancestor
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i[2]//c\"><C2/></xsl:template><xsl:template match=\"c\"><C/></xsl:template>", "<r><i><c/></i><i><x><c/></x></i></r>", Want::Out("<C/><C2/>\n"), &[]),
    // types
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"comment()\"><CM/></xsl:template><xsl:template match=\"processing-instruction()\"><PI/></xsl:template><xsl:template match=\"processing-instruction('p')\"><PIP/></xsl:template><xsl:template match=\"text()\"><TX/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<TX/><TX/><CM/><PIP/>\n"), &[]),
    // types-node
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"node()\"><N t=\"{name()}\"/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<N t=\"r\"/><N t=\"i\"/><N t=\"c\"/><N t=\"\"/><N t=\"c\"/><N t=\"\"/><N t=\"j\"/><N t=\"i\"/><N t=\"c\"/><N t=\"i\"/><N t=\"\"/><N t=\"p\"/><N t=\"c\"/>\n"), &[]),
    // types-cdata
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"><T><xsl:value-of select=\".\"/></T></xsl:template>", "<r><![CDATA[a<b]]></r>", Want::Out("<T>a&lt;b</T>\n"), &[]),
    // types-child-axis
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"child::i\"><CI/></xsl:template><xsl:template match=\"*\"><xsl:apply-templates select=\"@*|node()\"/></xsl:template><xsl:template match=\"attribute::n\"><AN/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<CI/><AN/><CI/><CI/>\n"), &[]),
    // types-attr-node
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*\"><xsl:apply-templates select=\"@*\"/></xsl:template><xsl:template match=\"@node()\"><AN n=\"{name()}\"/></xsl:template>", "<r a=\"1\"/>", Want::Out("<AN n=\"a\"/>\n"), &[]),
    // types-root-elem
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*|/\"><X/><xsl:apply-templates/></xsl:template>", "<r/>", Want::Out("<X/><X/>\n"), &[]),
    // ns-prefix
    (" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"p:i\"><PI/></xsl:template><xsl:template match=\"p:*\"><PS n=\"{name()}\"/><xsl:apply-templates/></xsl:template><xsl:template match=\"i\"><I/></xsl:template>", "<r xmlns:p=\"urn:p\" xmlns:q=\"urn:q\"><i/><p:i a=\"1\" p:a=\"2\" q:a=\"3\"/><j xmlns=\"urn:p\"><i/></j></r>", Want::Out("<I xmlns:p=\"urn:p\"/><PI xmlns:p=\"urn:p\"/><PS xmlns:p=\"urn:p\" n=\"j\"/><PI xmlns:p=\"urn:p\"/>\n"), &[]),
    // ns-attrs
    (" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*\"><xsl:apply-templates select=\"@*|*\"/></xsl:template><xsl:template match=\"@p:a\"><PA/></xsl:template><xsl:template match=\"@p:*\"><PS/></xsl:template><xsl:template match=\"@*\"><A n=\"{name()}\"/></xsl:template>", "<r xmlns:p=\"urn:p\" xmlns:q=\"urn:q\"><i/><p:i a=\"1\" p:a=\"2\" q:a=\"3\"/><j xmlns=\"urn:p\"><i/></j></r>", Want::Out("<A xmlns:p=\"urn:p\" n=\"a\"/><PA xmlns:p=\"urn:p\"/><A xmlns:p=\"urn:p\" n=\"q:a\"/>\n"), &[]),
    // ns-default-elem
    (" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"*\"><E n=\"{name()}\"/><xsl:apply-templates/></xsl:template><xsl:template match=\"i\"><I/></xsl:template>", "<r xmlns:p=\"urn:p\" xmlns:q=\"urn:q\"><i/><p:i a=\"1\" p:a=\"2\" q:a=\"3\"/><j xmlns=\"urn:p\"><i/></j></r>", Want::Out("<E xmlns:p=\"urn:p\" n=\"r\"/><I xmlns:p=\"urn:p\"/><E xmlns:p=\"urn:p\" n=\"p:i\"/><E xmlns:p=\"urn:p\" n=\"j\"/><E xmlns:p=\"urn:p\" n=\"i\"/>\n"), &[]),
    // ns-unbound
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"z:i\"><Z/></xsl:template>", "<r xmlns:p=\"urn:p\" xmlns:q=\"urn:q\"><i/><p:i a=\"1\" p:a=\"2\" q:a=\"3\"/><j xmlns=\"urn:p\"><i/></j></r>", Want::Import, &["xsltCompileStepPattern : no namespace bound to prefix z", "xsltCompilePattern : failed to compile 'z:i'"]),
    // id
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"id('x2')\"><X2/></xsl:template><xsl:template match=\"id('x1')/c\"><X1C/></xsl:template><xsl:template match=\"i\"><I/><xsl:apply-templates/></xsl:template>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\"><c/></i><j><i id=\"x2\"><c/></i></j></r>", Want::Out("<I/><X1C/><X2/>\n"), &[]),
    // id-ancestor
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"id('x2')//c\"><X2C/></xsl:template><xsl:template match=\"c\"><C/></xsl:template>", "<!DOCTYPE r [<!ATTLIST i id ID #IMPLIED>]><r><i id=\"x1\"><c/></i><j><i id=\"x2\"><c/></i></j></r>", Want::Out("<C/><X2C/>\n"), &[]),
    // key
    ("><xsl:key name=\"k\" match=\"i\" use=\"@n\"/><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"key('k','3')\"><K3/></xsl:template><xsl:template match=\"i\"><I/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<I/><K3/><I/>\n"), &[]),
    // key-prio
    ("><xsl:key name=\"k\" match=\"i\" use=\"@n\"/><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"key('k','1')\" priority=\"-1\"><K1/></xsl:template><xsl:template match=\"*\"><S/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<S/><S/><S/><S/><S/><S/><S/><S/><S/>\n"), &[]),
    // key-path
    ("><xsl:key name=\"k\" match=\"j\" use=\"@n\"/><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"key('k','2')/i\"><KI/></xsl:template><xsl:template match=\"i\"><I/><xsl:apply-templates/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<I/><KI/><I/>\n"), &[]),
    // key-nonliteral
    ("><xsl:key name=\"k\" match=\"i\" use=\"@n\"/><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"key('k',@n)\"><K/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["xsltCompileIdKeyPattern : Literal expected", "xsltCompilePattern : failed to compile 'key('k',@n)'"]),
    // mode
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"/\"><xsl:apply-templates select=\"r/i\" mode=\"m\"/><xsl:apply-templates select=\"r/i\"/></xsl:template><xsl:template match=\"i\" mode=\"m\"><M/></xsl:template><xsl:template match=\"i\"><I/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<M/><M/><I/><I/>\n"), &[]),
    // mode-qname
    (" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"/\"><xsl:apply-templates select=\"r/i\" mode=\"q:m\"/></xsl:template><xsl:template match=\"i\" mode=\"p:m\"><PM/></xsl:template><xsl:template match=\"i\" mode=\"m\"><M/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<PM xmlns:p=\"urn:p\" xmlns:q=\"urn:p\"/><PM xmlns:p=\"urn:p\" xmlns:q=\"urn:p\"/>\n"), &[]),
    // mode-builtin
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"/\"><xsl:apply-templates mode=\"m\"/></xsl:template><xsl:template match=\"c\" mode=\"m\"><MC/></xsl:template><xsl:template match=\"c\"><C/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<MC/><MC/><MC/><MC/>\n"), &[]),
    // mode-unbound
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"i\" mode=\"z:m\"><Z/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["z:m : no namespace bound to prefix z"]),
    // err-no-match-name
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template><X/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["xsl:template: need to specify match or name attribute"]),
    // err-dup-name
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template name=\"n\"><A/></xsl:template><xsl:template name=\"n\" match=\"/\"><B/></xsl:template><xsl:template match=\"/\"><xsl:call-template name=\"n\"/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["xsl:template: error duplicate name 'n'"]),
    // err-variable
    ("><xsl:variable name=\"v\" select=\"1\"/><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"i[$v]\"><V/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["Forbidden variable", "Failed to compile predicate"]),
    // err-bad-pattern
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"i[\"><X/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["xsltCompileStepPattern : ']' expected", "xsltCompilePattern : failed to compile 'i['"]),
    // err-empty-alt
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"i||j\"><X/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("xy\n"), &["xsltCompilePattern : NULL pattern"]),
    // err-trailing-bar
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/><xsl:template match=\"c|\"><X/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<X/><X/><X/><X/>\n"), &[]),
    // err-node-type
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"i/foo()\"><X/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["xsltCompileIdKeyPattern : node type", "xsltCompilePattern : failed to compile 'i/foo()'"]),
    // err-axis
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"parent::i\"><X/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["xsltCompileStepPattern : 'child' or 'attribute' expected", "xsltCompilePattern : failed to compile 'parent::i'"]),
    // call-missing
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:call-template name=\"nope\"/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Fail, &["The called template 'nope' was not found."]),
    // call-ns
    (" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template name=\"p:n\"><PN/></xsl:template><xsl:template name=\"n\"><N/></xsl:template><xsl:template match=\"/\"><xsl:call-template name=\"q:n\"/><xsl:call-template name=\"n\"/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<PN xmlns:p=\"urn:p\" xmlns:q=\"urn:p\"/><N xmlns:p=\"urn:p\" xmlns:q=\"urn:p\"/>\n"), &[]),
    // call-ns-missing
    (" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:call-template name=\"p:nope\"/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Fail, &["The called template '{urn:p}nope' was not found."]),
    // call-unbound
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template name=\"n\"><N/></xsl:template><xsl:template match=\"/\"><xsl:call-template name=\"z:n\"/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["No namespace bound to prefix 'z'."]),
    // call-badqname
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:call-template name=\"1n\"/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["The value '1n' of the attribute 'name' is not a valid QName."]),
    // call-noname
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:call-template/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["The attribute 'name' is missing."]),
    // call-xml-prefix
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template name=\"xml:n\"><X/></xsl:template><xsl:template match=\"/\"><xsl:call-template name=\"xml:n\"/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<X/>\n"), &[]),
    // call-in-variable
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:variable name=\"v\"><xsl:call-template name=\"z:n\"/></xsl:variable><xsl:template match=\"/\"><V/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["No namespace bound to prefix 'z'."]),
    // tmpl-badname
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template name=\"1n\"><N/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["xsl:template : error invalid name '1n'"]),
    // tmpl-unbound-name
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template name=\"z:n\"><N/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["z:n : no namespace bound to prefix z"]),
    // tmpl-dup-ns
    (" xmlns:p=\"urn:p\" xmlns:q=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template name=\"p:n\"><A/></xsl:template><xsl:template name=\"q:n\"><B/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["xsl:template: error duplicate name 'n'"]),
    // tmpl-same-local
    (" xmlns:p=\"urn:p\"><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template name=\"p:n\"><A/></xsl:template><xsl:template name=\"n\"><B/></xsl:template><xsl:template match=\"/\"><xsl:call-template name=\"n\"/><xsl:call-template name=\"p:n\"/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<B xmlns:p=\"urn:p\"/><A xmlns:p=\"urn:p\"/>\n"), &[]),
    // apply-unbound-mode
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:apply-templates mode=\"z:m\"/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["No namespace bound to prefix 'z'."]),
    // apply-bad-mode
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/\"><xsl:apply-templates mode=\"1m\"/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["The value '1m' of the attribute 'mode' is not a valid QName."]),
    // pat-unbound-attr
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"@z:a\"/>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["xsltCompileStepPattern : no namespace bound to prefix z", "xsltCompilePattern : failed to compile '@z:a'"]),
    // pat-pi-arg
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"processing-instruction(p)\"/>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["xsltCompileIdKeyPattern : Literal expected", "xsltCompilePattern : failed to compile 'processing-instruction(p)'"]),
    // pat-id-unterminated
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"id('x)\"/>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["xsltCompileIdKeyPattern : Literal expected", "xsltCompilePattern : failed to compile 'id('x)'"]),
    // pat-slash-only-bar
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"/|\"><X/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("<X/>\n"), &[]),
    // pat-space-bar
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\" | i\"><X/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Out("xy\n"), &["xsltCompilePattern : NULL pattern"]),
    // pat-pred-bad-xpath
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"i[1+]\"><X/></xsl:template>", "<r><i n=\"1\"><c>x</c><c>y</c></i><j n=\"2\"><i n=\"3\"/><c/></j><i n=\"4\" xml:lang=\"en\"><!--c--><?p x?><c/></i></r>", Want::Import, &["Invalid expression", "Failed to compile predicate"]),
    // applyimports-builtin
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"i\"><I><xsl:apply-imports/></I></xsl:template>", "<r><i>t<b>u</b></i></r>", Want::Out("<I>tu</I>\n"), &[]),
    // applyimports-foreach
    ("><xsl:output method=\"xml\" omit-xml-declaration=\"yes\"/><xsl:template match=\"r\"><xsl:for-each select=\"i\"><F><xsl:apply-imports/></F></xsl:for-each></xsl:template>", "<r><i>t</i></r>", Want::Fail, &["It is an error to call 'apply-imports' when there's no current template rule."]),
];

const FILES: &[(&str, &str)] = &[
    ("a.xsl", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:template match=\"i\" priority=\"5\"><A/><xsl:apply-imports/></xsl:template><xsl:template match=\"j\"><AJ/></xsl:template></xsl:stylesheet>\n"),
    ("b.xsl", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:import href=\"c.xsl\"/><xsl:template match=\"i\"><B/><xsl:apply-imports/></xsl:template></xsl:stylesheet>\n"),
    ("c.xsl", "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:template match=\"i\" priority=\"9\"><C/><xsl:apply-imports/></xsl:template><xsl:template match=\"j\" priority=\"9\"><CJ/></xsl:template></xsl:stylesheet>\n"),
    ("s.xsl", "<S xsl:version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:value-of select=\"name(/*)\"/></S>"),
];

const IMPORTS: &[(&str, &str, Want, &[&str])] = &[
    // imports
    ("<xsl:import href=\"a.xsl\"/><xsl:import href=\"b.xsl\"/><xsl:output omit-xml-declaration=\"yes\"/><xsl:template match=\"text()\"/>", "<r><i/><j/></r>", Want::Out("<B/><C/><A/><CJ/>\n"), &[]),
    // imports-main-wins
    ("<xsl:import href=\"a.xsl\"/><xsl:import href=\"b.xsl\"/><xsl:output omit-xml-declaration=\"yes\"/><xsl:template match=\"i\" priority=\"-9\"><M/><xsl:apply-imports/></xsl:template>", "<r><i/><j/></r>", Want::Out("<M/><B/><C/><A/><CJ/>\n"), &[]),
    // imports-include
    ("<xsl:include href=\"c.xsl\"/><xsl:output omit-xml-declaration=\"yes\"/><xsl:template match=\"i\"><M/></xsl:template>", "<r><i/><j/></r>", Want::Out("<C/><CJ/>\n"), &[]),
    // imports-include-simplified
    ("<xsl:include href=\"s.xsl\"/><xsl:output omit-xml-declaration=\"yes\"/>", "<r/>", Want::Out("<S>r</S>\n"), &[]),
];
