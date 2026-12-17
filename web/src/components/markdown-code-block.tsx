import { useState } from "react"
import {
  NodeViewContent,
  NodeViewWrapper,
  type NodeViewProps,
} from "@tiptap/react"
import { Markdown } from "@zccz14/ux"
import { Code2Icon, EyeIcon } from "lucide-react"

import { Button } from "@/components/ui/button"
import { useI18n } from "@/lib/i18n"
import { cn } from "@/lib/utils"

export function MarkdownCodeBlock({
  node,
  selected,
  editor,
  updateAttributes,
}: NodeViewProps) {
  const { t } = useI18n()
  const language = String(node.attrs.language ?? "").trim().toLowerCase()
  const isMermaid = language === "mermaid"
  const source = node.textContent
  const isEditable = editor.isEditable
  const [editingMermaid, setEditingMermaid] = useState(
    () => source.trim().length === 0
  )
  const [editingLanguage, setEditingLanguage] = useState(false)
  const [languageDraft, setLanguageDraft] = useState(language)

  const showMermaidDiagram =
    isMermaid && !editingMermaid && source.trim().length > 0

  const commitLanguage = () => {
    const next = languageDraft.trim().toLowerCase()
    if (next !== language) {
      updateAttributes({ language: next || null })
      if (next === "mermaid" && source.trim().length > 0) {
        setEditingMermaid(false)
      }
    }
    setEditingLanguage(false)
  }

  if (showMermaidDiagram) {
    return (
      <NodeViewWrapper
        className={cn(
          "markdown-code-block markdown-code-block--mermaid group relative my-4 rounded-lg transition-colors",
          isEditable && "cursor-pointer hover:bg-muted/35",
          selected && "ring-2 ring-ring/50"
        )}
      >
        <div
          contentEditable={false}
          className="overflow-x-auto px-2 py-3"
          onDoubleClick={() => {
            if (isEditable) setEditingMermaid(true)
          }}
        >
          <Markdown content={`\`\`\`mermaid\n${source}\n\`\`\``} />
        </div>
        {isEditable ? (
          <div
            contentEditable={false}
            className="pointer-events-none absolute top-1.5 right-1.5 opacity-0 transition-opacity group-hover:pointer-events-auto group-hover:opacity-100"
          >
            <Button
              type="button"
              variant="secondary"
              size="xs"
              className="h-6 gap-1 px-2 text-[11px] shadow-xs"
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => setEditingMermaid(true)}
            >
              <Code2Icon className="size-3" />
              {t("editorMermaidEdit")}
            </Button>
          </div>
        ) : null}
        <pre className="hidden">
          <NodeViewContent as="div" />
        </pre>
      </NodeViewWrapper>
    )
  }

  return (
    <NodeViewWrapper
      className={cn(
        "markdown-code-block group relative my-3 overflow-hidden rounded-lg border border-border/60 bg-muted",
        isMermaid && "markdown-code-block--mermaid",
        selected && "ring-2 ring-ring/50"
      )}
    >
      <div
        contentEditable={false}
        className="flex items-center justify-between gap-2 border-b border-border/50 bg-muted/80 px-3 py-1 text-[11px] text-muted-foreground select-none"
      >
        {editingLanguage && isEditable ? (
          <input
            type="text"
            autoFocus
            value={languageDraft}
            placeholder="code"
            aria-label={t("editorCodeLanguage")}
            className="w-28 rounded border border-border bg-background px-1.5 py-0.5 font-mono text-[11px] text-foreground outline-none"
            onChange={(event) => setLanguageDraft(event.target.value)}
            onBlur={commitLanguage}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault()
                commitLanguage()
              } else if (event.key === "Escape") {
                event.preventDefault()
                setLanguageDraft(language)
                setEditingLanguage(false)
              }
            }}
          />
        ) : (
          <button
            type="button"
            disabled={!isEditable}
            className="font-mono tracking-wide uppercase hover:text-foreground disabled:cursor-default"
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => {
              setLanguageDraft(language)
              setEditingLanguage(true)
            }}
          >
            {language || "code"}
          </button>
        )}
        {isMermaid && source.trim().length > 0 ? (
          <Button
            type="button"
            variant="ghost"
            size="xs"
            className="h-5 gap-1 px-1.5 text-[11px]"
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => setEditingMermaid(false)}
          >
            <EyeIcon className="size-3" />
            {t("editorMermaidDiagram")}
          </Button>
        ) : null}
      </div>

      <pre className="overflow-x-auto bg-muted px-4 py-3 text-[0.8125em] leading-[1.55] text-foreground">
        <NodeViewContent as="div" className="font-mono whitespace-pre" />
      </pre>

      {isMermaid && source.trim().length > 0 ? (
        <div
          contentEditable={false}
          className="overflow-x-auto border-t border-border/50 bg-background px-4 py-3"
        >
          <Markdown content={`\`\`\`mermaid\n${source}\n\`\`\``} />
        </div>
      ) : null}
    </NodeViewWrapper>
  )
}
