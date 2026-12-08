import { useEffect } from "react"

export const CANONICAL_ORIGIN = "https://docs.ntnl.io"

/**
 * Seamlessly migrates legacy HashRouter URLs (`/#/p/:id`, `/#/u/:id`, `/#/square`,
 * `/#/documents/...`) into clean BrowserRouter paths without touching Auth Mini
 * OAuth hash callbacks (`access_token=...` / `session_id=...`).
 */
export function normalizeLegacyHashRoute(): void {
  const { pathname, hash } = window.location
  if (!hash.startsWith("#/")) return
  if (
    hash.includes("access_token=") ||
    hash.includes("session_id=") ||
    hash.includes("refresh_token=")
  ) {
    return
  }
  const target = hash.slice(1)
  if (!target.startsWith("/")) return
  if (pathname === "/" || pathname === "") {
    window.history.replaceState(null, "", target)
  }
}

export function normalizeQueryLanguage(
  raw: string | null | undefined
): string | undefined {
  if (!raw) return undefined
  const trimmed = raw.trim()
  if (!trimmed || trimmed.length > 24) return undefined
  return trimmed
}

function upsertMeta(
  selector: string,
  attrName: "name" | "property",
  attrValue: string,
  content: string
): void {
  let el = document.head.querySelector<HTMLMetaElement>(selector)
  if (!el) {
    el = document.createElement("meta")
    el.setAttribute(attrName, attrValue)
    document.head.appendChild(el)
  }
  el.setAttribute("content", content)
}

function upsertLink(rel: string, href: string): void {
  let el = document.head.querySelector<HTMLLinkElement>(`link[rel="${rel}"]`)
  if (!el) {
    el = document.createElement("link")
    el.setAttribute("rel", rel)
    document.head.appendChild(el)
  }
  el.setAttribute("href", href)
}

export function usePageMeta(options: {
  title?: string
  description?: string
  canonicalPath?: string
  lang?: string
}): void {
  const { title, description, canonicalPath, lang } = options

  useEffect(() => {
    if (title) {
      document.title = title.includes("· Docs") ? title : `${title} · Docs`
      upsertMeta('meta[property="og:title"]', "property", "og:title", document.title)
      upsertMeta('meta[name="twitter:title"]', "name", "twitter:title", document.title)
    }
  }, [title])

  useEffect(() => {
    if (!description) return
    const trimmed = description.trim()
    if (!trimmed) return
    upsertMeta('meta[name="description"]', "name", "description", trimmed)
    upsertMeta('meta[property="og:description"]', "property", "og:description", trimmed)
    upsertMeta('meta[name="twitter:description"]', "name", "twitter:description", trimmed)
  }, [description])

  useEffect(() => {
    if (!canonicalPath) return
    const normalized = canonicalPath.startsWith("/")
      ? canonicalPath
      : `/${canonicalPath}`
    const href = `${CANONICAL_ORIGIN}${normalized}`
    upsertLink("canonical", href)
    upsertMeta('meta[property="og:url"]', "property", "og:url", href)
  }, [canonicalPath])

  useEffect(() => {
    if (!lang) return
    document.documentElement.lang = lang
  }, [lang])
}
