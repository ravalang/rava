// Paths into the product repository; the site is built from site/ (Design 134, decision 1).
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';

export const SITE = process.cwd();
export const REPO = path.resolve(SITE, '..');

export function repoPath(relative: string): string {
  const absolute = path.resolve(REPO, relative);
  if (absolute !== REPO && !absolute.startsWith(REPO + path.sep)) {
    throw new Error(`path outside the repository: ${relative}`);
  }
  return absolute;
}

export function readRepo(relative: string): string {
  return readFileSync(repoPath(relative), 'utf8');
}

export function repoExists(relative: string): boolean {
  return existsSync(repoPath(relative));
}

export function listRepo(relative: string): string[] {
  return readdirSync(repoPath(relative)).sort();
}

export function readJson<T>(relative: string): T {
  return JSON.parse(readRepo(relative)) as T;
}
