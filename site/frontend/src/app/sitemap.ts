export const dynamic = "force-static"

import type { MetadataRoute } from "next"
import { DOCS_VERSIONS, getDocsForVersion } from "@/lib/docs-data"

export default function sitemap(): MetadataRoute.Sitemap {
  const configured = process.env.NEXT_PUBLIC_SITE_URL
  if (!configured) return []

  const base = configured.replace(/\/$/, "")
  const versionPages = DOCS_VERSIONS.flatMap((version) => [
    {
      url: `${base}/docs/${version.id}`,
      changeFrequency: version.status === "current" ? ("weekly" as const) : ("yearly" as const),
      priority: version.status === "current" ? 0.9 : 0.6,
    },
    ...getDocsForVersion(version.id).map((entry) => ({
      url: `${base}/docs/${version.id}/${entry.slug}`,
      changeFrequency: version.status === "current" ? ("weekly" as const) : ("yearly" as const),
      priority: entry.tone === "reference" ? 0.9 : 0.8,
    })),
  ])

  return [
    { url: base, changeFrequency: "weekly", priority: 1 },
    ...versionPages,
  ]
}
