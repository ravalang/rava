// The address the site is served from. ravalang.org unless a build names another one.
export const SITE_URL = (process.env.NEXT_PUBLIC_SITE_URL || "https://ravalang.org").replace(/\/$/, "")
