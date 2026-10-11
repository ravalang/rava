// Compile the site's Tailwind CSS with Tailwind's own compiler and scanner (Design 134,
// decision 5). The PostCSS plugin is not used: its package is not in the local npm cache.
import { compile } from '@tailwindcss/node';
import { Scanner } from '@tailwindcss/oxide';
import { readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';

const site = path.resolve(import.meta.dirname, '..');
const input = path.join(site, 'app/globals.css');
const output = path.join(site, 'app/generated.css');

const css = await readFile(input, 'utf8');
const compiler = await compile(css, { base: path.dirname(input), onDependency() {} });
const scanner = new Scanner({
  sources: [
    { base: site, pattern: 'app/**/*.tsx', negated: false },
    { base: site, pattern: 'components/**/*.tsx', negated: false },
    { base: site, pattern: 'lib/**/*.ts', negated: false },
  ],
});
const result = compiler.build(scanner.scan());
await writeFile(output, result);
console.log(`css: ${result.length} bytes`);
