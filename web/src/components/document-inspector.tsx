import { useState, type ReactNode } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import {
  CalendarClockIcon,
  LanguagesIcon,
  ListTreeIcon,
  LoaderCircleIcon,
  SaveIcon,
  SlidersHorizontalIcon,
  SparklesIcon,
  XIcon,
} from "lucide-react"
import { toast } from "sonner"

import type { EditorHeading } from "@/components/markdown-editor"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Field, FieldDescription, FieldLabel } from "@/components/ui/field"
import { Input } from "@/components/ui/input"
import { Separator } from "@/components/ui/separator"
import { Skeleton } from "@/components/ui/skeleton"
import { request, type AuthSdk } from "@/lib/api"
import { useI18n } from "@/lib/i18n"
import type {
  AiRun,
  DocumentDetail,
  PublicationTime,
} from "@/lib/types"
import { cn } from "@/lib/utils"

export type InspectorTab = "outline" | "ai" | "settings"

function datetimeLocalValue(timestamp: number) {
  const date = new Date(timestamp * 1_000)
  const local = new Date(date.getTime() - date.getTimezoneOffset() * 60_000)
  return local.toISOString().slice(0, 19)
}

export function DocumentInspector({
  auth,
  detail,
  tab,
  title,
  sourceLanguage,
  content,
  savedRevisionId,
  headings,
  editorialMetadataNode,
  isBusy,
  onTabChange,
  onClose,
  onSelectHeading,
  onSourceLanguageChange,
  onEnsureSaved,
}: {
  auth: AuthSdk
  detail: DocumentDetail
  tab: InspectorTab
  title: string
  sourceLanguage: string
  content: string
  savedRevisionId: string
  headings: EditorHeading[]
  editorialMetadataNode: ReactNode
  isBusy: boolean
  onTabChange: (tab: InspectorTab) => void
  onClose: () => void
  onSelectHeading: (pos: number) => void
  onSourceLanguageChange: (value: string) => void
  onEnsureSaved: () => Promise<boolean>
}) {
  const { t } = useI18n()
  const queryClient = useQueryClient()
  const [run, setRun] = useState<AiRun>()

  const ai = useMutation({
    mutationFn: async (task: AiRun["task"]) => {
      const saved = await onEnsureSaved()
      if (!saved) throw new Error(t("saveBeforeAi"))
      return request<AiRun>(`/api/v1/documents/${detail.document.id}/ai`, auth, {
        method: "POST",
        body: JSON.stringify({ task }),
      })
    },
    onSuccess: (result) => {
      setRun(result)
      toast.success(t("aiWorkRecorded"))
    },
    onError: (error: Error) => toast.error(error.message),
  })

  const applyMetadata = useMutation({
    mutationFn: () => {
      let parsed: Record<string, unknown>
      try {
        const candidate = JSON.parse(run?.output ?? "") as unknown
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
      const inferredLang =
        typeof parsed.inferred_lang === "string"
          ? parsed.inferred_lang.trim()
          : ""
      const nextLanguage =
        (!sourceLanguage.trim() || sourceLanguage.trim() === "und") &&
        inferredLang &&
        inferredLang !== "und"
          ? inferredLang
          : sourceLanguage.trim()
      return request<DocumentDetail>(
        `/api/v1/documents/${detail.document.id}`,
        auth,
        {
          method: "PUT",
          body: JSON.stringify({
            title: title.trim(),
            source_language: nextLanguage,
            content,
            message: t("appliedAiMetadata"),
            metadata: parsed,
            autosave: false,
          }),
        }
      )
    },
    onSuccess: (savedDetail) => {
      toast.success(t("metadataSaved"))
      queryClient.setQueryData(["document", detail.document.id], savedDetail)
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
      void queryClient.invalidateQueries({
        queryKey: ["document", detail.document.id],
      })
      void queryClient.invalidateQueries({ queryKey: ["public-documents"] })
      void queryClient.invalidateQueries({
        queryKey: ["public-document", detail.document.id],
      })
    },
    onError: (error: Error) => toast.error(error.message),
  })

  const applyPolish = useMutation({
    mutationFn: () =>
      request<DocumentDetail>(
        `/api/v1/documents/${detail.document.id}`,
        auth,
        {
          method: "PUT",
          body: JSON.stringify({
            title: title.trim(),
            source_language: sourceLanguage.trim(),
            content: run?.proposed_content ?? content,
            message: t("appliedAiPolish"),
            autosave: false,
          }),
        }
      ),
    onSuccess: () => {
      toast.success(t("polishSaved"))
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
      void queryClient.invalidateQueries({
        queryKey: ["document", detail.document.id],
      })
    },
    onError: (error: Error) => toast.error(error.message),
  })

  const isAiPending =
    ai.isPending || applyMetadata.isPending || applyPolish.isPending
  const isPublished = detail.document.status === "published"
  const charCount = content.replace(/\s+/g, "").length

  const tabs: { id: InspectorTab; label: string; icon: typeof ListTreeIcon }[] =
    [
      {
        id: "outline",
        label: t("workspaceInspectorOutline"),
        icon: ListTreeIcon,
      },
      { id: "ai", label: t("workspaceInspectorAi"), icon: SparklesIcon },
      {
        id: "settings",
        label: t("workspaceInspectorSettings"),
        icon: SlidersHorizontalIcon,
      },
    ]

  return (
    <aside className="flex h-full w-80 shrink-0 flex-col border-l bg-background">
      <div className="flex h-12 shrink-0 items-center justify-between gap-1 border-b px-2">
        <div className="flex items-center gap-0.5">
          {tabs.map((item) => {
            const Icon = item.icon
            const active = tab === item.id
            return (
              <Button
                key={item.id}
                type="button"
                size="sm"
                variant={active ? "secondary" : "ghost"}
                className="h-7 gap-1.5 px-2.5 text-xs"
                onClick={() => onTabChange(item.id)}
              >
                <Icon className="size-3.5" />
                {item.label}
              </Button>
            )
          })}
        </div>
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label={t("workspaceCloseInspector")}
          onClick={onClose}
        >
          <XIcon className="size-3.5" />
        </Button>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-4">
        {tab === "outline" ? (
          <div className="flex h-full flex-col">
            {headings.length === 0 ? (
              <p className="py-6 text-xs leading-5 text-muted-foreground">
                {t("workspaceOutlineEmpty")}
              </p>
            ) : (
              <nav aria-label={t("workspaceInspectorOutline")} className="space-y-0.5">
                {headings.map((heading) => (
                  <button
                    key={heading.id}
                    type="button"
                    className={cn(
                      "block w-full truncate rounded-md py-1.5 pr-2 text-left text-sm text-foreground/85 transition-colors hover:bg-muted",
                      heading.level === 1 && "pl-2 font-medium",
                      heading.level === 2 && "pl-5 text-foreground/75",
                      heading.level === 3 && "pl-8 text-xs text-muted-foreground"
                    )}
                    onClick={() => onSelectHeading(heading.pos)}
                  >
                    {heading.text}
                  </button>
                ))}
              </nav>
            )}
            <div className="mt-auto border-t pt-3 text-xs text-muted-foreground">
              {t("workspaceWordCount").replace(
                "{chars}",
                charCount.toLocaleString()
              )}
            </div>
          </div>
        ) : null}

        {tab === "ai" ? (
          <div className="space-y-5">
            <div className="space-y-2">
              <p className="text-xs leading-5 text-muted-foreground">
                {t("documentAiDescription")}
              </p>
              <div className="flex flex-col gap-2">
                {(
                  [
                    ["polish", t("polishDocument")],
                    ["metadata", t("extractMetadata")],
                    ["detect_language", t("detectSourceLanguage")],
                  ] as const
                ).map(([task, label]) => (
                  <Button
                    key={task}
                    type="button"
                    variant="outline"
                    size="sm"
                    className="w-full justify-start"
                    disabled={isBusy || isAiPending}
                    onClick={() => ai.mutate(task)}
                  >
                    {ai.isPending ? (
                      <LoaderCircleIcon
                        className="animate-spin"
                        data-icon="inline-start"
                      />
                    ) : (
                      <SparklesIcon data-icon="inline-start" />
                    )}
                    {label}
                  </Button>
                ))}
              </div>
            </div>

            {run ? (
              <div className="space-y-2.5 border-t pt-4">
                <p className="text-xs font-medium text-muted-foreground">
                  {t("aiOutput")}
                </p>
                <pre className="max-h-72 overflow-auto rounded-md bg-muted p-3 font-mono text-xs leading-5 whitespace-pre-wrap">
                  {run.output}
                </pre>
                {run.task === "metadata" ? (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="w-full"
                    disabled={isBusy || isAiPending}
                    onClick={() => applyMetadata.mutate()}
                  >
                    {applyMetadata.isPending ? (
                      <LoaderCircleIcon
                        className="animate-spin"
                        data-icon="inline-start"
                      />
                    ) : (
                      <SaveIcon data-icon="inline-start" />
                    )}
                    {t("applyMetadata")}
                  </Button>
                ) : null}
                {run.task === "polish" && run.proposed_content ? (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="w-full"
                    disabled={isBusy || isAiPending}
                    onClick={() => applyPolish.mutate()}
                  >
                    {applyPolish.isPending ? (
                      <LoaderCircleIcon
                        className="animate-spin"
                        data-icon="inline-start"
                      />
                    ) : (
                      <SaveIcon data-icon="inline-start" />
                    )}
                    {t("applyPolish")}
                  </Button>
                ) : null}
                {run.task === "detect_language" ? (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="w-full"
                    disabled={isBusy || isAiPending}
                    onClick={() => onSourceLanguageChange(run.output.trim())}
                  >
                    <LanguagesIcon data-icon="inline-start" />
                    {t("applyDetectedLanguage")}
                  </Button>
                ) : null}
              </div>
            ) : null}

            {editorialMetadataNode ? (
              <div className="border-t pt-4">{editorialMetadataNode}</div>
            ) : null}
          </div>
        ) : null}

        {tab === "settings" ? (
          <div className="space-y-5">
            <Field className="gap-1.5">
              <FieldLabel htmlFor="document-source-language" className="text-xs">
                {t("sourceLanguage")}
              </FieldLabel>
              <Input
                id="document-source-language"
                value={sourceLanguage}
                placeholder={t("sourceLanguagePlaceholder")}
                disabled={isBusy}
                className="h-8 text-xs"
                onChange={(event) => onSourceLanguageChange(event.target.value)}
              />
              <FieldDescription className="text-xs leading-5">
                {t("sourceLanguageDescription")}
              </FieldDescription>
            </Field>

            <Separator />

            <div className="space-y-2">
              <h3 className="text-xs font-medium text-foreground">
                {t("workspaceRevisionPointer")}
              </h3>
              <div className="space-y-1.5 rounded-md border bg-muted/30 p-3 text-xs">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-muted-foreground">
                    {t("workspaceDraftRevision")}
                  </span>
                  <span className="font-mono">{savedRevisionId.slice(0, 8)}</span>
                </div>
                <div className="flex items-center justify-between gap-2">
                  <span className="text-muted-foreground">
                    {t("workspacePublishedRevision")}
                  </span>
                  {isPublished && detail.document.published_revision_id ? (
                    <Badge variant="secondary" className="font-mono text-[11px]">
                      {detail.document.published_revision_id.slice(0, 8)}
                    </Badge>
                  ) : (
                    <span className="text-muted-foreground">
                      {t("workspaceNotPublishedYet")}
                    </span>
                  )}
                </div>
              </div>
            </div>

            {isPublished ? (
              <>
                <Separator />
                <InspectorPublicationTime
                  auth={auth}
                  documentId={detail.document.id}
                />
              </>
            ) : null}
          </div>
        ) : null}
      </div>
    </aside>
  )
}

function InspectorPublicationTime({
  auth,
  documentId,
}: {
  auth: AuthSdk
  documentId: string
}) {
  const queryClient = useQueryClient()
  const { t } = useI18n()
  const publicationTime = useQuery({
    queryKey: ["publication-time", documentId],
    queryFn: () =>
      request<PublicationTime>(
        `/api/v1/documents/${documentId}/publication`,
        auth
      ),
  })
  const [value, setValue] = useState<string | null>(null)
  const publicationValue =
    value ??
    (publicationTime.data?.published_at != null
      ? datetimeLocalValue(publicationTime.data.published_at)
      : "")
  const update = useMutation({
    mutationFn: () =>
      request<PublicationTime>(
        `/api/v1/documents/${documentId}/publication`,
        auth,
        {
          method: "PUT",
          body: JSON.stringify({
            published_at: Math.floor(
              new Date(publicationValue).getTime() / 1_000
            ),
          }),
        }
      ),
    onSuccess: () => {
      toast.success(t("publicationTimeSaved"))
      void queryClient.invalidateQueries({ queryKey: ["public-documents"] })
      void queryClient.invalidateQueries({
        queryKey: ["public-document", documentId],
      })
      void queryClient.invalidateQueries({ queryKey: ["public-user-profile"] })
    },
    onError: (error: Error) => toast.error(error.message),
  })

  if (publicationTime.isPending) return <Skeleton className="h-20 w-full" />
  if (publicationTime.error) {
    return (
      <p className="text-xs text-destructive">
        {publicationTime.error.message}
      </p>
    )
  }

  return (
    <Field className="gap-1.5">
      <FieldLabel htmlFor="document-publication-time" className="text-xs">
        <CalendarClockIcon className="size-3.5" />
        {t("publicationTime")}
      </FieldLabel>
      <FieldDescription className="text-xs leading-5">
        {t("publicationTimeDescription")}
      </FieldDescription>
      <Input
        id="document-publication-time"
        type="datetime-local"
        step={1}
        value={publicationValue}
        disabled={update.isPending}
        className="h-8 text-xs"
        onChange={(event) => setValue(event.target.value)}
      />
      <Button
        type="button"
        variant="outline"
        size="sm"
        className="w-full"
        disabled={
          update.isPending ||
          !publicationValue ||
          Number.isNaN(new Date(publicationValue).getTime())
        }
        onClick={() => update.mutate()}
      >
        {update.isPending ? (
          <LoaderCircleIcon
            className="animate-spin"
            data-icon="inline-start"
          />
        ) : (
          <SaveIcon data-icon="inline-start" />
        )}
        {t("savePublicationTime")}
      </Button>
    </Field>
  )
}
