// Results of tools/site_examples.py (Design 134, decision 2): what each example did on which
// release. The build stops when a page shows a Rava block that the checker did not see.
import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { SITE } from './repo';

export type ExampleResult = {
  kind: 'inline' | 'file';
  page: string;
  source: string | null;
  /** The files of the package a guide block was checked in, with this block's own file. */
  package?: string[];
  status: 'run' | 'checked' | 'illustrative' | 'failed';
  stdout?: string;
  stderr?: string;
};

type Record = { release: string; examples: { [key: string]: ExampleResult } };

const file = path.join(SITE, 'generated/examples.json');
if (!existsSync(file)) throw new Error('generated/examples.json is missing; run tools/site_examples.py first');
const record: Record = JSON.parse(readFileSync(file, 'utf8'));

export const exampleRelease = record.release;

export function example(key: string): ExampleResult {
  const found = record.examples[key];
  if (!found) throw new Error(`no checked result for the example ${key}`);
  return found;
}
