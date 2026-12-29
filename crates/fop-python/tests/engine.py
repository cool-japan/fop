# Tests of fop.Engine. engine.rs sets FILES and FONT, and calls the functions.

import ast
import base64
import contextlib
import inspect
import io
import os
import pathlib
import re
import struct
import tempfile
import threading
import types

import fop

PAGE = """<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
<fo:layout-master-set>
<fo:simple-page-master master-name="A" page-width="300pt" page-height="400pt">
<fo:region-body/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="A"><fo:flow flow-name="xsl-region-body">
%s
</fo:flow></fo:page-sequence></fo:root>"""
TEXT = PAGE % '<fo:block font-family="Boxes">Hello</fo:block>'


def picture(src):
    return PAGE % f'<fo:block><fo:external-graphic src="{src}"/></fo:block>'


def bmp(width, height):
    """A red bitmap, 24 bits per pixel"""
    row = b"\0\0\xff" * width
    data = (row + bytes(-len(row) % 4)) * height
    header = struct.pack("<2sIII", b"BM", 54 + len(data), 0, 54)
    info = struct.pack("<IiiHHIIiiII", 40, width, height, 1, 24, 0, len(data), 0, 0, 0, 0)
    return header + info + data


def engine(events=None, **options):
    options.setdefault("system_fonts", False)
    if events is not None:
        options["on_event"] = events.append
    return fop.Engine(**options)


@contextlib.contextmanager
def raises(kind, *texts):
    try:
        yield
    except kind as error:
        assert type(error) is kind, repr(error)
        for text in texts:
            assert text in str(error), f"{text!r} is not in {str(error)!r}"
    else:
        raise AssertionError(f"no {kind.__name__}")


@contextlib.contextmanager
def directory():
    with tempfile.TemporaryDirectory() as path:
        yield pathlib.Path(path)


def ids(events):
    return [event["id"] for event in events]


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
        with raises(OSError, "nowhere"):
            engine(font_dirs=[path / "nowhere"])


def test_unusable_fonts():
    with raises(ValueError):
        engine(fonts=[b"no font"])
    with directory() as path:
        with raises(ValueError, "none.ttf"):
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
    assert (events[0]["line"], events[0]["column"]) == (7, 11)


def test_allow_and_base_url():
    with directory() as path:
        (path / "in").mkdir()
        (path / "in" / "red.bmp").write_bytes(bmp(2, 2))
        (path / "out.bmp").write_bytes(bmp(2, 2))
        for base in [path / "in", str(path / "in"), (path / "in" / "x.fo").as_uri()]:
            events = []
            allowed = engine(events, allow=[path / "in"], base_url=base)
            assert b"/Subtype /Image" in allowed.convert(picture("red.bmp"))
            assert events == []
            events.clear()
            assert b"/Subtype /Image" not in allowed.convert(picture("../out.bmp"))
            assert ids(events) == ["resources.denied"], events
            events.clear()
            allowed.convert(picture("red.bmp"), base_url=path)
            assert ids(events) == ["resources.denied"], events
        events = []
        allowed = engine(events, allow=[path / "in"])
        assert b"/Subtype /Image" in allowed.convert(picture("red.bmp"), base_url=path / "in")
        assert events == []
        with raises(OSError):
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
    assert event.pop("message") == "fo:block: colour is not an XSL-FO property and is ignored"
    assert event == {
        "id": "fo.unknown-property",
        "severity": "warning",
        "line": 7,
        "column": 1,
        "params": {},
    }
    events.clear()
    engine(events).convert(TEXT)
    assert events[0]["params"] == {"families": "Boxes", "used": "Helvetica"}
    assert events[0]["line"] is None and events[0]["column"] is None


def test_an_event_can_stop_the_conversion():
    fo = PAGE % '<fo:block colour="red">A</fo:block>'
    # Only False stops: None is what a function without return gives.
    for answer in [None, True, 0, ""]:
        fop.Engine(system_fonts=False, on_event=lambda event: answer).convert(fo)
    with raises(RuntimeError, "fo.unknown-property"):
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
    }
    assert list(small) == documented_limits()
    for name, (value, event) in small.items():
        events = []
        limited = engine(events, limits={name: value}, **options)
        if event:
            limited.convert(fo)
            assert ids(events) == [event], events
        else:
            with raises(RuntimeError, f"(maximum {value})"):
                limited.convert(fo)
    for limits in [{"strict": True}, {"max_image_pixels": 400, "max_pages": 1}]:
        events = []
        assert b"/Subtype /Image" in engine(events, limits=limits, **options).convert(fo)
        assert events == []
    # An explicit limit counts more than the strict one.
    with raises(RuntimeError, "page"):
        engine(limits={"max_pages": 0, "strict": True}).convert(TEXT)
    engine(limits={"max_pages": None}).convert(TEXT)


def documented_limits():
    return list(dict.fromkeys(re.findall(r"`(max_\w+)`", FILES["README.md"])))


def test_wrong_limits():
    with raises(ValueError, "max_page"):
        engine(limits={"max_page": 1})
    with raises(ValueError, "200"):
        engine(limits={"max_depth": 201})
    with raises(ValueError, "200"):
        engine(limits={"max_depth": None})
    with raises(TypeError):
        engine(limits={"max_pages": "1"})
    with raises(ValueError, "max_pages: -1"):
        engine(limits={"max_pages": -1})
    # Any mapping will do.
    with raises(RuntimeError, "(maximum 0)"):
        engine(limits=types.MappingProxyType({"max_pages": 0})).convert(TEXT)


def test_timeout():
    fo = PAGE % ("<fo:block>Some words that fill a line of the page</fo:block>" * 20000)
    with raises(RuntimeError, "time limit"):
        engine(timeout=0.05).convert(fo)
    engine(timeout=600).convert(TEXT)
    for wrong in [0, -1, float("nan"), float("inf")]:
        with raises(ValueError, "timeout"):
            engine(timeout=wrong)


def test_wrong_arguments():
    with raises(ValueError, "png"):
        engine().convert(TEXT, "png")
    for name in ["resolver", "on_event"]:
        with raises(TypeError, name):
            engine(**{name: 1})
    with raises(TypeError):
        engine().convert(5)
    with raises(ValueError, "base_url"):
        engine(base_url="")
    with raises(RuntimeError):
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

        with raises(RuntimeError):
            engine(limits={"max_pages": 0}).convert_file(path / "in.fo", path / "no.pdf")
        assert not (path / "no.pdf").exists()
        # A conversion that fails does not touch an older file, and leaves no other one.
        before = sorted(path.iterdir())
        with raises(RuntimeError):
            small = engine(allow=[path], limits={"max_output_bytes": 900})
            small.convert_file(path / "in.fo", path / "out.txt.pdf")
        (path / "out.txt").write_text("old")
        with raises(RuntimeError):
            engine(limits={"max_pages": 0}).convert_file(path / "in.fo", path / "out.txt")
        assert (path / "out.txt").read_text() == "old"
        assert sorted(path.iterdir()) == before
        with raises(OSError, "none.fo"):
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
    """Readme, type stubs and module have the same names and options."""
    stubs = {
        node.name: node
        for node in ast.parse(FILES["__init__.pyi"]).body
        if isinstance(node, (ast.ClassDef, ast.FunctionDef))
    }
    public = {name for name in dir(fop) if not name.startswith("_")}
    assert set(stubs) == public
    [exports] = [
        node.value
        for node in ast.parse(FILES["__init__.py"]).body
        if isinstance(node, ast.Assign)
    ]
    assert set(ast.literal_eval(exports)) == public

    def of_stub(function):
        arguments = function.args
        names = [a.arg for a in arguments.args + arguments.kwonlyargs]
        return [name for name in names if name != "self"]

    def of_module(function):
        return [name for name in inspect.signature(function).parameters if name != "self"]

    for name in ["Engine", "FopConverter"]:
        kind = getattr(fop, name)
        methods = {n.name: n for n in stubs[name].body if isinstance(n, ast.FunctionDef)}
        assert of_stub(methods.pop("__init__")) == of_module(kind)
        properties = {n.target.id for n in stubs[name].body if isinstance(n, ast.AnnAssign)}
        members = {n for n in vars(kind) if not n.startswith("_")}
        assert {n for n in methods if not n.startswith("_")} | properties == members, name
        for method, stub in methods.items():
            if not method.startswith("_"):
                assert of_stub(stub) == of_module(getattr(kind, method)), method
    options = re.findall(r"^\| `(\w+)=", FILES["README.md"], re.MULTILINE)
    assert options == of_module(fop.Engine)


def test_examples_of_the_readme():
    examples = re.findall(r"```python\n(.*?)```", FILES["README.md"], re.DOTALL)
    assert len(examples) >= 2
    before = os.getcwd()
    with directory() as path:
        os.chdir(path)
        try:
            (path / "Boxes.ttf").write_bytes(FONT)
            (path / "pictures").mkdir()
            (path / "pictures" / "logo.bmp").write_bytes(bmp(2, 2))
            names = {}
            with contextlib.redirect_stdout(io.StringIO()) as stdout:
                for example in examples:
                    exec(example, names)
            assert (path / "output.pdf").read_bytes().startswith(b"%PDF-")
            assert "not converted" not in stdout.getvalue(), stdout.getvalue()
        finally:
            os.chdir(before)
