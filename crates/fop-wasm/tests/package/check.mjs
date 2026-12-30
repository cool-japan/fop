// Tests of a finished package, for every JavaScript engine: `check(fop, input)` throws if
// something is wrong, and returns the files that have to be equal to those of the library.
//
// `input` has `font` (the family "Boxes") and `picture` as Uint8Array, `documents` (an object
// with XSL-FO texts), `options` (an array of FopOptions for each of them) and `examples` (the
// programs in docs/README.md, which is not a part of this crate's package).

function equal(actual, expected, what) {
  const [a, b] = [JSON.stringify(actual), JSON.stringify(expected)];
  if (a !== b) throw new Error(`${what}: ${a} instead of ${b}`);
}

function holds(condition, what) {
  if (!condition) throw new Error(what);
}

function failure(call) {
  try {
    call();
  } catch (error) {
    return error;
  }
  throw new Error(`no error from ${call}`);
}

function sameBytes(a, b) {
  return a.length === b.length && a.every((byte, index) => byte === b[index]);
}

const latin1 = (bytes) => new TextDecoder('latin1').decode(bytes);

// The content starts in line 7.
const document = (content) => `<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
<fo:layout-master-set>
<fo:simple-page-master master-name="A" page-width="300pt" page-height="400pt">
<fo:region-body/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="A"><fo:flow flow-name="xsl-region-body">
${content}
</fo:flow></fo:page-sequence></fo:root>`;

const HELLO = document('<fo:block font-family="Boxes">Hello</fo:block>');
const UNKNOWN = document('<fo:block font-family="Boxes" colour="red">Hello</fo:block>');

function stylesheet(text, more = '') {
  const root = HELLO.slice(HELLO.indexOf('<fo:root')).replace('Hello', text);
  return `<xsl:stylesheet version="2.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
<xsl:param name="who"/><xsl:template match="/">${root}</xsl:template>${more}</xsl:stylesheet>`;
}

export function check(fop, input) {
  const processor = new fop.FopProcessor();
  equal(processor.addFont(input.font), ['Boxes'], 'names of the font');
  processor.addResource('picture.bmp', input.picture);
  const works = (when) => {
    const pdf = processor.convert(HELLO);
    holds(latin1(pdf).startsWith('%PDF-'), `a PDF file ${when}`);
    equal(processor.convert(HELLO, 'text').length, 6, `length of the text ${when}`);
  };
  works('at first');

  // Results
  const starts = {
    pdf: ['%PDF-', 'application/pdf', 1],
    ps: ['%!PS', 'application/postscript', 1],
    svg: ['<?xml', 'image/svg+xml', 2],
    png: ['\u0089PNG', 'image/png', 2],
    jpeg: ['\u00ff\u00d8', 'image/jpeg', 2],
    text: ['Hello', 'text/plain', 1],
  };
  const second = '<fo:block font-family="Boxes" break-before="page">2</fo:block>\n</fo:flow>';
  for (const format of fop.supportedFormats()) {
    const [start, type, count] = starts[format];
    const result = processor.process(UNKNOWN.replace('</fo:flow>', second), { format });
    const { files, pages, mimeType, events } = result;
    equal([result.format, pages, mimeType, files.length], [format, 2, type, count], format);
    for (const file of files) holds(file instanceof Uint8Array, `${format}: bytes`);
    // windows-1252, which TextDecoder means by latin1, has another character for 0x89
    const first = String.fromCharCode(...files[0].slice(0, start.length));
    equal(first, start, `start of ${format}`);
    const [{ id, severity, line, column, file, params }] = events;
    equal(
      [events.length, id, severity, line, column, file, typeof params],
      [1, 'fo.unknown-property', 'warning', 7, 1, null, 'object'],
      'event',
    );
  }
  equal(processor.check(UNKNOWN).length, 1, 'events of check');
  const bytes = new TextEncoder().encode(HELLO);
  const now = { creationDate: new Date(0) };
  const same = [HELLO, bytes, bytes.buffer].map((source) => processor.convert(source, now));
  holds(sameBytes(same[0], same[1]) && sameBytes(same[0], same[2]), 'text and bytes');

  // Errors
  const wrong = failure(() => processor.convert(HELLO.replace('</fo:block>', '</fo:blok>')));
  holds(wrong instanceof Error && wrong.stack, 'an Error with a stack');
  equal(
    [wrong.name, wrong.kind, wrong.code, wrong.file, wrong.line],
    ['FopError', 'document', null, null, 7],
    'error in the document',
  );
  holds(wrong.column > 0 && wrong.message.includes('fo:blok'), wrong.message);
  works('after an error in the document');
  for (const options of [{ titel: 'x' }, { resolution: NaN }, 5, { creationDate: new Date('') }]) {
    equal(failure(() => processor.convert(HELLO, options)).kind, 'options', 'wrong option');
  }
  equal(failure(() => processor.convert(null)).kind, 'options', 'no document');

  wrongUse(fop, input, processor);
  works('after wrong use');

  // The function for events: it stops, throws, and calls the processor without end.
  const received = [];
  processor.onEvent((event) => {
    received.push(event.id);
    return false;
  });
  const stopped = failure(() => processor.convert(UNKNOWN));
  equal([stopped.kind, stopped.code], ['event', 'fo.unknown-property'], 'stopped');
  equal(received, ['fo.unknown-property'], 'events that were received');
  const thrown = new RangeError('mine');
  processor.onEvent(() => {
    throw thrown;
  });
  holds(failure(() => processor.convert(UNKNOWN)) === thrown, 'what the function throws');
  let calls = 0;
  processor.onEvent(() => {
    calls += 1;
    processor.convert(UNKNOWN);
  });
  for (let round = 0; round < 100; round += 1) {
    const error = failure(() => processor.convert(UNKNOWN));
    equal([error.kind, calls], ['options', 4 * (round + 1)], error.message);
  }
  processor.onEvent(undefined);
  works('after calls inside of each other');

  // Limits and time
  processor.setLimits({ maxPages: 0 });
  const limit = failure(() => processor.convert(HELLO));
  equal([limit.kind, limit.code], ['limit', 'pages'], 'limit');
  processor.setLimits({});
  processor.setTimeout(1);
  const long = document('<fo:block>Some words for a line</fo:block>'.repeat(20000));
  equal(failure(() => processor.convert(long)).kind, 'timeout', 'time');
  processor.setTimeout(undefined);
  works('after a timeout');

  // The deepest documents that the limits allow
  const nested = (count, start, end) => document(start.repeat(count) + end.repeat(count));
  const row = '<fo:table><fo:table-body><fo:table-row><fo:table-cell>';
  for (const deep of [
    nested(190, '<fo:block>', '</fo:block>'),
    nested(45, row, '</fo:table-cell></fo:table-row></fo:table-body></fo:table>'),
  ]) {
    holds(processor.convert(deep, { tagged: true }).length > 0, 'deep document');
  }

  // Random numbers: the same document is another file each time.
  const secret = { ...now, userPassword: 'secret' };
  const encrypted = [0, 1].map(() => processor.convert(HELLO, secret));
  holds(!sameBytes(encrypted[0], encrypted[1]), 'random numbers');
  holds(latin1(encrypted[0]).includes('/Encrypt'), 'encryption');

  // Stylesheets, with the clock of JavaScript and templates that call themselves without end
  if (!failure(() => processor.convert('<a/>', { stylesheet: 'x' })).message.includes('built')) {
    const date = '<xsl:value-of select="$who, year-from-date(current-date())"/>';
    const options = { format: 'text', stylesheet: stylesheet(date), parameters: { who: 'you' } };
    const text = latin1(processor.convert('<a/>', options)).trim();
    holds(Math.abs(Number(text.slice(4)) - new Date().getFullYear()) <= 1, text);
    equal(text.slice(0, 4), 'you ', 'parameter');
    const call = '<xsl:call-template name="r"/>';
    const endless = `<xsl:template name="r">${call}x</xsl:template>`;
    for (let round = 0; round < 3; round += 1) {
      const recursion = { stylesheet: stylesheet(call, endless) };
      const error = failure(() => processor.convert('<a/>', recursion));
      equal([error.kind, error.file], ['stylesheet', 'stylesheet'], error.message);
    }
    works('after a stylesheet without end');
    for (const example of input.examples) {
      const names = ['FopProcessor', 'styleXsl', 'dataXml'];
      const run = new Function(...names, `${example}; return { files, pages, events };`);
      const made = run(fop.FopProcessor, new TextEncoder().encode(stylesheet('you')), '<a/>');
      holds(latin1(made.files[0]).includes('/Title'), 'title of the example');
      equal([made.files.length, made.pages], [1, 1], 'example');
    }
  }

  const files = {};
  for (const [name, text] of Object.entries(input.documents)) {
    input.options.forEach((options, index) => {
      files[`${name}-${index}`] = processor.convert(text, options);
    });
  }
  processor.free();
  checkSmallStacks(fop);
  return files;
}

// Values that JavaScript allows, but that are not what is expected, are errors with a reason,
// and none of them is taken for an empty value.
function wrongUse(fop, input, processor) {
  const refused = (call, message) => {
    const error = failure(call);
    equal([error.name, error.kind], ['FopError', 'options'], `${call}: ${error}`);
    holds(error.message.includes(message), `${call}: ${error.message}`);
  };
  // A buffer that is longer than the file, as that of a Buffer of Node.js can be
  const padded = new Uint8Array(input.picture.length + 20);
  padded.set(input.picture, 10);
  const view = new DataView(padded.buffer, 10, input.picture.length);
  const shown = document('<fo:block><fo:external-graphic src="given.bmp"/></fo:block>');
  for (const given of [input.picture, input.picture.slice().buffer, view]) {
    const other = new fop.FopProcessor();
    other.addResource('given.bmp', given);
    equal(other.process(shown).events, [], `picture as ${given.constructor.name}`);
  }
  equal(new fop.FopProcessor().addFont(input.font.slice().buffer), ['Boxes'], 'ArrayBuffer');
  for (const given of ['text', undefined, null, 5, [1, 2], {}]) {
    refused(() => processor.addResource('a', given), 'a must be a Uint8Array');
    refused(() => processor.addFont(given), 'the font must be a Uint8Array');
  }
  const detached = new Uint8Array(10);
  structuredClone(detached.buffer, { transfer: [detached.buffer] });
  refused(() => processor.addResource('a', detached), 'a cannot be read');
  refused(() => processor.convert(detached), 'the document cannot be read');

  for (const given of [5, undefined, {}]) {
    refused(() => processor.addResource(given, input.picture), 'the URI must be a string');
    refused(() => processor.addHyphenation(given, 'a'), 'the language must be a string');
    refused(() => fop.convertFoToPdf(given), 'the document must be a string');
    refused(() => new fop.FopConverter().validate(given), 'the document must be a string');
  }
  refused(() => processor.setBaseUri(5), 'must be a string');
  refused(() => processor.setAbortOn(5), 'must be a string');
  refused(() => processor.setTimeout('1'), 'must be a number');
  refused(() => processor.setStrictValidation('false'), 'must be true or false');
  refused(() => processor.onEvent('text'), 'must be a function');

  class Options {
    get format() {
      return 'text';
    }
  }
  const strange = [[], new Date(), new Map([['format', 'text']]), new Options(), () => 1, 5n];
  for (const given of strange) {
    refused(() => processor.convert(HELLO, given), 'the options must be a plain object');
    refused(() => processor.setLimits(given), 'the limits must be a plain object');
    refused(() => processor.setSeverities(given), 'the severities must be a plain object');
  }
  refused(
    () => processor.convert(HELLO, { parameters: new Map([['a', 'b']]) }),
    'parameters cannot be of the type Map',
  );
  const nothing = Object.assign(Object.create(null), { format: 'text' });
  equal(processor.convert(HELLO, nothing).length, 6, 'object without a prototype');

  // What getters and proxies throw is the reason, and they can use the converter.
  const throwing = {
    get title() {
      throw new RangeError('mine');
    },
  };
  const proxy = new Proxy({}, { ownKeys: () => { throw new Error('mine'); } });
  refused(() => processor.convert(HELLO, throwing), 'the options cannot be read: mine');
  refused(() => processor.convert(HELLO, proxy), 'the options cannot be read: mine');
  refused(() => processor.setLimits(proxy), 'the limits cannot be read: mine');
  let inner;
  const working = {
    get format() {
      inner = processor.convert(HELLO, 'text').length;
      return 'text';
    },
  };
  equal([processor.convert(HELLO, working).length, inner], [6, 6], 'conversion in a getter');
}

// Conversions when nearly nothing is left of the stack give the right file or an error. The
// last test, because the module may refuse all work after it.
function checkSmallStacks(fop) {
  const processor = new fop.FopProcessor();
  const plain = document('<fo:block>Hello</fo:block>');
  const expected = processor.convert(plain, 'text');
  const results = { right: 0, wrong: 0, refused: 0 };
  let left = 200;
  const deeper = () => {
    try {
      deeper();
    } catch {
      // Here is the end of the stack, and each return leaves a little more.
    }
    if (left > 0) {
      left -= 1;
      try {
        const actual = processor.convert(plain, 'text');
        results[sameBytes(actual, expected) ? 'right' : 'wrong'] += 1;
      } catch {
        results.refused += 1;
      }
    }
  };
  deeper();
  equal([results.wrong, results.right + results.refused > 0], [0, true], 'small stacks');
  try {
    holds(sameBytes(processor.convert(plain, 'text'), expected), 'text after small stacks');
  } catch (error) {
    holds(error.kind === 'internal' && error.message.includes('load the module'), String(error));
  }
}
