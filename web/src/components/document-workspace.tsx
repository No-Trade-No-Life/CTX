import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import type { Editor } from "@tiptap/react"
import {
  CheckIcon,
  ChevronRightIcon,
  ExternalLinkIcon,
  FilePlus2Icon,
  FileTextIcon,
  ListTreeIcon,
  LoaderCircleIcon,
  MoreHorizontalIcon,
  PanelLeftIcon,
  PlusIcon,
  SaveIcon,
  SearchIcon,
  SlidersHorizontalIcon,
  AlertCircleIcon,
  RefreshCwIcon,
  SparklesIcon,
  Trash2Icon,
  UploadCloudIcon,
  UserRoundIcon,
  XIcon,
} from "lucide-react"
import {
  useLocation,
  useNavigate,
  useParams,
  useSearchParams,
} from "react-router-dom"
import { toast } from "sonner"

import {
  DocumentInspector,
  type InspectorTab,
} from "@/components/document-inspector"
import { DocumentPublishPopover } from "@/components/document-publish-popover"
import { DocumentTree, firstTreeDocument } from "@/components/document-tree"
import {
  MarkdownEditor,
  type EditorHeading,
} from "@/components/markdown-editor"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu"
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "@/components/ui/empty"
import { Input } from "@/components/ui/input"
import { Skeleton } from "@/components/ui/skeleton"
import { request, upload, type AuthSdk } from "@/lib/api"
import {
  clearDocumentDraft,
  documentDraftFrom,
  draftsMatch,
  loadDocumentDraft,
  saveDocumentDraft,
  type DocumentDraft,
} from "@/lib/document-drafts"
import { useI18n } from "@/lib/i18n"
import type {
  AiRun,
  Document,
  DocumentDetail,
  DocumentVisibility,
  GenerateImageRequest,
  GeneratedMedia,
  MediaUpload,
  SuggestImagePromptRequest,
  SuggestedImagePrompt,
} from "@/lib/types"
import { cn } from "@/lib/utils"

const SIDEBAR_STORAGE_KEY = "docs.workspace-sidebar-open.v1"

function readSidebarPreference(): boolean {
  try {
    const stored = window.localStorage.getItem(SIDEBAR_STORAGE_KEY)
    return stored === null ? true : stored === "1"
  } catch {
    return true
  }
}

function writeSidebarPreference(open: boolean) {
  try {
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, open ? "1" : "0")
  } catch {
    // Browser storage is optional.
  }
}

function countDescendants(documents: Document[], rootId: string): number {
  const childrenMap = new Map<string, string[]>()
  for (const doc of documents) {
    if (!doc.parent_id) continue
    const list = childrenMap.get(doc.parent_id)
    if (list) list.push(doc.id)
    else childrenMap.set(doc.parent_id, [doc.id])
  }
  let count = 0
  const stack = [...(childrenMap.get(rootId) ?? [])]
  while (stack.length > 0) {
    const id = stack.pop()!
    count += 1
    for (const childId of childrenMap.get(id) ?? []) stack.push(childId)
  }
  return count
}

function ancestorChain(documents: Document[], documentId: string): Document[] {
  const byId = new Map(documents.map((doc) => [doc.id, doc]))
  const chain: Document[] = []
  const visited = new Set<string>()
  let current = byId.get(documentId)
  while (current && !visited.has(current.id)) {
    visited.add(current.id)
    chain.push(current)
    current = current.parent_id ? byId.get(current.parent_id) : undefined
  }
  return chain.reverse()
}

export function InstantNewDocumentRedirect({ auth }: { auth: AuthSdk }) {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { t } = useI18n()
  const [searchParams] = useSearchParams()
  const parentId = searchParams.get("parent")
  const startedRef = useRef(false)

  useEffect(() => {
    if (startedRef.current) return
    startedRef.current = true
    void request<DocumentDetail>("/api/v1/documents", auth, {
      method: "POST",
      body: JSON.stringify({
        title: t("untitledDocument"),
        source_language: "und",
        content: "",
        parent_id: parentId || null,
      }),
    })
      .then((detail) => {
        void queryClient.invalidateQueries({ queryKey: ["documents"] })
        navigate(`/documents/${detail.document.id}`, {
          replace: true,
          state: { freshUntitled: true },
        })
      })
      .catch((error: Error) => {
        toast.error(error.message)
        navigate("/documents", { replace: true })
      })
  }, [auth, navigate, parentId, queryClient, t])

  return (
    <div className="flex h-full items-center justify-center p-6">
      <LoaderCircleIcon className="size-5 animate-spin text-muted-foreground" />
    </div>
  )
}

export function DocumentWorkspace({
  auth,
  hasEditorialMetadata,
  renderEditorialMetadata,
}: {
  auth: AuthSdk
  hasEditorialMetadata: (metadata: Record<string, unknown>) => boolean
  renderEditorialMetadata: (
    metadata: Record<string, unknown>,
    pending: boolean
  ) => ReactNode
}) {
  const { documentId } = useParams()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { t } = useI18n()

  const [sidebarOpen, setSidebarOpen] = useState(readSidebarPreference)
  const [mobileTreeOpen, setMobileTreeOpen] = useState(false)
  const [searchQuery, setSearchQuery] = useState("")
  const [deleteTarget, setDeleteTarget] = useState<Document | null>(null)

  const documentsQuery = useQuery({
    queryKey: ["documents"],
    queryFn: () => request<Document[]>("/api/v1/documents", auth),
  })

  const documents = useMemo(() => documentsQuery.data ?? [], [documentsQuery.data])
  const profile = documents.find((doc) => doc.kind === "profile")
  const articles = useMemo(
    () => documents.filter((doc) => doc.kind === "article"),
    [documents]
  )

  useEffect(() => {
    if (documentId || documentsQuery.isPending || articles.length === 0) return
    const topDocument = firstTreeDocument(articles)
    if (topDocument) {
      navigate(`/documents/${topDocument.id}`, { replace: true })
    }
  }, [articles, documentId, documentsQuery.isPending, navigate])

  const createDocument = useMutation({
    mutationFn: (parentId: string | null) =>
      request<DocumentDetail>("/api/v1/documents", auth, {
        method: "POST",
        body: JSON.stringify({
          title: t("untitledDocument"),
          source_language: "und",
          content: "",
          parent_id: parentId,
        }),
      }),
    onSuccess: (detail) => {
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
      setMobileTreeOpen(false)
      navigate(`/documents/${detail.document.id}`, {
        state: { freshUntitled: true },
      })
    },
    onError: (error: Error) => toast.error(error.message),
  })

  const openProfileDocument = useMutation({
    mutationFn: () =>
      request<DocumentDetail>("/api/v1/profile-document", auth, {
        method: "POST",
      }),
    onSuccess: (detail) => {
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
      setMobileTreeOpen(false)
      navigate(`/documents/${detail.document.id}`)
    },
    onError: (error: Error) => toast.error(error.message),
  })

  const removeDocument = useMutation({
    mutationFn: (id: string) =>
      request<void>(`/api/v1/documents/${id}`, auth, { method: "DELETE" }),
    onSuccess: (_data, deletedId) => {
      clearDocumentDraft(deletedId)
      setDeleteTarget(null)
      toast.success(t("documentDeleted"))
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
      void queryClient.invalidateQueries({ queryKey: ["public-documents"] })
      void queryClient.invalidateQueries({
        queryKey: ["public-document", deletedId],
      })
      if (documentId === deletedId) {
        const remaining = articles.filter((doc) => doc.id !== deletedId)
        const next = firstTreeDocument(remaining)
        navigate(next ? `/documents/${next.id}` : "/documents", {
          replace: true,
        })
      }
    },
    onError: (error: Error) => toast.error(error.message),
  })

  const toggleSidebar = () => {
    if (window.matchMedia("(max-width: 767px)").matches) {
      setMobileTreeOpen((open) => !open)
      return
    }
    setSidebarOpen((open) => {
      const next = !open
      writeSidebarPreference(next)
      return next
    })
  }

  const handleSelectDocument = (id: string) => {
    setMobileTreeOpen(false)
    navigate(`/documents/${id}`)
  }

  const sidebarBody = (
    <div className="flex h-full flex-col bg-sidebar/40">
      <div className="flex h-12 shrink-0 items-center gap-1.5 border-b px-2.5">
        <div className="relative min-w-0 flex-1">
          <SearchIcon className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" />
          <Input
            value={searchQuery}
            placeholder={t("workspaceSearchPlaceholder")}
            aria-label={t("workspaceSearchPlaceholder")}
            className="h-8 pr-7 pl-8 text-xs shadow-none"
            onChange={(event) => setSearchQuery(event.target.value)}
          />
          {searchQuery ? (
            <button
              type="button"
              aria-label={t("workspaceClearSearch")}
              className="absolute top-1/2 right-2 -translate-y-1/2 text-muted-foreground hover:text-foreground"
              onClick={() => setSearchQuery("")}
            >
              <XIcon className="size-3.5" />
            </button>
          ) : null}
        </div>
        <Button
          type="button"
          size="icon-sm"
          aria-label={t("newDocument")}
          title={t("newDocument")}
          disabled={createDocument.isPending}
          onClick={() => createDocument.mutate(null)}
        >
          {createDocument.isPending ? (
            <LoaderCircleIcon className="size-3.5 animate-spin" />
          ) : (
            <PlusIcon className="size-3.5" />
          )}
        </Button>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-1.5 py-2">
        {documentsQuery.isPending ? (
          <div className="space-y-2 px-2 py-1">
            <Skeleton className="h-7 w-full" />
            <Skeleton className="h-7 w-5/6" />
            <Skeleton className="h-7 w-4/6" />
          </div>
        ) : documentsQuery.error ? (
          <p className="px-2 py-4 text-xs text-destructive">
            {documentsQuery.error.message}
          </p>
        ) : articles.length === 0 ? (
          <div className="px-3 py-8 text-center">
            <p className="text-xs text-muted-foreground">
              {t("emptyDocumentsTitle")}
            </p>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="mt-3"
              disabled={createDocument.isPending}
              onClick={() => createDocument.mutate(null)}
            >
              <FilePlus2Icon data-icon="inline-start" />
              {t("newDocument")}
            </Button>
          </div>
        ) : (
          <DocumentTree
            documents={articles}
            auth={auth}
            activeDocumentId={documentId}
            searchQuery={searchQuery}
            onSelect={handleSelectDocument}
            onCreateChild={(parentId) => createDocument.mutate(parentId)}
            onViewPublic={(id) => navigate(`/p/${id}`)}
            onDeleteRequest={(doc) => setDeleteTarget(doc)}
          />
        )}
      </div>

      <div className="shrink-0 border-t p-2">
        <Button
          type="button"
          variant={profile && documentId === profile.id ? "secondary" : "ghost"}
          size="sm"
          className="w-full justify-start gap-2 text-xs"
          disabled={openProfileDocument.isPending}
          onClick={() =>
            profile
              ? handleSelectDocument(profile.id)
              : openProfileDocument.mutate()
          }
        >
          {openProfileDocument.isPending ? (
            <LoaderCircleIcon className="size-3.5 animate-spin" />
          ) : (
            <UserRoundIcon className="size-3.5 text-muted-foreground" />
          )}
          <span className="truncate">{t("personalPage")}</span>
          {profile?.status === "published" ? (
            <span className="ml-auto size-1.5 rounded-full bg-emerald-500" />
          ) : null}
        </Button>
      </div>
    </div>
  )

  const deleteDescendantCount = deleteTarget
    ? countDescendants(articles, deleteTarget.id)
    : 0

  return (
    <div className="docs-workspace">
      {sidebarOpen ? (
        <aside className="hidden h-full w-64 shrink-0 border-r md:block">
          {sidebarBody}
        </aside>
      ) : null}

      {mobileTreeOpen ? (
        <div className="fixed inset-0 z-50 flex md:hidden">
          <div
            className="fixed inset-0 bg-black/35"
            onClick={() => setMobileTreeOpen(false)}
          />
          <aside className="relative z-10 h-full w-72 max-w-[85vw] border-r bg-background shadow-xl">
            {sidebarBody}
          </aside>
        </div>
      ) : null}

      <div className="flex min-w-0 flex-1 flex-col overflow-hidden bg-background">
        {documentId ? (
          <WorkspaceDocumentLoader
            key={documentId}
            auth={auth}
            documentId={documentId}
            allDocuments={documents}
            onToggleSidebar={toggleSidebar}
            onSelectDocument={handleSelectDocument}
            onCreateChild={(parentId) => createDocument.mutate(parentId)}
            onDeleteRequest={(doc) => setDeleteTarget(doc)}
            hasEditorialMetadata={hasEditorialMetadata}
            renderEditorialMetadata={renderEditorialMetadata}
          />
        ) : (
          <div className="flex h-full flex-col">
            <div className="flex h-12 shrink-0 items-center border-b px-3">
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                aria-label={t("workspaceToggleSidebar")}
                onClick={toggleSidebar}
              >
                <PanelLeftIcon className="size-4" />
              </Button>
            </div>
            <div className="flex flex-1 items-center justify-center p-6">
              <Empty className="max-w-md">
                <EmptyHeader>
                  <EmptyMedia variant="icon">
                    <FileTextIcon />
                  </EmptyMedia>
                  <EmptyTitle>
                    {articles.length === 0
                      ? t("emptyDocumentsTitle")
                      : t("workspaceSelectDocumentTitle")}
                  </EmptyTitle>
                  <EmptyDescription>
                    {articles.length === 0
                      ? t("emptyDocumentsDescription")
                      : t("workspaceSelectDocumentDescription")}
                  </EmptyDescription>
                </EmptyHeader>
                <EmptyContent>
                  <Button
                    type="button"
                    disabled={createDocument.isPending}
                    onClick={() => createDocument.mutate(null)}
                  >
                    <PlusIcon data-icon="inline-start" />
                    {t("newDocument")}
                  </Button>
                </EmptyContent>
              </Empty>
            </div>
          </div>
        )}
      </div>

      <Dialog
        open={Boolean(deleteTarget)}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null)
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t("workspaceDeleteTitle")}</DialogTitle>
            <DialogDescription>
              {t("workspaceDeleteConfirmBody").replace(
                "{title}",
                deleteTarget?.title ?? ""
              )}
              {deleteDescendantCount > 0
                ? ` ${t("workspaceDeleteSubtreeBody").replace(
                    "{count}",
                    String(deleteDescendantCount)
                  )}`
                : ""}
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              disabled={removeDocument.isPending}
              onClick={() => setDeleteTarget(null)}
            >
              {t("cancel")}
            </Button>
            <Button
              type="button"
              variant="destructive"
              disabled={removeDocument.isPending || !deleteTarget}
              onClick={() => {
                if (deleteTarget) removeDocument.mutate(deleteTarget.id)
              }}
            >
              {removeDocument.isPending ? (
                <LoaderCircleIcon
                  className="animate-spin"
                  data-icon="inline-start"
                />
              ) : (
                <Trash2Icon data-icon="inline-start" />
              )}
              {t("deleteDocumentConfirm")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}

function WorkspaceDocumentLoader({
  auth,
  documentId,
  allDocuments,
  onToggleSidebar,
  onSelectDocument,
  onCreateChild,
  onDeleteRequest,
  hasEditorialMetadata,
  renderEditorialMetadata,
}: {
  auth: AuthSdk
  documentId: string
  allDocuments: Document[]
  onToggleSidebar: () => void
  onSelectDocument: (id: string) => void
  onCreateChild: (parentId: string) => void
  onDeleteRequest: (document: Document) => void
  hasEditorialMetadata: (metadata: Record<string, unknown>) => boolean
  renderEditorialMetadata: (
    metadata: Record<string, unknown>,
    pending: boolean
  ) => ReactNode
}) {
  const { t } = useI18n()
  const documentQuery = useQuery({
    queryKey: ["document", documentId],
    queryFn: () =>
      request<DocumentDetail>(`/api/v1/documents/${documentId}`, auth),
    enabled: Boolean(documentId),
    refetchInterval: (query) => {
      const data = query.state.data
      if (!data) return false
      if (hasEditorialMetadata(data.document.metadata)) return false
      if (data.metadata_status === "running") {
        return 2_500
      }
      return false
    },
  })

  if (documentQuery.isPending) {
    return (
      <div className="flex h-full flex-col">
        <div className="flex h-12 shrink-0 items-center gap-2 border-b px-3">
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={t("workspaceToggleSidebar")}
            onClick={onToggleSidebar}
          >
            <PanelLeftIcon className="size-4" />
          </Button>
          <Skeleton className="h-4 w-40" />
        </div>
        <div className="mx-auto w-full max-w-3xl space-y-4 px-8 py-10">
          <Skeleton className="h-10 w-2/3" />
          <Skeleton className="h-64 w-full" />
        </div>
      </div>
    )
  }

  if (documentQuery.error || !documentQuery.data) {
    return (
      <div className="flex h-full flex-col">
        <div className="flex h-12 shrink-0 items-center gap-2 border-b px-3">
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={t("workspaceToggleSidebar")}
            onClick={onToggleSidebar}
          >
            <PanelLeftIcon className="size-4" />
          </Button>
        </div>
        <div className="p-6 text-sm text-destructive">
          {documentQuery.error?.message ?? t("documentNotFound")}
        </div>
      </div>
    )
  }

  return (
    <WorkspaceEditor
      key={documentQuery.data.document.id}
      auth={auth}
      detail={documentQuery.data}
      allDocuments={allDocuments}
      onToggleSidebar={onToggleSidebar}
      onSelectDocument={onSelectDocument}
      onCreateChild={onCreateChild}
      onDeleteRequest={onDeleteRequest}
      hasEditorialMetadata={hasEditorialMetadata}
      renderEditorialMetadata={renderEditorialMetadata}
    />
  )
}

function WorkspaceEditor({
  auth,
  detail,
  allDocuments,
  onToggleSidebar,
  onSelectDocument,
  onCreateChild,
  onDeleteRequest,
  hasEditorialMetadata,
  renderEditorialMetadata,
}: {
  auth: AuthSdk
  detail: DocumentDetail
  allDocuments: Document[]
  onToggleSidebar: () => void
  onSelectDocument: (id: string) => void
  onCreateChild: (parentId: string) => void
  onDeleteRequest: (document: Document) => void
  hasEditorialMetadata: (metadata: Record<string, unknown>) => boolean
  renderEditorialMetadata: (
    metadata: Record<string, unknown>,
    pending: boolean
  ) => ReactNode
}) {
  const navigate = useNavigate()
  const location = useLocation()
  const queryClient = useQueryClient()
  const { t } = useI18n()

  const isPublished = detail.document.status === "published"
  const isProfile = detail.document.kind === "profile"

  const savedServerDraft = documentDraftFrom(
    detail.document.title,
    detail.document.source_language,
    detail.revision.content
  )
  const [recoveredDraft] = useState(() =>
    loadDocumentDraft(detail.document.id, detail.revision.id)
  )
  const initialDraft = recoveredDraft ?? savedServerDraft
  const [title, setTitle] = useState(initialDraft.title)
  const [sourceLanguage, setSourceLanguage] = useState(
    initialDraft.sourceLanguage
  )
  const [content, setContent] = useState(initialDraft.content)
  const [savedDraft, setSavedDraft] = useState(savedServerDraft)
  const [savedRevisionId, setSavedRevisionId] = useState(detail.revision.id)
  const [autosaveFailed, setAutosaveFailed] = useState(false)
  const [inspectorTab, setInspectorTab] = useState<InspectorTab | null>(null)
  const [summaryCollapsed, setSummaryCollapsed] = useState(false)
  const [headings, setHeadings] = useState<EditorHeading[]>([])

  const titleRef = useRef<HTMLTextAreaElement | null>(null)
  const editorRef = useRef<Editor | null>(null)
  const draftRef = useRef(initialDraft)
  const savedDraftRef = useRef(savedServerDraft)
  const savedRevisionRef = useRef(detail.revision.id)

  useEffect(() => {
    document.title = `${title || t("document")} · ${t("appName")}`
  }, [t, title])

  useEffect(() => {
    const state = location.state as { freshUntitled?: boolean } | null
    if (state?.freshUntitled && titleRef.current) {
      titleRef.current.focus()
      titleRef.current.select()
    }
  }, [location.state])

  const titleObserverRef = useRef<ResizeObserver | null>(null)

  const resizeTitle = useCallback(() => {
    const element = titleRef.current
    if (!element) return
    element.style.height = "auto"
    element.style.height = `${element.scrollHeight}px`
  }, [])

  const attachTitleRef = useCallback(
    (element: HTMLTextAreaElement | null) => {
      titleObserverRef.current?.disconnect()
      titleObserverRef.current = null
      titleRef.current = element
      if (!element) return
      element.style.height = "auto"
      element.style.height = `${element.scrollHeight}px`
      if (typeof ResizeObserver !== "undefined") {
        const observer = new ResizeObserver(() => {
          element.style.height = "auto"
          element.style.height = `${element.scrollHeight}px`
        })
        observer.observe(element)
        titleObserverRef.current = observer
      }
    },
    []
  )

  useLayoutEffect(() => {
    resizeTitle()
  }, [resizeTitle, title])

  const imageUpload = useCallback(
    async (image: File) =>
      (await upload<MediaUpload>("/api/v1/media", image, auth)).url,
    [auth]
  )

  const imageGenerate = useCallback(
    (input: GenerateImageRequest) =>
      request<GeneratedMedia>("/api/v1/media/generate", auth, {
        method: "POST",
        body: JSON.stringify(input),
      }),
    [auth]
  )

  const suggestImagePrompt = useCallback(
    (input: SuggestImagePromptRequest, signal?: AbortSignal) =>
      request<SuggestedImagePrompt>("/api/v1/media/suggest-prompt", auth, {
        method: "POST",
        body: JSON.stringify(input),
        signal,
      }),
    [auth]
  )

  const currentDraft = documentDraftFrom(title, sourceLanguage, content)
  const isDirty = !draftsMatch(currentDraft, savedDraft)
  const hasUnpublishedChanges =
    isPublished &&
    (isDirty || savedRevisionId !== detail.document.published_revision_id)

  const updateDraft = useCallback(
    (draft: DocumentDraft) => {
      draftRef.current = draft
      saveDocumentDraft(detail.document.id, savedRevisionRef.current, draft)
      setTitle(draft.title)
      setSourceLanguage(draft.sourceLanguage)
      setContent(draft.content)
    },
    [detail.document.id]
  )

  const saveCurrentRevision = useCallback(
    (draft: DocumentDraft, autosave: boolean) =>
      request<DocumentDetail>(
        `/api/v1/documents/${detail.document.id}`,
        auth,
        {
          method: "PUT",
          body: JSON.stringify({
            title: draft.title.trim() || t("untitledDocument"),
            source_language: draft.sourceLanguage.trim(),
            content: draft.content,
            autosave,
          }),
        }
      ),
    [auth, detail.document.id, t]
  )

  const markSaved = useCallback(
    (savedDetail: DocumentDetail, saved: DocumentDraft) => {
      savedDraftRef.current = saved
      savedRevisionRef.current = savedDetail.revision.id
      setSavedDraft(saved)
      setSavedRevisionId(savedDetail.revision.id)
      setAutosaveFailed(false)
      queryClient.setQueryData<DocumentDetail>(
        ["document", detail.document.id],
        savedDetail
      )
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
      if (draftsMatch(draftRef.current, saved)) {
        clearDocumentDraft(detail.document.id)
      } else {
        saveDocumentDraft(
          detail.document.id,
          savedDetail.revision.id,
          draftRef.current
        )
      }
    },
    [detail.document.id, queryClient]
  )

  const save = useMutation({
    mutationFn: ({
      draft,
      autosave,
    }: {
      draft: DocumentDraft
      autosave: boolean
      notify: boolean
    }) => saveCurrentRevision(draft, autosave),
    onSuccess: (savedDetail, { draft, notify }) => {
      markSaved(savedDetail, draft)
      if (notify) toast.success(t("savedNewRevision"))
    },
    onError: (error: Error, { notify }) => {
      setAutosaveFailed(true)
      if (notify) toast.error(error.message)
    },
  })

  const publish = useMutation({
    mutationFn: async (visibility: DocumentVisibility) => {
      const draft = draftRef.current
      const savedDetail = draftsMatch(draft, savedDraftRef.current)
        ? null
        : await saveCurrentRevision(draft, false)
      const publishedDoc = await request<Document>(
        `/api/v1/documents/${detail.document.id}/publish`,
        auth,
        {
          method: "POST",
          body: JSON.stringify({ visibility }),
        }
      )
      return { draft, savedDetail, publishedDoc, visibility }
    },
    onSuccess: ({ draft, savedDetail, visibility }) => {
      if (savedDetail) markSaved(savedDetail, draft)
      toast.success(
        isPublished
          ? t("workspaceLiveUpdated")
          : visibility === "private"
            ? t("publishedPrivately")
            : t("publishedCurrentRevision")
      )
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
      void queryClient.invalidateQueries({
        queryKey: ["document", detail.document.id],
      })
      void queryClient.invalidateQueries({ queryKey: ["public-documents"] })
    },
    onError: (error: Error) => {
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
      void queryClient.invalidateQueries({
        queryKey: ["document", detail.document.id],
      })
      toast.error(error.message)
    },
  })

  const updateVisibility = useMutation({
    mutationFn: (visibility: DocumentVisibility) =>
      request<Document>(
        `/api/v1/documents/${detail.document.id}/visibility`,
        auth,
        {
          method: "PUT",
          body: JSON.stringify({ visibility }),
        }
      ),
    onSuccess: () => {
      toast.success(t("workspaceVisibilityUpdated"))
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
      void queryClient.invalidateQueries({
        queryKey: ["document", detail.document.id],
      })
      void queryClient.invalidateQueries({ queryKey: ["public-documents"] })
    },
    onError: (error: Error) => toast.error(error.message),
  })

  const unpublish = useMutation({
    mutationFn: () =>
      request<Document>(
        `/api/v1/documents/${detail.document.id}/unpublish`,
        auth,
        { method: "POST" }
      ),
    onSuccess: () => {
      toast.success(t("workspaceUnpublished"))
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
      void queryClient.invalidateQueries({
        queryKey: ["document", detail.document.id],
      })
      void queryClient.invalidateQueries({ queryKey: ["public-documents"] })
    },
    onError: (error: Error) => toast.error(error.message),
  })

  const saveMutationRef = useRef(save.mutate)
  const savePendingRef = useRef(save.isPending)
  const publishPendingRef = useRef(publish.isPending)

  useEffect(() => {
    saveMutationRef.current = save.mutate
    savePendingRef.current = save.isPending
  }, [save.isPending, save.mutate])

  useEffect(() => {
    publishPendingRef.current = publish.isPending
  }, [publish.isPending])

  const saveIfNeeded = useCallback((autosave = true, notify = false) => {
    const draft = draftRef.current
    if (
      savePendingRef.current ||
      publishPendingRef.current ||
      (autosave && draftsMatch(draft, savedDraftRef.current))
    ) {
      return
    }
    savePendingRef.current = true
    saveMutationRef.current({ draft, autosave, notify })
  }, [])

  const ensureSavedAsync = useCallback(async () => {
    const draft = draftRef.current
    if (draftsMatch(draft, savedDraftRef.current)) return true
    try {
      const savedDetail = await saveCurrentRevision(draft, true)
      markSaved(savedDetail, draft)
      return true
    } catch {
      setAutosaveFailed(true)
      return false
    }
  }, [markSaved, saveCurrentRevision])

  const generateSummary = useMutation({
    mutationFn: async () => {
      const saved = await ensureSavedAsync()
      if (!saved) throw new Error(t("saveBeforeAi"))
      const run = await request<AiRun>(
        `/api/v1/documents/${detail.document.id}/ai`,
        auth,
        {
          method: "POST",
          body: JSON.stringify({ task: "metadata" }),
        }
      )
      let parsed: Record<string, unknown>
      try {
        const candidate = JSON.parse(run.output) as unknown
        if (
          !candidate ||
          typeof candidate !== "object" ||
          Array.isArray(candidate) ||
          Object.keys(candidate as Record<string, unknown>).length === 0
        ) {
          throw new Error(t("aiInvalidMetadataOutput"))
        }
        parsed = candidate as Record<string, unknown>
      } catch {
        throw new Error(t("aiInvalidMetadataOutput"))
      }
      const draft = draftRef.current
      const inferredLang =
        typeof parsed.inferred_lang === "string"
          ? parsed.inferred_lang.trim()
          : ""
      const nextLanguage =
        (!draft.sourceLanguage.trim() || draft.sourceLanguage.trim() === "und") &&
        inferredLang &&
        inferredLang !== "und"
          ? inferredLang
          : draft.sourceLanguage.trim()
      const nextDraft = documentDraftFrom(
        draft.title,
        nextLanguage,
        draft.content
      )
      const savedDetail = await request<DocumentDetail>(
        `/api/v1/documents/${detail.document.id}`,
        auth,
        {
          method: "PUT",
          body: JSON.stringify({
            title: nextDraft.title.trim() || t("untitledDocument"),
            source_language: nextDraft.sourceLanguage.trim(),
            content: nextDraft.content,
            message: t("appliedAiMetadata"),
            metadata: parsed,
            autosave: false,
          }),
        }
      )
      return { savedDetail, nextDraft }
    },
    onSuccess: ({ savedDetail, nextDraft }) => {
      updateDraft(nextDraft)
      markSaved(savedDetail, nextDraft)
      setSummaryCollapsed(false)
      toast.success(t("metadataSaved"))
      void queryClient.invalidateQueries({ queryKey: ["public-documents"] })
      void queryClient.invalidateQueries({
        queryKey: ["public-document", detail.document.id],
      })
    },
    onError: (error: Error) => toast.error(error.message),
  })

  useEffect(() => {
    if (recoveredDraft) toast.info(t("recoveredDocumentDraft"))
  }, [recoveredDraft, t])

  useEffect(() => {
    const timeout = window.setTimeout(() => saveIfNeeded(true, false), 2_500)
    return () => window.clearTimeout(timeout)
  }, [content, saveIfNeeded, sourceLanguage, title])

  useEffect(() => {
    const saveWhenHidden = () => {
      if (document.visibilityState === "hidden") saveIfNeeded(true, false)
    }
    document.addEventListener("visibilitychange", saveWhenHidden)
    return () => {
      document.removeEventListener("visibilitychange", saveWhenHidden)
      saveIfNeeded(true, false)
    }
  }, [saveIfNeeded])

  useEffect(() => {
    if (
      detail.revision.id === savedRevisionRef.current ||
      !draftsMatch(draftRef.current, savedDraftRef.current)
    ) {
      return
    }
    const nextDraft = documentDraftFrom(
      detail.document.title,
      detail.document.source_language,
      detail.revision.content
    )
    draftRef.current = nextDraft
    savedDraftRef.current = nextDraft
    savedRevisionRef.current = detail.revision.id
    setTitle(nextDraft.title)
    setSourceLanguage(nextDraft.sourceLanguage)
    setContent(nextDraft.content)
    setSavedDraft(nextDraft)
    setSavedRevisionId(detail.revision.id)
    clearDocumentDraft(detail.document.id)
  }, [
    detail.document.id,
    detail.document.source_language,
    detail.document.title,
    detail.revision.content,
    detail.revision.id,
  ])

  const breadcrumbs = useMemo(
    () => ancestorChain(allDocuments, detail.document.id),
    [allDocuments, detail.document.id]
  )

  const handleEditorReady = useCallback((editor: Editor | null) => {
    editorRef.current = editor
  }, [])

  const handleHeadingsChange = useCallback((next: EditorHeading[]) => {
    setHeadings((previous) => {
      if (
        previous.length === next.length &&
        previous.every(
          (item, index) =>
            item.pos === next[index].pos &&
            item.level === next[index].level &&
            item.text === next[index].text
        )
      ) {
        return previous
      }
      return next
    })
  }, [])

  const handleContentChange = useCallback(
    (value: string) => {
      if (value === draftRef.current.content) return
      updateDraft(
        documentDraftFrom(
          draftRef.current.title,
          draftRef.current.sourceLanguage,
          value
        )
      )
    },
    [updateDraft]
  )

  const handleSelectHeading = useCallback((pos: number) => {
    const editor = editorRef.current
    if (!editor) return
    editor.chain().focus().setTextSelection(pos + 1).scrollIntoView().run()
  }, [])

  const toggleInspector = (tab: InspectorTab) =>
    setInspectorTab((current) => (current === tab ? null : tab))

  const isBusy =
    save.isPending ||
    publish.isPending ||
    updateVisibility.isPending ||
    unpublish.isPending

  const openPublic = () =>
    navigate(
      isProfile ? `/u/${detail.document.owner_id}` : `/p/${detail.document.id}`
    )

  return (
    <div className="flex h-full min-h-0 overflow-hidden">
      <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
        <header className="flex h-12 shrink-0 items-center justify-between gap-2 border-b bg-background/95 px-3">
          <div className="flex min-w-0 items-center gap-1.5">
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label={t("workspaceToggleSidebar")}
              title={t("workspaceToggleSidebar")}
              onClick={onToggleSidebar}
            >
              <PanelLeftIcon className="size-4" />
            </Button>
            <nav
              aria-label="Breadcrumb"
              className="flex min-w-0 items-center gap-1 text-xs text-muted-foreground"
            >
              {breadcrumbs.slice(0, -1).map((ancestor) => (
                <span
                  key={ancestor.id}
                  className="hidden min-w-0 items-center gap-1 sm:inline-flex"
                >
                  <button
                    type="button"
                    className="max-w-32 truncate rounded px-1 py-0.5 hover:bg-muted hover:text-foreground"
                    onClick={() => onSelectDocument(ancestor.id)}
                  >
                    {ancestor.title}
                  </button>
                  <ChevronRightIcon className="size-3 shrink-0 opacity-60" />
                </span>
              ))}
              <span className="truncate font-medium text-foreground">
                {title.trim() || t("untitledDocument")}
              </span>
            </nav>
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            <button
              type="button"
              className={cn(
                "hidden items-center gap-1 rounded px-1.5 py-1 text-xs sm:inline-flex",
                autosaveFailed
                  ? "text-destructive hover:bg-destructive/10"
                  : "text-muted-foreground"
              )}
              disabled={!autosaveFailed && !isDirty}
              onClick={() => saveIfNeeded(true, false)}
            >
              {save.isPending ? (
                <LoaderCircleIcon className="size-3 animate-spin" />
              ) : !isDirty && !autosaveFailed ? (
                <CheckIcon className="size-3" />
              ) : null}
              <span>
                {save.isPending
                  ? t("autosaving")
                  : autosaveFailed
                    ? t("autosaveFailed")
                    : isDirty
                      ? t("autosavePending")
                      : t("autosaved")}
              </span>
            </button>

            {isPublished && hasUnpublishedChanges ? (
              <Button
                type="button"
                size="sm"
                disabled={isBusy}
                onClick={() => publish.mutate(detail.document.visibility)}
              >
                {publish.isPending ? (
                  <LoaderCircleIcon
                    className="animate-spin"
                    data-icon="inline-start"
                  />
                ) : (
                  <UploadCloudIcon data-icon="inline-start" />
                )}
                {t("workspaceUpdateLive")}
              </Button>
            ) : null}

            <DocumentPublishPopover
              auth={auth}
              detail={detail}
              hasUnpublishedChanges={hasUnpublishedChanges}
              isPublishing={publish.isPending}
              isUpdatingVisibility={updateVisibility.isPending}
              isUnpublishing={unpublish.isPending}
              disabled={isBusy}
              onPublish={(visibility) => publish.mutate(visibility)}
              onChangeVisibility={(visibility) =>
                updateVisibility.mutate(visibility)
              }
              onUnpublish={() => unpublish.mutate()}
              onOpenPublic={openPublic}
            />

            <div className="hidden items-center gap-0.5 border-l pl-1.5 sm:flex">
              <Button
                type="button"
                size="icon-sm"
                variant={inspectorTab === "outline" ? "secondary" : "ghost"}
                aria-label={t("workspaceInspectorOutline")}
                title={t("workspaceInspectorOutline")}
                onClick={() => toggleInspector("outline")}
              >
                <ListTreeIcon className="size-4" />
              </Button>
              <Button
                type="button"
                size="icon-sm"
                variant={inspectorTab === "ai" ? "secondary" : "ghost"}
                aria-label={t("workspaceInspectorAi")}
                title={t("workspaceInspectorAi")}
                onClick={() => toggleInspector("ai")}
              >
                <SparklesIcon className="size-4" />
              </Button>
              <Button
                type="button"
                size="icon-sm"
                variant={inspectorTab === "settings" ? "secondary" : "ghost"}
                aria-label={t("workspaceInspectorSettings")}
                title={t("workspaceInspectorSettings")}
                onClick={() => toggleInspector("settings")}
              >
                <SlidersHorizontalIcon className="size-4" />
              </Button>
            </div>

            <DropdownMenu>
              <DropdownMenuTrigger
                render={
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    aria-label={t("workspaceMoreActions")}
                  />
                }
              >
                <MoreHorizontalIcon className="size-4" />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="w-48">
                <DropdownMenuItem
                  disabled={isBusy}
                  onClick={() => saveIfNeeded(false, true)}
                >
                  <SaveIcon className="size-3.5" />
                  {t("workspaceSaveSnapshot")}
                </DropdownMenuItem>
                {!isProfile ? (
                  <DropdownMenuItem
                    onClick={() => onCreateChild(detail.document.id)}
                  >
                    <PlusIcon className="size-3.5" />
                    {t("newSubDocument")}
                  </DropdownMenuItem>
                ) : null}
                {isPublished ? (
                  <DropdownMenuItem onClick={openPublic}>
                    <ExternalLinkIcon className="size-3.5" />
                    {t(
                      detail.document.visibility === "private"
                        ? "viewPrivateArticle"
                        : "viewPublicArticle"
                    )}
                  </DropdownMenuItem>
                ) : null}
                <DropdownMenuSeparator className="sm:hidden" />
                <DropdownMenuItem
                  className="sm:hidden"
                  onClick={() => toggleInspector("outline")}
                >
                  <ListTreeIcon className="size-3.5" />
                  {t("workspaceInspectorOutline")}
                </DropdownMenuItem>
                <DropdownMenuItem
                  className="sm:hidden"
                  onClick={() => toggleInspector("ai")}
                >
                  <SparklesIcon className="size-3.5" />
                  {t("workspaceInspectorAi")}
                </DropdownMenuItem>
                <DropdownMenuItem
                  className="sm:hidden"
                  onClick={() => toggleInspector("settings")}
                >
                  <SlidersHorizontalIcon className="size-3.5" />
                  {t("workspaceInspectorSettings")}
                </DropdownMenuItem>
                {!isProfile ? (
                  <>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem
                      variant="destructive"
                      onClick={() => onDeleteRequest(detail.document)}
                    >
                      <Trash2Icon className="size-3.5" />
                      {t("deleteDocument")}
                    </DropdownMenuItem>
                  </>
                ) : null}
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </header>

        <div
          className="min-h-0 flex-1 overflow-hidden"
          onBlur={(event) => {
            if (!event.currentTarget.contains(event.relatedTarget)) {
              window.setTimeout(() => saveIfNeeded(true, false), 0)
            }
          }}
        >
          <MarkdownEditor
            value={content}
            disabled={publish.isPending}
            titleSlot={
              <textarea
                ref={attachTitleRef}
                id="document-title"
                rows={1}
                value={title}
                disabled={publish.isPending}
                placeholder={t("titlePlaceholder")}
                aria-label={t("title")}
                className="mb-6 block w-full resize-none overflow-hidden border-0 bg-transparent px-0 py-1 text-3xl leading-tight font-semibold tracking-tight text-balance text-foreground outline-none placeholder:text-muted-foreground/50 md:text-4xl"
                onChange={(event) =>
                  updateDraft(
                    documentDraftFrom(
                      event.target.value.replace(/\r?\n/g, " "),
                      sourceLanguage,
                      content
                    )
                  )
                }
                onKeyDown={(event) => {
                  if (event.key === "Enter" && !event.nativeEvent.isComposing) {
                    event.preventDefault()
                    editorRef.current?.commands.focus("start")
                  } else if (
                    event.key === "ArrowDown" &&
                    !event.nativeEvent.isComposing &&
                    event.currentTarget.selectionStart ===
                      event.currentTarget.value.length
                  ) {
                    event.preventDefault()
                    editorRef.current?.commands.focus("start")
                  }
                }}
              />
            }
            headerSlot={(() => {
              const hasSummary = hasEditorialMetadata(detail.document.metadata)
              const metadataPending =
                generateSummary.isPending ||
                (!hasSummary && detail.metadata_status === "running")
              const metadataFailed =
                !hasSummary &&
                !generateSummary.isPending &&
                detail.metadata_status === "failed"
              return (
                <div className="docs-workspace__editorial-card mb-6 rounded-lg border border-border/60 bg-muted/25 px-4 py-2.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex min-w-0 items-center gap-2">
                      <span className="inline-flex shrink-0 items-center gap-1.5 text-xs font-medium text-muted-foreground">
                        {metadataPending ? (
                          <LoaderCircleIcon className="size-3.5 animate-spin" />
                        ) : metadataFailed ? (
                          <AlertCircleIcon className="size-3.5 text-destructive" />
                        ) : (
                          <SparklesIcon className="size-3.5" />
                        )}
                        {t("metadata")}
                      </span>
                      {!hasSummary && !metadataPending && !metadataFailed ? (
                        <span className="truncate text-xs text-muted-foreground/80">
                          {t("editorSummaryEmptyHint")}
                        </span>
                      ) : null}
                      {metadataPending ? (
                        <span className="truncate text-xs text-muted-foreground">
                          {generateSummary.isPending
                            ? t("editorSummaryGenerating")
                            : t("metadataPreparing")}
                        </span>
                      ) : null}
                    </div>
                    <div className="flex items-center gap-1">
                      <Button
                        type="button"
                        variant="ghost"
                        size="xs"
                        className="h-6 gap-1 px-2 text-xs text-muted-foreground"
                        disabled={isBusy || generateSummary.isPending}
                        onClick={() => generateSummary.mutate()}
                      >
                        {generateSummary.isPending ? (
                          <LoaderCircleIcon className="size-3 animate-spin" />
                        ) : (
                          <RefreshCwIcon className="size-3" />
                        )}
                        {hasSummary || metadataFailed
                          ? t("editorSummaryRegenerate")
                          : t("editorSummaryGenerate")}
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="xs"
                        className="h-6 px-2 text-xs text-muted-foreground"
                        onClick={() => toggleInspector("ai")}
                      >
                        {t("workspaceInspectorAi")}
                      </Button>
                      {hasSummary ? (
                        <Button
                          type="button"
                          variant="ghost"
                          size="xs"
                          className="h-6 px-2 text-xs text-muted-foreground"
                          onClick={() => setSummaryCollapsed((value) => !value)}
                        >
                          {summaryCollapsed
                            ? t("editorSummaryExpand")
                            : t("editorSummaryCollapse")}
                        </Button>
                      ) : null}
                    </div>
                  </div>
                  {metadataFailed ? (
                    <div className="mt-2 rounded-md border border-destructive/30 bg-destructive/5 px-3 py-2 text-xs leading-5 text-destructive">
                      <p className="font-medium">{t("editorSummaryFailed")}</p>
                      {detail.metadata_error ? (
                        <p className="mt-0.5 break-words text-destructive/85">
                          {detail.metadata_error}
                        </p>
                      ) : null}
                    </div>
                  ) : null}
                  {hasSummary && !summaryCollapsed ? (
                    <div className="docs-workspace__editorial-body mt-2">
                      {renderEditorialMetadata(detail.document.metadata, false)}
                    </div>
                  ) : null}
                </div>
              )
            })()}
            documentTitle={title}
            onChange={handleContentChange}
            onImageUpload={imageUpload}
            onImageGenerate={imageGenerate}
            onSuggestImagePrompt={suggestImagePrompt}
            onEditorReady={handleEditorReady}
            onHeadingsChange={handleHeadingsChange}
            documentReferences={allDocuments}
            currentDocumentId={detail.document.id}
            returnDocumentLabel={t("editorReturnDocument")}
            sourceLabel={t("markdown")}
            insertMathLabel={t("editorInsertMath")}
            markdownLabel={t("markdown")}
            placeholder={t("editorPlaceholder")}
            commandsLabel={t("editorCommands")}
            insertLinkLabel={t("editorInsertLink")}
            insertDocumentLinkLabel={t("editorInsertDocument")}
            insertImageLabel={t("editorInsertImageUrl")}
            uploadImageFileLabel={t("editorUploadImageFile")}
            generateImageLabel={t("editorGenerateImage")}
            dropImageHintLabel={t("editorDropImageHint")}
            imageUploadingLabel={t("editorUploadingImage")}
            imageUploadFailedLabel={t("editorImageUploadFailed")}
            insertUrlLabel={t("editorInsertUrl")}
            insertLabel={t("editorInsert")}
            cancelLabel={t("cancel")}
            searchDocumentsLabel={t("editorSearchDocuments")}
            noReferenceDocumentsLabel={t("editorNoReferenceDocuments")}
            draftLabel={t("draft")}
            tableAddRowLabel={t("editorTableAddRow")}
            tableAddColLabel={t("editorTableAddCol")}
            tableDeleteRowLabel={t("editorTableDeleteRow")}
            tableDeleteColLabel={t("editorTableDeleteCol")}
            tableDeleteTableLabel={t("editorTableDeleteTable")}
          />
        </div>
      </div>

      {inspectorTab ? (
        <DocumentInspector
          key={detail.document.id}
          auth={auth}
          detail={detail}
          tab={inspectorTab}
          title={title}
          sourceLanguage={sourceLanguage}
          content={content}
          savedRevisionId={savedRevisionId}
          headings={headings}
          editorialMetadataNode={renderEditorialMetadata(
            detail.document.metadata,
            !hasEditorialMetadata(detail.document.metadata) &&
              detail.metadata_status === "running"
          )}
          isBusy={isBusy}
          onTabChange={setInspectorTab}
          onClose={() => setInspectorTab(null)}
          onSelectHeading={handleSelectHeading}
          onSourceLanguageChange={(value) =>
            updateDraft(documentDraftFrom(title, value, content))
          }
          onEnsureSaved={ensureSavedAsync}
        />
      ) : null}
    </div>
  )
}
