import {
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { AuthMiniButton, useAuthMini } from "auth-mini-react-components"
import { LinkitUserInfo } from "linkit-react-components"
import { AppLayout, Markdown, type AppNavGroup, type AppNavItem } from "@zccz14/ux"
import {
  ArrowLeftIcon,
  BookOpenIcon,
  CopyIcon,
  ExternalLinkIcon,
  EyeIcon,
  FileTextIcon,
  Globe2Icon,
  GaugeIcon,
  KeyRoundIcon,
  LanguagesIcon,
  LoaderCircleIcon,
  LockIcon,
  MessageSquareIcon,
  PencilIcon,
  PlusIcon,
  RefreshCwIcon,
  SaveIcon,
  Settings2Icon,
  ShieldCheckIcon,
  SparklesIcon,
  Trash2Icon,
  UserRoundIcon,
  XIcon,
} from "lucide-react"
import {
  Link,
  Navigate,
  Route,
  Routes,
  useLocation,
  useNavigate,
  useParams,
  useSearchParams,
} from "react-router-dom"
import { toast } from "sonner"

import { cn } from "cn"

import { ApiRequestError, request, type AuthSdk } from "./lib/api"
import { useI18n, type Locale } from "./lib/i18n"
import { normalizeQueryLanguage, usePageMeta } from "./lib/seo"
import type {
  AiConfiguration,
  AiRequest,
  AiTaskModels,
  ApiKey,
  CreatedApiKey,
  CybionThreadTokenScope,
  CybionThreadTokenSettings,
  DailyTimelineEntry,
  DocumentComment,
  DocumentDetail,
  MbtiAnalysis,
  Me,
  NormModelList,
  PublishedMetadata,
  PublicDocument,
  PublicDocumentDetail,
  PublicUserProfile,
  ProfileSummaryTaskResponse,
  SchwartzValue,
  SummaryEvidence,
} from "./lib/types"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button, buttonVariants } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "@/components/ui/empty"
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field"
import { Input } from "@/components/ui/input"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { DocsMark } from "@/components/docs-mark"
import {
  DocumentWorkspace,
  InstantNewDocumentRedirect,
} from "@/components/document-workspace"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { Separator } from "@/components/ui/separator"
import { Skeleton } from "@/components/ui/skeleton"
import { Switch } from "@/components/ui/switch"
import { Toaster } from "@/components/ui/sonner"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Textarea } from "@/components/ui/textarea"
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip"

export default function App() {
  return (
    <>
      <Routes>
        <Route path="*" element={<PrivateApp />} />
      </Routes>
      <Toaster />
    </>
  )
}

export function PublicApp() {
  return (
    <>
      <PublicShell />
      <Toaster />
    </>
  )
}

function RefreshButton() {
  const queryClient = useQueryClient()
  const { t } = useI18n()
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={t("refreshDocuments")}
            onClick={() => void queryClient.invalidateQueries()}
          />
        }
      >
        <RefreshCwIcon />
      </TooltipTrigger>
      <TooltipContent>{t("refreshDocuments")}</TooltipContent>
    </Tooltip>
  )
}

function retryTransientAuthQuery(failureCount: number, error: Error): boolean {
  if (failureCount >= 2) return false
  if (error instanceof ApiRequestError && error.status === 401) return false
  return true
}

function PrivateApp() {
  const { isReady, isAuthenticated, status, sdk, signIn } = useAuthMini()
  const redirectStartedRef = useRef(false)

  useEffect(() => {
    if (isAuthenticated) {
      redirectStartedRef.current = false
      return
    }
    if (
      isReady &&
      status === "anonymous" &&
      !window.location.hash.includes("access_token=") &&
      !redirectStartedRef.current
    ) {
      redirectStartedRef.current = true
      signIn()
    }
  }, [isAuthenticated, isReady, signIn, status])

  if (!isReady || !isAuthenticated || !sdk) return <LoadingPage />
  return <DocsShell auth={sdk} />
}

type NavigationCopy = (
  key:
    | "navigationGroupBrowse"
    | "navigationGroupSettings"
    | "navigationGroupAdministration"
    | "navigationDocuments"
    | "navigationSquare"
    | "navigationPersonalPage"
    | "navigationApiKeys"
    | "navigationCybion"
    | "navigationAiSettings"
    | "navigationAiRequests"
    | "navigationPerformance"
) => string

function contentNavItems(
  t: NavigationCopy,
  options: { documents: boolean; personalPage?: string }
): AppNavItem[] {
  return [
    ...(options.documents
      ? [
          {
            to: "/documents",
            label: t("navigationDocuments"),
            icon: <FileTextIcon />,
          },
        ]
      : []),
    { to: "/square", label: t("navigationSquare"), icon: <Globe2Icon /> },
    ...(options.personalPage
      ? [
          {
            to: options.personalPage,
            label: t("navigationPersonalPage"),
            icon: <UserRoundIcon />,
          },
        ]
      : []),
  ]
}

function settingsNavItems(t: NavigationCopy): AppNavItem[] {
  return [
    {
      to: "/settings/ai",
      label: t("navigationAiSettings"),
      icon: <Settings2Icon />,
    },
    {
      to: "/settings/api-keys",
      label: t("navigationApiKeys"),
      icon: <KeyRoundIcon />,
    },
    {
      to: "/settings/cybion",
      label: t("navigationCybion"),
      icon: <ShieldCheckIcon />,
    },
  ]
}

function administrationNavItems(t: NavigationCopy): AppNavItem[] {
  return [
    {
      to: "/admin/ai-requests",
      label: t("navigationAiRequests"),
      icon: <SparklesIcon />,
    },
    {
      to: "/admin/performance",
      label: t("navigationPerformance"),
      icon: <GaugeIcon />,
    },
  ]
}

function PublicShell() {
  const location = useLocation()
  const { isReady, isAuthenticated, sdk } = useAuthMini()
  const { t } = useI18n()
  const title = publicPageTitle(location.pathname, t)
  useBrowserTitle(
    location.pathname.startsWith("/p/") || location.pathname.startsWith("/u/")
      ? undefined
      : title
  )
  const me = useQuery({
    queryKey: ["me"],
    queryFn: () => request<Me>("/api/v1/me", sdk ?? undefined),
    enabled: isReady && isAuthenticated && Boolean(sdk),
    retry: retryTransientAuthQuery,
  })
  const signedIn = Boolean(me.data && !me.data.setup_required)
  const nav: AppNavGroup[] = [
    {
      label: t("navigationGroupBrowse"),
      items: contentNavItems(t, {
        documents: signedIn,
        personalPage: signedIn && me.data ? `/u/${me.data.user_id}` : undefined,
      }),
    },
    ...(signedIn
      ? [
          {
            label: t("navigationGroupSettings"),
            items: settingsNavItems(t),
          },
        ]
      : []),
    ...(me.data?.is_root
      ? [
          {
            label: t("navigationGroupAdministration"),
            items: administrationNavItems(t),
          },
        ]
      : []),
  ]

  return (
    <TooltipProvider>
      <AppLayout
        logo={<DocsMark />}
        title={t("appName")}
        nav={nav}
        pageTitle={title}
        headerSlot={<RefreshButton />}
      >
        <Routes>
          <Route path="/" element={<SquarePage />} />
          <Route path="/square" element={<SquarePage />} />
          <Route path="/p/:documentId" element={<PublicDocumentPage />} />
          <Route path="/u/:ownerId" element={<PublicUserPage />} />
          <Route path="*" element={<Navigate to="/square" replace />} />
        </Routes>
      </AppLayout>
    </TooltipProvider>
  )
}

function DocsShell({ auth }: { auth: AuthSdk }) {
  const queryClient = useQueryClient()
  const location = useLocation()
  const { t } = useI18n()
  const title = pageTitle(location.pathname, t)
  useBrowserTitle(
    location.pathname.startsWith("/documents/") ? undefined : title
  )
  const me = useQuery({
    queryKey: ["me"],
    queryFn: () => request<Me>("/api/v1/me", auth),
    retry: retryTransientAuthQuery,
  })
  const refresh = () => void queryClient.invalidateQueries()

  if (me.isPending) return <LoadingPage />
  if (me.error) return <PageError error={me.error} />
  if (!me.data) return <LoadingPage />
  if (me.data.setup_required)
    return <SetupPage auth={auth} onDone={refresh} />

  const nav: AppNavGroup[] = [
    {
      label: t("navigationGroupBrowse"),
      items: contentNavItems(t, {
        documents: true,
        personalPage: `/u/${me.data.user_id}`,
      }),
    },
    {
      label: t("navigationGroupSettings"),
      items: settingsNavItems(t),
    },
    ...(me.data.is_root
      ? [
          {
            label: t("navigationGroupAdministration"),
            items: administrationNavItems(t),
          },
        ]
      : []),
  ]

  return (
    <TooltipProvider>
      <AppLayout
        logo={<DocsMark />}
        title={t("appName")}
        nav={nav}
        pageTitle={title}
        headerSlot={<RefreshButton />}
      >
        <Routes>
          <Route
            path="/documents"
            element={
              <DocumentWorkspace
                auth={auth}
                hasEditorialMetadata={hasEditorialMetadata}
                renderEditorialMetadata={(metadata, pending) => (
                  <EditorialMetadata
                    metadata={publishedMetadata(metadata)}
                    pending={pending}
                    variant="private"
                  />
                )}
              />
            }
          />
          <Route
            path="/documents/new"
            element={<InstantNewDocumentRedirect auth={auth} />}
          />
          <Route
            path="/documents/:documentId"
            element={
              <DocumentWorkspace
                auth={auth}
                hasEditorialMetadata={hasEditorialMetadata}
                renderEditorialMetadata={(metadata, pending) => (
                  <EditorialMetadata
                    metadata={publishedMetadata(metadata)}
                    pending={pending}
                    variant="private"
                  />
                )}
              />
            }
          />
          <Route
            path="/admin"
            element={
              me.data.is_root ? (
                <Navigate to="/admin/ai-requests" replace />
              ) : (
                <Navigate to="/documents" replace />
              )
            }
          />
          <Route
            path="/admin/ai-requests"
            element={
              me.data.is_root ? (
                <AiRequestAuditPage auth={auth} />
              ) : (
                <Navigate to="/documents" replace />
              )
            }
          />
          <Route
            path="/admin/performance"
            element={
              me.data.is_root ? (
                <PerformancePage auth={auth} />
              ) : (
                <Navigate to="/documents" replace />
              )
            }
          />
          <Route path="/settings/ai" element={<AiSettingsPage auth={auth} />} />
          <Route
            path="/settings/api-keys"
            element={<ApiKeysPage auth={auth} />}
          />
          <Route
            path="/settings/cybion"
            element={<CybionSettingsPage auth={auth} />}
          />
          <Route path="*" element={<Navigate to="/documents" replace />} />
        </Routes>
      </AppLayout>
    </TooltipProvider>
  )
}

function publishedMetadata(value: Record<string, unknown>): PublishedMetadata {
  const strings = (key: string) =>
    typeof value[key] === "string" ? value[key] : ""
  const textList = (key: string) =>
    Array.isArray(value[key])
      ? value[key].filter((item): item is string => typeof item === "string")
      : []
  const record = (candidate: unknown): Record<string, unknown> | null =>
    candidate && typeof candidate === "object" && !Array.isArray(candidate)
      ? (candidate as Record<string, unknown>)
      : null
  const evidence = (candidate: unknown): SummaryEvidence[] =>
    Array.isArray(candidate)
      ? candidate.flatMap((item) => {
          const itemRecord = record(item)
          if (!itemRecord) return []
          return [
            {
              article_title:
                typeof itemRecord.article_title === "string"
                  ? itemRecord.article_title
                  : "",
              article_url:
                typeof itemRecord.article_url === "string"
                  ? itemRecord.article_url
                  : "",
              explanation:
                typeof itemRecord.explanation === "string"
                  ? itemRecord.explanation
                  : "",
            },
          ]
        })
      : []
  const mbtiRecord = record(value.mbti_analysis)
  const mbti_analysis: MbtiAnalysis = {
    type_code:
      typeof mbtiRecord?.type_code === "string" ? mbtiRecord.type_code : "",
    confidence:
      typeof mbtiRecord?.confidence === "string" ? mbtiRecord.confidence : "",
    dimensions: Array.isArray(mbtiRecord?.dimensions)
      ? mbtiRecord.dimensions.flatMap((item) => {
          const dimension = record(item)
          if (!dimension) return []
          return [
            {
              axis: typeof dimension.axis === "string" ? dimension.axis : "",
              preference:
                typeof dimension.preference === "string"
                  ? dimension.preference
                  : "",
              confidence:
                typeof dimension.confidence === "string"
                  ? dimension.confidence
                  : "",
              evidence: evidence(dimension.evidence),
            },
          ]
        })
      : [],
  }
  const schwartz_values: SchwartzValue[] = Array.isArray(value.schwartz_values)
    ? value.schwartz_values.flatMap((item) => {
        const schwartzValue = record(item)
        if (!schwartzValue) return []
        return [
          {
            key:
              typeof schwartzValue.key === "string" ? schwartzValue.key : "",
            score:
              typeof schwartzValue.score === "number" ? schwartzValue.score : 0,
            rank: typeof schwartzValue.rank === "number" ? schwartzValue.rank : 0,
            evidence: evidence(schwartzValue.evidence),
          },
        ]
      })
    : []
  const daily_timeline: DailyTimelineEntry[] = Array.isArray(value.daily_timeline)
    ? value.daily_timeline.flatMap((item) => {
        const entry = record(item)
        if (!entry) return []
        return [
          {
            date: typeof entry.date === "string" ? entry.date : "",
            summary: typeof entry.summary === "string" ? entry.summary : "",
            evidence: evidence(entry.evidence),
          },
        ]
      })
    : []
  return {
    description: strings("description"),
    summary: strings("summary"),
    short_summary: strings("short_summary"),
    tags: textList("tags"),
    inferred_date: strings("inferred_date"),
    inferred_lang: strings("inferred_lang"),
    key_points: textList("key_points"),
    audience: strings("audience"),
    experience_summary: strings("experience_summary"),
    personality_analysis: strings("personality_analysis"),
    mbti_analysis,
    schwartz_values,
    unconscious_motivations: strings("unconscious_motivations"),
    philosophical_references: strings("philosophical_references"),
    daily_timeline,
  }
}

function hasEditorialMetadata(value: Record<string, unknown>) {
  const metadata = publishedMetadata(value)
  return Boolean(
    metadata.description ||
    metadata.summary ||
    metadata.short_summary ||
    metadata.tags.length ||
    metadata.key_points.length ||
    metadata.audience ||
    metadata.experience_summary ||
    metadata.personality_analysis ||
    metadata.mbti_analysis.type_code ||
    metadata.schwartz_values.length ||
    metadata.unconscious_motivations ||
    metadata.philosophical_references ||
    metadata.daily_timeline.length
  )
}

function EditorialMetadata({
  metadata,
  pending = false,
  variant = "detail",
}: {
  metadata: PublishedMetadata
  pending?: boolean
  variant?: "list" | "detail" | "private"
}) {
  const { t } = useI18n()
  const hasMetadata = Boolean(
    metadata.description ||
    metadata.summary ||
    metadata.short_summary ||
    metadata.tags.length ||
    metadata.key_points.length ||
    metadata.audience
  )
  if (!hasMetadata)
    return pending ? (
      <p className="mt-3 flex items-center gap-2 text-sm text-muted-foreground">
        <LoaderCircleIcon
          className="size-3.5 animate-spin"
          aria-hidden="true"
        />
        {t("metadataPreparing")}
      </p>
    ) : null

  if (variant === "list")
    return (
      <div className="mt-3 space-y-2">
        <p className="line-clamp-2 text-sm leading-6 text-muted-foreground">
          {metadata.short_summary || metadata.description}
        </p>
        {metadata.tags.length ? (
          <div
            className="flex flex-wrap gap-1.5"
            aria-label={t("metadataTags")}
          >
            {metadata.tags.map((tag) => (
              <Badge key={tag} variant="secondary" className="font-normal">
                {tag}
              </Badge>
            ))}
          </div>
        ) : null}
      </div>
    )

  return (
    <section aria-label={t("metadata")} className="mt-6 border-t pt-5">
      <h2 className="text-sm font-medium">{t("metadata")}</h2>
      {metadata.description ? (
        <p className="mt-2 text-base leading-7 text-foreground/90">
          {metadata.description}
        </p>
      ) : null}
      {metadata.summary && metadata.summary !== metadata.description ? (
        <p className="mt-3 text-sm leading-6 text-muted-foreground">
          {metadata.summary}
        </p>
      ) : null}
      {metadata.tags.length ? (
        <div
          className="mt-4 flex flex-wrap gap-1.5"
          aria-label={t("metadataTags")}
        >
          {metadata.tags.map((tag) => (
            <Badge key={tag} variant="secondary" className="font-normal">
              {tag}
            </Badge>
          ))}
        </div>
      ) : null}
      {metadata.key_points.length ? (
        <div className="mt-5">
          <h3 className="text-sm font-medium">{t("metadataKeyPoints")}</h3>
          <ul className="mt-2 list-disc space-y-1 pl-5 text-sm leading-6 text-muted-foreground">
            {metadata.key_points.map((point) => (
              <li key={point}>{point}</li>
            ))}
          </ul>
        </div>
      ) : null}
      {metadata.audience ? (
        <p className="mt-5 text-sm leading-6 text-muted-foreground">
          <span className="font-medium text-foreground">
            {t("metadataAudience")}:{" "}
          </span>
          {metadata.audience}
        </p>
      ) : null}
    </section>
  )
}

function SquarePage() {
  const navigate = useNavigate()
  const [searchParams] = useSearchParams()
  const { locale, t } = useI18n()
  const queryLang = normalizeQueryLanguage(
    searchParams.get("lang") ?? searchParams.get("language")
  )
  const effectiveLang = queryLang ?? locale
  usePageMeta({
    title: t("pageTitleSquare"),
    description: t("squareDescription"),
    canonicalPath: queryLang?.toLowerCase().startsWith("en")
      ? "/?lang=en-US"
      : "/",
    lang: effectiveLang,
  })
  const documents = useQuery({
    queryKey: ["public-documents", effectiveLang],
    queryFn: () =>
      request<PublicDocument[]>(
        `/api/public/documents?language=${encodeURIComponent(effectiveLang)}`
      ),
  })

  return (
    <main className="mx-auto flex w-full max-w-4xl flex-col gap-10 p-6 md:py-14">
      <section className="max-w-2xl">
        <h1 className="text-3xl font-semibold tracking-tight text-balance">
          {t("squareTitle")}
        </h1>
        <p className="mt-3 text-base leading-7 text-muted-foreground">
          {t("squareDescription")}
        </p>
      </section>
      {documents.isPending ? (
        <PublicListSkeleton />
      ) : documents.error ? (
        <PageError error={documents.error} />
      ) : (documents.data ?? []).length === 0 ? (
        <Empty className="min-h-80">
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <BookOpenIcon />
            </EmptyMedia>
            <EmptyTitle>{t("squareEmptyTitle")}</EmptyTitle>
            <EmptyDescription>{t("squareEmptyDescription")}</EmptyDescription>
          </EmptyHeader>
          <EmptyContent>
            <Button onClick={() => navigate("/documents")}>
              <PlusIcon data-icon="inline-start" />
              {t("startWriting")}
            </Button>
          </EmptyContent>
        </Empty>
      ) : (
        <section aria-label={t("squareTitle")} className="flex flex-col">
          {(documents.data ?? []).map((document, index) => (
            <div key={document.id}>
              {index > 0 ? <Separator /> : null}
              <PublicDocumentRow
                document={document}
                date={formatDateTime(document.published_at, locale)}
                href={
                  queryLang
                    ? `/p/${document.id}?lang=${encodeURIComponent(queryLang)}`
                    : `/p/${document.id}`
                }
              />
            </div>
          ))}
        </section>
      )}
      <footer className="flex flex-wrap items-center gap-x-4 gap-y-2 border-t pt-6 text-xs text-muted-foreground">
        <a href="/feed.xml" className="hover:text-foreground">
          RSS
        </a>
        <a href="/llms.txt" className="hover:text-foreground">
          llms.txt
        </a>
        <a href="/llms-full.txt" className="hover:text-foreground">
          llms-full.txt
        </a>
        <a href="/sitemap.xml" className="hover:text-foreground">
          Sitemap
        </a>
      </footer>
    </main>
  )
}

function PublicDocumentRow({
  document,
  date,
  href,
}: {
  document: PublicDocument
  date: string
  href: string
}) {
  const { t } = useI18n()
  return (
    <article className="group flex items-center gap-4 py-5">
      <div className="min-w-0 flex-1">
        <Link
          to={href}
          className={cn(
            buttonVariants({ variant: "ghost" }),
            "h-auto w-full justify-start px-0 py-0 text-left hover:bg-transparent"
          )}
        >
          <span className="min-w-0">
            <span className="block truncate font-medium">{document.title}</span>
            <span className="mt-1 block text-sm font-normal text-muted-foreground">
              {t("publishedOn").replace("{date}", date)}
            </span>
          </span>
        </Link>
        <div className="mt-2 flex flex-wrap items-center gap-1.5">
          <LinkitUserInfo userId={document.owner_id} compact />
          <Link
            to={`/u/${document.owner_id}`}
            className={buttonVariants({ variant: "ghost", size: "sm" })}
          >
            <UserRoundIcon data-icon="inline-start" />
            {t("viewAuthorPage")}
          </Link>
        </div>
        <EditorialMetadata
          metadata={document.metadata}
          pending={
            document.metadata_status === "running"
          }
          variant="list"
        />
      </div>
      <Link
        to={href}
        className={buttonVariants({ variant: "ghost", size: "sm" })}
      >
        {t("readArticle")}
        <ArrowLeftIcon className="rotate-180" data-icon="inline-end" />
      </Link>
    </article>
  )
}

function PublicDocumentPage() {
  const { documentId = "" } = useParams()
  const [searchParams] = useSearchParams()
  const navigate = useNavigate()
  const { locale, t } = useI18n()
  const { isReady, isAuthenticated, sdk } = useAuthMini()
  const queryLang = normalizeQueryLanguage(
    searchParams.get("lang") ?? searchParams.get("language")
  )
  const effectiveLang = queryLang ?? locale
  const articleRef = useRef<HTMLElement>(null)
  const [commentAnchor, setCommentAnchor] = useState<{
    documentId: string
    anchor: CommentAnchor
  } | null>(null)
  const document = useQuery({
    queryKey: ["public-document", documentId, effectiveLang],
    queryFn: () =>
      request<PublicDocumentDetail>(
        `/api/public/documents/${documentId}?language=${encodeURIComponent(effectiveLang)}`,
        sdk ?? undefined
      ),
    enabled: isReady && Boolean(documentId),
    refetchInterval: (query) => {
      const data = query.state.data
      if (!data) return false
      const metadataActive =
        data.metadata_status === "running"
      const translationActive =
        data.is_translation_fallback &&
        data.translation_status !== "failed"
      return translationActive || metadataActive ? 2_500 : false
    },
  })
  const isPrivateDocument =
    document.error instanceof ApiRequestError && document.error.status === 403
  const canonicalDocPath =
    document.data &&
    !document.data.is_translation_fallback &&
    document.data.language.toLowerCase() !==
      document.data.source_language.toLowerCase()
      ? `/p/${document.data.id}?lang=${encodeURIComponent(document.data.language)}`
      : documentId
        ? `/p/${documentId}`
        : undefined
  usePageMeta({
    title:
      document.data?.title ??
      (isPrivateDocument ? t("privateDocumentTitle") : t("pageTitleEditor")),
    description:
      document.data?.metadata.description ||
      document.data?.metadata.short_summary ||
      document.data?.metadata.summary,
    canonicalPath: canonicalDocPath,
    lang: document.data?.language ?? effectiveLang,
  })
  const me = useQuery({
    queryKey: ["me"],
    queryFn: () => request<Me>("/api/v1/me", sdk ?? undefined),
    enabled: isReady && isAuthenticated && Boolean(sdk),
    retry: retryTransientAuthQuery,
  })
  const activeCommentAnchor =
    commentAnchor?.documentId === documentId ? commentAnchor.anchor : null

  if (document.isPending) return <LoadingPage />
  if (isPrivateDocument)
    return (
      <main className="mx-auto w-full max-w-3xl p-6 md:py-14">
        <Empty className="min-h-80">
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <LockIcon />
            </EmptyMedia>
            <EmptyTitle>{t("privateDocumentTitle")}</EmptyTitle>
            <EmptyDescription>
              {isAuthenticated
                ? t("privateDocumentNoAccess")
                : t("privateDocumentSignIn")}
            </EmptyDescription>
          </EmptyHeader>
          <EmptyContent>
            {isAuthenticated ? null : (
              <AuthMiniButton lang={locale} variant="outline" />
            )}
            <Button variant="outline" onClick={() => navigate("/square")}>
              <ArrowLeftIcon data-icon="inline-start" />
              {t("backToSquare")}
            </Button>
          </EmptyContent>
        </Empty>
      </main>
    )
  if (document.error || !document.data)
    return (
      <PageError
        error={document.error ?? new Error(t("publishedDocumentNotFound"))}
        action={
          <Button variant="outline" onClick={() => navigate("/square")}>
            <ArrowLeftIcon data-icon="inline-start" />
            {t("backToSquare")}
          </Button>
        }
      />
    )

  const availableLanguages = Array.from(
    new Set(
      (document.data.available_languages ?? []).filter(
        (l) => l && l.toLowerCase() !== "und"
      )
    )
  )
  const markdownHref =
    !document.data.is_translation_fallback &&
    document.data.language.toLowerCase() !==
      document.data.source_language.toLowerCase()
      ? `/p/${document.data.id}.md?lang=${encodeURIComponent(document.data.language)}`
      : `/p/${document.data.id}.md`

  return (
    <main className="mx-auto w-full max-w-3xl p-6 md:py-14">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Link
          to="/"
          className={buttonVariants({ variant: "ghost", size: "sm" })}
        >
          <ArrowLeftIcon data-icon="inline-start" />
          {t("backToSquare")}
        </Link>
        {me.data && me.data.user_id === document.data.owner_id ? (
          <Link
            to={`/documents/${document.data.id}`}
            className={buttonVariants({ variant: "outline", size: "sm" })}
          >
            <PencilIcon data-icon="inline-start" />
            {t("workspaceEditDocument")}
          </Link>
        ) : null}
      </div>
      <header className="mt-10 max-w-[72ch]">
        <h1 className="text-3xl font-semibold tracking-tight text-balance md:text-4xl">
          {document.data.title}
        </h1>
        <p className="mt-3 text-sm text-muted-foreground">
          {t("publishedOn").replace(
            "{date}",
            formatDateTime(document.data.published_at, locale)
          )}
        </p>
        <div className="mt-4 flex flex-wrap items-center gap-3">
          <LinkitUserInfo userId={document.data.owner_id} compact />
          <Link
            to={`/u/${document.data.owner_id}`}
            className={buttonVariants({ variant: "ghost", size: "sm" })}
          >
            <UserRoundIcon data-icon="inline-start" />
            {t("viewAuthorPage")}
          </Link>
          <Badge variant="outline">
            <EyeIcon data-icon="inline-start" />
            {t("viewCount").replace(
              "{count}",
              document.data.views.total.toLocaleString(locale)
            )}
          </Badge>
          {availableLanguages.length > 1 ? (
            availableLanguages.map((langCode) => {
              const isCurrent =
                langCode.toLowerCase() === document.data.language.toLowerCase()
              const langHref =
                langCode.toLowerCase() ===
                document.data.source_language.toLowerCase()
                  ? `/p/${document.data.id}`
                  : `/p/${document.data.id}?lang=${encodeURIComponent(langCode)}`
              return (
                <Link key={langCode} to={langHref} hrefLang={langCode}>
                  <Badge variant={isCurrent ? "secondary" : "outline"}>
                    {langCode}
                  </Badge>
                </Link>
              )
            })
          ) : (
            <Badge variant="outline">{document.data.language}</Badge>
          )}
          {document.data.visibility === "private" ? (
            <Badge variant="outline">
              <LockIcon data-icon="inline-start" />
              {t("privateDocumentBadge")}
            </Badge>
          ) : null}

        </div>
        <EditorialMetadata
          metadata={document.data.metadata}
          pending={
            document.data.metadata_status === "running"
          }
        />
      </header>
      {document.data.is_translation_fallback ? (
        <Alert className="mt-6 max-w-[72ch]">
          <LanguagesIcon data-icon="inline-start" />
          <AlertTitle>{t("translationInProgressTitle")}</AlertTitle>
          <AlertDescription>{t("translationInProgress")}</AlertDescription>
        </Alert>
      ) : null}
      <article
        ref={articleRef}
        data-commentable
        className="mt-10 max-w-[72ch]"
        onMouseUp={() => {
          const anchor = readCommentAnchor(articleRef.current)
          setCommentAnchor(anchor ? { documentId, anchor } : null)
        }}
        onKeyUp={() => {
          const anchor = readCommentAnchor(articleRef.current)
          setCommentAnchor(anchor ? { documentId, anchor } : null)
        }}
        onClick={(event) => {
          const mark = (event.target as HTMLElement).closest<HTMLElement>(
            "mark[data-comment-id]"
          )
          const commentId = mark?.dataset.commentId
          if (commentId)
            window.document
              .getElementById(`comment-${commentId}`)
              ?.scrollIntoView({ behavior: "smooth", block: "center" })
        }}
      >
        <Markdown content={document.data.content} />
      </article>
      {document.data.visibility === "private" ? null : (
        <DocumentComments
          documentId={document.data.id}
          language={document.data.language}
          auth={sdk ?? undefined}
          canComment={isReady && isAuthenticated && Boolean(sdk)}
          articleRef={articleRef}
          anchor={activeCommentAnchor}
          onClearAnchor={() => setCommentAnchor(null)}
        />
      )}
      {document.data.visibility === "private" ? null : (
        <footer className="mt-12 flex max-w-[72ch] flex-wrap items-center gap-x-4 gap-y-2 border-t pt-6 text-xs text-muted-foreground">
          <a href={markdownHref} className="hover:text-foreground">
            Markdown (.md)
          </a>
          <a href="/feed.xml" className="hover:text-foreground">
            RSS
          </a>
          <a href="/llms.txt" className="hover:text-foreground">
            llms.txt
          </a>
        </footer>
      )}
    </main>
  )
}

type CommentAnchor = {
  quote: string
  prefix: string
  suffix: string
}

function DocumentComments({
  documentId,
  language,
  auth,
  canComment,
  articleRef,
  anchor,
  onClearAnchor,
}: {
  documentId: string
  language: string
  auth?: AuthSdk
  canComment: boolean
  articleRef: { current: HTMLElement | null }
  anchor: CommentAnchor | null
  onClearAnchor: () => void
}) {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { locale, t } = useI18n()
  const [content, setContent] = useState("")
  const comments = useQuery({
    queryKey: ["public-document-comments", documentId, language],
    queryFn: () =>
      request<DocumentComment[]>(
        `/api/public/documents/${documentId}/comments?language=${encodeURIComponent(language)}`
      ),
    enabled: Boolean(documentId && language),
  })
  const post = useMutation({
    mutationFn: () => {
      if (!auth) throw new Error(t("signInToComment"))
      return request<DocumentComment>(
        `/api/v1/public-documents/${documentId}/comments`,
        auth,
        {
          method: "POST",
          body: JSON.stringify({
            language,
            content,
            anchor: anchor ?? undefined,
          }),
        }
      )
    },
    onSuccess: () => {
      setContent("")
      onClearAnchor()
      toast.success(t("commentPosted"))
      void queryClient.invalidateQueries({
        queryKey: ["public-document-comments", documentId, language],
      })
    },
    onError: showError,
  })
  useEffect(() => {
    const article = articleRef.current
    if (!article) return
    return applyCommentHighlights(article, comments.data ?? [])
  }, [articleRef, comments.data])

  return (
    <section
      className="mt-14 max-w-[72ch] border-t pt-8"
      aria-labelledby="comments-title"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-3">
        <div>
          <h2
            id="comments-title"
            className="text-xl font-semibold tracking-tight"
          >
            <MessageSquareIcon data-icon="inline-start" />
            {t("commentsTitle")}
          </h2>
          <p className="mt-2 text-sm leading-6 text-muted-foreground">
            {t("commentsDescription")}
          </p>
        </div>
        <span className="text-sm text-muted-foreground">
          {comments.data?.length ?? 0}
        </span>
      </div>
      {canComment ? (
        <form
          className="mt-6 border-y py-5"
          onSubmit={(event) => {
            event.preventDefault()
            post.mutate()
          }}
        >
          {anchor ? (
            <div className="mb-3 rounded-md bg-muted px-3 py-2 text-sm">
              <div className="flex items-center justify-between gap-3">
                <span className="font-medium">{t("selectedText")}</span>
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  onClick={onClearAnchor}
                >
                  <XIcon data-icon="inline-start" />
                  {t("clearSelectionComment")}
                </Button>
              </div>
              <blockquote className="mt-2 border-l border-primary/35 pl-3 leading-6 text-muted-foreground">
                {anchor.quote}
              </blockquote>
            </div>
          ) : null}
          <Field>
            <FieldLabel htmlFor="new-document-comment">
              {anchor ? t("commentOnSelection") : t("writeComment")}
            </FieldLabel>
            <Textarea
              id="new-document-comment"
              value={content}
              maxLength={4_000}
              placeholder={t("commentPlaceholder")}
              disabled={post.isPending}
              className="min-h-24 resize-y"
              onChange={(event) => setContent(event.target.value)}
            />
          </Field>
          <div className="mt-3 flex justify-end">
            <Button disabled={post.isPending || !content.trim()} type="submit">
              {post.isPending ? (
                <LoaderCircleIcon
                  className="animate-spin"
                  data-icon="inline-start"
                />
              ) : (
                <MessageSquareIcon data-icon="inline-start" />
              )}
              {t("postComment")}
            </Button>
          </div>
        </form>
      ) : (
        <div className="mt-6 border-y py-5">
          <Button variant="outline" onClick={() => navigate("/documents")}>
            <MessageSquareIcon data-icon="inline-start" />
            {t("signInToComment")}
          </Button>
        </div>
      )}
      {comments.isPending ? (
        <div className="mt-6 space-y-4">
          <Skeleton className="h-24 w-full" />
          <Skeleton className="h-20 w-full" />
        </div>
      ) : comments.error ? (
        <PageError error={comments.error} />
      ) : (comments.data ?? []).length === 0 ? (
        <p className="mt-6 text-sm leading-6 text-muted-foreground">
          {t("commentsEmpty")}
        </p>
      ) : (
        <div className="mt-2 divide-y">
          {(comments.data ?? []).map((comment) => (
            <article
              id={`comment-${comment.id}`}
              key={comment.id}
              className="py-5"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <LinkitUserInfo userId={comment.author_id} compact />
                <div className="flex items-center gap-2 text-xs text-muted-foreground">
                  <Badge variant="outline">
                    {comment.quote ? t("inlineComment") : t("fullComment")}
                  </Badge>
                  <time
                    dateTime={new Date(
                      comment.created_at * 1_000
                    ).toISOString()}
                  >
                    {formatDateTime(comment.created_at, locale)}
                  </time>
                </div>
              </div>
              {comment.quote ? (
                <blockquote className="mt-3 border-l border-primary/35 pl-3 text-sm leading-6 text-muted-foreground">
                  {comment.quote}
                </blockquote>
              ) : null}
              <p className="mt-3 leading-7 whitespace-pre-wrap">
                {comment.content}
              </p>
            </article>
          ))}
        </div>
      )}
    </section>
  )
}

function readCommentAnchor(root: HTMLElement | null): CommentAnchor | null {
  if (!root) return null
  const selection = window.getSelection()
  if (!selection || selection.rangeCount === 0 || selection.isCollapsed)
    return null
  const range = selection.getRangeAt(0)
  if (
    !root.contains(range.startContainer) ||
    !root.contains(range.endContainer)
  )
    return null
  const selected = range.toString()
  const quote = selected.trim()
  if (!quote || quote.length > 1_200) return null
  const leading = selected.length - selected.trimStart().length
  const before = range.cloneRange()
  before.selectNodeContents(root)
  before.setEnd(range.startContainer, range.startOffset)
  const start = before.toString().length + leading
  const fullText = root.textContent ?? ""
  return {
    quote,
    prefix: fullText.slice(Math.max(0, start - 80), start),
    suffix: fullText.slice(start + quote.length, start + quote.length + 80),
  }
}

function applyCommentHighlights(
  root: HTMLElement,
  comments: DocumentComment[]
) {
  clearCommentHighlights(root)
  const text = root.textContent ?? ""
  const anchored = comments
    .filter((comment) => comment.quote)
    .flatMap((comment) => {
      const start = commentAnchorOffset(text, comment)
      return start === null ? [] : [{ comment, start }]
    })
    .sort((left, right) => right.start - left.start)
  for (const { comment, start } of anchored) {
    if (comment.quote)
      highlightTextRange(root, start, start + comment.quote.length, comment)
  }
  return () => clearCommentHighlights(root)
}

function clearCommentHighlights(root: HTMLElement) {
  for (const mark of root.querySelectorAll("mark[data-comment-id]")) {
    const parent = mark.parentNode
    if (!parent) continue
    while (mark.firstChild) parent.insertBefore(mark.firstChild, mark)
    parent.removeChild(mark)
    parent.normalize()
  }
}

function commentAnchorOffset(
  text: string,
  comment: DocumentComment
): number | null {
  const quote = comment.quote
  if (!quote) return null
  const fallback = text.indexOf(quote)
  let offset = fallback
  while (offset >= 0) {
    const prefixMatches =
      !comment.prefix ||
      text.slice(Math.max(0, offset - comment.prefix.length), offset) ===
        comment.prefix
    const suffixMatches =
      !comment.suffix ||
      text.slice(
        offset + quote.length,
        offset + quote.length + comment.suffix.length
      ) === comment.suffix
    if (prefixMatches && suffixMatches) return offset
    offset = text.indexOf(quote, offset + quote.length)
  }
  return fallback >= 0 ? fallback : null
}

function highlightTextRange(
  root: HTMLElement,
  start: number,
  end: number,
  comment: DocumentComment
) {
  const walker = window.document.createTreeWalker(root, NodeFilter.SHOW_TEXT)
  const nodes: Array<{ node: Text; start: number; end: number }> = []
  let node = walker.nextNode() as Text | null
  let offset = 0
  while (node) {
    const nextOffset = offset + node.data.length
    nodes.push({ node, start: offset, end: nextOffset })
    offset = nextOffset
    node = walker.nextNode() as Text | null
  }
  for (const entry of nodes) {
    if (entry.end <= start || entry.start >= end) continue
    if (entry.node.parentElement?.closest("mark[data-comment-id]")) continue
    const localStart = Math.max(0, start - entry.start)
    const localEnd = Math.min(entry.node.data.length, end - entry.start)
    const fragment = window.document.createDocumentFragment()
    if (localStart) fragment.append(entry.node.data.slice(0, localStart))
    const mark = window.document.createElement("mark")
    mark.dataset.commentId = comment.id
    mark.className = "ctx-inline-comment"
    mark.tabIndex = 0
    mark.textContent = entry.node.data.slice(localStart, localEnd)
    fragment.append(mark)
    if (localEnd < entry.node.data.length)
      fragment.append(entry.node.data.slice(localEnd))
    entry.node.replaceWith(fragment)
  }
}

const profileTabs = [
  "resume",
  "personality",
  "mbti",
  "schwartz",
  "motivations",
  "philosophy",
  "timeline",
  "article",
] as const

type ProfileTab = (typeof profileTabs)[number]

const schwartzValueOrder = [
  "self_direction",
  "stimulation",
  "hedonism",
  "achievement",
  "power",
  "security",
  "conformity",
  "tradition",
  "benevolence",
  "universalism",
]

function isProfileTab(value: string | null): value is ProfileTab {
  return profileTabs.some((tab) => tab === value)
}

function SummaryEvidenceList({ evidence }: { evidence: SummaryEvidence[] }) {
  const { t } = useI18n()
  if (!evidence.length)
    return <span className="text-sm text-muted-foreground">{t("summaryNoEvidence")}</span>

  return (
    <ul className="space-y-2 text-sm leading-6">
      {evidence.map((item, index) => (
        <li key={`${item.article_url}-${index}`}>
          <a
            href={item.article_url}
            target="_blank"
            rel="noreferrer"
            className="font-medium text-primary underline-offset-4 hover:underline focus-visible:rounded-sm focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
          >
            {item.article_title}
            <ExternalLinkIcon
              className="ml-1 inline size-3 align-text-top"
              aria-hidden="true"
            />
          </a>{" "}
          <span className="text-muted-foreground">{item.explanation}</span>
        </li>
      ))}
    </ul>
  )
}

function SummaryMarkdown({ content }: { content: string }) {
  return (
    <article className="mt-10 max-w-[72ch]">
      <Markdown content={content} />
    </article>
  )
}

function ProfileSummaryHeader({
  title,
  description,
}: {
  title: string
  description: string
}) {
  return (
    <>
      <h2 className="text-3xl font-semibold tracking-tight text-balance">
        {title}
      </h2>
      <p className="mt-3 max-w-[72ch] text-sm leading-6 text-muted-foreground">
        {description}
      </p>
    </>
  )
}

function confidenceLabel(
  confidence: string,
  t: ReturnType<typeof useI18n>["t"]
) {
  const labels = {
    high: t("summaryConfidenceHigh"),
    medium: t("summaryConfidenceMedium"),
    low: t("summaryConfidenceLow"),
    undetermined: t("summaryConfidenceUndetermined"),
  }
  return labels[confidence as keyof typeof labels] ?? labels.undetermined
}

function MbtiSummary({
  analysis,
  metadataStatus,
}: {
  analysis: MbtiAnalysis
  metadataStatus: PublicDocumentDetail["metadata_status"]
}) {
  const { t } = useI18n()
  return (
    <>
      <ProfileSummaryHeader
        title={t("mbtiTitle")}
        description={t("mbtiDescription")}
      />
      {analysis.type_code ? (
        <>
          <div className="mt-8 flex flex-wrap items-center gap-3">
            <span className="text-sm font-medium text-muted-foreground">
              {t("mbtiClassification")}
            </span>
            <Badge variant="secondary" className="font-mono text-base">
              {analysis.type_code}
            </Badge>
            <span className="text-sm text-muted-foreground">
              {t("summaryConfidence")}: {confidenceLabel(analysis.confidence, t)}
            </span>
          </div>
          <div className="mt-8 overflow-x-auto rounded-md border">
            <table className="w-full min-w-[44rem] text-left text-sm">
              <thead className="bg-muted/60 text-muted-foreground">
                <tr>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("mbtiDimension")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("summaryResult")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("summaryConfidence")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("summaryEvidence")}
                  </th>
                </tr>
              </thead>
              <tbody className="divide-y">
                {analysis.dimensions.map((dimension) => (
                  <tr key={dimension.axis} className="align-top">
                    <th scope="row" className="px-4 py-4 font-medium">
                      {dimension.axis}
                    </th>
                    <td className="px-4 py-4 font-mono">
                      {dimension.preference}
                    </td>
                    <td className="px-4 py-4">
                      {confidenceLabel(dimension.confidence, t)}
                    </td>
                    <td className="px-4 py-4">
                      <SummaryEvidenceList evidence={dimension.evidence} />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      ) : metadataStatus ? (
        <Skeleton className="mt-8 h-72 w-full" />
      ) : (
        <p className="mt-8 text-sm leading-7 text-muted-foreground">
          {t("mbtiEmpty")}
        </p>
      )}
    </>
  )
}

function SchwartzRadar({ values }: { values: SchwartzValue[] }) {
  const { t } = useI18n()
  const valuesByKey = new Map(values.map((value) => [value.key, value]))
  const orderedValues = schwartzValueOrder.map(
    (key) => valuesByKey.get(key) ?? { key, score: 0, rank: 0, evidence: [] }
  )
  const center = 180
  const radius = 112
  const point = (index: number, score: number) => {
    const angle = (Math.PI * 2 * index) / orderedValues.length - Math.PI / 2
    const distance = (radius * score) / 100
    return [center + Math.cos(angle) * distance, center + Math.sin(angle) * distance]
  }
  const polygonPoints = (score: number) =>
    orderedValues
      .map((_, index) => point(index, score).map((value) => value.toFixed(1)).join(","))
      .join(" ")
  const dataPoints = orderedValues
    .map((value, index) =>
      point(index, value.score)
        .map((item) => item.toFixed(1))
        .join(",")
    )
    .join(" ")

  return (
    <figure className="mx-auto mt-8 max-w-xl" aria-labelledby="schwartz-radar-caption">
      <svg viewBox="0 0 360 360" className="h-auto w-full" role="img">
        <title>{t("schwartzRadarTitle")}</title>
        {[25, 50, 75, 100].map((score) => (
          <polygon
            key={score}
            points={polygonPoints(score)}
            fill="none"
            stroke="currentColor"
            strokeOpacity="0.16"
            strokeWidth="1"
          />
        ))}
        {orderedValues.map((value, index) => {
          const [x, y] = point(index, 100)
          const [labelX, labelY] = point(index, 118)
          return (
            <g key={value.key}>
              <line
                x1={center}
                y1={center}
                x2={x}
                y2={y}
                stroke="currentColor"
                strokeOpacity="0.16"
              />
              <text
                x={labelX}
                y={labelY}
                textAnchor={
                  labelX > center + 8
                    ? "start"
                    : labelX < center - 8
                      ? "end"
                      : "middle"
                }
                dominantBaseline={labelY < center - 8 ? "auto" : "hanging"}
                className="fill-muted-foreground text-[9px]"
              >
                {schwartzValueLabel(value.key, t)}
              </text>
            </g>
          )
        })}
        <polygon
          points={dataPoints}
          fill="var(--primary)"
          fillOpacity="0.16"
          stroke="var(--primary)"
          strokeWidth="2"
        />
        {orderedValues.map((value, index) => {
          const [x, y] = point(index, value.score)
          return <circle key={value.key} cx={x} cy={y} r="3" fill="var(--primary)" />
        })}
      </svg>
      <figcaption
        id="schwartz-radar-caption"
        className="mt-2 text-center text-sm text-muted-foreground"
      >
        {t("schwartzRadarCaption")}
      </figcaption>
    </figure>
  )
}

function SchwartzSummary({
  values,
  metadataStatus,
}: {
  values: SchwartzValue[]
  metadataStatus: PublicDocumentDetail["metadata_status"]
}) {
  const { t } = useI18n()
  const rankedValues = values.slice().sort((left, right) => left.rank - right.rank)
  return (
    <>
      <ProfileSummaryHeader
        title={t("schwartzTitle")}
        description={t("schwartzDescription")}
      />
      {values.length ? (
        <>
          <SchwartzRadar values={values} />
          <div className="mt-10 overflow-x-auto rounded-md border">
            <table className="w-full min-w-[46rem] text-left text-sm">
              <thead className="bg-muted/60 text-muted-foreground">
                <tr>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("schwartzRank")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("schwartzValue")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("schwartzScore")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("summaryEvidence")}
                  </th>
                </tr>
              </thead>
              <tbody className="divide-y">
                {rankedValues.map((value) => (
                  <tr key={value.key} className="align-top">
                    <td className="px-4 py-4 font-mono text-muted-foreground">
                      {value.rank}
                    </td>
                    <th scope="row" className="px-4 py-4 font-medium">
                      {schwartzValueLabel(value.key, t)}
                    </th>
                    <td className="px-4 py-4 font-mono">{value.score}</td>
                    <td className="px-4 py-4">
                      <SummaryEvidenceList evidence={value.evidence} />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      ) : metadataStatus ? (
        <Skeleton className="mt-8 h-96 w-full" />
      ) : (
        <p className="mt-8 text-sm leading-7 text-muted-foreground">
          {t("schwartzEmpty")}
        </p>
      )}
    </>
  )
}

function DailyTimeline({
  entries,
  metadataStatus,
}: {
  entries: DailyTimelineEntry[]
  metadataStatus: PublicDocumentDetail["metadata_status"]
}) {
  const { t } = useI18n()
  const timeline = entries.slice().sort((left, right) => left.date.localeCompare(right.date))
  return (
    <>
      <ProfileSummaryHeader
        title={t("timelineTitle")}
        description={t("timelineDescription")}
      />
      {timeline.length ? (
        <ol className="mt-10 divide-y border-t">
          {timeline.map((entry) => (
            <li
              key={entry.date}
              className="grid gap-3 py-6 sm:grid-cols-[9rem_minmax(0,1fr)] sm:gap-8"
            >
              <time
                dateTime={entry.date}
                className="font-mono text-sm font-medium text-muted-foreground"
              >
                {entry.date}
              </time>
              <div>
                <p className="text-base leading-7 text-foreground/90">
                  {entry.summary}
                </p>
                <div className="mt-3">
                  <SummaryEvidenceList evidence={entry.evidence} />
                </div>
              </div>
            </li>
          ))}
        </ol>
      ) : metadataStatus ? (
        <Skeleton className="mt-8 h-72 w-full" />
      ) : (
        <p className="mt-8 text-sm leading-7 text-muted-foreground">
          {t("timelineEmpty")}
        </p>
      )}
    </>
  )
}

function schwartzValueLabel(
  key: string,
  t: ReturnType<typeof useI18n>["t"]
) {
  const labels = {
    self_direction: t("schwartzValueSelfDirection"),
    stimulation: t("schwartzValueStimulation"),
    hedonism: t("schwartzValueHedonism"),
    achievement: t("schwartzValueAchievement"),
    power: t("schwartzValuePower"),
    security: t("schwartzValueSecurity"),
    conformity: t("schwartzValueConformity"),
    tradition: t("schwartzValueTradition"),
    benevolence: t("schwartzValueBenevolence"),
    universalism: t("schwartzValueUniversalism"),
  }
  return labels[key as keyof typeof labels] ?? key
}

function PublicUserPage() {
  const { ownerId = "" } = useParams()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [searchParams, setSearchParams] = useSearchParams()
  const { locale, t } = useI18n()
  const requestedTab = searchParams.get("tab")
  const activeTab: ProfileTab = isProfileTab(requestedTab)
    ? requestedTab
    : "resume"
  const activeTabTitles: Record<ProfileTab, string> = {
    resume: t("experienceSummary"),
    personality: t("personalityAnalysis"),
    mbti: t("mbtiTitle"),
    schwartz: t("schwartzTitle"),
    motivations: t("motivationsTitle"),
    philosophy: t("philosophyTitle"),
    timeline: t("timelineTitle"),
    article: t("profileArticle"),
  }
  const queryLang = normalizeQueryLanguage(
    searchParams.get("lang") ?? searchParams.get("language")
  )
  const effectiveLang = queryLang ?? locale
  const { isReady, isAuthenticated, sdk } = useAuthMini()
  const profile = useQuery({
    queryKey: ["public-user-profile", ownerId, effectiveLang],
    queryFn: () =>
      request<PublicUserProfile>(
        `/api/public/users/${encodeURIComponent(ownerId)}/profile?language=${encodeURIComponent(effectiveLang)}`
      ),
    enabled: Boolean(ownerId),
    refetchInterval: (query) => {
      const document = query.state.data?.profile
      return document?.is_translation_fallback || document?.metadata_status
        ? 2_000
        : false
    },
  })
  usePageMeta({
    title: `${activeTabTitles[activeTab]} — ${t("pageTitlePersonalPage")}`,
    description: profile.data?.profile?.metadata.description,
    canonicalPath: ownerId ? `/u/${ownerId}` : undefined,
    lang: profile.data?.profile?.language ?? effectiveLang,
  })
  const me = useQuery({
    queryKey: ["me"],
    queryFn: () => request<Me>("/api/v1/me", sdk ?? undefined),
    enabled: isReady && isAuthenticated && Boolean(sdk),
    retry: retryTransientAuthQuery,
  })
  const profileDocument = useMutation({
    mutationFn: () =>
      request<DocumentDetail>(
        "/api/v1/profile-document",
        sdk ?? undefined,
        {
          method: "POST",
        }
      ),
    onSuccess: (detail) => navigate(`/documents/${detail.document.id}`),
    onError: showError,
  })
  const profileSummaries = useMutation({
    mutationFn: () =>
      request<ProfileSummaryTaskResponse>(
        `/api/v1/documents/${profile.data?.profile?.id ?? ""}/profile-summaries`,
        sdk ?? undefined,
        {
          method: "POST",
          body: JSON.stringify({ task: "all" }),
        }
      ),
    onSuccess: () => {
      toast.success(t("profileSummariesQueued"))
      void queryClient.invalidateQueries({
        queryKey: ["public-user-profile", ownerId, locale],
      })
    },
    onError: showError,
  })
  useEffect(() => {
    if (searchParams.get("tab") === activeTab) return
    const nextSearchParams = new URLSearchParams(searchParams)
    nextSearchParams.set("tab", activeTab)
    setSearchParams(nextSearchParams, { replace: true })
  }, [activeTab, searchParams, setSearchParams])

  if (profile.isPending) return <LoadingPage />
  if (profile.error || !profile.data)
    return (
      <PageError
        error={profile.error ?? new Error(t("profileNotFound"))}
        action={
          <Button variant="outline" onClick={() => navigate("/square")}>
            <ArrowLeftIcon data-icon="inline-start" />
            {t("backToSquare")}
          </Button>
        }
      />
    )

  const document = profile.data.profile
  const isOwner = me.data?.user_id === profile.data.owner_id
  return (
    <main className="mx-auto w-full max-w-6xl p-6 md:py-14">
      <Link
        to="/"
        className={buttonVariants({ variant: "ghost", size: "sm" })}
      >
        <ArrowLeftIcon data-icon="inline-start" />
        {t("backToSquare")}
      </Link>
      <header className="mt-10 flex flex-wrap items-start justify-between gap-5 border-b pb-10">
        <div>
          <h1 className="text-2xl font-semibold tracking-tight">
            {t("personalPage")}
          </h1>
          <div className="mt-3">
            <LinkitUserInfo userId={profile.data.owner_id} />
          </div>
        </div>
        {isOwner ? (
          <div className="flex flex-wrap gap-2">
            <Button
              variant="outline"
              disabled={profileDocument.isPending}
              onClick={() => profileDocument.mutate()}
            >
              {profileDocument.isPending ? (
                <LoaderCircleIcon
                  className="animate-spin"
                  data-icon="inline-start"
                />
              ) : (
                <PencilIcon data-icon="inline-start" />
              )}
              {t("editPersonalPage")}
            </Button>
            {document ? (
              <Button
                variant="ghost"
                disabled={profileSummaries.isPending}
                onClick={() => profileSummaries.mutate()}
              >
                {profileSummaries.isPending ? (
                  <LoaderCircleIcon
                    className="animate-spin"
                    data-icon="inline-start"
                  />
                ) : (
                  <RefreshCwIcon data-icon="inline-start" />
                )}
                {t("refreshProfileSummaries")}
              </Button>
            ) : null}
          </div>
        ) : null}
      </header>
      <section className="py-10" aria-labelledby="profile-activity-title">
        <div className="flex flex-wrap items-baseline justify-between gap-3">
          <div>
            <h2
              id="profile-activity-title"
              className="text-xl font-semibold tracking-tight"
            >
              {t("profileActivityTitle")}
            </h2>
            <p className="mt-1 text-sm leading-6 text-muted-foreground">
              {t("profileActivityDescription")}
            </p>
          </div>
          <span className="text-sm text-muted-foreground">
            {t("profilePublishedCount").replace(
              "{count}",
              String(profile.data.published_article_dates.length)
            )}
          </span>
        </div>
        <PublicationHeatmap dates={profile.data.published_article_dates} />
      </section>
      {document ? (
        <Tabs
          value={activeTab}
          onValueChange={(tab) => {
            const nextSearchParams = new URLSearchParams(searchParams)
            nextSearchParams.set("tab", tab)
            setSearchParams(nextSearchParams)
          }}
          className="border-t pt-10"
        >
          {document.is_translation_fallback ? (
            <Alert>
              <LanguagesIcon data-icon="inline-start" />
              <AlertTitle>{t("translationInProgressTitle")}</AlertTitle>
              <AlertDescription>{t("translationInProgress")}</AlertDescription>
            </Alert>
          ) : null}
          <TabsList
            aria-label={t("personalPage")}
            className="mt-6 h-auto w-full max-w-full justify-start overflow-x-auto p-1"
          >
            <TabsTrigger value="resume" className="shrink-0 px-3">
              {t("profileTabResume")}
            </TabsTrigger>
            <TabsTrigger value="personality" className="shrink-0 px-3">
              {t("profileTabPersonality")}
            </TabsTrigger>
            <TabsTrigger value="mbti" className="shrink-0 px-3">
              {t("profileTabMbti")}
            </TabsTrigger>
            <TabsTrigger value="schwartz" className="shrink-0 px-3">
              {t("profileTabSchwartz")}
            </TabsTrigger>
            <TabsTrigger value="motivations" className="shrink-0 px-3">
              {t("profileTabMotivations")}
            </TabsTrigger>
            <TabsTrigger value="philosophy" className="shrink-0 px-3">
              {t("profileTabPhilosophy")}
            </TabsTrigger>
            <TabsTrigger value="timeline" className="shrink-0 px-3">
              {t("profileTabTimeline")}
            </TabsTrigger>
            <TabsTrigger value="article" className="shrink-0 px-3">
              {t("profileTabArticle")}
            </TabsTrigger>
          </TabsList>
          <TabsContent value="resume" className="mt-8 max-w-[72ch]">
            <h2 className="text-3xl font-semibold tracking-tight text-balance">
              {t("experienceSummary")}
            </h2>
            <p className="mt-3 text-sm leading-6 text-muted-foreground">
              {t("experienceSummaryDescription")}
            </p>
            {document.metadata.experience_summary ? (
              <article className="mt-10">
                <Markdown content={document.metadata.experience_summary} />
              </article>
            ) : document.metadata_status ? (
              <Skeleton className="mt-8 h-48 w-full" />
            ) : (
              <p className="mt-8 text-sm leading-7 text-muted-foreground">
                {t("experienceSummaryEmpty")}
              </p>
            )}
          </TabsContent>
          <TabsContent value="personality" className="mt-8 max-w-[72ch]">
            <h2
              id="personality-analysis-title"
              className="text-3xl font-semibold tracking-tight text-balance"
            >
              {t("personalityAnalysis")}
            </h2>
            <p className="mt-3 text-sm leading-6 text-muted-foreground">
              {t("personalityAnalysisDescription")}
            </p>
            {document.metadata.personality_analysis ? (
              <article className="mt-10">
                <Markdown content={document.metadata.personality_analysis} />
              </article>
            ) : document.metadata_status ? (
              <Skeleton className="mt-8 h-64 w-full" />
            ) : (
              <p className="mt-8 text-sm leading-7 text-muted-foreground">
                {t("personalityAnalysisEmpty")}
              </p>
            )}
          </TabsContent>
          <TabsContent value="mbti" className="mt-8 max-w-5xl">
            <MbtiSummary
              analysis={document.metadata.mbti_analysis}
              metadataStatus={document.metadata_status}
            />
          </TabsContent>
          <TabsContent value="schwartz" className="mt-8 max-w-5xl">
            <SchwartzSummary
              values={document.metadata.schwartz_values}
              metadataStatus={document.metadata_status}
            />
          </TabsContent>
          <TabsContent value="motivations" className="mt-8 max-w-[72ch]">
            <ProfileSummaryHeader
              title={t("motivationsTitle")}
              description={t("motivationsDescription")}
            />
            {document.metadata.unconscious_motivations ? (
              <SummaryMarkdown content={document.metadata.unconscious_motivations} />
            ) : document.metadata_status ? (
              <Skeleton className="mt-8 h-64 w-full" />
            ) : (
              <p className="mt-8 text-sm leading-7 text-muted-foreground">
                {t("motivationsEmpty")}
              </p>
            )}
          </TabsContent>
          <TabsContent value="philosophy" className="mt-8 max-w-[72ch]">
            <ProfileSummaryHeader
              title={t("philosophyTitle")}
              description={t("philosophyDescription")}
            />
            {document.metadata.philosophical_references ? (
              <SummaryMarkdown content={document.metadata.philosophical_references} />
            ) : document.metadata_status ? (
              <Skeleton className="mt-8 h-64 w-full" />
            ) : (
              <p className="mt-8 text-sm leading-7 text-muted-foreground">
                {t("philosophyEmpty")}
              </p>
            )}
          </TabsContent>
          <TabsContent value="timeline" className="mt-8 max-w-5xl">
            <DailyTimeline
              entries={document.metadata.daily_timeline}
              metadataStatus={document.metadata_status}
            />
          </TabsContent>
          <TabsContent value="article" className="mt-8 max-w-[72ch]">
            <div className="flex flex-wrap items-start justify-between gap-4">
              <div>
                <p className="text-sm font-medium text-muted-foreground">
                  {t("profileArticle")}
                </p>
                <h2
                  id="profile-article-title"
                  className="mt-2 text-3xl font-semibold tracking-tight text-balance"
                >
                  {document.title}
                </h2>
              </div>
              <Badge variant="outline">{document.language}</Badge>
            </div>
            <p className="mt-3 text-sm text-muted-foreground">
              {t("publishedOn").replace(
                "{date}",
                formatDateTime(document.published_at, locale)
              )}
            </p>
            <article className="mt-10 max-w-[72ch]">
              <Markdown content={document.content} />
            </article>
          </TabsContent>
        </Tabs>
      ) : (
        <Empty className="min-h-72 border-t">
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <UserRoundIcon />
            </EmptyMedia>
            <EmptyTitle>{t("profileArticleUnavailableTitle")}</EmptyTitle>
            <EmptyDescription>
              {t("profileArticleUnavailableDescription")}
            </EmptyDescription>
          </EmptyHeader>
        </Empty>
      )}
    </main>
  )
}

function PublicationHeatmap({ dates }: { dates: number[] }) {
  const { locale, t } = useI18n()
  const today = startOfDay(new Date())
  const firstDay = new Date(today)
  firstDay.setDate(today.getDate() - 363)
  const counts = new Map<string, number>()
  for (const timestamp of dates) {
    const key = calendarDayKey(new Date(timestamp * 1_000))
    counts.set(key, (counts.get(key) ?? 0) + 1)
  }
  const days = Array.from({ length: 364 }, (_, index) => {
    const day = new Date(firstDay)
    day.setDate(firstDay.getDate() + index)
    return day
  })

  return (
    <div className="mt-5 overflow-x-auto pb-1">
      <div
        className="grid w-max grid-flow-col grid-rows-7 gap-1"
        role="img"
        aria-label={t("profileActivityTitle")}
      >
        {days.map((day) => {
          const count = counts.get(calendarDayKey(day)) ?? 0
          const label = t("profileActivityDay")
            .replace("{date}", formatDate(day.getTime() / 1_000, locale))
            .replace("{count}", String(count))
          return (
            <span
              key={calendarDayKey(day)}
              title={label}
              aria-label={label}
              className={publicationActivityClass(count)}
            />
          )
        })}
      </div>
      <div className="mt-3 flex items-center gap-1.5 text-xs text-muted-foreground">
        <span>{t("profileActivityLess")}</span>
        {[0, 1, 2, 3].map((level) => (
          <span key={level} className={publicationActivityClass(level)} />
        ))}
        <span>{t("profileActivityMore")}</span>
      </div>
    </div>
  )
}

function startOfDay(value: Date): Date {
  const date = new Date(value)
  date.setHours(0, 0, 0, 0)
  return date
}

function calendarDayKey(value: Date): string {
  const year = value.getFullYear()
  const month = String(value.getMonth() + 1).padStart(2, "0")
  const day = String(value.getDate()).padStart(2, "0")
  return `${year}-${month}-${day}`
}

function publicationActivityClass(count: number): string {
  if (count === 0) return "size-3 rounded-sm bg-muted"
  if (count === 1) return "size-3 rounded-sm bg-primary/25"
  if (count === 2) return "size-3 rounded-sm bg-primary/55"
  return "size-3 rounded-sm bg-primary"
}

function SetupPage({ auth, onDone }: { auth: AuthSdk; onDone: () => void }) {
  const { t } = useI18n()
  const setup = useMutation({
    mutationFn: () => request<Me>("/api/v1/setup", auth, { method: "POST" }),
    onSuccess: () => {
      toast.success(t("rootConfigured"))
      onDone()
    },
    onError: showError,
  })
  return (
    <main className="grid min-h-svh place-items-center p-4">
      <Card className="w-full max-w-md">
        <CardHeader>
          <CardTitle>{t("initializeTitle")}</CardTitle>
          <CardDescription>{t("initializeDescription")}</CardDescription>
        </CardHeader>
        <CardContent>
          <Button disabled={setup.isPending} onClick={() => setup.mutate()}>
            {setup.isPending ? (
              <LoaderCircleIcon
                className="animate-spin"
                data-icon="inline-start"
              />
            ) : (
              <ShieldCheckIcon data-icon="inline-start" />
            )}
            {t("becomeRoot")}
          </Button>
        </CardContent>
      </Card>
    </main>
  )
}

function ApiKeysPage({ auth }: { auth: AuthSdk }) {
  const { locale, t } = useI18n()
  const queryClient = useQueryClient()
  const [createOpen, setCreateOpen] = useState(false)
  const [label, setLabel] = useState("")
  const [created, setCreated] = useState<CreatedApiKey | null>(null)
  const [revoking, setRevoking] = useState<ApiKey | null>(null)
  const keys = useQuery({
    queryKey: ["api-keys"],
    queryFn: () => request<ApiKey[]>("/api/v1/api-keys", auth),
  })
  const create = useMutation({
    mutationFn: () =>
      request<CreatedApiKey>("/api/v1/api-keys", auth, {
        method: "POST",
        body: JSON.stringify({ label: label.trim() }),
      }),
    onSuccess: (key) => {
      setCreated(key)
      setLabel("")
      void queryClient.invalidateQueries({ queryKey: ["api-keys"] })
    },
    onError: showError,
  })
  const revoke = useMutation({
    mutationFn: (id: string) =>
      request<void>(`/api/v1/api-keys/${encodeURIComponent(id)}`, auth, {
        method: "DELETE",
      }),
    onSuccess: () => {
      toast.success(t("apiKeyRevoked"))
      void queryClient.invalidateQueries({ queryKey: ["api-keys"] })
    },
    onError: showError,
  })

  return (
    <main className="mx-auto flex w-full max-w-6xl flex-col gap-8 p-4 md:p-6">
      <section className="flex flex-wrap items-end justify-between gap-4">
        <div className="max-w-2xl">
          <h1 className="text-2xl font-semibold tracking-tight text-balance">
            {t("apiKeysTitle")}
          </h1>
          <p className="mt-2 text-sm leading-6 text-muted-foreground">
            {t("apiKeysDescription")}
          </p>
        </div>
        <Button
          onClick={() => {
            setCreated(null)
            setLabel("")
            setCreateOpen(true)
          }}
        >
          <PlusIcon data-icon="inline-start" />
          {t("createApiKey")}
        </Button>
      </section>
      {keys.isPending ? (
        <PageSkeleton />
      ) : keys.error ? (
        <PageError error={keys.error} />
      ) : (keys.data ?? []).length === 0 ? (
        <Empty className="min-h-60">
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <KeyRoundIcon />
            </EmptyMedia>
            <EmptyTitle>{t("apiKeysEmpty")}</EmptyTitle>
          </EmptyHeader>
        </Empty>
      ) : (
        <Card>
          <CardContent className="divide-y">
            {(keys.data ?? []).map((key) => (
              <div
                key={key.id}
                className="flex flex-wrap items-center justify-between gap-3 py-4 first:pt-0 last:pb-0"
              >
                <div className="min-w-0">
                  <p className="truncate text-sm font-medium">{key.label}</p>
                  <p className="mt-0.5 font-mono text-xs text-muted-foreground">
                    {key.prefix}…
                  </p>
                  <p className="mt-1 text-xs text-muted-foreground">
                    {t("apiKeyCreatedAt").replace(
                      "{date}",
                      formatDate(key.created_at, locale)
                    )}
                    {" · "}
                    {key.last_used_at
                      ? t("apiKeyLastUsed").replace(
                          "{date}",
                          formatDate(key.last_used_at, locale)
                        )
                      : t("apiKeyNeverUsed")}
                  </p>
                </div>
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => setRevoking(key)}
                >
                  {t("apiKeyRevoke")}
                </Button>
              </div>
            ))}
          </CardContent>
        </Card>
      )}

      <Dialog
        open={createOpen}
        onOpenChange={(open) => {
          setCreateOpen(open)
          if (!open) {
            setCreated(null)
            setLabel("")
          }
        }}
      >
        <DialogContent>
          {created ? (
            <>
              <DialogHeader>
                <DialogTitle>{t("apiKeySecretTitle")}</DialogTitle>
                <DialogDescription>
                  {t("apiKeySecretDescription")}
                </DialogDescription>
              </DialogHeader>
              <div className="rounded-md border bg-muted/40 p-3">
                <code className="break-all font-mono text-sm">
                  {created.secret}
                </code>
              </div>
              <DialogFooter>
                <Button
                  variant="outline"
                  onClick={() => {
                    void navigator.clipboard
                      .writeText(created.secret)
                      .then(() => toast.success(t("apiKeyCopied")))
                      .catch(showError)
                  }}
                >
                  <CopyIcon data-icon="inline-start" />
                  {t("apiKeyCopy")}
                </Button>
                <Button onClick={() => setCreateOpen(false)}>
                  {t("close")}
                </Button>
              </DialogFooter>
            </>
          ) : (
            <form
              onSubmit={(event) => {
                event.preventDefault()
                if (label.trim() && !create.isPending) create.mutate()
              }}
            >
              <DialogHeader>
                <DialogTitle>{t("apiKeyCreateTitle")}</DialogTitle>
                <DialogDescription>
                  {t("apiKeyCreateDescription")}
                </DialogDescription>
              </DialogHeader>
              <Field className="py-2">
                <FieldLabel htmlFor="api-key-label">
                  {t("apiKeyLabel")}
                </FieldLabel>
                <Input
                  id="api-key-label"
                  value={label}
                  onChange={(event) => setLabel(event.target.value)}
                  placeholder={t("apiKeyLabelPlaceholder")}
                  autoFocus
                />
              </Field>
              <DialogFooter>
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => setCreateOpen(false)}
                >
                  {t("cancel")}
                </Button>
                <Button disabled={!label.trim() || create.isPending}>
                  {create.isPending ? (
                    <LoaderCircleIcon
                      className="animate-spin"
                      data-icon="inline-start"
                    />
                  ) : null}
                  {t("createApiKey")}
                </Button>
              </DialogFooter>
            </form>
          )}
        </DialogContent>
      </Dialog>

      <Dialog
        open={revoking !== null}
        onOpenChange={(open) => {
          if (!open) setRevoking(null)
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t("apiKeyRevokeTitle")}</DialogTitle>
            <DialogDescription>
              {t("apiKeyRevokeDescription")}
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setRevoking(null)}>
              {t("cancel")}
            </Button>
            <Button
              variant="destructive"
              disabled={revoke.isPending}
              onClick={() => {
                if (revoking) {
                  revoke.mutate(revoking.id, {
                    onSuccess: () => setRevoking(null),
                  })
                }
              }}
            >
              {revoke.isPending ? (
                <LoaderCircleIcon
                  className="animate-spin"
                  data-icon="inline-start"
                />
              ) : null}
              {t("apiKeyRevokeConfirm")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </main>
  )
}

const CYBION_SCOPE_META: Record<
  CybionThreadTokenScope,
  {
    titleKey:
      | "cybionScopeDocumentsReadTitle"
      | "cybionScopeDocumentsWriteTitle"
      | "cybionScopeDocumentsPublishTitle"
      | "cybionScopeMediaWriteTitle"
      | "cybionScopeCommentsWriteTitle"
    descriptionKey:
      | "cybionScopeDocumentsReadDescription"
      | "cybionScopeDocumentsWriteDescription"
      | "cybionScopeDocumentsPublishDescription"
      | "cybionScopeMediaWriteDescription"
      | "cybionScopeCommentsWriteDescription"
  }
> = {
  "documents:read": {
    titleKey: "cybionScopeDocumentsReadTitle",
    descriptionKey: "cybionScopeDocumentsReadDescription",
  },
  "documents:write": {
    titleKey: "cybionScopeDocumentsWriteTitle",
    descriptionKey: "cybionScopeDocumentsWriteDescription",
  },
  "documents:publish": {
    titleKey: "cybionScopeDocumentsPublishTitle",
    descriptionKey: "cybionScopeDocumentsPublishDescription",
  },
  "media:write": {
    titleKey: "cybionScopeMediaWriteTitle",
    descriptionKey: "cybionScopeMediaWriteDescription",
  },
  "comments:write": {
    titleKey: "cybionScopeCommentsWriteTitle",
    descriptionKey: "cybionScopeCommentsWriteDescription",
  },
}

function sameScopeSet(
  a: readonly CybionThreadTokenScope[],
  b: readonly CybionThreadTokenScope[]
) {
  if (a.length !== b.length) return false
  const set = new Set(a)
  return b.every((scope) => set.has(scope))
}

function CybionSettingsPage({ auth }: { auth: AuthSdk }) {
  const { locale, t } = useI18n()
  const queryClient = useQueryClient()
  const settings = useQuery({
    queryKey: ["cybion-thread-token-settings"],
    queryFn: () =>
      request<CybionThreadTokenSettings>(
        "/api/v1/settings/cybion-thread-token",
        auth
      ),
  })
  const [draftScopes, setDraftScopes] = useState<
    CybionThreadTokenScope[] | null
  >(null)

  const savedScopes = settings.data?.scopes ?? []
  const availableScopes = settings.data?.available_scopes ?? []
  const activeScopes = draftScopes ?? savedScopes
  const isDirty =
    draftScopes !== null && !sameScopeSet(draftScopes, savedScopes)

  const save = useMutation({
    mutationFn: (scopes: CybionThreadTokenScope[]) =>
      request<CybionThreadTokenSettings>(
        "/api/v1/settings/cybion-thread-token",
        auth,
        {
          method: "PUT",
          body: JSON.stringify({ scopes }),
        }
      ),
    onSuccess: (updated) => {
      queryClient.setQueryData(["cybion-thread-token-settings"], updated)
      setDraftScopes(null)
      toast.success(t("cybionSaved"))
    },
    onError: showError,
  })

  const toggleScope = (scope: CybionThreadTokenScope, checked: boolean) => {
    const next = new Set(activeScopes)
    if (checked) {
      next.add(scope)
    } else {
      next.delete(scope)
    }
    setDraftScopes(availableScopes.filter((item) => next.has(item)))
  }

  return (
    <main className="mx-auto flex w-full max-w-6xl flex-col gap-8 p-4 md:p-6">
      <section className="flex flex-wrap items-end justify-between gap-4">
        <div className="max-w-2xl">
          <div className="flex flex-wrap items-center gap-2.5">
            <h1 className="text-2xl font-semibold tracking-tight text-balance">
              {t("cybionTitle")}
            </h1>
            {settings.data ? (
              <Badge variant={activeScopes.length > 0 ? "default" : "outline"}>
                {activeScopes.length > 0
                  ? t("cybionEnabledCount")
                      .replace("{count}", String(activeScopes.length))
                      .replace("{total}", String(availableScopes.length))
                  : t("cybionAllDisabled")}
              </Badge>
            ) : null}
          </div>
          <p className="mt-2 text-sm leading-6 text-muted-foreground">
            {t("cybionDescription")}
          </p>
        </div>
        {settings.data ? (
          <Button
            disabled={!isDirty || save.isPending}
            onClick={() => save.mutate(activeScopes)}
          >
            {save.isPending ? (
              <LoaderCircleIcon
                className="animate-spin"
                data-icon="inline-start"
              />
            ) : (
              <SaveIcon data-icon="inline-start" />
            )}
            {t("cybionSave")}
          </Button>
        ) : null}
      </section>

      {settings.isPending ? (
        <PageSkeleton />
      ) : settings.error ? (
        <PageError error={settings.error} />
      ) : settings.data ? (
        <>
          <Card>
            <CardHeader className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
              <div className="space-y-1">
                <CardTitle>{t("cybionScopesTitle")}</CardTitle>
                <CardDescription>
                  {t("cybionScopesDescription")}
                </CardDescription>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={
                    save.isPending ||
                    activeScopes.length === availableScopes.length
                  }
                  onClick={() => setDraftScopes([...availableScopes])}
                >
                  {t("cybionEnableAll")}
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={save.isPending || activeScopes.length === 0}
                  onClick={() => setDraftScopes([])}
                >
                  {t("cybionDisableAll")}
                </Button>
              </div>
            </CardHeader>
            <CardContent className="divide-y">
              {availableScopes.map((scope) => {
                const meta = CYBION_SCOPE_META[scope]
                const checked = activeScopes.includes(scope)
                const switchId = `cybion-scope-${scope.replace(":", "-")}`
                return (
                  <div
                    key={scope}
                    className="flex items-center justify-between gap-4 py-4 first:pt-0 last:pb-0"
                  >
                    <label
                      htmlFor={switchId}
                      className="min-w-0 flex-1 cursor-pointer space-y-1"
                    >
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-sm font-medium">
                          {t(meta.titleKey)}
                        </span>
                        <Badge
                          variant="secondary"
                          className="font-mono text-[11px] font-normal"
                        >
                          {scope}
                        </Badge>
                      </div>
                      <p className="text-xs leading-5 text-muted-foreground">
                        {t(meta.descriptionKey)}
                      </p>
                    </label>
                    <div className="shrink-0">
                      <Switch
                        id={switchId}
                        checked={checked}
                        disabled={save.isPending}
                        aria-label={t(meta.titleKey)}
                        onCheckedChange={(next) => toggleScope(scope, next)}
                      />
                    </div>
                  </div>
                )
              })}
            </CardContent>
            {settings.data.updated_at ? (
              <div className="border-t px-6 pt-4 text-xs text-muted-foreground">
                {t("cybionUpdatedAt").replace(
                  "{date}",
                  formatDate(settings.data.updated_at, locale)
                )}
              </div>
            ) : null}
          </Card>

          <Card>
            <CardHeader>
              <CardTitle>{t("cybionGuideTitle")}</CardTitle>
              <CardDescription>{t("cybionGuideDescription")}</CardDescription>
            </CardHeader>
            <CardContent className="space-y-4">
              <div className="grid gap-4 sm:grid-cols-2">
                <div className="space-y-1">
                  <p className="text-xs font-medium text-muted-foreground">
                    {t("cybionIssuerLabel")}
                  </p>
                  <p className="break-all font-mono text-xs">
                    {settings.data.issuer}
                  </p>
                </div>
                <div className="space-y-1">
                  <p className="text-xs font-medium text-muted-foreground">
                    {t("cybionGuideUrlLabel")}
                  </p>
                  <p className="break-all font-mono text-xs">
                    {settings.data.agent_guide_url}
                  </p>
                </div>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <a
                  href={settings.data.agent_guide_url}
                  target="_blank"
                  rel="noreferrer"
                  className={buttonVariants({ variant: "outline", size: "sm" })}
                >
                  <ExternalLinkIcon data-icon="inline-start" />
                  {t("cybionOpenGuide")}
                </a>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => {
                    void navigator.clipboard
                      .writeText(settings.data.agent_guide_url)
                      .then(() => toast.success(t("cybionUrlCopied")))
                      .catch(showError)
                  }}
                >
                  <CopyIcon data-icon="inline-start" />
                  {t("cybionCopyUrl")}
                </Button>
              </div>
            </CardContent>
          </Card>
        </>
      ) : null}
    </main>
  )
}

function PerformancePage({ auth }: { auth: AuthSdk }) {
  const { t } = useI18n()
  const performance = useQuery({
    queryKey: ["admin-performance"],
    queryFn: () => request<RoutePerformance>("/api/v1/admin/performance", auth),
  })

  return (
    <main className="mx-auto flex w-full max-w-6xl flex-col gap-8 p-4 md:p-6">
      <section className="max-w-2xl">
        <h1 className="text-2xl font-semibold tracking-tight text-balance">
          {t("pageTitlePerformance")}
        </h1>
        <p className="mt-2 text-sm leading-6 text-muted-foreground">
          {t("performanceDescription")}
        </p>
        <Button
          className="mt-4"
          disabled={performance.isFetching}
          onClick={() => void performance.refetch()}
          variant="outline"
        >
          {t("performanceLoad")}
        </Button>
      </section>
      {performance.isPending ? (
        <Skeleton className="h-64 rounded-lg" />
      ) : performance.error ? (
        <PageError error={performance.error} />
      ) : !performance.data || performance.data.routes.length === 0 ? (
        <p className="text-sm text-muted-foreground">{t("performanceEmpty")}</p>
      ) : (
        <Card className="shadow-none">
          <CardContent className="overflow-x-auto p-0">
            <table className="w-full text-sm">
              <thead className="text-left text-xs text-muted-foreground">
                <tr className="border-b">
                  <th className="px-4 py-3 font-medium">Route</th>
                  <th className="px-4 py-3 text-right font-medium">{t("performanceRequests")}</th>
                  <th className="px-4 py-3 text-right font-medium">{t("performanceAverage")}</th>
                  <th className="px-4 py-3 text-right font-medium">{t("performanceP50")}</th>
                  <th className="px-4 py-3 text-right font-medium">{t("performanceP95")}</th>
                  <th className="px-4 py-3 text-right font-medium">{t("performanceErrors")}</th>
                </tr>
              </thead>
              <tbody>
                {performance.data.routes.map((row) => (
                  <tr key={row.route} className="border-b last:border-0">
                    <td className="px-4 py-3 font-mono text-xs">{row.route}</td>
                    <td className="px-4 py-3 text-right tabular-nums">{row.requests}</td>
                    <td className="px-4 py-3 text-right tabular-nums">{row.avg_ms.toFixed(0)} ms</td>
                    <td className="px-4 py-3 text-right tabular-nums">{row.p50_ms.toFixed(0)} ms</td>
                    <td className="px-4 py-3 text-right tabular-nums">{row.p95_ms.toFixed(0)} ms</td>
                    <td className="px-4 py-3 text-right tabular-nums">{row.errors}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </CardContent>
        </Card>
      )}
    </main>
  )
}

type RoutePerformance = {
  window_seconds: number
  routes: {
    route: string
    requests: number
    avg_ms: number
    p50_ms: number
    p95_ms: number
    errors: number
  }[]
}

const NORM_API_BASE_URL = "https://norm.ntnl.io/v1"
const DEFAULT_NORM_TEXT_MODEL = "deepseek-v4.1-flash"
const DEFAULT_NORM_IMAGE_MODEL = "gpt-image-1.5"
const INHERIT_TASK_MODEL = "__inherit__"

type AiTaskKey = keyof AiTaskModels

function mergeModelOptions(
  models: string[] | undefined,
  ...extras: Array<string | undefined>
): string[] {
  const seen = new Set<string>()
  const merged: string[] = []
  for (const item of [...(models ?? []), ...extras]) {
    const trimmed = item?.trim()
    if (!trimmed || seen.has(trimmed)) continue
    seen.add(trimmed)
    merged.push(trimmed)
  }
  return merged
}

function normalizeTaskModels(taskModels: AiTaskModels): AiTaskModels {
  const normalized: AiTaskModels = {}
  const keys: AiTaskKey[] = [
    "metadata",
    "translate",
    "polish",
    "detect_language",
    "profile_summary",
  ]
  for (const key of keys) {
    const value = taskModels[key]?.trim()
    if (value) normalized[key] = value
  }
  return normalized
}

export function AiSettingsView({
  configuration,
  normModels,
  normModelsPending,
  normModelsFetching,
  normModelsError,
  onRefreshModels,
  model,
  imageModel,
  taskModels,
  apiKey,
  onModelChange,
  onImageModelChange,
  onTaskModelChange,
  onApiKeyChange,
  busy,
  saving,
  testing,
  clearing,
  canTest,
  onSave,
  onTest,
  onClearToken,
}: {
  configuration: AiConfiguration | undefined
  normModels: NormModelList | undefined
  normModelsPending: boolean
  normModelsFetching: boolean
  normModelsError: boolean
  onRefreshModels: () => void
  model: string | undefined
  imageModel: string | undefined
  taskModels: AiTaskModels | undefined
  apiKey: string
  onModelChange: (value: string) => void
  onImageModelChange: (value: string) => void
  onTaskModelChange: (task: AiTaskKey, value: string | undefined) => void
  onApiKeyChange: (value: string) => void
  busy: boolean
  saving: boolean
  testing: boolean
  clearing: boolean
  canTest: boolean
  onSave: () => void
  onTest: () => void
  onClearToken: () => void
}) {
  const { t } = useI18n()
  const activeTextModel =
    model ?? configuration?.model ?? DEFAULT_NORM_TEXT_MODEL
  const activeImageModel =
    imageModel ?? configuration?.image_model ?? DEFAULT_NORM_IMAGE_MODEL
  const activeTaskModels = taskModels ?? configuration?.task_models ?? {}

  const textModelOptions = mergeModelOptions(
    normModels?.text_models,
    activeTextModel,
    DEFAULT_NORM_TEXT_MODEL,
    activeTaskModels.metadata,
    activeTaskModels.translate,
    activeTaskModels.polish,
    activeTaskModels.detect_language,
    activeTaskModels.profile_summary
  )
  const imageModelOptions = mergeModelOptions(
    normModels?.image_models,
    activeImageModel,
    DEFAULT_NORM_IMAGE_MODEL
  )

  const scenarios: {
    key: AiTaskKey
    label: string
    description: string
  }[] = [
    {
      key: "metadata",
      label: t("aiTaskMetadataLabel"),
      description: t("aiTaskMetadataDescription"),
    },
    {
      key: "translate",
      label: t("aiTaskTranslateLabel"),
      description: t("aiTaskTranslateDescription"),
    },
    {
      key: "polish",
      label: t("aiTaskPolishLabel"),
      description: t("aiTaskPolishDescription"),
    },
    {
      key: "detect_language",
      label: t("aiTaskDetectLanguageLabel"),
      description: t("aiTaskDetectLanguageDescription"),
    },
    {
      key: "profile_summary",
      label: t("aiTaskProfileSummaryLabel"),
      description: t("aiTaskProfileSummaryDescription"),
    },
  ]

  const modelSourceLabel = normModelsPending
    ? t("normModelsLoading")
    : normModels?.source === "token"
      ? t("normModelsSourceToken")
      : t("normModelsSourceMarket")

  return (
    <main className="mx-auto flex w-full max-w-3xl flex-col gap-6 p-4 md:p-6">
      <section className="max-w-2xl">
        <h1 className="text-2xl font-semibold tracking-tight text-balance">
          {t("pageTitleAiSettings")}
        </h1>
        <p className="mt-2 text-sm leading-6 text-muted-foreground">
          {t("aiSettingsDescription")}
        </p>
      </section>

      <Card>
        <CardHeader>
          <div className="flex items-start justify-between gap-3">
            <div>
              <CardTitle>{t("normRouting")}</CardTitle>
              <CardDescription className="mt-1">
                {t("normRoutingDescription")}
              </CardDescription>
            </div>
            <Badge
              variant={configuration?.configured ? "secondary" : "outline"}
            >
              {configuration?.configured ? t("configured") : t("needsKey")}
            </Badge>
          </div>
        </CardHeader>
        <CardContent>
          <FieldGroup>
            <Field>
              <FieldLabel>{t("normEndpoint")}</FieldLabel>
              <div className="flex h-9 items-center rounded-md border bg-muted/40 px-3 font-mono text-sm text-muted-foreground">
                {NORM_API_BASE_URL}
              </div>
            </Field>
            <Field>
              <FieldLabel htmlFor="ai-api-key">{t("apiKey")}</FieldLabel>
              <Input
                id="ai-api-key"
                type="password"
                value={apiKey}
                placeholder={t("apiKeyPlaceholder")}
                onChange={(event) => onApiKeyChange(event.target.value)}
              />
              <FieldDescription>{t("apiKeyDescription")}</FieldDescription>
            </Field>

            <Separator />

            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Badge variant="outline" className="gap-1.5 font-normal">
                  {(normModelsPending || normModelsFetching) && (
                    <LoaderCircleIcon className="size-3 animate-spin" />
                  )}
                  {modelSourceLabel}
                </Badge>
              </div>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={normModelsFetching}
                onClick={onRefreshModels}
              >
                <RefreshCwIcon
                  className={cn(normModelsFetching && "animate-spin")}
                  data-icon="inline-start"
                />
                {t("normModelsRefresh")}
              </Button>
            </div>

            {normModelsError && (
              <Alert variant="destructive">
                <AlertDescription>{t("normModelsLoadFailed")}</AlertDescription>
              </Alert>
            )}

            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <Field>
                <FieldLabel htmlFor="ai-model">{t("model")}</FieldLabel>
                <Select
                  value={activeTextModel}
                  disabled={busy}
                  onValueChange={(value) => {
                    if (value) onModelChange(value)
                  }}
                >
                  <SelectTrigger
                    id="ai-model"
                    className="h-9 w-full font-mono text-xs sm:text-sm"
                  >
                    <SelectValue className="truncate">{activeTextModel}</SelectValue>
                  </SelectTrigger>
                  <SelectContent
                    alignItemWithTrigger={false}
                    className="max-h-72 p-1"
                  >
                    {textModelOptions.map((item) => (
                      <SelectItem
                        key={item}
                        value={item}
                        className="font-mono text-xs sm:text-sm"
                      >
                        {item}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <FieldDescription>{t("textModelDescription")}</FieldDescription>
              </Field>

              <Field>
                <FieldLabel htmlFor="ai-image-model">
                  {t("imageModel")}
                </FieldLabel>
                <Select
                  value={activeImageModel}
                  disabled={busy}
                  onValueChange={(value) => {
                    if (value) onImageModelChange(value)
                  }}
                >
                  <SelectTrigger
                    id="ai-image-model"
                    className="h-9 w-full font-mono text-xs sm:text-sm"
                  >
                    <SelectValue className="truncate">{activeImageModel}</SelectValue>
                  </SelectTrigger>
                  <SelectContent
                    alignItemWithTrigger={false}
                    className="max-h-72 p-1"
                  >
                    {imageModelOptions.map((item) => (
                      <SelectItem
                        key={item}
                        value={item}
                        className="font-mono text-xs sm:text-sm"
                      >
                        {item}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <FieldDescription>
                  {t("imageModelDescription")}
                </FieldDescription>
              </Field>
            </div>
          </FieldGroup>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t("aiTaskModelsTitle")}</CardTitle>
          <CardDescription>{t("aiTaskModelsDescription")}</CardDescription>
        </CardHeader>
        <CardContent>
          <div className="divide-y divide-border">
            {scenarios.map((scenario) => {
              const override = activeTaskModels[scenario.key]?.trim()
              const selectValue = override || INHERIT_TASK_MODEL
              return (
                <div
                  key={scenario.key}
                  className="flex flex-col gap-2 py-3.5 first:pt-0 last:pb-0 sm:flex-row sm:items-center sm:justify-between sm:gap-4"
                >
                  <div className="min-w-0 flex-1">
                    <label
                      htmlFor={`ai-task-${scenario.key}`}
                      className="text-sm font-medium leading-5 text-foreground"
                    >
                      {scenario.label}
                    </label>
                    <p className="mt-0.5 text-xs leading-5 text-muted-foreground">
                      {scenario.description}
                    </p>
                  </div>
                  <div className="w-full sm:w-72 sm:shrink-0">
                    <Select
                      value={selectValue}
                      disabled={busy}
                      onValueChange={(value) => {
                        if (!value || value === INHERIT_TASK_MODEL) {
                          onTaskModelChange(scenario.key, undefined)
                        } else {
                          onTaskModelChange(scenario.key, value)
                        }
                      }}
                    >
                      <SelectTrigger
                        id={`ai-task-${scenario.key}`}
                        className={cn(
                          "h-9 w-full",
                          override
                            ? "font-mono text-xs sm:text-sm"
                            : "text-muted-foreground"
                        )}
                      >
                        <SelectValue className="truncate">
                          {override || t("aiTaskFollowGeneral")}
                        </SelectValue>
                      </SelectTrigger>
                      <SelectContent
                        alignItemWithTrigger={false}
                        className="max-h-72 p-1"
                      >
                        <SelectItem value={INHERIT_TASK_MODEL}>
                          {t("aiTaskFollowGeneral")}
                        </SelectItem>
                        {textModelOptions.map((item) => (
                          <SelectItem
                            key={item}
                            value={item}
                            className="font-mono text-xs sm:text-sm"
                          >
                            {item}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>
                </div>
              )
            })}
          </div>
        </CardContent>
      </Card>

      <div className="flex flex-wrap items-center gap-2">
        <Button disabled={busy} onClick={onSave}>
          {saving ? (
            <LoaderCircleIcon
              className="animate-spin"
              data-icon="inline-start"
            />
          ) : (
            <SaveIcon data-icon="inline-start" />
          )}
          {t("saveAiConfiguration")}
        </Button>
        <Button
          variant="outline"
          disabled={busy || !canTest}
          onClick={onTest}
        >
          {testing && (
            <LoaderCircleIcon
              className="animate-spin"
              data-icon="inline-start"
            />
          )}
          {t("testAiConfiguration")}
        </Button>
        {configuration?.configured && (
          <Button variant="outline" disabled={busy} onClick={onClearToken}>
            {clearing ? (
              <LoaderCircleIcon
                className="animate-spin"
                data-icon="inline-start"
              />
            ) : (
              <Trash2Icon data-icon="inline-start" />
            )}
            {t("clearAiToken")}
          </Button>
        )}
      </div>
    </main>
  )
}

function AiSettingsPage({ auth }: { auth: AuthSdk }) {
  const { t } = useI18n()
  const queryClient = useQueryClient()
  const aiConfiguration = useQuery({
    queryKey: ["settings-ai"],
    queryFn: () => request<AiConfiguration>("/api/v1/settings/ai", auth),
  })
  const normModels = useQuery({
    queryKey: ["settings-ai-models"],
    queryFn: () => request<NormModelList>("/api/v1/settings/ai/models", auth),
    staleTime: 60_000,
    retry: 1,
  })
  const [model, setModel] = useState<string>()
  const [imageModel, setImageModel] = useState<string>()
  const [taskModels, setTaskModels] = useState<AiTaskModels>()
  const [apiKey, setApiKey] = useState("")

  const currentModel = model ?? aiConfiguration.data?.model ?? ""
  const currentImageModel =
    imageModel ?? aiConfiguration.data?.image_model ?? ""
  const currentTaskModels = normalizeTaskModels(
    taskModels ?? aiConfiguration.data?.task_models ?? {}
  )

  const update = useMutation({
    mutationFn: () =>
      request<AiConfiguration>("/api/v1/settings/ai", auth, {
        method: "PUT",
        body: JSON.stringify({
          model: currentModel,
          image_model: currentImageModel,
          task_models: currentTaskModels,
          api_key: apiKey.trim() || undefined,
        }),
      }),
    onSuccess: (configuration) => {
      setApiKey("")
      setModel(configuration.model)
      setImageModel(configuration.image_model)
      setTaskModels(configuration.task_models ?? {})
      queryClient.setQueryData(["settings-ai"], configuration)
      void queryClient.invalidateQueries({ queryKey: ["settings-ai"] })
      void queryClient.invalidateQueries({ queryKey: ["settings-ai-models"] })
      toast.success(t("aiConfigurationSaved"))
    },
    onError: showError,
  })
  const clearToken = useMutation({
    mutationFn: () =>
      request<AiConfiguration>("/api/v1/settings/ai", auth, {
        method: "PUT",
        body: JSON.stringify({
          model: currentModel,
          image_model: currentImageModel,
          task_models: currentTaskModels,
          clear_api_key: true,
        }),
      }),
    onSuccess: (configuration) => {
      setApiKey("")
      setTaskModels(configuration.task_models ?? {})
      queryClient.setQueryData(["settings-ai"], configuration)
      void queryClient.invalidateQueries({ queryKey: ["settings-ai"] })
      void queryClient.invalidateQueries({ queryKey: ["settings-ai-models"] })
      toast.success(t("aiTokenCleared"))
    },
    onError: showError,
  })
  const test = useMutation({
    mutationFn: () =>
      request<{ request_id: string | null }>("/api/v1/settings/ai/test", auth, {
        method: "POST",
        body: JSON.stringify({
          model: currentModel,
          image_model: currentImageModel,
          task_models: currentTaskModels,
          api_key: apiKey.trim() || undefined,
        }),
      }),
    onSuccess: (result) =>
      toast.success(
        result.request_id
          ? `${t("aiConfigurationTestSucceeded")} (${result.request_id})`
          : t("aiConfigurationTestSucceeded")
      ),
    onError: showError,
  })

  const configuration = aiConfiguration.data
  const busy = update.isPending || clearToken.isPending || test.isPending
  const canTest = Boolean(apiKey.trim() || configuration?.configured)

  if (aiConfiguration.isPending) return <PageSkeleton />
  if (aiConfiguration.error) return <PageError error={aiConfiguration.error} />

  return (
    <AiSettingsView
      configuration={configuration}
      normModels={normModels.data}
      normModelsPending={normModels.isPending}
      normModelsFetching={normModels.isFetching}
      normModelsError={normModels.isError}
      onRefreshModels={() => {
        void normModels.refetch()
      }}
      model={model}
      imageModel={imageModel}
      taskModels={taskModels}
      apiKey={apiKey}
      onModelChange={setModel}
      onImageModelChange={setImageModel}
      onTaskModelChange={(task, value) => {
        const next: AiTaskModels = {
          ...(taskModels ?? configuration?.task_models ?? {}),
        }
        if (value) {
          next[task] = value
        } else {
          delete next[task]
        }
        setTaskModels(next)
      }}
      onApiKeyChange={setApiKey}
      busy={busy}
      saving={update.isPending}
      testing={test.isPending}
      clearing={clearToken.isPending}
      canTest={canTest}
      onSave={() => update.mutate()}
      onTest={() => test.mutate()}
      onClearToken={() => clearToken.mutate()}
    />
  )
}
function AiRequestAuditPage({ auth }: { auth: AuthSdk }) {
  const { locale, t } = useI18n()
  const queryClient = useQueryClient()
  const requests = useQuery({
    queryKey: ["admin-ai-requests"],
    queryFn: () => request<AiRequest[]>("/api/v1/admin/ai/requests", auth),
    refetchInterval: (query) =>
      (query.state.data ?? []).some(
        (item) => item.status === "running"
      )
        ? 3_000
        : false,
  })
  const retryRequest = useMutation({
    mutationFn: (requestId: string) =>
      request<{ status: string }>(
        `/api/v1/admin/ai/requests/${encodeURIComponent(requestId)}/retry`,
        auth,
        { method: "POST" }
      ),
    onSuccess: () => {
      toast.success(t("aiRequestRetried"))
      void queryClient.invalidateQueries({ queryKey: ["admin-ai-requests"] })
    },
    onError: showError,
  })

  if (requests.isPending) return <PageSkeleton />
  if (requests.error) return <PageError error={requests.error} />
  const items = requests.data ?? []

  return (
    <main className="mx-auto flex w-full max-w-7xl flex-col gap-8 p-4 md:p-6">
      <section className="max-w-2xl">
        <h1 className="text-2xl font-semibold tracking-tight text-balance">
          {t("aiRequestsTitle")}
        </h1>
        <p className="mt-2 text-sm leading-6 text-muted-foreground">
          {t("aiRequestsDescription")}
        </p>
      </section>
      {items.length === 0 ? (
        <Empty className="min-h-72 border">
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <SparklesIcon />
            </EmptyMedia>
            <EmptyTitle>{t("aiRequestsEmpty")}</EmptyTitle>
          </EmptyHeader>
        </Empty>
      ) : (
        <div className="overflow-x-auto rounded-md border">
          <table className="w-full min-w-[1120px] text-left text-sm">
            <thead className="bg-muted/50 text-xs text-muted-foreground">
              <tr>
                <th className="px-4 py-3 font-medium">
                  {t("aiRequestDocument")}
                </th>
                <th className="px-4 py-3 font-medium">{t("aiRequestTask")}</th>
                <th className="px-4 py-3 font-medium">
                  {t("aiRequestTargetLanguage")}
                </th>
                <th className="px-4 py-3 font-medium">
                  {t("aiRequestStatus")}
                </th>
                <th className="px-4 py-3 font-medium">
                  {t("aiRequestCreated")}
                </th>
                <th className="px-4 py-3 font-medium">
                  {t("aiRequestCompleted")}
                </th>
                <th className="px-4 py-3 font-medium">
                  {t("aiRequestOpenAiLbRequestId")}
                </th>
                <th className="px-4 py-3 font-medium">
                  {t("aiRequestResult")}
                </th>
              </tr>
            </thead>
            <tbody>
              {items.map((item) => (
                <tr key={item.id} className="border-t align-top">
                  <td className="max-w-64 px-4 py-3">
                    <p
                      className="truncate font-medium"
                      title={item.document_title}
                    >
                      {item.document_title}
                    </p>
                    <p className="mt-1 font-mono text-xs text-muted-foreground">
                      {item.source_revision_id.slice(0, 8)}
                    </p>
                  </td>
                  <td className="px-4 py-3">{aiTaskLabel(item, t)}</td>
                  <td className="px-4 py-3 font-mono text-xs">
                    {item.target_language || "—"}
                  </td>
                  <td className="px-4 py-3">
                    <Badge
                      variant={
                        item.status === "failed" ? "destructive" : "outline"
                      }
                    >
                      {aiStatusLabel(item, t)}
                    </Badge>
                  </td>
                  <td className="px-4 py-3 whitespace-nowrap text-muted-foreground">
                    {formatDateTime(item.created_at, locale)}
                  </td>
                  <td className="px-4 py-3 whitespace-nowrap text-muted-foreground">
                    {item.completed_at
                      ? formatDateTime(item.completed_at, locale)
                      : "—"}
                  </td>
                  <td className="max-w-72 px-4 py-3 font-mono text-xs text-muted-foreground">
                    <p
                      className="truncate"
                      title={item.openai_lb_request_id ?? ""}
                    >
                      {item.openai_lb_request_id ?? "—"}
                    </p>
                  </td>
                  <td className="max-w-96 px-4 py-3 text-muted-foreground">
                    <div className="flex items-start justify-between gap-2">
                      <p
                        className="line-clamp-2 min-w-0 flex-1"
                        title={item.error ?? item.result_summary ?? ""}
                      >
                        {item.error ?? item.result_summary ?? "—"}
                      </p>
                      {item.status === "failed" ? (
                        <Button
                          type="button"
                          variant="outline"
                          size="xs"
                          className="shrink-0"
                          disabled={retryRequest.isPending}
                          onClick={() => retryRequest.mutate(item.id)}
                        >
                          {t("aiRequestRetry")}
                        </Button>
                      ) : null}
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </main>
  )
}

function PublicListSkeleton() {
  return (
    <div className="flex flex-col gap-4">
      <Skeleton className="h-16 w-full" />
      <Skeleton className="h-16 w-full" />
      <Skeleton className="h-16 w-full" />
    </div>
  )
}

function PageSkeleton() {
  return (
    <main className="p-6">
      <Skeleton className="h-8 w-56" />
      <Skeleton className="mt-6 h-56 w-full" />
    </main>
  )
}

function LoadingPage() {
  return (
    <main className="grid min-h-svh place-items-center">
      <Skeleton className="h-8 w-48" />
    </main>
  )
}

function PageError({ error, action }: { error: Error; action?: ReactNode }) {
  const { t } = useI18n()
  return (
    <main className="mx-auto flex w-full max-w-3xl flex-col gap-4 p-6">
      <Alert variant="destructive">
        <AlertTitle>{t("requestFailed")}</AlertTitle>
        <AlertDescription>{error.message}</AlertDescription>
      </Alert>
      {action}
    </main>
  )
}

function showError(error: Error) {
  toast.error(error.message)
}

function aiTaskLabel(
  request: AiRequest,
  t: (key:
    | "aiTaskMetadata"
    | "aiTaskTranslate"
    | "aiTaskProfileExperience"
    | "aiTaskProfilePersonality"
    | "aiTaskProfileMbti"
    | "aiTaskProfileSchwartz"
    | "aiTaskProfileMotivations"
    | "aiTaskProfilePhilosophy"
    | "aiTaskProfileTimeline") => string
) {
  const labels = {
    metadata: "aiTaskMetadata",
    translate: "aiTaskTranslate",
    profile_experience: "aiTaskProfileExperience",
    profile_personality: "aiTaskProfilePersonality",
    profile_mbti: "aiTaskProfileMbti",
    profile_schwartz: "aiTaskProfileSchwartz",
    profile_motivations: "aiTaskProfileMotivations",
    profile_philosophy: "aiTaskProfilePhilosophy",
    profile_timeline: "aiTaskProfileTimeline",
  } as const
  return t(labels[request.task])
}

function aiStatusLabel(
  request: AiRequest,
  t: (key: "aiStatusRunning" | "aiStatusSucceeded" | "aiStatusFailed") => string
) {
  if (request.status === "running") return t("aiStatusRunning")
  if (request.status === "succeeded") return t("aiStatusSucceeded")
  return t("aiStatusFailed")
}

function formatDate(timestamp: number, locale: Locale) {
  return new Intl.DateTimeFormat(locale, {
    day: "numeric",
    month: "short",
    year: "numeric",
  }).format(new Date(timestamp * 1000))
}

function formatDateTime(timestamp: number, locale: Locale) {
  return new Intl.DateTimeFormat(locale, {
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    month: "short",
    second: "2-digit",
    year: "numeric",
  }).format(new Date(timestamp * 1000))
}

function useBrowserTitle(title?: string) {
  useEffect(() => {
    if (!title) return
    window.document.title = `${title} · Docs`
  }, [title])
}


function pageTitle(
  pathname: string,
  t: (
    key:
      | "pageTitleAiSettings"
      | "pageTitleDocuments"
      | "pageTitleEditor"
      | "pageTitleAiRequests"
      | "pageTitlePerformance"
      | "pageTitleApiKeys"
      | "pageTitleCybion"
  ) => string
) {
  if (pathname === "/settings/ai") return t("pageTitleAiSettings")
  if (pathname === "/settings/cybion") return t("pageTitleCybion")
  if (pathname === "/settings/api-keys") return t("pageTitleApiKeys")
  if (pathname === "/admin/performance") return t("pageTitlePerformance")
  if (pathname === "/admin/ai-requests") return t("pageTitleAiRequests")
  if (pathname.startsWith("/documents/") && pathname !== "/documents")
    return t("pageTitleEditor")
  return t("pageTitleDocuments")
}

function publicPageTitle(
  pathname: string,
  t: (key: "document" | "pageTitlePersonalPage" | "pageTitleSquare") => string
) {
  if (pathname.startsWith("/u/")) return t("pageTitlePersonalPage")
  if (pathname.startsWith("/p/")) return t("document")
  return t("pageTitleSquare")
}
