import { useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { LinkitUserInfo, LinkitUserPicker } from "linkit-react-components"
import {
  CheckCircle2Icon,
  CopyIcon,
  ExternalLinkIcon,
  Globe2Icon,
  LoaderCircleIcon,
  LockIcon,
  RotateCcwIcon,
  UploadCloudIcon,
  XIcon,
} from "lucide-react"
import { toast } from "sonner"

import { Button } from "@/components/ui/button"
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover"
import { Separator } from "@/components/ui/separator"
import { request, type AuthSdk } from "@/lib/api"
import { useI18n } from "@/lib/i18n"
import type {
  DocumentDetail,
  DocumentReader,
  DocumentVisibility,
} from "@/lib/types"
import { cn } from "@/lib/utils"

export function DocumentPublishPopover({
  auth,
  detail,
  hasUnpublishedChanges,
  isPublishing,
  isUpdatingVisibility,
  isUnpublishing,
  disabled,
  onPublish,
  onChangeVisibility,
  onUnpublish,
  onOpenPublic,
}: {
  auth: AuthSdk
  detail: DocumentDetail
  hasUnpublishedChanges: boolean
  isPublishing: boolean
  isUpdatingVisibility: boolean
  isUnpublishing: boolean
  disabled: boolean
  onPublish: (visibility: DocumentVisibility) => void
  onChangeVisibility: (visibility: DocumentVisibility) => void
  onUnpublish: () => void
  onOpenPublic: () => void
}) {
  const { locale, t } = useI18n()
  const queryClient = useQueryClient()
  const [open, setOpen] = useState(false)
  const [draftVisibility, setDraftVisibility] =
    useState<DocumentVisibility>("public")

  const documentId = detail.document.id
  const isPublished = detail.document.status === "published"
  const isPrivate = isPublished && detail.document.visibility === "private"
  const isProfile = detail.document.kind === "profile"
  const isBusy = isPublishing || isUpdatingVisibility || isUnpublishing

  const readersQueryKey = ["document-readers", documentId]
  const readers = useQuery({
    queryKey: readersQueryKey,
    queryFn: () =>
      request<DocumentReader[]>(
        `/api/v1/documents/${documentId}/readers`,
        auth
      ),
    enabled: open && isPrivate && !isProfile,
  })

  const invalidateReaders = () =>
    void queryClient.invalidateQueries({ queryKey: readersQueryKey })

  const grant = useMutation({
    mutationFn: (userId: string) =>
      request<void>(
        `/api/v1/documents/${documentId}/readers/${encodeURIComponent(userId)}`,
        auth,
        { method: "PUT" }
      ),
    onSuccess: invalidateReaders,
    onError: (error: Error) => toast.error(error.message),
  })

  const revoke = useMutation({
    mutationFn: (userId: string) =>
      request<void>(
        `/api/v1/documents/${documentId}/readers/${encodeURIComponent(userId)}`,
        auth,
        { method: "DELETE" }
      ),
    onSuccess: invalidateReaders,
    onError: (error: Error) => toast.error(error.message),
  })

  const publicUrl = isProfile
    ? `${window.location.origin}/u/${detail.document.owner_id}`
    : `${window.location.origin}/p/${documentId}`

  const copyPublicLink = () => {
    void navigator.clipboard
      .writeText(publicUrl)
      .then(() => toast.success(t("workspaceLinkCopied")))
      .catch((error: Error) => toast.error(error.message))
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        render={
          <Button
            type="button"
            size="sm"
            variant={isPublished ? "outline" : "default"}
            disabled={disabled && !isPublished}
            className="gap-1.5"
          />
        }
      >
        {isBusy ? (
          <LoaderCircleIcon className="size-3.5 animate-spin" />
        ) : isPrivate ? (
          <LockIcon className="size-3.5" />
        ) : (
          <Globe2Icon className="size-3.5" />
        )}
        <span>
          {!isPublished
            ? t("publish")
            : isPrivate
              ? t("workspacePublishedPrivateLabel")
              : t("workspacePublishedPublicLabel")}
        </span>
        {isPublished && !hasUnpublishedChanges ? (
          <span className="size-1.5 rounded-full bg-emerald-500" />
        ) : null}
      </PopoverTrigger>
      <PopoverContent align="end" className="w-88 space-y-4">
        {!isPublished ? (
          <>
            <div>
              <h3 className="text-sm font-semibold">{t("publishDialogTitle")}</h3>
              <p className="mt-0.5 text-xs text-muted-foreground">
                {t("publishVisibilityQuestion")}
              </p>
            </div>
            <div
              role="radiogroup"
              aria-label={t("publishVisibilityQuestion")}
              className="grid gap-2"
            >
              {(["public", "private"] as const).map((option) => (
                <button
                  key={option}
                  type="button"
                  role="radio"
                  aria-checked={draftVisibility === option}
                  className={cn(
                    "rounded-md border px-3 py-2.5 text-left transition-colors focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
                    draftVisibility === option
                      ? "border-primary bg-primary/5"
                      : "hover:bg-muted/60"
                  )}
                  onClick={() => setDraftVisibility(option)}
                >
                  <span className="flex items-center gap-2 text-sm font-medium">
                    {option === "public" ? (
                      <Globe2Icon className="size-3.5" />
                    ) : (
                      <LockIcon className="size-3.5" />
                    )}
                    {t(
                      option === "public"
                        ? "publishPublicOption"
                        : "publishPrivateOption"
                    )}
                  </span>
                  <span className="mt-1 block text-xs leading-5 text-muted-foreground">
                    {t(
                      option === "public"
                        ? "publishPublicDescription"
                        : "publishPrivateDescription"
                    )}
                  </span>
                </button>
              ))}
            </div>
            <Button
              type="button"
              className="w-full"
              disabled={disabled || isBusy}
              onClick={() => {
                onPublish(draftVisibility)
                setOpen(false)
              }}
            >
              {isPublishing ? (
                <LoaderCircleIcon
                  className="animate-spin"
                  data-icon="inline-start"
                />
              ) : (
                <Globe2Icon data-icon="inline-start" />
              )}
              {t("workspacePublishNow")}
            </Button>
          </>
        ) : (
          <>
            <div className="flex items-start justify-between gap-2">
              <div className="min-w-0">
                <h3 className="text-sm font-semibold">
                  {t("workspaceShareAndPublish")}
                </h3>
                <p
                  className={cn(
                    "mt-0.5 flex items-center gap-1 text-xs",
                    hasUnpublishedChanges
                      ? "text-amber-600 dark:text-amber-400"
                      : "text-emerald-600 dark:text-emerald-400"
                  )}
                >
                  {hasUnpublishedChanges ? (
                    <UploadCloudIcon className="size-3.5 shrink-0" />
                  ) : (
                    <CheckCircle2Icon className="size-3.5 shrink-0" />
                  )}
                  <span>
                    {hasUnpublishedChanges
                      ? t("workspaceHasUnpublishedChanges")
                      : t("workspaceLiveInSync")}
                  </span>
                </p>
              </div>
              <div className="flex shrink-0 items-center gap-1">
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  aria-label={t("workspaceCopyLink")}
                  title={t("workspaceCopyLink")}
                  onClick={copyPublicLink}
                >
                  <CopyIcon className="size-3.5" />
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  aria-label={t(
                    isPrivate ? "viewPrivateArticle" : "viewPublicArticle"
                  )}
                  title={t(
                    isPrivate ? "viewPrivateArticle" : "viewPublicArticle"
                  )}
                  onClick={() => {
                    setOpen(false)
                    onOpenPublic()
                  }}
                >
                  <ExternalLinkIcon className="size-3.5" />
                </Button>
              </div>
            </div>

            {hasUnpublishedChanges ? (
              <Button
                type="button"
                size="sm"
                className="w-full"
                disabled={disabled || isBusy}
                onClick={() => onPublish(detail.document.visibility)}
              >
                {isPublishing ? (
                  <LoaderCircleIcon
                    className="animate-spin"
                    data-icon="inline-start"
                  />
                ) : (
                  <UploadCloudIcon data-icon="inline-start" />
                )}
                {t("workspaceSyncDraftNow")}
              </Button>
            ) : null}

            <div className="space-y-2">
              <div className="grid grid-cols-2 gap-1.5 rounded-md bg-muted p-1">
                {(["public", "private"] as const).map((option) => {
                  const selected = detail.document.visibility === option
                  return (
                    <Button
                      key={option}
                      type="button"
                      size="sm"
                      variant={selected ? "secondary" : "ghost"}
                      className={cn(
                        "h-8 text-xs shadow-none",
                        selected && "bg-background shadow-xs"
                      )}
                      disabled={isBusy || selected}
                      onClick={() => onChangeVisibility(option)}
                    >
                      {option === "public" ? (
                        <Globe2Icon className="size-3.5" />
                      ) : (
                        <LockIcon className="size-3.5" />
                      )}
                      {t(
                        option === "public"
                          ? "publishPublicOption"
                          : "publishPrivateOption"
                      )}
                    </Button>
                  )
                })}
              </div>
              <p className="text-xs leading-5 text-muted-foreground">
                {t("workspaceVisibilityNotice")}
              </p>
            </div>

            {isPrivate && !isProfile ? (
              <div className="space-y-2.5 border-t pt-3">
                <p className="text-xs font-medium text-foreground">
                  {t("privateAccessAddLabel")}
                </p>
                <LinkitUserPicker
                  lang={locale}
                  label={t("privateAccessAddLabel")}
                  placeholder={t("privateAccessAddPlaceholder")}
                  value=""
                  disabled={grant.isPending}
                  onValueChange={(userId) => {
                    if (userId) grant.mutate(userId)
                  }}
                />
                {readers.isPending ? (
                  <LoaderCircleIcon className="size-4 animate-spin text-muted-foreground" />
                ) : readers.error ? (
                  <p className="text-xs text-destructive">
                    {readers.error.message}
                  </p>
                ) : (readers.data ?? []).length === 0 ? (
                  <p className="text-xs text-muted-foreground">
                    {t("privateAccessEmpty")}
                  </p>
                ) : (
                  <div className="max-h-36 divide-y overflow-y-auto rounded-md border px-2">
                    {(readers.data ?? []).map((reader) => (
                      <div
                        key={reader.user_id}
                        className="flex items-center justify-between gap-2 py-1.5"
                      >
                        <LinkitUserInfo userId={reader.user_id} compact />
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon-xs"
                          aria-label={t("privateAccessRemove")}
                          disabled={revoke.isPending}
                          onClick={() => revoke.mutate(reader.user_id)}
                        >
                          <XIcon className="size-3.5" />
                        </Button>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            ) : null}

            <Separator />
            <div className="flex items-center justify-between gap-2">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="text-muted-foreground hover:text-destructive"
                disabled={isBusy}
                onClick={() => {
                  onUnpublish()
                  setOpen(false)
                }}
              >
                {isUnpublishing ? (
                  <LoaderCircleIcon
                    className="animate-spin"
                    data-icon="inline-start"
                  />
                ) : (
                  <RotateCcwIcon data-icon="inline-start" />
                )}
                {t("workspaceUnpublish")}
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={copyPublicLink}
              >
                <CopyIcon data-icon="inline-start" />
                {t("workspaceCopyLink")}
              </Button>
            </div>
          </>
        )}
      </PopoverContent>
    </Popover>
  )
}
