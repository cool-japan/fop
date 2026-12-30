# What the tests of the module share

import contextlib
import pathlib
import struct
import tempfile

import fop

CRATE = pathlib.Path(__file__).parent.parent
FILES = {
    "README.md": (CRATE / "README.md").read_text(encoding="utf-8"),
    "__init__.py": pathlib.Path(fop.__file__).read_text(encoding="utf-8"),
    "__init__.pyi": pathlib.Path(fop.__file__).with_suffix(".pyi").read_text(encoding="utf-8"),
}


def boxes():
    """A TrueType font of the family "Boxes" with the characters of ASCII, all of which are
    boxes half an em wide"""
    count = 96  # .notdef, and U+0020 to U+007E
    box = struct.pack(">hhhhh", 1, 50, 0, 450, 700)
    box += struct.pack(">HH4B4h4h", 3, 0, 1, 1, 1, 1, 50, 0, 400, 0, 0, 700, 0, -700)
    segments = struct.pack(">HHHHH", 0x7E, 0xFFFF, 0, 0x20, 0xFFFF)
    segments += struct.pack(">HHHH", (1 - 0x20) & 0xFFFF, 1, 0, 0)
    cmap = struct.pack(">HHHHI", 0, 1, 3, 1, 12)
    cmap += struct.pack(">HHHHHHH", 4, 14 + len(segments), 0, 4, 4, 1, 0) + segments
    texts = {1: "Boxes", 2: "Regular", 4: "Boxes", 6: "Boxes"}
    records = strings = b""
    for number, text in texts.items():
        text = text.encode("utf-16-be")
        records += struct.pack(">6H", 3, 1, 0x409, number, len(text), len(strings))
        strings += text
    os2 = struct.pack(">HhHHH", 4, 500, 400, 5, 0) + bytes(20 + 2 + 10 + 16) + b"NONE"
    os2 += struct.pack(">HHHhhhHH", 0x40, 0x20, 0x7E, 800, -200, 0, 800, 200)
    os2 += bytes(8) + struct.pack(">hhHHH", 500, 700, 0, 0x20, 0)
    tables = {
        b"OS/2": os2,
        b"cmap": cmap,
        b"glyf": box * count,
        b"head": struct.pack(">IIIIHH", 0x10000, 0x10000, 0, 0x5F0F3CF5, 0, 1000)
        + bytes(16)
        + struct.pack(">hhhhHHhhh", 50, 0, 450, 700, 0, 8, 2, 1, 0),
        b"hhea": struct.pack(">IhhhH", 0x10000, 800, -200, 0, 500)
        + bytes(22)
        + struct.pack(">H", count),
        b"hmtx": struct.pack(">Hh", 500, 50) * count,
        b"loca": struct.pack(f">{count + 1}I", *(len(box) * n for n in range(count + 1))),
        b"maxp": struct.pack(">IHHH", 0x10000, count, 4, 1) + bytes(22),
        b"name": struct.pack(">HHH", 0, len(texts), 6 + len(records)) + records + strings,
        b"post": struct.pack(">I", 0x30000) + bytes(28),
    }
    directory = struct.pack(">IHHHH", 0x10000, len(tables), 128, 3, 16 * len(tables) - 128)
    data = b""
    start = len(directory) + 16 * len(tables)
    for tag, table in tables.items():
        padded = table + bytes(-len(table) % 4)
        total = sum(struct.unpack(f">{len(padded) // 4}I", padded)) & 0xFFFFFFFF
        directory += tag + struct.pack(">III", total, start + len(data), len(table))
        data += padded
    return directory + data


FONT = boxes()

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
