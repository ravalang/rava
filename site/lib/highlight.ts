// Build-time syntax highlighting (Design 134, decision 7). Rava uses the repository's own
// tree-sitter grammar and the Zed extension's highlight queries through the pinned tree-sitter
// binary, so the site and the editor colour code the same way. Manifests (TOML) and shell use a
// small tokenizer. The output is HTML spans with classes; the reader's browser runs no code.
import { execFileSync } from 'node:child_process';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { repoPath } from './repo';

export function escapeHtml(text: string): string {
  return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

const treeSitter = process.env.RAVA_TREE_SITTER || 'tree-sitter';
let workspace: string | undefined;
const cache = new Map<string, string>();

function scratch(): string {
  if (!workspace) {
    workspace = mkdtempSync(path.join(tmpdir(), 'rava-site-highlight-'));
    writeFileSync(path.join(workspace, 'config.json'), JSON.stringify({ 'parser-directories': [repoPath('editors')] }));
  }
  return workspace;
}

/** Highlighted HTML for one Rava source, without the surrounding <pre>. */
export function highlightRava(code: string): string {
  const known = cache.get(code);
  if (known !== undefined) return known;
  const dir = scratch();
  const file = path.join(dir, `block-${cache.size}.rava`);
  writeFileSync(file, code);
  const html = execFileSync(
    treeSitter,
    [
      'highlight', '--html', '--css-classes',
      '--query-paths', repoPath('editors/zed-rava/languages/rava/highlights.scm'),
      '--config-path', path.join(dir, 'config.json'),
      file,
    ],
    { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 },
  );
  // tree-sitter writes a table with one <td class=line> per source line.
  const lines = [...html.matchAll(/<td class=line>([\s\S]*?)\n?<\/td><\/tr>/g)].map((match) => match[1]);
  if (lines.length === 0 && code.trim() !== '') throw new Error('tree-sitter produced no highlighted lines');
  const result = lines.join('\n');
  cache.set(code, result);
  return result;
}

function span(kind: string, text: string): string {
  return `<span class="${kind}">${escapeHtml(text)}</span>`;
}

/** TOML: comments, table headers, keys, strings, numbers and booleans. */
export function highlightToml(code: string): string {
  return code
    .split('\n')
    .map((line) => {
      const comment = line.match(/^(\s*)(#.*)$/);
      if (comment) return escapeHtml(comment[1]) + span('comment', comment[2]);
      const header = line.match(/^(\s*)(\[\[?[^\]]+\]\]?)(.*)$/);
      if (header) return escapeHtml(header[1]) + span('type', header[2]) + escapeHtml(header[3]);
      const pair = line.match(/^(\s*)([A-Za-z0-9_."-]+)(\s*=\s*)(.*)$/);
      if (!pair) return escapeHtml(line);
      return escapeHtml(pair[1]) + span('property', pair[2]) + escapeHtml(pair[3]) + tomlValue(pair[4]);
    })
    .join('\n');
}

function tomlValue(value: string): string {
  let out = '';
  const token = /("(?:[^"\\]|\\.)*"|'[^']*')|(\b(?:true|false)\b)|(-?\b\d[\d_]*(?:\.\d+)?\b)|(#.*$)|([^"'#\d]+|.)/g;
  for (const match of value.matchAll(token)) {
    if (match[1]) out += span('string', match[1]);
    else if (match[2]) out += span('constant', match[2]);
    else if (match[3]) out += span('number', match[3]);
    else if (match[4]) out += span('comment', match[4]);
    else out += escapeHtml(match[0]);
  }
  return out;
}

/** Shell: comments, the command word, flags and quoted strings. */
export function highlightShell(code: string): string {
  return code
    .split('\n')
    .map((line) => {
      const comment = line.match(/^(\s*)(#.*)$/);
      if (comment) return escapeHtml(comment[1]) + span('comment', comment[2]);
      let out = '';
      let first = true;
      const token = /("(?:[^"\\]|\\.)*"|'[^']*')|(\s+)|(--?[A-Za-z][\w-]*)|([^\s"']+)/g;
      for (const match of line.matchAll(token)) {
        if (match[1]) out += span('string', match[1]);
        else if (match[2]) out += match[2];
        else if (match[3]) out += span('property', match[3]);
        else if (first) { out += span('function', match[4]); first = false; continue; }
        else out += escapeHtml(match[4]);
        if (!match[2]) first = false;
      }
      return out;
    })
    .join('\n');
}

export function highlight(language: string, code: string): string {
  if (language === 'rava') return highlightRava(code);
  if (language === 'toml') return highlightToml(code);
  if (language === 'sh' || language === 'shell' || language === 'bash' || language === 'console') return highlightShell(code);
  return escapeHtml(code);
}
