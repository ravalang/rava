// Build the library reference (Design 134, decision 4) from the toolchain's own documentation
// export. A package that selects every module in stdlib/modules.json is documented with
// `rava doc --manifest … --json`, and the export is reduced to generated/library.json: one entry
// per module with its types and functions. Byte ranges in the export refer to the library text
// bundled in that release, so the script reads that text and checks its digests.
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, readdirSync, realpathSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { functionHeader } from './declaration.mjs';

const site = path.resolve(import.meta.dirname, '..');
const repo = path.resolve(site, '..');
const generated = path.join(site, 'generated');
const rava = process.env.RAVA || 'rava';

function sha256(bytes) {
  return createHash('sha256').update(bytes).digest('hex');
}

function which(command) {
  if (command.includes('/')) return realpathSync(command);
  for (const dir of (process.env.PATH || '').split(path.delimiter)) {
    const candidate = path.join(dir, command);
    if (existsSync(candidate)) return realpathSync(candidate);
  }
  throw new Error(`${command} is not on PATH`);
}

// The library text that this toolchain release bundles.
function stdlibDirectory() {
  if (process.env.RAVA_STDLIB) return process.env.RAVA_STDLIB;
  const bundled = path.resolve(path.dirname(which(rava)), '../share/rava/stdlib');
  return existsSync(bundled) ? bundled : path.join(repo, 'stdlib');
}

const catalog = JSON.parse(readFileSync(path.join(repo, 'stdlib/modules.json'), 'utf8')).modules;
const domains = catalog.map((row) => row.domain);
const stdlib = stdlibDirectory();

const releaseText = execFileSync(rava, ['--version'], { encoding: 'utf8' });
const release = /^rava (\S+)/.exec(releaseText)?.[1];
if (!release) throw new Error(`cannot read the release from: ${releaseText}`);

function libraryFiles(directory) {
  const out = [];
  for (const name of readdirSync(directory, { withFileTypes: true })) {
    const full = path.join(directory, name.name);
    if (name.isDirectory()) out.push(...libraryFiles(full));
    else if (name.name.endsWith('.rava')) out.push(full);
  }
  return out.sort();
}

const cacheKey = sha256(
  JSON.stringify({ release, domains, files: libraryFiles(path.join(stdlib, 'Rava')).map((file) => [path.relative(stdlib, file), sha256(readFileSync(file))]) }),
);
const rawPath = path.join(generated, 'reference-raw.json');
const testPath = path.join(generated, 'reference-doctest.json');
const keyPath = path.join(generated, 'reference-raw.key');
mkdirSync(generated, { recursive: true });

let raw;
let doctest;
if (existsSync(rawPath) && existsSync(testPath) && existsSync(keyPath) && readFileSync(keyPath, 'utf8') === cacheKey) {
  raw = JSON.parse(readFileSync(rawPath, 'utf8'));
  doctest = JSON.parse(readFileSync(testPath, 'utf8'));
  console.log('reference: reusing the export for this release and library text');
} else {
  const project = path.join(generated, 'reference-package');
  mkdirSync(project, { recursive: true });
  writeFileSync(path.join(project, 'main.rava'), 'domain Reference\n\n## @rava 1\n## Holds the package that selects every bundled module.\npublic def placeholder() ret Int =\n  return 0\n');
  writeFileSync(
    path.join(project, 'rava.toml'),
    `[project]\nname = "library-reference"\nlanguage = "0.0.2"\nunicode = "16.0.0"\nmarkdown = "commonmark-0.31.2-safe"\n\n[grants]\n\n[modules]\nReference = "main.rava"\n\n[standard]\nmodules = [${domains.map((domain) => `"${domain}"`).join(', ')}]\n`,
  );
  console.log(`reference: documenting ${domains.length} modules with rava ${release}`);
  const json = execFileSync(rava, ['doc', '--manifest', path.join(project, 'rava.toml'), '--json'], { encoding: 'utf8', maxBuffer: 1024 * 1024 * 1024 });
  raw = JSON.parse(json);
  // The documentation test compiles every example. It finds no runnable tests in the library,
  // so it exits with status 1 and reports `no_tests`; the report is what is read.
  const tested = spawnSync(rava, ['test', '--manifest', path.join(project, 'rava.toml'), '--doc', '--reference', '--json'], { encoding: 'utf8', maxBuffer: 1024 * 1024 * 1024 });
  doctest = JSON.parse(tested.stdout);
  writeFileSync(rawPath, json);
  writeFileSync(testPath, JSON.stringify(doctest));
  writeFileSync(keyPath, cacheKey);
}

// Every library example must have compiled in the documentation test.
{
  const compiled = new Set();
  for (const example of doctest.examples) {
    if (example.status !== 'checked' || example.diagnostics.length > 0) {
      throw new Error(`library example ${example.id} did not compile: ${JSON.stringify(example.diagnostics).slice(0, 300)}`);
    }
    compiled.add(`${example.owner.key.module.domain}\u0000${example.owner.key.name.join('.')}\u0000${example.id}`);
  }
  for (const example of raw.examples) {
    const key = `${example.owner.key.module.domain}\u0000${example.owner.key.name.join('.')}\u0000${example.id}`;
    if (!compiled.has(key)) throw new Error(`library example ${example.id} is missing from the documentation test report`);
  }
}

// Sources by digest, checked against the bundled text.
const sources = new Map();
for (const source of raw.sources) {
  if (source.module?.origin !== 'standard') continue;
  const file = path.join(stdlib, source.path);
  if (!existsSync(file)) throw new Error(`the release does not bundle ${source.path}`);
  const bytes = readFileSync(file);
  if (bytes.length !== source.byte_length || sha256(bytes) !== source.digest) {
    throw new Error(`${source.path} differs from the text the documentation export describes; use the library text of the same release (RAVA_STDLIB)`);
  }
  sources.set(source.digest, { bytes, domain: source.module.domain, path: source.path });
}

function lineOf(sourceDigest, offset) {
  const { bytes } = sources.get(sourceDigest);
  const start = bytes.lastIndexOf(0x0a, offset - 1) + 1;
  let end = bytes.indexOf(0x0a, offset);
  if (end < 0) end = bytes.length;
  return { start, end, bytes };
}

/** The declaration's head line, and for a type its indented field or case lines. */
function declarationText(digest, offset, multiline) {
  const { start, end, bytes } = lineOf(digest, offset);
  const lines = [bytes.subarray(start, end).toString('utf8')];
  if (multiline) {
    let cursor = end + 1;
    while (cursor < bytes.length) {
      let next = bytes.indexOf(0x0a, cursor);
      if (next < 0) next = bytes.length;
      const line = bytes.subarray(cursor, next).toString('utf8');
      if (!line.startsWith('  ') || line.trim() === '') break;
      lines.push(line);
      cursor = next + 1;
    }
  }
  return lines.join('\n');
}

/** Examples written in a doc comment: `## @example ID MODE` followed by a fenced block. */
function commentExamples(digest, origin) {
  const { bytes } = sources.get(digest);
  const lines = bytes.subarray(origin.start, origin.end).toString('utf8').split('\n').map((line) => line.replace(/^##\s?/, ''));
  const found = new Map();
  for (let index = 0; index < lines.length; index += 1) {
    const head = /^@example\s+(\S+)\s+(\S+)/.exec(lines[index]);
    if (!head || !/^```/.test(lines[index + 1] ?? '')) continue;
    const code = [];
    for (let cursor = index + 2; cursor < lines.length && !/^```/.test(lines[cursor]); cursor += 1) code.push(lines[cursor]);
    found.set(head[1], { id: head[1], mode: head[2], code: code.join('\n') + '\n' });
  }
  return found;
}

const SECTION_TITLES = {
  meaning: 'Meaning', origin: 'Where values come from', absence: 'Absence', failure: 'Failure', faults: 'Faults',
  authority: 'Authority', lifecycle: 'Lifecycle', cancellation: 'Cancellation', cost: 'Cost',
  interoperability: 'Interoperability', compatibility: 'Compatibility', verification: 'Verification',
};

const symbolKey = (key) => `${key.module.domain}\u0000${key.kind}\u0000${key.name.join('.')}`;
const operations = new Map(raw.operations.filter((op) => op.symbol.key.module.origin === 'standard').map((op) => [symbolKey(op.symbol.key), op]));

const modules = new Map(domains.map((domain) => [domain, { domain, path: null, types: [], functions: [] }]));
for (const source of sources.values()) modules.get(source.domain).path = source.path;

for (const symbol of raw.symbols) {
  const key = symbol.key;
  if (key.module.origin !== 'standard' || symbol.visibility !== 'public') continue;
  const module = modules.get(key.module.domain);
  if (!module) continue;
  const position = symbol.declaration.start;
  const digest = symbol.declaration.digest;
  const summary = symbol.documentation?.markdown?.trim() ?? '';
  if (key.kind === 'function') {
    const op = operations.get(symbolKey(key));
    const sections = [];
    let examples = [];
    if (op) {
      for (const [name, title] of Object.entries(SECTION_TITLES)) {
        const section = op.sections[name];
        if (section && section.state !== 'missing' && section.text?.trim()) sections.push({ key: name, title, state: section.state, text: section.text.trim() });
      }
      const written = commentExamples(op.author_origin.digest, op.author_origin);
      const exported = raw.examples.filter((example) => symbolKey(example.owner.key) === symbolKey(key));
      examples = exported.map((example) => {
        const text = written.get(example.id);
        if (!text) throw new Error(`${key.module.domain}.${key.name.join('.')}: example ${example.id} has no text in its comment`);
        return { id: example.id, mode: example.mode, code: text.code };
      });
    }
    module.functions.push({
      name: key.name.join('.'),
      position,
      header: functionHeader(sources.get(digest).bytes.subarray(lineOf(digest, position).start, symbol.declaration.end).toString('utf8')),
      summary,
      capabilities: op?.capabilities ?? [],
      profiles: op?.profiles ?? [],
      sections,
      examples,
    });
  } else if (key.kind === 'record' || key.kind === 'variant' || key.kind === 'alias') {
    module.types.push({ name: key.name.join('.'), kind: key.kind, position, declaration: declarationText(digest, position, key.kind !== 'alias'), summary });
  }
}

const result = {
  release,
  modules: [...modules.values()].map((module) => {
    module.types.sort((a, b) => a.position - b.position);
    module.functions.sort((a, b) => a.position - b.position);
    const profiles = new Set(module.functions.flatMap((fn) => fn.profiles));
    const language = module.functions.length && ![...module.functions].some((fn) => fn.profiles.includes('rava-0.0.1')) ? '0.0.2' : '0.0.1';
    return {
      ...module,
      language,
      profiles: [...profiles].sort(),
      types: module.types.map(({ position, ...rest }) => rest),
      functions: module.functions.map(({ position, ...rest }) => rest),
    };
  }),
};
writeFileSync(path.join(generated, 'library.json'), JSON.stringify(result, null, 1) + '\n');
const count = result.modules.reduce((sum, module) => sum + module.functions.length, 0);
const types = result.modules.reduce((sum, module) => sum + module.types.length, 0);
const missingSummary = result.modules.flatMap((module) => module.functions.filter((fn) => !fn.summary).map((fn) => `${module.domain}.${fn.name}`));
console.log(`reference: ${result.modules.length} modules, ${count} functions, ${types} types${missingSummary.length ? `, ${missingSummary.length} functions without a summary` : ''}`);
