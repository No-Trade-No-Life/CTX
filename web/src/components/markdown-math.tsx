import { useEffect, useRef, useState } from "react"
import { Node, mergeAttributes } from "@tiptap/core"
import {
  NodeViewWrapper,
  ReactNodeViewRenderer,
  type NodeViewProps,
} from "@tiptap/react"
import { Markdown as UxMarkdown } from "@zccz14/ux"
import { CheckIcon, PencilIcon, Trash2Icon } from "lucide-react"

import { Button } from "@/components/ui/button"
import { useI18n } from "@/lib/i18n"
import { cn } from "@/lib/utils"

function BlockMathView({
  node,
  selected,
  editor,
  updateAttributes,
  deleteNode,
}: NodeViewProps) {
  const { t } = useI18n()
  const storedLatex = String(node.attrs.latex ?? "")
  const [editing, setEditing] = useState(() => storedLatex.trim().length === 0)
  const [draft, setDraft] = useState(storedLatex)
  const textareaRef = useRef<HTMLTextAreaElement | null>(null)
  const isEditable = editor.isEditable

  useEffect(() => {
    if (!editing) return
    const el = textareaRef.current
    if (!el) return
    el.focus()
    el.setSelectionRange(el.value.length, el.value.length)
  }, [editing])

  const openEditor = () => {
    if (!isEditable) return
    setDraft(storedLatex)
    setEditing(true)
  }

  const commit = () => {
    const trimmed = draft.trim()
    if (trimmed !== storedLatex.trim()) {
      updateAttributes({ latex: trimmed })
    }
    if (trimmed.length > 0) {
      setEditing(false)
    }
  }

  const cancel = () => {
    setDraft(storedLatex)
    if (storedLatex.trim().length > 0) {
      setEditing(false)
    }
  }

  if (editing && isEditable) {
    return (
      <NodeViewWrapper
        className={cn(
          "markdown-block-math my-3 overflow-hidden rounded-lg border border-border bg-background shadow-xs",
          selected && "ring-2 ring-ring/50"
        )}
      >
        <div
          contentEditable={false}
          className="flex items-center justify-between gap-2 border-b border-border/60 bg-muted/50 px-3 py-1.5 text-[11px] text-muted-foreground select-none"
        >
          <span className="font-mono tracking-wide uppercase">KaTeX</span>
          <div className="flex items-center gap-1">
            <Button
              type="button"
              variant="ghost"
              size="xs"
              className="h-5 gap-1 px-1.5 text-[11px]"
              onMouseDown={(event) => event.preventDefault()}
              onClick={commit}
            >
              <CheckIcon className="size-3" />
              {t("editorBlockDone")}
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="xs"
              className="h-5 px-1.5 text-[11px] text-destructive hover:text-destructive"
              aria-label={t("editorBlockDelete")}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => deleteNode()}
            >
              <Trash2Icon className="size-3" />
            </Button>
          </div>
        </div>
        {draft.trim() ? (
          <div
            contentEditable={false}
            className="overflow-x-auto border-b border-border/50 bg-background px-4 py-3 text-center"
          >
            <UxMarkdown content={`$$\n${draft.trim()}\n$$`} />
          </div>
        ) : null}
        <div contentEditable={false} className="bg-muted/30 p-3">
          <textarea
            ref={textareaRef}
            rows={Math.max(2, Math.min(8, draft.split("\n").length))}
            value={draft}
            placeholder={t("editorMathPlaceholder")}
            aria-label={t("editorMathFormula")}
            className="block w-full resize-y border-0 bg-transparent font-mono text-xs leading-6 text-foreground outline-none placeholder:text-muted-foreground/60"
            onChange={(event) => setDraft(event.target.value)}
            onBlur={commit}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault()
                cancel()
              } else if (
                (event.metaKey || event.ctrlKey) &&
                event.key === "Enter"
              ) {
                event.preventDefault()
                commit()
              }
            }}
          />
        </div>
      </NodeViewWrapper>
    )
  }

  return (
    <NodeViewWrapper
      className={cn(
        "markdown-block-math group relative my-3 rounded-lg transition-colors",
        isEditable && "cursor-pointer hover:bg-muted/40",
        selected && "ring-2 ring-ring/50"
      )}
    >
      <div
        contentEditable={false}
        className="overflow-x-auto px-3 py-2 text-center"
        onClick={openEditor}
      >
        {storedLatex.trim() ? (
          <UxMarkdown content={`$$\n${storedLatex.trim()}\n$$`} />
        ) : (
          <span className="text-sm text-muted-foreground">
            {t("editorMathPlaceholder")}
          </span>
        )}
      </div>
      {isEditable ? (
        <div
          contentEditable={false}
          className="pointer-events-none absolute top-1.5 right-1.5 flex items-center gap-1 opacity-0 transition-opacity group-hover:pointer-events-auto group-hover:opacity-100"
        >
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
        </div>
      ) : null}
    </NodeViewWrapper>
  )
}

function InlineMathView({
  node,
  selected,
  editor,
  updateAttributes,
}: NodeViewProps) {
  const { t } = useI18n()
  const storedLatex = String(node.attrs.latex ?? "")
  const [editing, setEditing] = useState(() => storedLatex.trim().length === 0)
  const [draft, setDraft] = useState(storedLatex)
  const inputRef = useRef<HTMLInputElement | null>(null)
  const isEditable = editor.isEditable

  useEffect(() => {
    if (!editing) return
    const el = inputRef.current
    if (!el) return
    el.focus()
    el.select()
  }, [editing])

  const openEditor = () => {
    if (!isEditable) return
    setDraft(storedLatex)
    setEditing(true)
  }

  const commit = () => {
    const trimmed = draft.trim()
    if (trimmed !== storedLatex.trim()) {
      updateAttributes({ latex: trimmed })
    }
    if (trimmed.length > 0) {
      setEditing(false)
    }
  }

  const cancel = () => {
    setDraft(storedLatex)
    if (storedLatex.trim().length > 0) {
      setEditing(false)
    }
  }

  if (editing && isEditable) {
    return (
      <NodeViewWrapper
        as="span"
        className="markdown-inline-math markdown-inline-math--editing mx-0.5 inline-flex items-center gap-1 rounded border border-ring/60 bg-muted/60 px-1.5 py-0.5 align-baseline"
      >
        <span contentEditable={false} className="font-mono text-xs text-muted-foreground">
          $
        </span>
        <input
          ref={inputRef}
          type="text"
          value={draft}
          aria-label={t("editorMathFormula")}
          size={Math.max(6, Math.min(40, draft.length + 2))}
          className="border-0 bg-transparent font-mono text-xs text-foreground outline-none"
          onChange={(event) => setDraft(event.target.value)}
          onBlur={commit}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault()
              commit()
            } else if (event.key === "Escape") {
              event.preventDefault()
              cancel()
            }
          }}
        />
        <span contentEditable={false} className="font-mono text-xs text-muted-foreground">
          $
        </span>
      </NodeViewWrapper>
    )
  }

  return (
    <NodeViewWrapper
      as="span"
      className={cn(
        "markdown-inline-math mx-0.5 inline rounded px-0.5 align-baseline transition-colors",
        isEditable && "cursor-pointer hover:bg-muted/70",
        selected && "ring-2 ring-ring/50"
      )}
      onClick={openEditor}
    >
      <span contentEditable={false} className="markdown-inline-math__rendered">
        <UxMarkdown content={`$${storedLatex.trim()}$`} />
      </span>
    </NodeViewWrapper>
  )
}

export const BlockMath = Node.create({
  name: "blockMath",
  group: "block",
  atom: true,
  selectable: true,

  addAttributes() {
    return {
      latex: {
        default: "",
      },
    }
  },

  parseHTML() {
    return [
      {
        tag: 'div[data-type="block-math"]',
        getAttrs: (element) => ({
          latex:
            typeof element === "string"
              ? ""
              : (element.getAttribute("data-latex") ?? ""),
        }),
      },
    ]
  },

  renderHTML({ node, HTMLAttributes }) {
    return [
      "div",
      mergeAttributes(HTMLAttributes, {
        "data-type": "block-math",
        "data-latex": String(node.attrs.latex ?? ""),
      }),
    ]
  },

  addNodeView() {
    return ReactNodeViewRenderer(BlockMathView)
  },

  markdownTokenName: "blockMath",

  markdownTokenizer: {
    name: "blockMath",
    level: "block",
    start(src: string) {
      return src.indexOf("$$")
    },
    tokenize(src: string) {
      const match = src.match(
        /^\$\$(?:[ \t]*\n([\s\S]*?)\n[ \t]*\$\$|[ \t]*([^\n]+?)[ \t]*\$\$)(?:[ \t]*(?:\n|$))/
      )
      if (!match) return undefined
      const latex = (match[1] ?? match[2] ?? "").trim()
      return {
        type: "blockMath",
        raw: match[0],
        text: latex,
      }
    },
  },

  parseMarkdown(token) {
    return {
      type: "blockMath",
      attrs: {
        latex: String(token.text ?? "").trim(),
      },
    }
  },

  renderMarkdown(node) {
    const latex = String(node.attrs?.latex ?? "").trim()
    return latex ? `$$\n${latex}\n$$` : "$$\n\n$$"
  },
})

export const InlineMath = Node.create({
  name: "inlineMath",
  group: "inline",
  inline: true,
  atom: true,
  selectable: true,

  addAttributes() {
    return {
      latex: {
        default: "",
      },
    }
  },

  parseHTML() {
    return [
      {
        tag: 'span[data-type="inline-math"]',
        getAttrs: (element) => ({
          latex:
            typeof element === "string"
              ? ""
              : (element.getAttribute("data-latex") ?? ""),
        }),
      },
    ]
  },

  renderHTML({ node, HTMLAttributes }) {
    return [
      "span",
      mergeAttributes(HTMLAttributes, {
        "data-type": "inline-math",
        "data-latex": String(node.attrs.latex ?? ""),
      }),
    ]
  },

  addNodeView() {
    return ReactNodeViewRenderer(InlineMathView)
  },

  markdownTokenName: "inlineMath",

  markdownTokenizer: {
    name: "inlineMath",
    level: "inline",
    start(src: string) {
      for (let i = 0; i < src.length; i += 1) {
        if (src[i] !== "$") continue
        if (i > 0 && src[i - 1] === "\\") continue
        if (src[i + 1] === "$") {
          i += 1
          continue
        }
        return i
      }
      return -1
    },
    tokenize(src: string) {
      const match = src.match(/^\$(?!\$)(?!\s)((?:\\.|[^$\\\n])+?)(?<!\s)\$(?!\$)/)
      if (!match) return undefined
      const body = match[1].trim()
      if (!body || /^\d+(?:[.,]\d+)?\s/.test(body)) return undefined
      return {
        type: "inlineMath",
        raw: match[0],
        text: body,
      }
    },
  },

  parseMarkdown(token) {
    return {
      type: "inlineMath",
      attrs: {
        latex: String(token.text ?? "").trim(),
      },
    }
  },

  renderMarkdown(node) {
    const latex = String(node.attrs?.latex ?? "").trim()
    return `$${latex}$`
  },
})
