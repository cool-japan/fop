// run.mjs PACKAGE DIRECTORY: runs check.mjs with a package for Node.js. The directory has the
// input, and gets the files.

import { readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { check } from './check.mjs';

const [path, directory] = process.argv.slice(2);
const fop = createRequire(import.meta.url)(join(path, 'fop_wasm.js'));
const read = (name) => new Uint8Array(readFileSync(join(directory, name)));
const { documents, options, examples } = JSON.parse(new TextDecoder().decode(read('input.json')));
const [font, picture] = [read('font.ttf'), read('picture.bmp')];
const input = { font, picture, documents, options, examples };
for (const [name, bytes] of Object.entries(check(fop, input))) {
  writeFileSync(join(directory, `${name}.pdf`), bytes);
}
