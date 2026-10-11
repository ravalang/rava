import { languages, latestLanguage, latestRelease, releases } from '@/lib/versions';

export const dynamic = 'force-static';

export function GET() {
  return Response.json({ releases, languages, latest: { release: latestRelease.version, language: latestLanguage } });
}
