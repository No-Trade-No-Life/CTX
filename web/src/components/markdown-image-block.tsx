import { useEffect, useRef, useState } from "react"
import Image from "@tiptap/extension-image"
import {
  NodeViewWrapper,
  ReactNodeViewRenderer,
  type NodeViewProps,
} from "@tiptap/react"
import {
  CheckIcon,
  ExternalLinkIcon,
  ImageOffIcon,
  PencilIcon,
  Trash2Icon,
  XIcon,
} from "lucide-react"

import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { useI18n } from "@/lib/i18n"
import { cn } from "@/lib/utils"

function MarkdownImageView({
  node,
  selected,
  editor,
  updateAttributes,
  deleteNode,
}: NodeViewProps) {
  const { t } = useI18n()
  const storedSrc = String(node.attrs.src ?? "")
  const storedAlt = String(node.attrs.alt ?? "")
  const [editing, setEditing] = useState(() => storedSrc.trim().length === 0)
  const [srcDraft, setSrcDraft] = useState(storedSrc)
  const [altDraft, setAltDraft] = useState(storedAlt)
  const [failedSrc, setFailedSrc] = useState<string | null>(null)
  const srcInputRef = useRef<HTMLInputElement | null>(null)
  const isEditable = editor.isEditable
  const loadFailed = failedSrc === storedSrc

  useEffect(() => {
    if (!editing) return
    srcInputRef.current?.focus()
  }, [editing])

  const openEditor = () => {
    if (!isEditable) return
    setSrcDraft(storedSrc)
    setAltDraft(storedAlt)
    setEditing(true)
  }

  const commit = () => {
    const nextSrc = srcDraft.trim()
    const nextAlt = altDraft.trim()
    if (!nextSrc) {
      deleteNode()
      return
    }
    if (nextSrc !== storedSrc || nextAlt !== storedAlt) {
      updateAttributes({ src: nextSrc, alt: nextAlt })
      if (nextSrc !== storedSrc) setFailedSrc(null)
    }
    setEditing(false)
  }

  const cancel = () => {
    setSrcDraft(storedSrc)
    setAltDraft(storedAlt)
    if (storedSrc.trim()) {
      setEditing(false)
    }
  }

  return (
    <NodeViewWrapper
      className={cn(
        "markdown-image-block group relative my-4 rounded-lg",
        selected && "ring-2 ring-ring/50"
      )}
    >
      <figure contentEditable={false} className="m-0">
        {storedSrc && !loadFailed ? (
          <div className="relative overflow-hidden rounded-md">
            <img
              src={storedSrc}
              alt={storedAlt}
              className={cn(
                "block max-h-[34rem] w-auto max-w-full rounded-md",
                isEditable && "cursor-pointer"
              )}
              onDoubleClick={openEditor}
              onError={() => setFailedSrc(storedSrc)}
            />
            {isEditable && !editing ? (
              <div className="pointer-events-none absolute top-2 right-2 flex items-center gap-1 opacity-0 transition-opacity group-hover:pointer-events-auto group-hover:opacity-100">
                <Button
                  type="button"
                  variant="secondary"
                  size="xs"
                  className="h-6 gap-1 px-2 text-[11px] shadow-xs"
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={openEditor}
                >
                  <PencilIcon className="size-3" />
                  {t("editorBlockEdit")}
                </Button>
                <a
                  href={storedSrc}
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex h-6 items-center gap-1 rounded-md bg-secondary px-2 text-[11px] font-medium text-secondary-foreground shadow-xs hover:bg-secondary/80"
                  aria-label={t("editorImageOpen")}
                >
                  <ExternalLinkIcon className="size-3" />
                </a>
                <Button
                  type="button"
                  variant="secondary"
                  size="xs"
                  className="h-6 px-1.5 text-destructive shadow-xs hover:text-destructive"
                  aria-label={t("editorBlockDelete")}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => deleteNode()}
                >
                  <Trash2Icon className="size-3" />
                </Button>
              </div>
            ) : null}
          </div>
        ) : (
          <div
            className={cn(
              "flex items-center justify-between gap-3 rounded-lg border border-dashed border-border bg-muted/35 px-4 py-4 text-sm text-muted-foreground",
              isEditable && "cursor-pointer hover:bg-muted/55"
            )}
            onClick={openEditor}
          >
            <div className="flex min-w-0 items-center gap-2">
              <ImageOffIcon className="size-4 shrink-0" />
              <span className="truncate">
                {storedSrc ? t("editorImageLoadFailed") : t("editorInsertImageUrl")}
              </span>
            </div>
            {isEditable ? (
              <Button
                type="button"
                variant="outline"
                size="xs"
                onClick={(event) => {
                  event.stopPropagation()
                  openEditor()
                }}
              >
                {t("editorBlockEdit")}
              </Button>
            ) : null}
          </div>
        )}

        {!editing && storedAlt ? (
          <figcaption
            className={cn(
              "mt-1.5 text-xs text-muted-foreground",
              isEditable && "cursor-pointer hover:text-foreground"
            )}
            onClick={openEditor}
          >
            {storedAlt}
          </figcaption>
        ) : null}
      </figure>

      {editing && isEditable ? (
        <div
          contentEditable={false}
          className="mt-2 space-y-2 rounded-lg border border-border bg-muted/30 p-3"
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault()
              cancel()
            } else if (event.key === "Enter") {
              event.preventDefault()
              commit()
            }
          }}
        >
          <div className="grid gap-2 sm:grid-cols-2">
            <Input
              ref={srcInputRef}
              value={srcDraft}
              placeholder={t("editorInsertUrl")}
              aria-label={t("editorImageUrlLabel")}
              className="h-8 bg-background text-xs"
              onChange={(event) => setSrcDraft(event.target.value)}
            />
            <Input
              value={altDraft}
              placeholder={t("editorImageAltPlaceholder")}
              aria-label={t("editorImageAltLabel")}
              className="h-8 bg-background text-xs"
              onChange={(event) => setAltDraft(event.target.value)}
            />
          </div>
          <div className="flex items-center justify-end gap-1.5">
            <Button
              type="button"
              variant="ghost"
              size="xs"
              onMouseDown={(event) => event.preventDefault()}
              onClick={cancel}
            >
              <XIcon className="size-3" />
              {t("cancel")}
            </Button>
            <Button
              type="button"
              variant="secondary"
              size="xs"
              onMouseDown={(event) => event.preventDefault()}
              onClick={commit}
            >
              <CheckIcon className="size-3" />
              {t("editorBlockDone")}
            </Button>
          </div>
        </div>
      ) : null}
    </NodeViewWrapper>
  )
}

export const MarkdownImage = Image.extend({
  addNodeView() {
    return ReactNodeViewRenderer(MarkdownImageView)
  },
})
