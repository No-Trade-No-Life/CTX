import { StrictMode } from "react"
import { createRoot } from "react-dom/client"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { AuthMiniProvider } from "auth-mini-react-components"
import { LinkitProvider } from "linkit-react-components"
import { BrowserRouter, useLocation } from "react-router-dom"

import "./index.css"
import App, { PublicApp } from "./App.tsx"
import { I18nProvider, localeFor } from "@/lib/i18n.tsx"
import { normalizeLegacyHashRoute } from "@/lib/seo.ts"

normalizeLegacyHashRoute()

const queryClient = new QueryClient({
  defaultOptions: { queries: { retry: false, staleTime: 5_000 } },
})

// The Linkit profile owns the language preference. Until one is stored, or
// while the viewer is signed out, Linkit falls back to the browser language.
const fallbackLanguage = localeFor(window.navigator.language)

// "ctx.ntnl.io" stays first: it is the Auth Mini audience identifier Docs
// requests, and credentials issued before the rename still carry it. The SDK
// additionally requires the current hostname to appear in the list, so the
// new hostname has to be declared here or sign-in throws before redirecting.
const AUTH_AUDIENCES = ["ctx.ntnl.io", "linkit.ntnl.io", window.location.hostname]

function RouteBoundary() {
  const location = useLocation()

  if (
    location.pathname === "/" ||
    location.pathname.startsWith("/square") ||
    location.pathname.startsWith("/p/") ||
    location.pathname.startsWith("/u/")
  )
    return (
      // "ctx.ntnl.io" is the Auth Mini audience identifier, not the hostname:
      // Docs keeps requesting it so credentials issued before the rename still
      // validate.
      <AuthMiniProvider
        authMiniBaseUrl="https://auth.ntnl.io"
        audiences={AUTH_AUDIENCES}
        autoRedirectToLogin={false}
      >
        <LinkitProvider
          lang={fallbackLanguage}
          linkitBaseUrl="https://linkit.ntnl.io"
        >
          <I18nProvider>
            <PublicApp />
          </I18nProvider>
        </LinkitProvider>
      </AuthMiniProvider>
    )

  return (
    <AuthMiniProvider
      authMiniBaseUrl="https://auth.ntnl.io"
      audiences={AUTH_AUDIENCES}
      autoRedirectToLogin
    >
      <LinkitProvider
        lang={fallbackLanguage}
        linkitBaseUrl="https://linkit.ntnl.io"
      >
        <I18nProvider>
          <App />
        </I18nProvider>
      </LinkitProvider>
    </AuthMiniProvider>
  )
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <RouteBoundary />
      </BrowserRouter>
    </QueryClientProvider>
  </StrictMode>
)
