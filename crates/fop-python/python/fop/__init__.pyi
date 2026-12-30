# Copyright (c) COOLJAPAN OU (Team KitaSan)
# SPDX-License-Identifier: Apache-2.0
#
# Type stubs for the fop native extension module.

from collections.abc import Callable, Iterable, Mapping
from os import PathLike
from pathlib import Path
from typing import Any, Literal, Protocol, TypedDict

from typing_extensions import Buffer, Unpack

_Path = str | PathLike[str]
_Severity = Literal["info", "warning", "error", "fatal"]
_Format = Literal["pdf", "ps", "svg", "png", "jpeg", "text"]

class _Readable(Protocol):
    def read(self) -> str | bytes: ...

class _Writable(Protocol):
    def write(self, data: bytes, /) -> Any: ...

# A str is the document itself, and not a path.
_Source = str | Buffer | PathLike[str] | _Readable

class _Options(TypedDict, total=False):
    # All formats
    base_url: _Path | None
    stylesheet: _Source | None
    parameters: Mapping[str, str | int | float] | None
    timeout: float | None
    cancel: CancelToken | None
    name: str | None
    # PNG and JPEG
    resolution: int | None
    quality: int | None
    # PDF
    pdf_version: Literal["1.4", "1.5", "1.6", "1.7"] | None
    pdfa: str | None
    pdf_ua: bool | None
    tagged: bool | None
    transparent_images: Literal["refuse", "flatten"] | None
    title: str | None
    author: str | None
    subject: str | None
    keywords: str | None
    owner_password: str | None
    user_password: str | None
    encryption: Literal["aes256", "aes128", "rc4"] | None
    forbid: (
        Iterable[
            Literal[
                "print",
                "print-high-quality",
                "copy",
                "modify",
                "annotate",
                "fill-forms",
                "accessibility",
                "assemble",
            ]
        ]
        | None
    )
    compress: bool | None
    threads: int | None

class FopError(RuntimeError):
    """A document cannot be converted; the base of all exceptions of this module.

    The place is in ``file``, or in the document if that is ``None``.
    """

    kind: str | None
    file: str | None
    line: int | None
    column: int | None
    code: str | None
    """The name of an XSLT error, of the event that stopped the conversion, or of
    what is limited."""

class DocumentError(FopError):
    """The document is not well-formed XML or not XSL-FO."""

class StylesheetError(FopError):
    """The stylesheet has an error, or ended the transformation itself."""

class ConformanceError(FopError):
    """The document cannot conform to PDF/A or PDF/UA."""

class StoppedError(FopError):
    """The conversion was stopped, by an event or for the reason in the derived class."""

class LimitError(StoppedError):
    """The document needs more of something than the limits allow."""

class TimeoutExceeded(StoppedError, TimeoutError):
    """The time for the conversion was over."""

class CancelledError(StoppedError):
    """Somebody has called ``CancelToken.cancel()``."""

class OptionError(FopError, ValueError):
    """An option or the configuration file has a wrong value."""

class FileError(FopError, OSError):
    """A file cannot be read or written."""

class Event:
    """Something that the author of a document should know."""

    @property
    def id(self) -> str:
        """The kind of event, such as ``"resources.not-found"``."""
        ...

    @property
    def severity(self) -> _Severity: ...
    @property
    def message(self) -> str:
        """Description for people."""
        ...

    @property
    def file(self) -> str | None:
        """The file that the place is in, such as the stylesheet or the configuration
        file; ``None`` if that is the document."""
        ...

    @property
    def line(self) -> int | None:
        """The line in the document or in ``file``, if known."""
        ...

    @property
    def column(self) -> int | None: ...
    @property
    def params(self) -> dict[str, str]:
        """Names and values that depend on the kind of event."""
        ...

class Result:
    """What a conversion to files or to a stream has done."""

    @property
    def pages(self) -> int: ...
    @property
    def bytes(self) -> int:
        """Size of the output."""
        ...

    @property
    def files(self) -> list[Path]:
        """The files that were written: one for all pages, or one for each."""
        ...

    @property
    def events(self) -> list[Event]: ...

class CancelToken:
    """Ends conversions from another thread.

    It stays cancelled, so use a new one for the next conversion.
    """

    def __init__(self) -> None: ...
    def cancel(self) -> None:
        """End the conversions with this token; they raise ``CancelledError``."""
        ...

    @property
    def cancelled(self) -> bool: ...

class Engine:
    """Converts documents with fonts, resources and limits of its own.

    Reading the fonts takes some time, so use one engine for many documents.
    Several threads can use it at once.

    Example::

        import fop

        engine = fop.Engine(
            fonts=["NotoSansJP-Regular.ttf"],
            allow=["pictures"],
            limits={"max_pages": 100},
            timeout=30,
            on_event=lambda event: print(event.line, event.message),
        )
        pdf = engine.convert(fo, base_url="pictures/", title="Report")
    """

    def __init__(
        self,
        *,
        fonts: Iterable[_Path | bytes] | None = None,
        font_dirs: Iterable[_Path] | None = None,
        system_fonts: bool = True,
        config: _Path | None = None,
        base_url: _Path | None = None,
        allow: Iterable[_Path] | None = None,
        resolver: Callable[[str, str], bytes | None] | None = None,
        catalogs: Iterable[_Path] | None = None,
        hyphenation: Mapping[str, _Path] | None = None,
        limits: Mapping[str, int | bool | None] | None = None,
        timeout: float | None = None,
        on_event: Callable[[Event], Any] | None = None,
        severities: Mapping[str, _Severity] | None = None,
        abort_on: _Severity = "fatal",
        strict_validation: bool | None = None,
    ) -> None:
        """Read the fonts and create an engine.

        Args:
            fonts: Paths of TrueType or OpenType files and collections, or their
                bytes.
            font_dirs: Directories with fonts, searched recursively.
            system_fonts: Whether to use the fonts that are installed. Without them,
                PNG and JPEG need a font of ``fonts`` or ``font_dirs`` for all text.
            config: A configuration file of Apache FOP.
            base_url: What relative references are relative to: a URI, a file or a
                directory.
            allow: Files, and directories below which documents may read files, also
                those that an XML document names as external entities.
            resolver: Called with a URI and a kind such as ``"image"``,
                ``"stylesheet"`` or ``"input-entity"`` (what the XML document of a
                stylesheet brings in as an external entity or a DTD). Returns bytes, or ``None`` if it does not have the
                resource; then ``allow`` decides.
            catalogs: XML catalogs for stylesheets and XML documents.
            hyphenation: Languages such as ``de`` and files with patterns.
            limits: A dictionary such as ``{"strict": True, "max_pages": 100}``.
            timeout: Seconds for one conversion.
            on_event: Called with an ``Event`` for each problem. ``False`` stops the
                conversion. Without it, events go to ``logging.getLogger("fop")``.
            severities: Names of events, or their beginnings, and their severity.
            abort_on: The severity of events that stop the conversion.
            strict_validation: Whether to refuse documents with wrong nesting, unknown
                elements and properties, required properties that are missing, ids that
                are used twice, and references to page masters, regions and ids that do
                not exist.

        Raises:
            OptionError: If a font of ``fonts``, a limit or another value is not
                usable.
            FileError: If a directory or the configuration file does not exist.
        """
        ...

    def convert(
        self, source: _Source, format: _Format = "pdf", **options: Unpack[_Options]
    ) -> bytes:
        """Convert a document.

        Args:
            source: The document as a string, as bytes or another buffer in the
                encoding that it declares, as a ``pathlib.Path`` or as a file object.
            format: The output format.

        Returns:
            The output. SVG and text are UTF-8. PNG and JPEG are possible for a
            document of one page.

        Raises:
            FopError: Or one of the classes that derive from it. An exception that a
                callback raises is passed on.
            TypeError: If there is no such option, or its value has a wrong type.
        """
        ...

    def convert_pages(
        self,
        source: _Source,
        format: Literal["svg", "png", "jpeg"] = "png",
        **options: Unpack[_Options],
    ) -> list[bytes]:
        """Convert a document to one picture for each page."""
        ...

    def write(
        self,
        source: _Source,
        output: _Path | _Writable | Callable[[int, bytes], Any],
        format: _Format | None = None,
        **options: Unpack[_Options],
    ) -> Result:
        """Convert a document to a file or a stream.

        Args:
            source: See ``convert``.
            output: A path, an object with ``write()``, or a function that gets the
                number and the bytes of each page of SVG, PNG and JPEG.
            format: The output format. Without it, the extension of the file selects
                it: ``.pdf``, ``.ps``, ``.svg``, ``.png``, ``.jpg``, ``.jpeg`` or
                ``.txt``; without an extension it is PDF.

        Returns:
            What was written. SVG, PNG and JPEG have a file for each page:
            ``out.png``, ``out-page2.png`` and so on. Files are written only if the
            conversion succeeds.
        """
        ...

    def convert_file(
        self,
        input_path: _Path,
        output_path: _Path,
        format: _Format | None = None,
        **options: Unpack[_Options],
    ) -> Result:
        """Convert a file to another file.

        This is ``write`` with two paths. References in the document are relative to
        the input file, unless there is a ``base_url``. The document can read only the
        files that the engine allows.
        """
        ...

    def check(self, source: _Source, **options: Unpack[_Options]) -> list[Event]:
        """Read a document without converting it.

        Args:
            source: See ``convert``.

        Returns:
            What is ignored or wrong in the document, and references to page masters,
            regions and ids that do not exist. What only layout can find is not in it,
            such as a picture that does not exist.

        Raises:
            FopError: If something prevents a conversion.
        """
        ...

    def font_families(self) -> list[str]:
        """Get the families of the fonts of this engine, without the standard ones."""
        ...

    def __repr__(self) -> str:
        """Return a string representation of the engine."""
        ...

class FopConverter:
    """FOP converter for XSL-FO to PDF/SVG/text conversion.

    It uses the fonts of the system. A document cannot load files; for that, and for
    other options, there is ``Engine``.

    Example::

        import fop

        converter = fop.FopConverter()
        pdf_bytes = converter.convert_to_pdf(fo_xml_string)
        svg_string = converter.convert_to_svg(fo_xml_string)
        converter.convert_file("input.fo", "output.pdf")
    """

    verbose: bool
    """Whether problems with the document are written to ``sys.stderr``."""

    def __init__(self) -> None:
        """Create a new FOP converter."""
        ...

    def convert_to_pdf(self, fo_xml: str) -> bytes:
        """Convert XSL-FO string to PDF bytes.

        Args:
            fo_xml: XSL-FO document as a string.

        Returns:
            PDF content as bytes.

        Raises:
            FopError: If the FO document is invalid or conversion fails.
        """
        ...

    def convert_to_svg(self, fo_xml: str) -> str:
        """Convert XSL-FO string to SVG string.

        Args:
            fo_xml: XSL-FO document as a string.

        Returns:
            SVG content as a string.

        Raises:
            FopError: If the FO document is invalid or conversion fails.
        """
        ...

    def convert_to_text(self, fo_xml: str) -> str:
        """Convert XSL-FO string to plain text.

        Args:
            fo_xml: XSL-FO document as a string.

        Returns:
            Plain text content as a string.

        Raises:
            FopError: If the FO document is invalid or conversion fails.
        """
        ...

    def convert_file(self, input_path: _Path, output_path: _Path) -> None:
        """Convert a file to another file.

        The output format is detected from the output file extension:
        - ``.pdf`` -> PDF
        - ``.svg`` -> SVG
        - ``.txt`` -> Plain text
        - Any other extension defaults to PDF.

        Args:
            input_path: Path to the input XSL-FO file.
            output_path: Path to the output file.

        Raises:
            FopError: If the FO document is invalid or conversion fails.
        """
        ...

    def validate(self, fo_xml: str) -> tuple[bool, int, str | None]:
        """Validate an XSL-FO document.

        Args:
            fo_xml: XSL-FO document as a string.

        Returns:
            A tuple of ``(valid, node_count, error_message)``:
            - ``valid``: Whether the document parsed successfully.
            - ``node_count``: Number of FO nodes found (0 if invalid).
            - ``error_message``: Error description if invalid, ``None`` if valid.
        """
        ...

    def version(self) -> str:
        """Get version information.

        Returns:
            Version string in the form ``"fop-python X.Y.Z"``.
        """
        ...

    def __repr__(self) -> str:
        """Return a string representation of the converter."""
        ...

def convert_to_pdf(fo_xml: str) -> bytes:
    """One-shot conversion: XSL-FO string to PDF bytes.

    Convenience function that creates a temporary ``FopConverter`` internally.

    Args:
        fo_xml: XSL-FO document as a string.

    Returns:
        PDF content as bytes.

    Raises:
        FopError: If the FO document is invalid or conversion fails.
    """
    ...

def convert_to_svg(fo_xml: str) -> str:
    """One-shot conversion: XSL-FO string to SVG string.

    Convenience function that creates a temporary ``FopConverter`` internally.

    Args:
        fo_xml: XSL-FO document as a string.

    Returns:
        SVG content as a string.

    Raises:
        FopError: If the FO document is invalid or conversion fails.
    """
    ...

def version() -> str:
    """Get version information.

    Returns:
        Version string in the form ``"fop-python X.Y.Z"``.
    """
    ...
