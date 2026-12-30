/** What every function throws, except for what your own function has thrown */
export interface FopError extends Error {
    name: "FopError";
    /**
     * What kind of thing went wrong; "internal" is a defect in the converter, or a lack of
     * memory or of stack
     */
    kind:
        | "options"
        | "io"
        | "document"
        | "stylesheet"
        | "conformance"
        | "conversion"
        | "limit"
        | "timeout"
        | "event"
        | "internal";
    /**
     * A name for programs, or null: that of an XSLT error, such as "XTSE0010", the id of
     * the event that has stopped the conversion, or what is limited, such as "pages"
     */
    code: string | null;
    /** The file that the place is in, or null if it is the document */
    file: string | null;
    line: number | null;
    column: number | null;
}

export type FopSeverity = "info" | "warning" | "error" | "fatal";

/** A problem that a conversion reports */
export interface FopEvent {
    /** For example "resources.not-found" */
    id: string;
    severity: FopSeverity;
    message: string;
    params: Record<string, string>;
    /** The file that the place is in, or null if it is the document */
    file: string | null;
    /** The place, or null if it is not known */
    line: number | null;
    column: number | null;
}

/** "png" and "jpeg" need the feature raster, which is on by default */
export type FopFormat = "pdf" | "ps" | "svg" | "png" | "jpeg" | "text";

/** What `process` returns */
export interface FopResult {
    format: FopFormat;
    mimeType: string;
    /** The number of pages */
    pages: number;
    /** One file for each page of SVG, PNG and JPEG, and a single one for all other formats */
    files: Uint8Array[];
    events: FopEvent[];
}

/**
 * Options of a conversion: a plain object, without a class. Those that are not for the format
 * are errors.
 */
export interface FopOptions {
    /** "pdf" by default */
    format?: FopFormat | null;
    /**
     * An XSLT stylesheet, which makes the XSL-FO document from the XML document: the name
     * of a resource, or the content, which begins with "<" if it is a string
     */
    stylesheet?: string | Uint8Array | ArrayBuffer | null;
    /** Parameters of the stylesheet. The name can be "{namespace}name". */
    parameters?: Record<string, string | number | null> | null;
    /** The name of the document for messages */
    name?: string | null;

    /** PNG and JPEG: dots per inch, from 1 to 10000; 96 by default */
    resolution?: number | null;
    /** JPEG: from 1 to 100; 85 by default */
    quality?: number | null;

    /** This and all others are for PDF. What the document says itself wins. */
    title?: string | null;
    author?: string | null;
    subject?: string | null;
    keywords?: string | null;
    /** The time of the conversion, for files that are the same each time; now by default */
    creationDate?: Date | number | null;
    pdfVersion?: "1.4" | "1.5" | "1.6" | "1.7" | null;
    /** A profile such as "PDF/A-2b" or "2b" */
    pdfa?: string | null;
    pdfUa?: boolean | null;
    tagged?: boolean | null;
    /** What becomes of transparent pictures in PDF/A-1; "refuse" by default */
    transparentImages?: "refuse" | "flatten" | null;
    /** This password gives full access. */
    ownerPassword?: string | null;
    /** This password is needed to open the file. */
    userPassword?: string | null;
    /** "aes256" by default, if there is a password or something is forbidden */
    encryption?: "aes256" | "aes128" | "rc4" | null;
    /** What a reader without the password of the owner may not do */
    forbid?: Array<
        | "print"
        | "print-high-quality"
        | "copy"
        | "modify"
        | "annotate"
        | "fill-forms"
        | "accessibility"
        | "assemble"
    > | null;
    /** true by default */
    compress?: boolean | null;
}

/** Limits of a conversion. null removes one. */
export interface FopLimits {
    /** Whether the other limits are low if they are not given */
    strict?: boolean;
    maxInputBytes?: number | null;
    maxNodes?: number | null;
    /** 200 at most */
    maxDepth?: number;
    maxPages?: number | null;
    maxAreas?: number | null;
    maxImagePixels?: number | null;
    maxResourceBytes?: number | null;
    maxOutputBytes?: number | null;
    /** Bytes that a stylesheet may hold for strings, sequences and what it parses */
    maxStylesheetMemory?: number | null;
}
