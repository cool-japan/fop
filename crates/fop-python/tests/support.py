# What the tests of the module share

import contextlib
import pathlib
import struct
import tempfile

import fop

PACKAGE = pathlib.Path(fop.__file__).parent
FILES = {
    name: (PACKAGE / name).read_text(encoding="utf-8")
    for name in ["README.md", "__init__.py", "__init__.pyi"]
}
FONT = (PACKAGE / "boxes.ttf").read_bytes()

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
    return [event.id for event in events]
