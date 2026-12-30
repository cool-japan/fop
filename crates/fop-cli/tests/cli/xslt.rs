//! XML input with a stylesheet.

use crate::common::*;

const XSL: &str =
    "xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:fo='http://www.w3.org/1999/XSL/Format'";

/// The words of the only page
fn words(dir: &Dir, name: &str) -> String {
    let pages = pdf_text(&dir.read(name));
    assert_eq!(pages.len(), 1);
    pages[0].split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A stylesheet with everything in it that is usual in XSLT 1.0. No program is found
/// that could be started for it.
#[test]
fn an_invoice() {
    let dir = Dir::new();
    std::fs::create_dir(dir.path("lib")).expect("test: directory");
    // Of the two templates for `invoice`, the one that imports has precedence.
    dir.write(
        "lib/page.xsl",
        format!(
            "<xsl:stylesheet version='1.0' {XSL}>
               <xsl:include href='formats.xsl'/>
               <xsl:template match='invoice'>wrong</xsl:template>
               <xsl:template match='/'>
                 <fo:root><fo:layout-master-set>
                   <fo:simple-page-master master-name='A' page-width='400pt' page-height='600pt'>
                     <fo:region-body margin='20pt'/></fo:simple-page-master>
                 </fo:layout-master-set>
                 <fo:page-sequence master-reference='A'><fo:flow flow-name='xsl-region-body'>
                   <xsl:apply-templates/>
                 </fo:flow></fo:page-sequence></fo:root>
               </xsl:template>
             </xsl:stylesheet>"
        ),
    );
    dir.write(
        "lib/formats.xsl",
        format!(
            "<xsl:stylesheet version='1.0' {XSL}>
               <xsl:decimal-format name='eu' decimal-separator=',' grouping-separator='.'/>
             </xsl:stylesheet>"
        ),
    );
    dir.write(
        "customers.xml",
        "<customers><c id='c1'>Nobody</c><c id='c7'>Ada Byron</c></customers>",
    );
    dir.write(
        "invoice.xml",
        "<invoice customer='c7'>
           <item kind='Books' count='2' price='12.50'>Algebra</item>
           <item kind='Tools' count='3' price='4.20'>Compass</item>
           <item kind='Books' count='1' price='1000'>Geometry</item>
         </invoice>",
    );
    dir.write(
        "invoice.xsl",
        format!(
            "<xsl:stylesheet version='1.0' {XSL} xmlns:exsl='http://exslt.org/common'
                 exclude-result-prefixes='exsl'>
               <xsl:import href='lib/page.xsl'/>
               <xsl:param name='title'>none</xsl:param>
               <xsl:key name='kind' match='item' use='@kind'/>
               <xsl:template match='invoice'>
                 <fo:block><xsl:value-of select='$title'/></fo:block>
                 <fo:block><xsl:value-of
                   select=\"document('customers.xml', .)//c[@id = current()/@customer]\"/></fo:block>
                 <xsl:variable name='rows'>
                   <xsl:for-each select='item'><sum><xsl:value-of
                     select='@count * @price'/></sum></xsl:for-each>
                 </xsl:variable>
                 <xsl:for-each select=\"item[generate-id() = generate-id(key('kind', @kind)[1])]\">
                   <xsl:sort select='@kind' order='descending'/>
                   <fo:block><xsl:number value='position()' format='I. '/><xsl:value-of
                     select=\"concat(@kind, ' ', count(key('kind', @kind)))\"/></fo:block>
                   <xsl:for-each select=\"key('kind', @kind)\">
                     <fo:block><xsl:value-of select=\"concat(., ' ',
                       format-number(@count * @price, '#.##0,00', 'eu'))\"/></fo:block>
                   </xsl:for-each>
                 </xsl:for-each>
                 <fo:block>Total <xsl:value-of select=\"format-number(
                   sum(exsl:node-set($rows)/sum), '#,##0.00')\"/></fo:block>
               </xsl:template>
             </xsl:stylesheet>"
        ),
    );
    let output = assert_cmd::cargo::cargo_bin_cmd!("fop")
        .args(["-xml", "invoice.xml", "-xsl", "invoice.xsl"])
        .args(["-param", "title", "Invoice 12", "-pdf", "o.pdf"])
        .args(["--foout", "o.fo"])
        .current_dir(dir.path(""))
        .env("PATH", dir.path("lib"))
        .output()
        .expect("test: run fop");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    // 2 * 12.50 = 25, 3 * 4.20 = 12.60, and 25 + 12.60 + 1000 = 1037.60
    assert_eq!(
        words(&dir, "o.pdf"),
        "Invoice 12 Ada Byron I. Tools 1 Compass 12,60 \
         II. Books 2 Algebra 25,00 Geometry 1.000,00 Total 1,037.60"
    );
    dir.fop(&["o.fo", "again.pdf"]).expect_code(0);
    assert_eq!(words(&dir, "again.pdf"), words(&dir, "o.pdf"));
}

#[test]
fn both_inputs_and_outputs_can_be_streams() {
    let dir = Dir::new();
    dir.write("s.xsl", stylesheet("<xsl:value-of select='name(*)'/>"));
    let args = ["--xml", "-", "--xsl", "s.xsl", "--foout", "-", "-q"];
    let run = dir.fop_with_stdin(&args, "<data/>").expect_code(0);
    assert!(run.stdout_text().contains(">data</fo:block>"));
    assert_eq!(run.stderr, "");
}

/// With --allow, a stylesheet reads nothing else, in whichever way it tries.
#[test]
fn files_outside_the_allowed_directories_are_refused() {
    let dir = Dir::new();
    std::fs::create_dir(dir.path("in")).expect("test: directory");
    dir.write("secret.xml", "<s>TOPSECRET</s>");
    dir.write("secret.xsl", stylesheet("TOPSECRET"));
    let plain =
        |content: &str| format!("<xsl:stylesheet version='2.0' {XSL}>{content}</xsl:stylesheet>");
    dir.write("in/open.xml", "<s>open</s>");
    dir.write("in/data.xml", "<data/>");
    dir.write("in/plain.xsl", stylesheet("<xsl:value-of select='.'/>"));
    dir.write(
        "in/entity.xml",
        "<!DOCTYPE d [<!ENTITY e SYSTEM '../secret.xml'>]><d>&e;</d>",
    );
    let absolute = format!("document('file://{}')", dir.path("secret.xml").display());
    for (name, content) in [
        (
            "inside",
            stylesheet("<xsl:value-of select=\"document('open.xml')\"/>"),
        ),
        (
            "document",
            stylesheet("<xsl:value-of select=\"document('../secret.xml')\"/>"),
        ),
        (
            "absolute",
            stylesheet(&format!("<xsl:value-of select=\"{absolute}\"/>")),
        ),
        (
            "text",
            stylesheet("<xsl:value-of select=\"unparsed-text('../secret.xml')\"/>")
                .replacen("1.0", "2.0", 1),
        ),
        ("import", plain("<xsl:import href='../secret.xsl'/>")),
        ("include", plain("<xsl:include href='../secret.xsl'/>")),
    ] {
        dir.write(&format!("in/{name}.xsl"), content);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path("secret.xml"), dir.path("in/link.xml"))
            .expect("test: link");
        dir.write(
            "in/link.xsl",
            stylesheet("<xsl:value-of select=\"document('link.xml')\"/>"),
        );
    }

    let run = |xml: &str, name: &str, allow: &[&str]| {
        let xsl = format!("in/{name}.xsl");
        let args = ["--xml", xml, "--xsl", &xsl, "--foout", "o.fo"];
        dir.fop(&[&args, allow].concat())
    };
    let allow = ["--allow", "in"];
    run("in/data.xml", "inside", &allow).expect_code(0);
    assert!(contains(&dir.read("o.fo"), "open"));
    let mut names = vec!["document", "absolute", "text", "import", "include"];
    if cfg!(unix) {
        names.push("link");
    }
    for name in names {
        // This shows that the name is right.
        // Without the option, what the stylesheet names is read.
        run("in/data.xml", name, &[]).expect_code(0);
        assert!(contains(&dir.read("o.fo"), "TOPSECRET"), "{name}");
        dir.write("o.fo", "old");
        let refused = run("in/data.xml", name, &allow)
            .expect_code(1)
            .expect_stderr("access");
        assert!(!refused.stderr.contains("TOPSECRET"));
        assert_eq!(dir.read("o.fo"), b"old", "{name}");
    }
    // What the document names is not read without the option either (a decision of the owner
    // for 0.2.0; before, this was so only with `--allow`).
    dir.write("o.fo", "old");
    for allow in [&[][..], &allow] {
        let refused = run("in/entity.xml", "plain", allow)
            .expect_code(1)
            .expect_stderr(
                "in/entity.xml:1:53: the external entity &e; (../secret.xml) is not read",
            )
            .expect_stderr("name the file or a directory above it with --allow");
        assert!(!refused.stderr.contains("TOPSECRET"));
        assert_eq!(dir.read("o.fo"), b"old");
    }
    run("in/entity.xml", "plain", &["--allow", "."]).expect_code(0);
    assert!(contains(&dir.read("o.fo"), "TOPSECRET"));
}

/// A document in several files, as DocBook books are: it is whole or not there.
#[test]
fn entities_of_the_document_need_a_permission() {
    let dir = Dir::new();
    std::fs::create_dir(dir.path("chapters")).expect("test: directory");
    dir.write("chapters/one.xml", "<chapter>First</chapter>");
    dir.write(
        "chapters/two.ent",
        "<!ENTITY two '<chapter>Second</chapter>'>",
    );
    dir.write("book.dtd", "<!ENTITY by 'Nobody'>");
    dir.write("s.xsl", stylesheet("<xsl:value-of select='.'/>"));
    dir.write(
        "catalog.xml",
        "<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>\
         <public publicId='-//X//DTD Book//EN' uri='book.dtd'/>\
         <system systemId='urn:one' uri='chapters/one.xml'/>\
         <rewriteSystem systemIdStartString='urn:parts/' rewritePrefix='chapters/'/></catalog>",
    );
    let run = |document: &str, args: &[&str]| {
        dir.write("book.xml", document);
        let input = ["-q", "-xml", "book.xml", "-xsl", "s.xsl", "-txt", "-"];
        dir.fop(&[&input, args].concat())
    };
    let hint = "--allow";

    let one = "<!DOCTYPE book [<!ENTITY one SYSTEM 'chapters/one.xml'>]>\n<book>&one;</book>";
    let refused = run(one, &[]).expect_code(1).expect_stderr(hint);
    assert!(
        (refused.stderr).contains("book.xml:2:7: the external entity &one; (chapters/one.xml)"),
        "{}",
        refused.stderr
    );
    assert_eq!(refused.stdout_text(), "");
    for allowed in [".", "chapters", "chapters/one.xml"] {
        // The stylesheet itself needs no permission.
        let whole = run(one, &["--allow", allowed]).expect_code(0);
        assert!(whole.stdout_text().contains("First"), "{allowed}");
    }
    run(one, &["--allow", "s.xsl"]).expect_code(1);
    // An entity that is only made of others
    let both = "<!DOCTYPE book [<!ENTITY one SYSTEM 'chapters/one.xml'>\
                <!ENTITY all '&one;&one;'>]><book>&all;</book>";
    run(both, &[]).expect_code(1).expect_stderr(hint);
    let whole = run(both, &["--allow", "."]).expect_code(0);
    assert_eq!(whole.stdout_text().matches("First").count(), 2);

    // The document type definition only: a warning, and no error
    let public =
        "<!DOCTYPE book PUBLIC '-//X//DTD Book//EN' 'http://example.org/b.dtd'>\n<book>By BY</book>";
    let plain = public.replace("BY", "me");
    let output = run(&plain, &[]).expect_code(0);
    let output = output
        .expect_stderr("b.dtd is left out")
        .expect_stderr("[xslt.dtd-not-read]");
    assert!(output.stdout_text().contains("By me"));
    // but its entities are text, which is not left out
    let entity = public.replace("BY", "&by;");
    run(&entity, &[])
        .expect_code(1)
        .expect_stderr("book.xml:2:10: the general entity `by`");
    let output = run(&entity, &["--catalog=catalog.xml"]).expect_code(0);
    assert_eq!(output.stderr, "");
    assert!(output.stdout_text().contains("By Nobody"));
    let local = entity.replace("http://example.org/b.dtd", "book.dtd");
    let output = run(&local, &["--allow", "."]).expect_code(0);
    assert!(output.stdout_text().contains("By Nobody"));

    // A parameter entity is a part of the definition.
    let two = "<!DOCTYPE book [<!ENTITY % p SYSTEM 'chapters/two.ent'>%p;]>\n<book>&two;</book>";
    run(two, &[])
        .expect_code(1)
        .expect_stderr("two.ent is left out")
        .expect_stderr("`two`");
    let output = run(two, &["--allow", "."]).expect_code(0);
    assert!(output.stdout_text().contains("Second"));

    // The catalog is the permission for the files that it leads to, within those of `--allow`,
    // but not for others by a way out of its directory.
    let mapped = "<!DOCTYPE book [<!ENTITY one SYSTEM 'urn:one'>]><book>&one;</book>";
    run(mapped, &[]).expect_code(1);
    let output = run(mapped, &["--catalog=catalog.xml"]).expect_code(0);
    assert!(output.stdout_text().contains("First"));
    run(mapped, &["--catalog=catalog.xml", "--allow", "s.xsl"]).expect_code(1);
    dir.write("secret.txt", "TOPSECRET");
    for way in [
        "../secret.txt",
        "%2e%2e/secret.txt",
        "%2E./secret.txt",
        "..%2fsecret.txt",
    ] {
        let document =
            format!("<!DOCTYPE book [<!ENTITY s SYSTEM 'urn:parts/{way}'>]><book>&s;</book>");
        let found = run(&document, &["--catalog=catalog.xml"]).expect_code(1);
        assert!(!found.stderr.contains("TOPSECRET"), "{way}");
    }
    // Entities inside of the document need nothing.
    let inner = "<!DOCTYPE book [<!ENTITY i '<b>inside</b>'>]><book>&i;</book>";
    let output = run(inner, &[]).expect_code(0);
    assert_eq!(output.stderr, "");
    assert!(output.stdout_text().contains("inside"));
}

/// Where a stylesheet parses text of the document, that names no files either.
#[test]
fn a_document_in_the_document_reads_no_file() {
    let dir = Dir::new();
    dir.write("secret.txt", "TOPSECRET");
    let doctype = |file: &str| format!("<!DOCTYPE d [<!ENTITY e SYSTEM '{file}'>]><d>&e;</d>");
    let absolute = format!("file://{}", dir.path("secret.txt").display());
    let sheet = |expression: &str| {
        stylesheet(&format!("<xsl:value-of select=\"{expression}\"/>")).replacen("1.0", "3.0", 1)
    };
    dir.write("parse.xsl", sheet("parse-xml(string(.))"));
    dir.write("load.xsl", sheet("document(string(.))"));
    // An imported stylesheet has a base of its own.
    dir.write(
        "import.xsl",
        format!(
            "<xsl:stylesheet version='3.0' {XSL}><xsl:import href='parse.xsl'/></xsl:stylesheet>"
        ),
    );
    // So has a part of a stylesheet with `xml:base`, and one for `transform()`.
    let base = format!("xml:base='file://{}'", dir.path("x.xsl").display());
    let based = sheet("parse-xml(string(.))");
    let based = based.replacen("<xsl:stylesheet ", &format!("<xsl:stylesheet {base} "), 1);
    assert!(based.contains(&base));
    dir.write("based.xsl", based);
    dir.write(
        "inner.xsl",
        format!(
            "<xsl:stylesheet version='3.0' {XSL}><xsl:template match='/'>\
             <o><xsl:value-of select='parse-xml(string(.))'/></o></xsl:template></xsl:stylesheet>"
        ),
    );
    let options = [
        ("node", "doc('inner.xsl')"),
        ("location", "'inner.xsl'"),
        ("location", "resolve-uri('inner.xsl', base-uri(/))"),
        ("location", "'inner.xsl','stylesheet-base-uri':base-uri(/)"),
    ];
    for (number, (name, option)) in options.into_iter().enumerate() {
        let call = format!("transform(map{{'stylesheet-{name}':{option},'source-node':/}})?output");
        dir.write(&format!("transform-{number}.xsl"), sheet(&call));
    }
    let data = format!(
        "data:text/xml,{}",
        doctype(&absolute)
            .replace('<', "%3C")
            .replace('>', "%3E")
            .replace(' ', "%20")
    );
    for (sheet, text) in [
        ("parse.xsl", doctype("secret.txt")),
        ("import.xsl", doctype("secret.txt")),
        ("based.xsl", doctype("secret.txt")),
        ("transform-0.xsl", doctype("secret.txt")),
        ("transform-1.xsl", doctype("secret.txt")),
        ("transform-2.xsl", doctype("secret.txt")),
        ("transform-3.xsl", doctype("secret.txt")),
        ("transform-3.xsl", doctype(&absolute)),
        ("load.xsl", data.clone()),
        (
            "load.xsl",
            format!("\n {}", data.replacen("data", "DATA", 1)),
        ),
    ] {
        dir.write("d.xml", format!("<d><![CDATA[{text}]]></d>"));
        let found = dir
            .fop(&["-xml", "d.xml", "-xsl", sheet, "-txt", "o.txt"])
            .expect_code(1);
        assert!(
            !found.stderr.contains("TOPSECRET"),
            "{sheet}: {}",
            found.stderr
        );
        assert!(
            found.stderr.contains("not allowed"),
            "{sheet}: {}",
            found.stderr
        );
        // With the permission of the caller, as for the entities of the document itself
        let args = ["-xml", "d.xml", "-xsl", sheet, "-txt", "-", "--allow", "."];
        let found = dir.fop(&args).expect_code(0);
        assert!(found.stdout_text().contains("TOPSECRET"), "{sheet}");
        let args = ["-xml", "d.xml", "-xsl", sheet, "-txt", "o.txt"];
        let own = ["--allow", "inner.xsl", "--allow", "parse.xsl"];
        let found = dir.fop(&[&args[..], &own].concat()).expect_code(1);
        assert!(!found.stderr.contains("TOPSECRET"), "{sheet}");
    }
    // Internal entities work.
    let text = "<!DOCTYPE d [<!ENTITY e 'inside'>]><d>&e;</d>";
    dir.write("d.xml", format!("<d><![CDATA[{text}]]></d>"));
    let found = dir.fop(&["-q", "-xml", "d.xml", "-xsl", "parse.xsl", "-txt", "-"]);
    assert!(found.expect_code(0).stdout_text().contains("inside"));
    // So does a stylesheet that is named by an absolute address.
    for sheet in ["transform-2.xsl", "transform-3.xsl"] {
        let found = dir.fop(&["-q", "-xml", "d.xml", "-xsl", sheet, "-txt", "-"]);
        assert!(found.expect_code(0).stdout_text().contains("inside"));
    }
}

/// Nothing includes the files, and the warning says so before somebody misses them.
#[test]
fn xinclude_is_reported() {
    let dir = Dir::new();
    dir.write("a.xml", "<chapter>First</chapter>");
    dir.write("s.xsl", stylesheet("<xsl:value-of select='.'/>"));
    let document = |parts: &str| {
        format!("<book xmlns:xi='http://www.w3.org/2001/XInclude'>\nBook{parts}</book>")
    };
    let args = ["-q", "-xml", "book.xml", "-xsl", "s.xsl", "-txt", "-"];
    dir.write("book.xml", document("<xi:include href='a.xml'/>"));
    let found = dir.fop(&args).expect_code(0);
    let expected = "line 2, column 5: XInclude is not supported: the stylesheet gets the document \
                    without a.xml";
    assert!(found.stderr.contains(expected), "{}", found.stderr);
    dir.write(
        "book.xml",
        document("<xi:include href='a.xml'/><xi:include href='b.xml'/>"),
    );
    dir.fop(&args)
        .expect_code(0)
        .expect_stderr("without a.xml and 1 more");
    let strict = ["--severity", "xslt.xinclude-not-read=fatal"];
    dir.fop(&[&args[..], &strict].concat()).expect_code(1);
    // The namespace is written in another way, or is in an entity.
    let written = document("<xi:include href='a.xml'/>").replace("XInclude'", "XInclud&#101;'");
    dir.write("book.xml", written);
    dir.fop(&args).expect_code(0).expect_stderr("without a.xml");
    dir.write(
        "part.xml",
        "<part xmlns:x='http://www.w3.org/2001/XInclude'><x:include href='a.xml'/></part>",
    );
    dir.write(
        "book.xml",
        "<!DOCTYPE book [<!ENTITY part SYSTEM 'part.xml'>]><book>&part;</book>",
    );
    dir.fop(&[&args[..], &["--allow", "."]].concat())
        .expect_code(0)
        .expect_stderr("without a.xml");
    dir.write("book.xml", document(""));
    assert_eq!(dir.fop(&args).expect_code(0).stderr, "");
}

#[test]
fn failures_have_the_documented_codes() {
    let dir = Dir::new();
    let write = |name: &str, template: &str| {
        dir.write(
            name,
            format!("<xsl:stylesheet version='1.0' {XSL}>\n<xsl:template match='/'>{template}</xsl:template></xsl:stylesheet>"),
        );
    };
    dir.write("data.xml", "<data/>");
    dir.write("no.xsl", "<xsl:stylesheet");
    write("empty.xsl", "");
    write("html.xsl", "<html/>");
    write(
        "stop.xsl",
        "<xsl:message terminate='yes'>No customer</xsl:message>",
    );
    write("call.xsl", "<xsl:call-template name='nothing'/>");
    for (xml, xsl, code, message) in [
        ("data.xml", "stop.xsl", 1, "No customer"),
        ("data.xml", "call.xsl", 1, "call.xsl:2:"),
        ("data.xml", "no.xsl", 1, "The XSLT transformation failed"),
        ("bad.fo", "html.xsl", 1, "The XSLT transformation failed"),
        (
            "data.xml",
            "empty.xsl",
            1,
            "the result of the stylesheet is empty",
        ),
        ("data.xml", "html.xsl", 1, "html"),
        ("data.xml", "missing.xsl", 4, "missing.xsl"),
        ("missing.xml", "html.xsl", 4, "missing.xml"),
    ] {
        let input = ["--xml", xml, "--xsl", xsl];
        let run = dir.fop(&[&input[..], &["o.pdf"]].concat());
        run.expect_code(code).expect_stderr(message);
        let code = if code == 1 { 3 } else { code };
        dir.fop(&[&input[..], &["--validate-only"]].concat())
            .expect_code(code)
            .expect_stderr(message);
    }
    // The position of the message is a part of the error.
    dir.fop(&["--xml", "data.xml", "--xsl", "stop.xsl", "o.pdf"])
        .expect_code(1)
        .expect_stderr("stop.xsl:2:");
    assert!(!dir.exists("o.pdf"));
}

#[test]
fn messages_and_places_are_those_of_the_stylesheet() {
    let dir = Dir::new();
    dir.write("data.xml", "<data/>");
    let content = stylesheet("<xsl:message>Half way</xsl:message>x")
        .replace("<fo:block>", "\n<fo:block odd='1'>");
    // Line and column, counted from 1
    let before = content
        .split_once("<fo:block")
        .map_or("", |(before, _)| before);
    let place = format!("line {}, column 1", before.lines().count() + 1);
    dir.write("s.xsl", content);
    let args = ["--xml", "data.xml", "--xsl", "s.xsl", "o.txt"];
    let with = |more: &[&str]| dir.fop(&[&args, more].concat()).expect_code(0);

    let run = with(&[])
        .expect_stderr("Half way")
        .expect_stderr("(in s.xsl)");
    assert!(run.stderr.contains(&place), "{place}: {}", run.stderr);
    assert!(!with(&["-q"]).stderr.contains("Half way"));
    let verbose = with(&["-v"]).stderr;
    assert_eq!(verbose.matches("Half way").count(), 1, "{verbose}");

    let json = with(&["--output-format", "json"]).json();
    let events = json["events"].as_array().expect("events");
    let id = |id: &str| {
        events
            .iter()
            .find(|event| event["id"] == id)
            .unwrap_or_else(|| panic!("{id} in {json}"))
    };
    let message = id("xslt.message");
    assert_eq!(message["severity"], "info");
    assert!(message["message"]
        .as_str()
        .is_some_and(|m| m.contains("Half way")));
    assert_eq!(id("fo.unknown-property")["params"]["stylesheet"], "s.xsl");
}

#[test]
fn a_transformation_is_stopped_by_time_and_limits() {
    let dir = Dir::new();
    dir.write("data.xml", "<data/>");
    dir.write(
        "endless.xsl",
        format!(
            "<xsl:stylesheet version='1.0' {XSL}><xsl:template match='/' name='t'>
             <xsl:param name='n' select='1'/><xsl:call-template name='t'>
             <xsl:with-param name='n' select='$n + 1'/></xsl:call-template>
             </xsl:template></xsl:stylesheet>"
        ),
    );
    dir.write(
        "doubles.xsl",
        format!(
            "<xsl:stylesheet version='1.0' {XSL}><xsl:template match='/' name='t'>
             <xsl:param name='s' select='\"0123456789\"'/><xsl:call-template name='t'>
             <xsl:with-param name='s' select='concat($s, $s)'/></xsl:call-template>
             </xsl:template></xsl:stylesheet>"
        ),
    );
    dir.write(
        "loops.xsl",
        stylesheet(
            "<xsl:value-of select='count(for $a in 1 to 100000, $b in 1 to 100000 return $a)'/>",
        )
        .replacen("1.0", "2.0", 1),
    );
    for (name, args, reason) in [
        (
            "endless.xsl",
            &["--limit", "nodes=1000"][..],
            "the stylesheet does not end within",
        ),
        (
            "loops.xsl",
            &["--timeout", "0.5"],
            "the time limit of the job is exceeded",
        ),
        (
            "doubles.xsl",
            &["--limit", "stylesheet-memory=5000000"],
            "bytes of memory for the stylesheet (maximum 5000000)",
        ),
        (
            "doubles.xsl",
            &["--strict-limits"],
            "bytes of memory for the stylesheet (maximum 100000000)",
        ),
    ] {
        let input = ["--xml", "data.xml", "--xsl", name, "o.pdf"];
        // Nothing else ends them.
        let made = dir.fop(&[&input, args].concat());
        assert!(made.stderr.contains(reason), "{name}: {}", made.stderr);
        let is_memory = made.stderr.contains("--limit stylesheet-memory=NUMBER");
        assert_eq!(is_memory, name == "doubles.xsl", "{}", made.stderr);
        made.expect_code(1);
        assert!(!dir.exists("o.pdf"));
    }
    dir.write("s.xsl", stylesheet("x"));
    dir.fop(&[
        "--xml",
        "data.xml",
        "--xsl",
        "s.xsl",
        "o.pdf",
        "--limit",
        "input-bytes=6",
    ])
    .expect_code(1);
}

#[test]
fn catalogs() {
    let dir = Dir::new();
    dir.write("data.xml", "<data/>");
    dir.write("other.xml", "<other/>");
    dir.write(
        "s.xsl",
        stylesheet("<xsl:value-of select=\"name(document('http://example.org/x.xml')/*)\"/>"),
    );
    dir.write(
        "c.xml",
        "<catalog xmlns='urn:oasis:names:tc:entity:xmlns:xml:catalog'>\
         <rewriteURI uriStartString='http://example.org/x' rewritePrefix='other'/></catalog>",
    );
    let input = ["--xml", "data.xml", "--xsl", "s.xsl", "-q", "o.pdf"];
    // Nothing is loaded from the network.
    dir.fop(&input).expect_code(1).expect_stderr("http");
    dir.fop(&[&input[..], &["--catalog=c.xml"]].concat())
        .expect_code(0);
    assert_eq!(words(&dir, "o.pdf"), "other");
    dir.fop(&[&input[..], &["--catalog=missing.xml"]].concat())
        .expect_code(4)
        .expect_stderr("missing.xml");
    let output = assert_cmd::cargo::cargo_bin_cmd!("fop")
        .args(input)
        .arg("-catalog")
        .env("XML_CATALOG_FILES", "c.xml")
        .current_dir(dir.path(""))
        .output()
        .expect("test: run fop");
    assert!(output.status.success());
}

/// A stylesheet and an own font make a file for archives and for screen readers: Japanese text,
/// the total of the end of the table, a first line in another style and rounded corners.
#[test]
fn a_japanese_invoice_for_archives_and_readers() {
    let dir = Dir::new();
    let text = "請求書株式会社青空御中品名金額表示装置接続線合計円お支払いは月末まで";
    let font = crate::support::build_font::FontBuilder::new("Own")
        .chars(" 0123456789,", 500)
        .chars(text, 1000);
    dir.write("own.ttf", font.build());
    dir.write(
        "in.xml",
        "<請求書 番号='7'><明細 品名='表示装置' 金額='90000'/><明細 品名='接続線' 金額='6000'/></請求書>",
    );
    dir.write(
        "in.xsl",
        format!(
            "<xsl:stylesheet version='1.0' {XSL} xmlns:fox='http://xmlgraphics.apache.org/fop/extensions'>
             <xsl:template match='/請求書'><fo:root xml:lang='ja' font-family='Own' font-size='10pt'>
               <fo:layout-master-set><fo:simple-page-master master-name='A' page-width='200pt'
                 page-height='200pt'><fo:region-body margin='20pt'/></fo:simple-page-master></fo:layout-master-set>
               <fo:page-sequence master-reference='A'><fo:flow flow-name='xsl-region-body'>
                 <fo:block role='H1'>請求書<xsl:value-of select='@番号'/></fo:block>
                 <fo:block><fo:initial-property-set font-size='12pt'/>株式会社青空御中</fo:block>
                 <fo:table table-layout='fixed' width='100%'>
                   <fo:table-header><fo:table-row><fo:table-cell><fo:block>品名</fo:block></fo:table-cell>
                     <fo:table-cell><fo:block>金額</fo:block></fo:table-cell></fo:table-row></fo:table-header>
                   <fo:table-footer><fo:table-row><fo:table-cell><fo:block>合計</fo:block></fo:table-cell>
                     <fo:table-cell><fo:block><fo:retrieve-table-marker retrieve-class-name='s'
                       retrieve-position-within-table='last-ending'/>円</fo:block></fo:table-cell></fo:table-row></fo:table-footer>
                   <fo:table-body><xsl:for-each select='明細'><fo:table-row>
                     <fo:marker marker-class-name='s'><xsl:value-of select=\"format-number(sum(@金額 | preceding-sibling::明細/@金額), '#,##0')\"/></fo:marker>
                     <fo:table-cell><fo:block><xsl:value-of select='@品名'/></fo:block></fo:table-cell>
                     <fo:table-cell><fo:block><xsl:value-of select=\"format-number(@金額, '#,##0')\"/></fo:block></fo:table-cell>
                   </fo:table-row></xsl:for-each></fo:table-body></fo:table>
                 <fo:block border='1pt solid' fox:border-radius='4pt'>お支払いは月末まで</fo:block>
               </fo:flow></fo:page-sequence></fo:root></xsl:template></xsl:stylesheet>"
        ),
    );
    let run = dir.fop(&[
        "-xml",
        "in.xml",
        "-xsl",
        "in.xsl",
        "-pdf",
        "o.pdf",
        "--font-file",
        "own.ttf",
        "--no-system-fonts",
        "--pdfa=2a",
        "--pdf-ua",
        "--title",
        "請求書",
        "--validate",
        "--strict",
    ]);
    let run = run.expect_code(0);
    assert!(!run.stderr.contains("WARN"), "{}", run.stderr);
    let pdf = dir.read("o.pdf");
    assert!(contains(&pdf, "<pdfaid:part>2</pdfaid:part>"));
    assert!(contains(&pdf, "<pdfaid:conformance>A</pdfaid:conformance>"));
    fn read(elements: &[fop_render::TaggedElement], out: &mut String) {
        for element in elements {
            out.push_str(&element.kind);
            out.push('(');
            for content in &element.content {
                match content {
                    fop_render::TaggedContent::Element(element) => {
                        read(std::slice::from_ref(element), out);
                    }
                    fop_render::TaggedContent::Text(text) => out.push_str(text),
                    fop_render::TaggedContent::Annotation => out.push('@'),
                }
            }
            out.push(')');
        }
    }
    let mut found = String::new();
    read(&fop_render::PdfValidator::new().structure(&pdf), &mut found);
    assert_eq!(
        found,
        "Document(Part(Sect(H1(請求書7)P(株式会社青空御中)Table(\
         THead(TR(TH(P(品名))TH(P(金額))))\
         TBody(TR(TD(P(表示装置))TD(P(90,000)))TR(TD(P(接続線))TD(P(6,000))))\
         TFoot(TR(TD(P(合計))TD(P(96,000円)))))P(お支払いは月末まで))))"
    );
}
