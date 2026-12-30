# Copyright (c) COOLJAPAN OU (Team KitaSan)
# SPDX-License-Identifier: Apache-2.0
#
# Python package for fop: XSL-FO to PDF, PostScript, SVG, PNG, JPEG and text.
# The actual implementation is provided by the native Rust extension module
# built with PyO3 + maturin. This file is intentionally minimal; maturin
# merges the native module into this package automatically.

from .fop import (
    CancelledError,
    CancelToken,
    ConformanceError,
    DocumentError,
    Engine,
    Event,
    FileError,
    FopConverter,
    FopError,
    LimitError,
    OptionError,
    Result,
    StoppedError,
    StylesheetError,
    TimeoutExceeded,
    convert_to_pdf,
    convert_to_svg,
    version,
)

__all__ = [
    "CancelToken",
    "CancelledError",
    "ConformanceError",
    "DocumentError",
    "Engine",
    "Event",
    "FileError",
    "FopConverter",
    "FopError",
    "LimitError",
    "OptionError",
    "Result",
    "StoppedError",
    "StylesheetError",
    "TimeoutExceeded",
    "convert_to_pdf",
    "convert_to_svg",
    "version",
]
