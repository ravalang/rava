// Published versions (Design 134, decision 3). site/versions.json lists every release and
// language version the site has pages for; the last of each is `latest`.
import { readJson } from './repo';

export type Release = { version: string; candidate: boolean; language: string };
type Versions = { releases: Release[]; languages: string[] };

const versions = readJson<Versions>('site/versions.json');

export const releases = versions.releases;
export const languages = versions.languages;
export const latestRelease = releases[releases.length - 1];
export const latestLanguage = languages[languages.length - 1];

export function release(version: string): Release {
  const found = releases.find((entry) => entry.version === version);
  if (!found) throw new Error(`unknown release ${version}`);
  return found;
}

/** The release whose documentation this build writes (Design 134, decision 3). */
export const buildRelease = process.env.SITE_RELEASE ?? latestRelease.version;
