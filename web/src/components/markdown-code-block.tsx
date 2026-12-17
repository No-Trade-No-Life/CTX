import { useState } from "react"
import { NodeViewContent, NodeViewWrapper, type NodeViewProps } from "@tiptap/react"
import { Markdown } from "@zccz14/ux"
import { Code2Icon, EyeIcon } from "lucide-react"

import { Button } from "@/components/ui/button"
import { useI18n } from "@/lib/i18n"
import { cn } from "@/lib/utils"

export function MarkdownCodeBlock({ node, selected }: NodeViewProps) {
  const { t } = useI18n()
  const language = String(node.attrs.language ?? "").trim().toLowerCase()
  const isMermaid = language === "mermaid"
  const source = node.textContent
  const [editingMermaid, setEditingMermaid] = useState(
    () => source.trim().length === 0
  )

  const showMermaidDiagram =
    isMermaid && !editingMermaid && source.trim().length > 0

  return (
    <NodeViewWrapper
      className={cn(
        "markdown-code-block group relative my-3 overflow-hidden rounded-lg border border-border/70",
        isMermaid && "markdown-code-block--mermaid",
        selected && "ring-2 ring-ring/50"
      )}
    >
      <div
        contentEditable={false}
        className="flex items-center justify-between gap-2 border-b border-border/60 bg-muted/60 px-3 py-1 text-[11px] text-muted-foreground select-none"
      >
        <span className="font-mono tracking-wide uppercase">
          {language || "code"}
        </span>
        {isMermaid ? (
          <Button
            type="button"
            variant="ghost"
            size="xs"
            className="h-5 gap-1 px-1.5 text-[11px]"
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => setEditingMermaid((value) => !value)}
          >
            {showMermaidDiagram ? (
              <>
                <Code2Icon className="size-3" />
                {t("editorMermaidEdit")}
              </>
            ) : (
              <>
                <EyeIcon className="size-3" />
                {t("editorMermaidDiagram")}
              </>
            )}
          </Button>
        ) : null}
      </div>

      {showMermaidDiagram ? (
        <div
          contentEditable={false}
          className="cursor-pointer overflow-x-auto bg-background p-4"
          onDoubleClick={() => setEditingMermaid(true)}
        >
          <Markdown content={`\`\`\`mermaid\n${source}\n\`\`\``} />
        </div>
      ) : null}

      <pre
        className={cn(
          "overflow-x-auto bg-muted px-4 py-3 text-[0.8125em] leading-[1.55] text-foreground",
          showMermaidDiagram && "hidden"
        )}
      >
        <NodeViewContent as="div" className="font-mono whitespace-pre" />
      </pre>
    </NodeViewWrapper>
  )
}
