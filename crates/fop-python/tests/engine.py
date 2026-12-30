# Tests of fop.Engine and fop.FopConverter. engine.rs calls the functions.

import ast
import base64
import contextlib
import inspect
import io
import os
import re
import signal
import sys
import textwrap
import threading
import types

import fop
from support import CRATE, FILES, FONT, PAGE, TEXT, bmp, directory, engine, ids, picture, raises


def test_font_bytes_are_in_the_pdf():
    events = []
    with_font = engine(events, fonts=[FONT])
    assert with_font.font_families() == ["Boxes"]
    pdf = with_font.convert(TEXT)
    assert type(pdf) is bytes and pdf.startswith(b"%PDF-")
    assert re.search(rb"/BaseFont /[A-Z]{6}\+Boxes", pdf)
    assert re.search(rb"/FontFile[23]? ", pdf)
    assert events == []

    pdf = engine(events).convert(TEXT)
    assert b"/FontFile" not in pdf
    assert ids(events) == ["fonts.family-not-found"], events


def test_font_files_and_directories():
    with directory() as path:
        (path / "below").mkdir()
        (path / "below" / "boxes.ttf").write_bytes(FONT)
        for file in [path / "below" / "boxes.ttf", str(path / "below" / "boxes.ttf")]:
            assert engine(fonts=[file]).font_families() == ["Boxes"]
        assert engine(font_dirs=[path]).font_families() == ["Boxes"]
        with raises(fop.FileError, "nowhere"):
            engine(font_dirs=[path / "nowhere"])


def test_unusable_fonts():
    with raises(fop.OptionError):
        engine(fonts=[b"no font"])
    with directory() as path:
        with raises(fop.OptionError, "none.ttf"):
            engine(fonts=[path / "none.ttf"])
        # One bad file does not make a directory useless.
        (path / "bad.ttf").write_bytes(b"no font")
        (path / "good.ttf").write_bytes(FONT)
        events = []
        assert engine(events, font_dirs=[path]).font_families() == ["Boxes"]
        assert ids(events) == ["fonts.unreadable"], events
    with raises(TypeError):
        engine(fonts=[1])


def test_system_fonts():
    assert engine().font_families() == []
    assert fop.Engine().font_families() == engine(system_fonts=True).font_families()


def test_pictures_reach_the_engine():
    asked = []

    def resolver(uri, kind):
        asked.append((uri, kind))
        return bmp(2, 2)

    events = []
    engine(events, resolver=resolver).convert(picture("app:/red.bmp"))
    assert asked == [("app:/red.bmp", "image")]
    assert events == []


def test_a_picture_is_in_the_pdf():
    pdf = engine(resolver=lambda uri, kind: bmp(2, 3)).convert(picture("app:/red.bmp"))
    assert b"/Subtype /Image" in pdf
    assert b"/Width 2" in pdf and b"/Height 3" in pdf


def test_nothing_is_allowed_without_options():
    with directory() as path:
        (path / "red.bmp").write_bytes(bmp(2, 2))
        events = []
        engine(events).convert(picture((path / "red.bmp").as_uri()))
    assert ids(events) == ["resources.denied"], events
    assert (events[0].line, events[0].column) == (7, 11)


def test_allow_and_base_url():
    failures = []

    # All of them are tried, because some systems are only at hand in a run on GitHub.
    def check(what, own, events, src, expected, **options):
        events.clear()
        try:
            has_picture = b"/Subtype /Image" in own.convert(picture(src), **options)
            found = (has_picture, ids(events))
        except fop.FopError as error:
            found = repr(error)
        if found != expected:
            details = [(event.id, event.message, event.params) for event in events]
            failures.append(f"{what}, {src}, {options}: {found}, not {expected}; {details}")

    shown, denied = (True, []), (False, ["resources.denied"])
    with directory() as path:
        (path / "in").mkdir()
        (path / "in" / "red.bmp").write_bytes(bmp(2, 2))
        (path / "out.bmp").write_bytes(bmp(2, 2))
        inside = path / "in"
        bases = [inside, str(inside), (inside / "x.fo").as_uri()]
        bases += [str(inside) + os.sep, str(inside / "x.fo"), inside / "x.fo"]
        if os.name == "nt":
            # Other names of the same directory: with slashes, with the long names of the
            # directories above it, and as the system writes long paths
            real = os.path.realpath(inside)
            bases += [inside.as_posix(), inside.as_posix() + "/", real, "\\\\?\\" + real]
        for base in bases:
            events = []
            own = engine(events, allow=[inside], base_url=base)
            about = f"base_url={base!r}"
            check(about, own, events, "red.bmp", shown)
            check(about, own, events, "../out.bmp", denied)
            check(about, own, events, "red.bmp", denied, base_url=path)
            check(about, own, events, "red.bmp", denied, base_url=str(path))
        for base in bases:
            events = []
            own = engine(events, allow=[inside])
            check("no base_url", own, events, "red.bmp", shown, base_url=base)
        if os.name == "nt":
            for src in [str(inside / "red.bmp"), (inside / "red.bmp").as_posix()]:
                check("a path as src", own, events, src, shown)
            check("a path as src", own, events, str(path / "out.bmp"), denied)
        assert not failures, "\n".join(["", *failures])
        with raises(fop.FileError, "allow"):
            engine(allow=[path / "nowhere"])


def test_resolver():
    events = []
    nothing = engine(events, resolver=lambda uri, kind: None)
    nothing.convert(picture("app:/red.bmp"))
    assert ids(events) == ["resources.unsupported-scheme"], events
    # data: needs no resolver.
    asked = []
    events.clear()
    data = "data:image/bmp;base64," + base64.b64encode(bmp(2, 2)).decode()
    pdf = engine(events, resolver=lambda uri, kind: asked.append(uri)).convert(picture(data))
    assert b"/Subtype /Image" in pdf
    assert asked == [] and events == []


def test_events():
    events = []
    fo = PAGE % '<fo:block colour="red">A</fo:block>'
    engine(events).convert(fo)
    [event] = events
    assert type(event) is fop.Event
    assert event.message == "fo:block: colour is not an XSL-FO property and is ignored"
    assert (event.id, event.severity) == ("fo.unknown-property", "warning")
    assert (event.line, event.column, event.params) == (7, 1, {})
    assert str(event) == f"line 7, column 1: {event.message}"
    with raises(AttributeError):
        event.line = 8
    events.clear()
    engine(events).convert(TEXT)
    assert events[0].params == {"families": "Boxes", "used": "Helvetica"}
    assert events[0].line is None and events[0].column is None


def test_an_event_can_stop_the_conversion():
    fo = PAGE % '<fo:block colour="red">A</fo:block>'
    # Only False stops: None is what a function without return gives.
    for answer in [None, True, 0, ""]:
        fop.Engine(system_fonts=False, on_event=lambda event: answer).convert(fo)
    with raises(fop.StoppedError, "fo.unknown-property"):
        fop.Engine(system_fonts=False, on_event=lambda event: False).convert(fo)


def test_exceptions_of_callbacks():
    class Own(Exception):
        pass

    calls = []

    def fail(*arguments):
        calls.append(arguments)
        raise Own("mine")

    with raises(Own, "mine"):
        fop.Engine(system_fonts=False, on_event=fail).convert(
            PAGE % '<fo:block colour="red" size="1">A</fo:block>'
        )
    assert len(calls) == 1
    events = []
    with raises(Own, "mine"):
        engine(events, resolver=fail).convert(picture("app:/red.bmp"))
    assert events == []
    with raises(TypeError):
        engine(resolver=lambda uri, kind: 5).convert(picture("app:/red.bmp"))


# A string that gets twice as long without an end
DOUBLES = """<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
<xsl:template match="/" name="t"><xsl:param name="s" select="'0123456789'"/>
<xsl:call-template name="t"><xsl:with-param name="s" select="concat($s, $s)"/>
</xsl:call-template></xsl:template></xsl:stylesheet>"""


def test_every_limit():
    options = {"resolver": lambda uri, kind: bmp(20, 20)}
    fo = picture("app:/red.bmp")
    # The value, and the event if it is only the picture that is refused
    small = {
        "max_input_bytes": (10, None),
        "max_nodes": (2, None),
        "max_depth": (2, None),
        "max_pages": (0, None),
        "max_areas": (1, None),
        "max_image_pixels": (399, "images.too-large"),
        "max_resource_bytes": (100, "resources.too-large"),
        "max_output_bytes": (100, None),
        "max_stylesheet_memory": (1000, None),
    }
    assert list(small) == documented_limits()
    for name, (value, event) in small.items():
        events = []
        limited = engine(events, limits={name: value}, **options)
        if event:
            limited.convert(fo)
            assert ids(events) == [event], events
        elif name == "max_stylesheet_memory":
            with raises(fop.LimitError, f"(maximum {value}); the limit {name}"):
                limited.convert("<a/>", stylesheet=DOUBLES)
        else:
            with raises(fop.LimitError, f"(maximum {value})"):
                limited.convert(fo)
    for limits in [{"strict": True}, {"max_image_pixels": 400, "max_pages": 1}]:
        events = []
        assert b"/Subtype /Image" in engine(events, limits=limits, **options).convert(fo)
        assert events == []
    # An explicit limit counts more than the strict one.
    with raises(fop.LimitError, "page"):
        engine(limits={"max_pages": 0, "strict": True}).convert(TEXT)
    engine(limits={"max_pages": None}).convert(TEXT)


def documented_limits():
    return list(dict.fromkeys(re.findall(r"`(max_\w+)`", FILES["README.md"])))


def test_wrong_limits():
    with raises(fop.OptionError, "max_page"):
        engine(limits={"max_page": 1})
    with raises(fop.OptionError, "200"):
        engine(limits={"max_depth": 201})
    with raises(fop.OptionError, "200"):
        engine(limits={"max_depth": None})
    with raises(TypeError):
        engine(limits={"max_pages": "1"})
    with raises(fop.OptionError, "max_pages: -1"):
        engine(limits={"max_pages": -1})
    # Any mapping will do.
    with raises(fop.LimitError, "(maximum 0)"):
        engine(limits=types.MappingProxyType({"max_pages": 0})).convert(TEXT)


def test_timeout():
    fo = PAGE % ("<fo:block>Some words that fill a line of the page</fo:block>" * 20000)
    with raises(fop.TimeoutExceeded, "time limit"):
        engine(timeout=0.05).convert(fo)
    engine(timeout=600).convert(TEXT)
    for wrong in [0, -1, float("nan"), float("inf")]:
        with raises(fop.OptionError, "timeout"):
            engine(timeout=wrong)


def test_wrong_arguments():
    with raises(fop.OptionError, "tiff"):
        engine().convert(TEXT, "tiff")
    for name in ["resolver", "on_event"]:
        with raises(TypeError, name):
            engine(**{name: 1})
    with raises(TypeError):
        engine().convert(5)
    with raises(fop.OptionError, "base_url"):
        engine(base_url="")
    with raises(fop.DocumentError):
        engine().convert("<broken")


def test_formats():
    own = engine(fonts=[FONT])
    assert own.convert(TEXT, "pdf").startswith(b"%PDF-")
    assert b"Boxes" in own.convert(TEXT, format="svg")
    events = []
    text = engine(events).convert(PAGE % "<fo:block>\u65e5\u672c</fo:block>", "text")
    assert "\u65e5\u672c" in text.decode()
    # Plain text needs no fonts.
    assert events == []


def test_encodings():
    fo = PAGE % "<fo:block>caf\u00e9</fo:block>"
    latin = fo.replace('"1.0"', '"1.0" encoding="ISO-8859-1"').encode("latin-1")
    for document in [fo, fo.encode(), latin, bytearray(latin)]:
        assert "caf\u00e9" in engine().convert(document, "text").decode()


def test_convert_file():
    with directory() as path:
        (path / "red.bmp").write_bytes(bmp(2, 2))
        (path / "in.fo").write_text(picture("red.bmp"))
        events = []
        own = engine(events, allow=[path])
        own.convert_file(path / "in.fo", path / "out.pdf")
        # The picture is found next to the document.
        assert b"/Subtype /Image" in (path / "out.pdf").read_bytes()
        assert events == []
        own.convert_file(str(path / "in.fo"), str(path / "out.svg"))
        assert "<svg" in (path / "out.svg").read_text()
        own.convert_file(path / "in.fo", path / "out.txt")
        assert (path / "out.txt").exists()

        with raises(fop.LimitError):
            engine(limits={"max_pages": 0}).convert_file(path / "in.fo", path / "no.pdf")
        assert not (path / "no.pdf").exists()
        # A conversion that fails does not touch an older file, and leaves no other one.
        before = sorted(path.iterdir())
        with raises(fop.LimitError):
            small = engine(allow=[path], limits={"max_output_bytes": 900})
            small.convert_file(path / "in.fo", path / "out.txt.pdf")
        (path / "out.txt").write_text("old")
        with raises(fop.LimitError):
            engine(limits={"max_pages": 0}).convert_file(path / "in.fo", path / "out.txt")
        assert (path / "out.txt").read_text() == "old"
        assert sorted(path.iterdir()) == before
        with raises(fop.FileError, "none.fo"):
            own.convert_file(path / "none.fo", path / "no.pdf")


def test_threads():
    own = engine(fonts=[FONT], resolver=lambda uri, kind: bmp(2, 2))
    results = []
    threads = [
        threading.Thread(target=lambda: results.append(own.convert(TEXT, "svg")))
        for _ in range(4)
    ]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    assert len(results) == 4 and len(set(results)) == 1


def test_converter_uses_the_same_steps():
    fo = PAGE % "<fo:block>A</fo:block>"
    converter = fop.FopConverter()
    assert converter.convert_to_svg(fo) == fop.Engine().convert(fo, "svg").decode()
    assert fop.convert_to_svg(fo) == converter.convert_to_svg(fo)
    titled = fo.replace("<fo:root ", '<fo:root xml:lang="de" ')
    assert b"/Metadata" in converter.convert_to_pdf(titled)


def test_verbose():
    fo = PAGE % '<fo:block colour="red">A</fo:block>'
    converter = fop.FopConverter()
    for verbose in [False, True]:
        converter.verbose = verbose
        with contextlib.redirect_stderr(io.StringIO()) as stderr:
            converter.convert_to_text(fo)
        lines = stderr.getvalue().splitlines()
        assert len(lines) == verbose, lines
    assert "colour" in lines[0] and "fo.unknown-property" in lines[0]


def test_documentation():
    """Readme, type stubs and module have the same names, options and defaults."""
    stubs = {
        node.name: node
        for node in ast.parse(FILES["__init__.pyi"]).body
        if isinstance(node, (ast.ClassDef, ast.FunctionDef))
    }
    public = {name for name in dir(fop) if not name.startswith("_")}
    public.remove("fop")  # the extension module in the package
    assert {name for name in stubs if not name.startswith("_")} == public
    assert set(fop.__all__) == public and len(fop.__all__) == len(public)
    for name in public:
        assert fop.__dict__[name] is getattr(fop.fop, name)

    def of_stub(function):
        arguments = function.args
        assert not arguments.vararg
        names = [a.arg for a in arguments.args + arguments.kwonlyargs]
        required = len(arguments.args) - len(arguments.defaults)
        defaults = [None] * required + arguments.defaults + arguments.kw_defaults
        # `...` is for defaults that the signature cannot show in the same way.
        values = [d if d is None else ast.literal_eval(d) for d in defaults]
        pairs = [(n, d is None, v) for n, d, v in zip(names, defaults, values)]
        if arguments.kwarg:
            pairs.append((arguments.kwarg.arg, True, None))
        return [pair for pair in pairs if pair[0] != "self"]

    def of_module(function, stub):
        pairs = []
        for parameter in inspect.signature(function).parameters.values():
            if parameter.name != "self":
                is_required = parameter.default is inspect.Parameter.empty
                pairs.append((parameter.name, is_required, parameter.default))
        assert len(pairs) == len(stub), (pairs, stub)
        return [
            (name, required, documented if required or documented is ... else default)
            for (name, required, default), (_, _, documented) in zip(pairs, stub)
        ]

    for name, node in stubs.items():
        if name.startswith("_"):
            continue
        real = getattr(fop, name)
        if isinstance(node, ast.FunctionDef):
            assert of_stub(node) == of_module(real, of_stub(node)), name
            continue
        bases = [base.id for base in node.bases]
        assert bases == [b.__name__ for b in real.__bases__ if b is not object], name
        members = {n.name: n for n in node.body if isinstance(n, ast.FunctionDef)}
        attributes = {n.target.id for n in node.body if isinstance(n, ast.AnnAssign)}
        if issubclass(real, Exception):
            assert all(getattr(real, attribute) is None for attribute in attributes)
            continue
        if "__init__" in members:
            stub = of_stub(members["__init__"])
            # CPython 3.9 removes the signature from the description of such a class.
            if sys.version_info >= (3, 10) or real.__text_signature__:
                assert stub == of_module(real, stub), name
        else:
            with raises(TypeError):
                real()
        public_members = {n for n in vars(real) if not n.startswith("_")}
        assert {n for n in members if not n.startswith("_")} | attributes == public_members
        for member, stub in members.items():
            is_property = [getattr(d, "id", None) for d in stub.decorator_list] == ["property"]
            if member.startswith("_"):
                continue
            assert is_property == inspect.isgetsetdescriptor(vars(real)[member]), member
            if not is_property:
                stub = of_stub(stub)
                assert stub == of_module(getattr(real, member), stub), member

    # The options of one conversion: the stub, the message of the module and the readme
    [message] = [str(e) for e in [failure(lambda: engine().convert(TEXT, no=1))]]
    names = message.partition("there are: ")[2].split(", ")
    in_stub = [n.target.id for n in stubs["_Options"].body if isinstance(n, ast.AnnAssign)]
    assert sorted(names) == sorted(in_stub)
    options = re.findall(r"^\| `(\w+)=", FILES["README.md"], re.MULTILINE)
    [start] = [n for n in stubs["Engine"].body if getattr(n, "name", None) == "__init__"]
    of_engine = [name for name, _, _ in of_stub(start)]
    assert options[: len(of_engine)] == of_engine
    assert sorted(options[len(of_engine) :]) == sorted(names)


def failure(call):
    try:
        call()
    except TypeError as error:
        return error
    raise AssertionError("no error")


def test_examples_of_the_readme():
    examples = re.findall(r"```python\n(.*?)```", FILES["README.md"], re.DOTALL)
    assert len(examples) >= 2
    before = os.getcwd()
    with directory() as path:
        os.chdir(path)
        try:
            (path / "Boxes.ttf").write_bytes(FONT)
            (path / "pictures").mkdir()
            write_readme_files(path)
            (path / "pictures" / "logo.bmp").write_bytes(bmp(2, 2))
            names = {}
            with contextlib.redirect_stdout(io.StringIO()) as stdout:
                for example in examples:
                    exec(example, names)
            assert (path / "output.pdf").read_bytes().startswith(b"%PDF-")
            assert "not converted" not in stdout.getvalue(), stdout.getvalue()
        finally:
            os.chdir(before)


def test_examples_of_the_guide():
    # This is not a part of the package of this crate.
    guide = CRATE.parent.parent / "docs" / "README.md"
    if not guide.exists():
        return
    text = guide.read_text(encoding="utf-8")
    examples = re.findall(r"^ *```python\n(.*?)```", text, re.DOTALL | re.MULTILINE)
    assert len(examples) == 2
    before, handler = os.getcwd(), signal.getsignal(signal.SIGTERM)
    with directory() as path:
        os.chdir(path)
        try:
            write_readme_files(path)
            (path / "invoice.xml").rename(path / "data.xml")
            (path / "invoice.xsl").rename(path / "style.xsl")
            (path / "fop.xconf").write_text("<fop/>")
            names = {}
            with contextlib.redirect_stdout(io.StringIO()) as stdout:
                for example in examples:
                    exec(textwrap.dedent(example), names)
            assert stdout.getvalue() == "2 page(s)\n"
            assert (path / "output.pdf").read_bytes().startswith(b"%PDF-")
            signal.raise_signal(signal.SIGTERM)
            with raises(fop.CancelledError):
                names["engine"].convert(TEXT, cancel=names["token"])
        finally:
            os.chdir(before)
            signal.signal(signal.SIGTERM, handler)


def write_readme_files(path):
    """What the examples read"""
    (path / "invoice.xml").write_text("<invoice><item>Tea</item><item>Milk</item></invoice>")
    sheet = """<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
        <xsl:output method="xml"/><xsl:param name="currency"/>
        <xsl:template match="/">%s</xsl:template></xsl:stylesheet>"""
    page = PAGE.partition("?>")[2] % (
        '<xsl:for-each select="//item"><fo:block break-after="page">'
        '<xsl:value-of select="concat(., $currency)"/></fo:block></xsl:for-each>'
    )
    (path / "invoice.xsl").write_text(sheet % page)
