import assert from 'node:assert/strict';
import { test } from 'node:test';
import { functionHeader } from './declaration.mjs';

test('wrapped defaults, result and effects remain visible; the body is omitted', () => {
  const header = `public def summarize(
    style of SummaryStyle default SummaryStyle.Focused,
    focus of String default ""
)
    ret Outcome of Summary because TextServiceIssue
    requires [Network] =`;
  assert.equal(functionHeader(`${header}\n  return call service()\n`), header);
});

test('quoted and commented equals signs do not end the signature', () => {
  const header = `public def label(
    value of String default "a = b", # retain this = sign
    template of String default literal"""
      name =
      """
) ret String =`;
  assert.equal(functionHeader(`${header}\n  return value`), header);
});

test('one-line signatures retain Unicode and escaped quotes', () => {
  const header = 'public def label(value of String default "café \\"=\\"") ret String =';
  assert.equal(functionHeader(`${header}\n  return value`), header);
});
