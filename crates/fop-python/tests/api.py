# Tests of the outputs, options, errors and threads of fop.Engine. engine.rs calls them.

import array
import enum
import io
import logging
import os
import pathlib
import re
import signal
import struct
import threading
import time

import fop
from support import FONT, PAGE, TEXT, bmp, directory, engine, ids, picture, raises

PAGES = PAGE % (
    '<fo:block font-family="Boxes">One</fo:block>'
    '<fo:block font-family="Boxes" break-before="page">Two</fo:block>'
)
# Takes much longer than the tests wait
LONG = PAGE % ('<fo:block font-family="Boxes">many words in a line </fo:block>' * 60000)
UNKNOWN = PAGE % '<fo:block colour="red">A</fo:block>'
SHEET = """<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
<xsl:output method="xml"/><xsl:param name="end"/>
<xsl:template match="/">%s</xsl:template>
</xsl:stylesheet>""" % (
    PAGE.partition("?>")[2] % '<fo:block><xsl:value-of select="concat(/a, $end)"/></fo:block>'
)


def caught(kind, call):
    try:
        call()
    except kind as error:
        assert type(error) is kind, repr(error)
        return error
    raise AssertionError(f"no {kind.__name__}")


def write_files(path):
    """engine.rs compares them with those of the library."""
    path = pathlib.Path(path)
    documents = list(path.glob("*.fo"))
    assert documents
    own = engine()
    for document in documents:
        own.write(document, document.with_suffix(".pdf"), title="Title", tagged=True)
        for format in ["ps", "text"]:
            own.write(document, document.with_suffix("." + format), format)


def png_size(data):
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    return struct.unpack(">II", data[16:24])


def test_exceptions_derive_from_the_old_ones():
    # 0.1 raised RuntimeError, ValueError and OSError, and programs may catch these.
    for name in fop.__all__:
        kind = getattr(fop, name)
        if isinstance(kind, type) and issubclass(kind, BaseException):
            assert issubclass(kind, fop.FopError) and issubclass(kind, RuntimeError)
            assert kind.__module__ == "fop" and kind.__qualname__ == name and kind.__doc__
    assert issubclass(fop.OptionError, ValueError)
    assert issubclass(fop.FileError, OSError)
    assert issubclass(fop.TimeoutExceeded, TimeoutError)
    for kind in [fop.LimitError, fop.TimeoutExceeded, fop.CancelledError]:
        assert issubclass(kind, fop.StoppedError)


def test_places_of_errors():
    own = engine()
    error = caught(fop.DocumentError, lambda: own.convert(TEXT.replace("Hello</fo:block>", "\n  </b>")))
    # The block is on line 7, and the end tag that does not match on line 8 after two blanks.
    assert (error.kind, error.line, error.column) == ("document", 8, 3)
    assert error.file is None and error.code is None
    error = caught(fop.LimitError, lambda: engine(limits={"max_pages": 1}).convert(PAGES))
    assert (error.kind, error.code) == ("limit", "pages")
    stop = engine(on_event=lambda event: False)
    error = caught(fop.StoppedError, lambda: stop.convert(UNKNOWN))
    assert (error.kind, error.code) == ("event", "fo.unknown-property")
    with directory() as path:
        missing = path / "none.fo"
        error = caught(fop.FileError, lambda: own.convert(missing))
        assert error.kind == "io" and "none.fo" in str(error)


def test_every_format():
    own = engine(fonts=[FONT])
    starts = {
        "pdf": b"%PDF-1.",
        "ps": b"%!PS-Adobe-3.0",
        "png": b"\x89PNG\r\n\x1a\n",
        "jpeg": b"\xff\xd8\xff",
    }
    for name, start in starts.items():
        output = own.convert(TEXT, name)
        assert type(output) is bytes and output.startswith(start), (name, output[:20])
    assert "<svg" in own.convert(TEXT, "svg").decode()
    assert own.convert(TEXT, "text").decode().split() == ["Hello"]


def test_pages():
    own = engine(fonts=[FONT])
    # 300 by 400 points are 400 by 533.3 pixels of 1/96 inch.
    for page in own.convert_pages(PAGES):
        width, height = png_size(page)
        assert width == 400 and height in (533, 534)
    assert len(own.convert_pages(PAGES)) == 2
    svg = own.convert_pages(PAGES, "svg")
    assert len(svg) == 2 and all(b"<svg" in page for page in svg) and svg[0] != svg[1]
    assert all(page[:2] == b"\xff\xd8" for page in own.convert_pages(PAGES, "jpeg"))
    with raises(fop.OptionError):
        own.convert_pages(PAGES, "pdf")
    # One picture cannot show two pages, and a page is not left out silently.
    with raises(fop.FopError, "2 pages", "only one"):
        own.convert(PAGES, "png")


def test_outputs():
    own = engine(fonts=[FONT])
    with directory() as path:
        result = own.write(PAGES, path / "out.pdf")
        assert type(result) is fop.Result
        size = (path / "out.pdf").stat().st_size
        assert (result.pages, result.bytes, result.events) == (2, size, [])
        assert result.files == [path / "out.pdf"]

        result = own.write(PAGES, path / "out.png")
        assert result.files == [path / "out.png", path / "out-page2.png"]
        assert result.bytes == sum(file.stat().st_size for file in result.files)
        # The name of the format is stronger than that of the file.
        own.write(TEXT, path / "a.dat", "text")
        assert (path / "a.dat").read_text().split() == ["Hello"]
        own.write(TEXT, path / "none")
        assert (path / "none").read_bytes().startswith(b"%PDF")
        with raises(fop.OptionError, ".doc", ".pdf"):
            own.write(TEXT, path / "a.doc")

        with open(path / "stream.pdf", "wb") as file:
            result = own.write(PAGES, file, "pdf")
            assert file.tell() == result.bytes
        assert (path / "stream.pdf").read_bytes().startswith(b"%PDF")

    stream = io.BytesIO()
    result = own.write(PAGES, stream, "svg")
    assert stream.getvalue() == own.convert(PAGES, "svg")
    assert (result.pages, result.files) == (2, [])

    pages = []
    result = own.write(PAGES, lambda number, page: pages.append((number, page)), "png")
    assert [number for number, _ in pages] == [1, 2]
    assert [page for _, page in pages] == own.convert_pages(PAGES)
    assert result.bytes == sum(len(page) for _, page in pages)

    with raises(fop.OptionError, "format is necessary"):
        own.write(TEXT, stream)
    with raises(TypeError, "output must be"):
        own.write(TEXT, 5, "pdf")


def test_no_input_file_is_overwritten():
    own = engine(fonts=[FONT])
    with directory() as path:
        # The second page of out.svg would get the name of the document.
        for name in ["out-page2.svg", "out.svg"]:
            source = path / name
            source.write_text(PAGES)
            with raises(fop.OptionError, "overwrite", name):
                own.convert_file(source, path / "out.svg")
            assert source.read_text() == PAGES and list(path.iterdir()) == [source]
            source.unlink()
        config = path / "fop.svg"
        config.write_text("<fop/>")
        with raises(fop.OptionError, "overwrite", "fop.svg"):
            engine(config=config).write(TEXT, config)
        assert config.read_text() == "<fop/>"


class Slow(io.RawIOBase):
    """Takes a few bytes at a time, as raw streams may"""

    def __init__(self):
        self.data = b""

    def writable(self):
        return True

    def write(self, data):
        self.data += bytes(data[:7])
        return min(len(data), 7)


# PNG and JPEG draw all text. A font of the system is not used against the wish of the
# caller, so there is an error that names the font (a decision of the owner for 0.2.0).
def test_pictures_of_text_need_a_font():
    text = PAGE % '<fo:block font-family="Helvetica">Hello</fo:block>'
    for format in ["png", "jpeg"]:
        with raises(fop.FopError, "the font Helvetica has to be drawn", "; to give a font, use fonts"):
            engine().convert(text, format)
        assert engine(fonts=[FONT]).convert(text, format)
    error = caught(fop.FopError, lambda: engine().convert(text, "png"))
    assert (error.kind, error.code) == ("conversion", "font-missing")
    for format in ["pdf", "ps", "svg", "text"]:
        assert engine().convert(text, format)


# What the XML document of a stylesheet names itself is read only from allowed places (a
# decision of the owner for 0.2.0).
def test_external_entities():
    show = SHEET.replace("concat(/a, $end)", "/a")
    doctype = '<!DOCTYPE a [<!ENTITY e SYSTEM "%s">]>\n<a>&e;</a>'
    with directory() as path:
        (path / "in").mkdir()
        (path / "in" / "part.txt").write_text("a part")
        (path / "secret.txt").write_text("TOPSECRET")
        inside, outside = doctype % "in/part.txt", doctype % "secret.txt"
        for own, document in [
            (engine(base_url=path), inside),
            (engine(base_url=path, allow=[path / "in"]), outside),
        ]:
            error = caught(fop.DocumentError, lambda: own.convert(document, "text", stylesheet=show))
            assert "the external entity &e; (" in str(error), error
            assert "; to allow it, give the Engine the directory in allow" in str(error), error
            assert (error.code, error.line, error.column) == ("external-entity", 2, 4)
            assert "TOPSECRET" not in str(error)
        allowed = engine(base_url=path, allow=[path / "in"])
        assert b"a part" in allowed.convert(inside, "text", stylesheet=show)
        asked = []

        def resolver(uri, kind):
            asked.append((uri, kind))
            return b"from the resolver"

        own = engine(resolver=resolver)
        assert b"from the resolver" in own.convert(
            doctype % "app:/x", "text", stylesheet=show
        )
        assert asked == [("app:/x", "input-entity")]
        # Without its document type definition, a document can be used.
        events = []
        output = engine(events, base_url=path).convert(
            '<!DOCTYPE a PUBLIC "-//X//EN" "a.dtd"><a>x</a>', "text", stylesheet=show
        )
        assert b"x" in output
        assert ids(events) == ["xslt.dtd-not-read"], events


def test_a_stream_that_fails():
    class Full(Exception):
        pass

    class Stream:
        def write(self, data):
            raise Full("no space")

    with raises(Full, "no space"):
        engine().write(TEXT, Stream(), "pdf")

    def refuse(number, page):
        raise Full(f"page {number}")

    with raises(Full, "page 1"):
        engine(fonts=[FONT]).write(PAGES, refuse, "png")
    # A stream that takes nothing would lose the output, or never end.
    class Nothing(io.RawIOBase):
        def __init__(self, answer):
            self.answer = answer

        def write(self, data):
            return self.answer

    for answer in [0, None, -1]:
        with raises(OSError, "has taken nothing"):
            engine().write(TEXT, Nothing(answer), "pdf")
    slow = Slow()
    result = engine().write(PAGE % "<fo:block>A</fo:block>", slow, "svg")
    assert len(slow.data) == result.bytes and slow.data.rstrip().endswith(b"</svg>")


def test_sources():
    own = engine()
    expected = own.convert(TEXT, "svg")
    with directory() as path:
        (path / "a.fo").write_text(TEXT)
        assert own.convert(path / "a.fo", "svg") == expected
        for mode in ["r", "rb"]:
            with open(path / "a.fo", mode) as file:
                assert own.convert(file, "svg") == expected
        # Relative references are relative to the file.
        (path / "red.bmp").write_bytes(bmp(2, 2))
        (path / "b.fo").write_text(picture("red.bmp"))
        assert b"<image" in engine(allow=[path]).convert(path / "b.fo", "svg")
    assert own.convert(io.BytesIO(TEXT.encode()), "svg") == expected
    data = TEXT.encode()
    for source in [bytearray(data), memoryview(data), array.array("B", data)]:
        assert own.convert(source, "svg") == expected
    # A str is a document, also if there could be such a file.
    with raises(fop.DocumentError):
        own.convert("a.fo")
    with raises(TypeError, "int"):
        own.convert(5)

    class Strange:
        def read(self):
            return 5

    with raises(TypeError, "read()"):
        own.convert(Strange())


def test_stylesheet():
    own = engine()
    text = own.convert("<a>Tea</a>", "text", stylesheet=SHEET, parameters={"end": "pot"})
    assert text.decode().split() == ["Teapot"]
    text = own.convert("<a>Tea</a>", "text", stylesheet=SHEET.encode(), parameters={"end": 4})
    assert text.decode().split() == ["Tea4"]
    with directory() as path:
        (path / "a.xsl").write_text(SHEET)
        (path / "a.xml").write_text("<a>Milk</a>")
        own.convert_file(str(path / "a.xml"), path / "a.txt", stylesheet=path / "a.xsl")
        assert (path / "a.txt").read_text().split() == ["Milk"]
        # xsl:include goes through the same access rules as pictures.
        including = SHEET.replace("<xsl:param", '<xsl:include href="more.xsl"/><xsl:param')
        (path / "main.xsl").write_text(including)
        (path / "more.xsl").write_text(
            '<xsl:stylesheet version="1.0" '
            'xmlns:xsl="http://www.w3.org/1999/XSL/Transform"/>'
        )
        sheet = path / "main.xsl"
        with raises(fop.StylesheetError, "more.xsl"):
            own.convert("<a>1</a>", "text", stylesheet=sheet)
        allowed = engine(allow=[path])
        assert allowed.convert("<a>1</a>", "text", stylesheet=sheet).split() == [b"1"]
        # Files can be named by URIs, and on Windows by paths too. What they name in turn is
        # next to them.
        names = [sheet.as_uri()]
        if os.name == "nt":
            names += [str(sheet), sheet.as_posix()]
        for name in names:
            outer = (path / "more.xsl").read_text().replace("/>", f'><xsl:import href="{name}"/>')
            outer += "</xsl:stylesheet>"
            text = allowed.convert("<a>1</a>", "text", stylesheet=outer)
            assert text.split() == [b"1"], (name, text)


def test_numbers_for_a_stylesheet():
    own = engine()
    add = SHEET.replace("concat(/a, $end)", "concat($end, ' ', $end + 1)")

    class Size(int, enum.Enum):
        LARGE = 7

    # XPath 1.0, 3.7: a number has digits and a point, but no exponent.
    for value, expected in [
        (0.00001, "0.00001 1.00001"),
        (1e20, "100000000000000000000 100000000000000000000"),
        (4.0, "4 5"),
        (-0.0, "0 1"),
        (float("nan"), "NaN NaN"),
        (Size.LARGE, "7 8"),
    ]:
        text = own.convert("<a/>", "text", stylesheet=add, parameters={"end": value})
        assert text.decode().strip() == expected, (value, text)
    with raises(fop.OptionError, 'parameters["end"]', "inf"):
        own.convert("<a/>", stylesheet=add, parameters={"end": float("inf")})
    with raises(TypeError, "a name in parameters must be a str, not int"):
        own.convert("<a/>", stylesheet=add, parameters={1: "a"})


def test_events_name_their_file():
    # The block is on line 7 of the sheet, and its property is unknown.
    sheet = SHEET.replace("<fo:block>", '<fo:block colour="red">')
    line = sheet[: sheet.index("<fo:block ")].count("\n") + 1
    with directory() as path:
        (path / "a.xsl").write_text(sheet)
        for stylesheet, name in [(sheet, "stylesheet"), (path / "a.xsl", str(path / "a.xsl"))]:
            events = []
            engine(events).convert("<a>1</a>", "svg", stylesheet=stylesheet)
            [event] = events
            assert (event.id, event.line, event.file) == ("fo.unknown-property", line, name)
            assert str(event).endswith(f"(in {name})")
        config = path / "fop.xconf"
        config.write_text("<fop>\n<bogus/></fop>")
        events = []
        engine(events, config=config).convert(TEXT, "text")
        [event] = events
        assert (event.id, event.line, event.file) == ("config.unknown", 2, str(config))
    events = []
    engine(events).convert(UNKNOWN, "svg")
    assert events[0].file is None


def test_stylesheet_errors():
    own = engine()
    # The file that is not well-formed decides about the class.
    error = caught(fop.StylesheetError, lambda: own.convert("<a/>", stylesheet="<xsl:x"))
    assert (error.kind, error.file) == ("stylesheet", "stylesheet")
    wrong = SHEET.replace("<xsl:template match=", "<xsl:template match='/a['/>\n<xsl:template match=")
    error = caught(fop.StylesheetError, lambda: own.convert("<a/>", stylesheet=wrong))
    assert error.kind == "stylesheet" and error.line == 3, (error, error.line)
    message = SHEET.replace("<fo:root", '<xsl:message terminate="yes">Stop!</xsl:message><fo:root')
    with raises(fop.StylesheetError, "Stop!"):
        own.convert("<a/>", stylesheet=message)
    with raises(fop.DocumentError):
        own.convert("<a>", stylesheet=SHEET)
    with raises(fop.OptionError, "parameters"):
        own.convert(TEXT, parameters={"a": "b"})
    with raises(TypeError, 'parameters["a"]', "list"):
        own.convert(TEXT, stylesheet=SHEET, parameters={"a": []})


def test_document_information():
    pdf = engine().convert(
        TEXT, title="Plan", author="Ada", subject="Work", keywords="a, b", pdf_version="1.7"
    )
    assert pdf.startswith(b"%PDF-1.7")
    for entry in [b"/Title (Plan)", b"/Author (Ada)", b"/Subject (Work)", b"/Keywords (a, b)"]:
        assert entry in pdf, entry
    assert b"/Title" not in engine().convert(TEXT)


def permissions(pdf):
    return int(re.search(rb"/P (-?\d+)", pdf).group(1)) & 0xFFFFFFFF


def test_encryption():
    own = engine(fonts=[FONT])
    assert b"/Encrypt" not in own.convert(TEXT)
    # ISO 32000-2, table 21: V 5 is AES-256; ISO 32000-1: 4 is AES-128, and 2 is RC4.
    for name, version in [(None, 5), ("aes256", 5), ("aes128", 4), ("rc4", 2)]:
        pdf = own.convert(TEXT, owner_password="o", user_password="u", encryption=name)
        assert b"/Encrypt" in pdf and re.search(rb"/V %d\b" % version, pdf), name
    everything = permissions(own.convert(TEXT, owner_password="o", encryption="aes128"))
    # ISO 32000-1, table 22: the numbers of the bits, counted from 1
    bits = {
        "print": 3,
        "modify": 4,
        "copy": 5,
        "annotate": 6,
        "fill-forms": 9,
        "accessibility": 10,
        "assemble": 11,
        "print-high-quality": 12,
    }
    for name, bit in bits.items():
        pdf = own.convert(TEXT, owner_password="o", encryption="aes128", forbid={name})
        removed = everything & ~permissions(pdf)
        assert removed >> (bit - 1) & 1, (name, bin(removed))
    pdf = own.convert(TEXT, owner_password="o", encryption="aes128", forbid=["copy"])
    assert everything & ~permissions(pdf) == 1 << 4
    with raises(fop.OptionError, "forbid", "fly", '"print"'):
        own.convert(TEXT, forbid=["fly"])
    with raises(TypeError, "forbid"):
        own.convert(TEXT, forbid="print")
    with raises(fop.OptionError):
        own.convert(TEXT, encryption="aes128")
    with raises(fop.OptionError):
        own.convert(TEXT, owner_password="o", pdfa="1b")


def test_pdfa_and_pdfua():
    own = engine(fonts=[FONT])
    for name in ["PDF/A-2b", "2b", "2B"]:
        pdf = own.convert(TEXT, pdfa=name)
        assert b"<pdfaid:part>2</pdfaid:part>" in pdf
        assert b"<pdfaid:conformance>B</pdfaid:conformance>" in pdf
    # PDF/A embeds all fonts, and those that every reader has are not there.
    standard = PAGE % "<fo:block>A</fo:block>"
    error = caught(fop.ConformanceError, lambda: own.convert(standard, pdfa="2b"))
    assert error.kind == "conformance"
    tagged = own.convert(TEXT, tagged=True)
    assert b"/StructTreeRoot" in tagged and b"/StructTreeRoot" not in own.convert(TEXT)
    german = TEXT.replace("<fo:root ", '<fo:root xml:lang="de" ')
    pdf = own.convert(german, pdf_ua=True, title="A")
    assert b"<pdfuaid:part>1</pdfuaid:part>" in pdf and b"/Lang (de)" in pdf
    with raises(fop.OptionError, "4x", "2b"):
        own.convert(TEXT, pdfa="4x")


def test_raster_options():
    own = engine(fonts=[FONT])
    # 300 by 400 points at 144 dots per inch
    assert png_size(own.convert(TEXT, "png", resolution=144)) == (600, 800)
    small = own.convert(TEXT, "jpeg", quality=5)
    assert len(small) < len(own.convert(TEXT, "jpeg", quality=100))
    for options in [{"resolution": 0}, {"resolution": -1}, {"resolution": 1 << 40}]:
        with raises(fop.OptionError, "resolution must be from 1 to 10000"):
            own.convert(TEXT, "png", **options)
    with raises(fop.OptionError, "quality must be from 1 to 100, not 101"):
        own.convert(TEXT, "jpeg", quality=101)


def test_wrong_options():
    own = engine()
    for option in ["fonts", "font_dirs", "allow", "catalogs"]:
        with raises(TypeError, f"{option} must be a list, not str"):
            engine(**{option: "a"})
        with raises(TypeError, f"{option}[1] must be a path"):
            engine(**{option: [pathlib.Path("."), 5]})
        assert repr(engine(**{option: None})) == "Engine(0 fonts)"
    with raises(TypeError, "fonts must be a list, not bytes"):
        engine(fonts=FONT)
    with raises(TypeError, 'severities["fonts"] must be a str, not int'):
        engine(severities={"fonts": 5})
    with raises(TypeError, 'limits["max_pages"] must be an int or None, not str'):
        engine(limits={"max_pages": "5"})
    with raises(TypeError, 'limits["strict"] must be True or False, not str'):
        engine(limits={"strict": "no"})
    for timeout in [0, -1, 1e30, 10**400, float("nan")]:
        with raises(fop.OptionError, "above 0 and below 2**64"):
            own.convert(TEXT, timeout=timeout)
    # Python takes True for 1.
    for call, name in [
        (lambda: own.convert(TEXT, "png", resolution=True), "resolution"),
        (lambda: own.convert(TEXT, timeout=True), "timeout"),
        (lambda: engine(limits={"max_pages": True}), "max_pages"),
    ]:
        with raises(TypeError, name, "not bool"):
            call()
    with raises(TypeError, "convert()", "'titel'", "title"):
        own.convert(TEXT, titel="A")
    with raises(TypeError, "convert_file()", "'x'"):
        own.convert_file("a.fo", "a.pdf", x=1)
    with raises(TypeError, "title must be a str, not int"):
        own.convert(TEXT, title=5)
    with raises(TypeError, "tagged must be True or False, not str"):
        own.convert(TEXT, tagged="no")
    with raises(TypeError, "cancel must be a fop.CancelToken"):
        own.convert(TEXT, cancel=True)
    with raises(fop.OptionError, "title is for the format pdf only, not for svg"):
        own.convert(TEXT, "svg", title="A")
    with raises(fop.OptionError, "quality is for the format jpeg only, not for png"):
        own.convert(TEXT, "png", quality=5)
    with raises(fop.OptionError, 'pdf_version: there is no "2.0", only "1.4"'):
        own.convert(TEXT, pdf_version="2.0")
    # None is the same as no option, for all formats.
    assert own.convert(TEXT, "svg", title=None) == own.convert(TEXT, "svg")
    with raises(fop.OptionError, "abort_on"):
        engine(abort_on="never")
    with raises(fop.OptionError, 'severities["fonts"]'):
        engine(severities={"fonts": "bad"})


def test_configuration_file():
    with directory() as path:
        (path / "boxes.ttf").write_bytes(FONT)
        config = path / "fop.xconf"
        config.write_text(
            '<fop version="1.0"><renderers><renderer mime="application/pdf"><version>1.4</version>'
            '<fonts><font embed-url="boxes.ttf"><font-triplet name="Mine" style="normal" '
            'weight="normal"/></font></fonts></renderer></renderers></fop>'
        )
        own = engine(config=config)
        assert own.font_families() == ["Mine"]
        pdf = own.convert(TEXT.replace("Boxes", "Mine"))
        assert pdf.startswith(b"%PDF-1.4") and b"/FontFile" in pdf
        # The option is stronger.
        assert own.convert(TEXT, pdf_version="1.6").startswith(b"%PDF-1.6")
        config.write_text("<fop>\n<renderers></fop>")
        error = caught(fop.OptionError, lambda: engine(config=config))
        assert error.line == 2 and "fop.xconf" in error.file
        with raises(fop.FileError, "none.xconf"):
            engine(config=path / "none.xconf")


def test_hyphenation():
    with directory() as path:
        patterns = path / "xx.tex"
        # The only place to break is between the two halves.
        patterns.write_text("\\patterns{a1b}\n")
        with raises(fop.FileError, "none.txt"):
            engine(hyphenation={"xx": path / "none.txt"})
        own = engine(fonts=[FONT], hyphenation={"xx": patterns})
        # A letter is half an em wide: 7 fit in 35 points.
        fo = PAGE % (
            '<fo:block font-family="Boxes" font-size="10pt" hyphenate="true" language="xx" '
            'end-indent="265pt">aaaaabbbbb</fo:block>'
        )
        assert own.convert(fo, "text").decode().split() == ["aaaaa\u2010", "bbbbb"]


def test_severities():
    events = []
    own = engine(events, severities={"fo.unknown-property": "error"})
    own.convert(UNKNOWN, "svg")
    assert [event.severity for event in events] == ["error"]
    strict = engine(on_event=lambda event: None, abort_on="warning")
    error = caught(fop.StoppedError, lambda: strict.convert(UNKNOWN))
    assert error.code == "fo.unknown-property"
    strict.convert(TEXT, "text")


def test_strict_validation():
    fo = PAGE % "<fo:block>A</fo:block>text"
    engine(on_event=lambda event: None).convert(fo)
    strict = engine(on_event=lambda event: None, strict_validation=True)
    error = caught(fop.StoppedError, lambda: strict.convert(fo))
    assert (error.code, error.line) == ("fo.misplaced-content", 7)


def test_check():
    seen = []
    own = engine(seen)
    # The flow is in line 7.
    fo = PAGE % '<fo:block id="a">A<fo:page-number-citation ref-id="b"/></fo:block>'
    found = own.check(fo)
    assert [(event.id, event.severity, event.line) for event in found] == [
        ("layout.unresolved-reference", "warning", 7)
    ]
    assert found[0].params == {"ref-id": "b"}
    assert ids(seen) == ids(found)
    assert own.check(TEXT) == []
    assert own.check("<a/>", stylesheet=SHEET, parameters={"end": "b"}) == []
    with raises(fop.DocumentError):
        own.check("<a/>")
    with raises(TypeError, "check"):
        own.check(TEXT, colour="red")
    strict = engine(on_event=lambda event: None, strict_validation=True)
    error = caught(fop.StoppedError, lambda: strict.check(fo))
    assert (error.code, error.line) == ("layout.unresolved-reference", 7)


def test_events_go_to_the_logger():
    records = []

    class Handler(logging.Handler):
        def emit(self, record):
            records.append(record)

    logger = logging.getLogger("fop")
    logger.addHandler(Handler())
    logger.propagate = False
    own = engine()
    for _ in range(2):
        own.convert(UNKNOWN, "svg")
    # Also that of the second document
    assert [record.levelno for record in records] == [logging.WARNING] * 2
    assert type(records[0].event) is fop.Event
    assert records[0].getMessage() == str(records[0].event)
    assert "colour" in records[0].getMessage()
    logger.setLevel(logging.ERROR)
    result = own.write(UNKNOWN, io.BytesIO(), "svg")
    assert len(records) == 2 and ids(result.events) == ["fo.unknown-property"]
    # A function gets the events instead.
    logger.setLevel(logging.DEBUG)
    engine([]).convert(UNKNOWN, "svg")
    assert len(records) == 2


def test_cancel_from_another_thread():
    token = fop.CancelToken()
    own = engine(fonts=[FONT])
    threading.Timer(0.2, token.cancel).start()
    start = time.monotonic()
    error = caught(fop.CancelledError, lambda: own.convert(LONG, cancel=token))
    assert error.kind == "cancelled" and token.cancelled
    assert time.monotonic() - start < 60
    # It stays cancelled, for this and for other engines, and the engine goes on.
    with raises(fop.CancelledError):
        engine().convert(TEXT, cancel=token)
    own.convert(TEXT, cancel=fop.CancelToken())
    # Also from a callback, at the last event of a short document
    token = fop.CancelToken()
    with raises(fop.CancelledError):
        engine(on_event=lambda event: token.cancel()).convert(UNKNOWN, "text", cancel=token)


def test_keyboard_interrupt():
    own = engine(fonts=[FONT])
    timer = threading.Timer(0.2, signal.raise_signal, [signal.SIGINT])
    timer.start()
    with raises(KeyboardInterrupt):
        own.convert(LONG)
    timer.join()
    assert own.convert(TEXT, "text").split() == [b"Hello"]
    # Nothing is left behind.
    with directory() as path:
        threading.Timer(0.2, signal.raise_signal, [signal.SIGINT]).start()
        with raises(KeyboardInterrupt):
            own.write(LONG, path / "a.pdf")
        assert list(path.iterdir()) == []


def test_a_handler_for_sigterm():
    # What the guide for services tells: the program cancels with a token.
    own = engine(fonts=[FONT])
    token = fop.CancelToken()
    before = signal.signal(signal.SIGTERM, lambda number, frame: token.cancel())
    try:
        with directory() as path:
            (path / "a.pdf").write_bytes(b"old")

            def terminate():
                # When there is a temporary file, so that something has to be removed
                while len(list(path.iterdir())) < 2:
                    time.sleep(0.005)
                signal.raise_signal(signal.SIGTERM)

            timer = threading.Thread(target=terminate)
            timer.start()
            with raises(fop.CancelledError):
                own.write(LONG, path / "a.pdf", cancel=token)
            timer.join()
            assert [file.name for file in path.iterdir()] == ["a.pdf"]
            assert (path / "a.pdf").read_bytes() == b"old"
    finally:
        signal.signal(signal.SIGTERM, before)


def test_other_threads_run():
    own = engine(fonts=[FONT])
    token = fop.CancelToken()
    count = 0

    def work():
        # Ends the conversion only after it has done something at the same time.
        nonlocal count
        while count < 1000:
            count += 1
            time.sleep(0)
        token.cancel()

    threading.Thread(target=work).start()
    with raises(fop.CancelledError):
        own.convert(LONG, cancel=token)
    assert count == 1000


def test_callbacks_run_in_the_calling_thread():
    threads = set()

    def resolver(uri, kind):
        threads.add(threading.get_ident())

    def on_event(event):
        threads.add(threading.get_ident())

    engine(resolver=resolver, on_event=on_event).convert(picture("x:a"))
    assert threads == {threading.get_ident()}


def test_an_engine_in_a_callback():
    # A picture that is made with the engine itself
    inner = engine(fonts=[FONT])
    outer = engine(resolver=lambda uri, kind: inner.convert(TEXT, "png"))
    assert b"<image" in outer.convert(picture("x:a"), "svg")
