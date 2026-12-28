# Copyright (c) COOLJAPAN OU (Team KitaSan)
# SPDX-License-Identifier: Apache-2.0
#
# Type stubs for the fop native extension module.

from os import PathLike
from typing import Any, Callable, Literal, Mapping, Sequence

class Engine:
    """Converts XSL-FO documents with fonts, resources and limits of its own.

    Reading the fonts takes some time, so use one engine for many documents.
    Several threads can use it at once.

    Example::

        import fop

        engine = fop.Engine(
            fonts=["NotoSansJP-Regular.ttf"],
            allow=["pictures"],
            limits={"max_pages": 100},
            timeout=30,
            on_event=lambda event: print(event["message"]),
        )
        pdf = engine.convert(fo, base_url="pictures/")
    """

    def __init__(
        self,
        *,
        fonts: Sequence[str | PathLike[str] | bytes] = ...,
        font_dirs: Sequence[str | PathLike[str]] = ...,
        system_fonts: bool = True,
        base_url: str | PathLike[str] | None = None,
        allow: Sequence[str | PathLike[str]] = ...,
        resolver: Callable[[str, str], bytes | None] | None = None,
        limits: Mapping[str, int | bool | None] | None = None,
        timeout: float | None = None,
        on_event: Callable[[dict[str, Any]], Any] | None = None,
    ) -> None:
        """Read the fonts and create an engine.

        Args:
            fonts: Paths of TrueType or OpenType files and collections, or their
                bytes.
            font_dirs: Directories with fonts, searched recursively.
            system_fonts: Whether to use the fonts that are installed.
            base_url: What relative references are relative to: a URI, a file or a
                directory.
            allow: Files, and directories below which documents may read files.
            resolver: Called with a URI and ``"image"``. Returns bytes, or ``None``
                if it does not have the resource; then ``allow`` decides.
            limits: A dictionary such as ``{"strict": True, "max_pages": 100}``.
            timeout: Seconds for one conversion.
            on_event: Called with a dictionary for each problem. ``False`` stops the
                conversion.

        Raises:
            ValueError: If a font of ``fonts``, a limit or another value is not usable.
            OSError: If a directory does not exist.
        """
        ...

    def convert(
        self,
        fo: str | bytes,
        format: Literal["pdf", "svg", "text"] = "pdf",
        *,
        base_url: str | PathLike[str] | None = None,
    ) -> bytes:
        """Convert a document.

        Args:
            fo: XSL-FO document as a string, or as bytes in the encoding that it
                declares.
            format: ``"pdf"``, ``"svg"`` or ``"text"``.
            base_url: Replaces the one of the engine for this document.

        Returns:
            The output. SVG and text are UTF-8.

        Raises:
            RuntimeError: If the document is invalid, or the conversion is stopped by
                a limit, the time or ``on_event``. An exception that a callback raises
                is passed on.
        """
        ...

    def convert_file(
        self, input_path: str | PathLike[str], output_path: str | PathLike[str]
    ) -> None:
        """Convert a file to another file.

        References in the document are relative to the input file, unless the engine
        has a ``base_url``. The document can read only the files that the engine
        allows. The extension ``.svg`` or ``.txt`` of the output selects the format,
        and anything else is PDF. It is written only if the conversion succeeds.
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
            RuntimeError: If the FO document is invalid or conversion fails.
        """
        ...

    def convert_to_svg(self, fo_xml: str) -> str:
        """Convert XSL-FO string to SVG string.

        Args:
            fo_xml: XSL-FO document as a string.

        Returns:
            SVG content as a string.

        Raises:
            RuntimeError: If the FO document is invalid or conversion fails.
        """
        ...

    def convert_to_text(self, fo_xml: str) -> str:
        """Convert XSL-FO string to plain text.

        Args:
            fo_xml: XSL-FO document as a string.

        Returns:
            Plain text content as a string.

        Raises:
            RuntimeError: If the FO document is invalid or conversion fails.
        """
        ...

    def convert_file(self, input_path: str, output_path: str) -> None:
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
            IOError: If the input file cannot be read or the output cannot be written.
            RuntimeError: If the FO document is invalid or conversion fails.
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
        RuntimeError: If the FO document is invalid or conversion fails.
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
        RuntimeError: If the FO document is invalid or conversion fails.
    """
    ...

def version() -> str:
    """Get version information.

    Returns:
        Version string in the form ``"fop-python X.Y.Z"``.
    """
    ...
