export const dynamic = "force-static"

import type { MetadataRoute } from "next"
import { DOCS_VERSIONS, getDocsForVersion } from "@/lib/docs-data"
import { SITE_URL } from "@/lib/site-url"

export default function sitemap(): MetadataRoute.Sitemap {
  const versionPages = DOCS_VERSIONS.flatMap((version) => [
    {
      url: `${SITE_URL}/docs/${version.id}`,
      changeFrequency: version.status === "current" ? ("weekly" as const) : ("yearly" as const),
      priority: version.status === "current" ? 0.9 : 0.6,
    },
    ...getDocsForVersion(version.id).map((entry) => ({
      url: `${SITE_URL}/docs/${version.id}/${entry.slug}`,
      changeFrequency: version.status === "current" ? ("weekly" as const) : ("yearly" as const),
      priority: entry.tone === "reference" ? 0.9 : 0.8,
    })),
  ])

  return [
    { url: SITE_URL, changeFrequency: "weekly", priority: 1 },
    { url: `${SITE_URL}/why`, changeFrequency: "monthly", priority: 0.9 },
    { url: `${SITE_URL}/glance`, changeFrequency: "weekly", priority: 0.9 },
    ...versionPages,
  ]
}
