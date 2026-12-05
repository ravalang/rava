import { permanentRedirect } from "next/navigation"
import { CURRENT_DOCS_VERSION } from "@/lib/docs-data"

export default function DocsHome() {
  permanentRedirect(`/docs/${CURRENT_DOCS_VERSION.id}`)
}
