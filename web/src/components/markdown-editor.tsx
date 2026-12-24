import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ChangeEvent,
  type ClipboardEvent,
  type DragEvent,
  type ReactNode,
} from "react"
import { createPortal } from "react-dom"
import Placeholder from "@tiptap/extension-placeholder"
import TableCell from "@tiptap/extension-table-cell"
import TableHeader from "@tiptap/extension-table-header"
import TableRow from "@tiptap/extension-table-row"
import TaskItem from "@tiptap/extension-task-item"
import TaskList from "@tiptap/extension-task-list"
import Typography from "@tiptap/extension-typography"
import { Table } from "@tiptap/extension-table"
import { Markdown } from "@tiptap/markdown"
import { BubbleMenu } from "@tiptap/react/menus"
import {
  EditorContent,
  ReactNodeViewRenderer,
  type Editor,
  useEditor,
  useEditorState,
} from "@tiptap/react"
import StarterKit from "@tiptap/starter-kit"
import {
  BoldIcon,
  Code2Icon,
  SigmaIcon,
  FileCode2Icon,
  FileTextIcon,
  Heading1Icon,
  Heading2Icon,
  Heading3Icon,
  ImageIcon,
  ImageUpIcon,
  LinkIcon,
  ListChecksIcon,
  ListIcon,
  ListOrderedIcon,
  LoaderCircleIcon,
  MinusIcon,
  PilcrowIcon,
  PlusIcon,
  QuoteIcon,
  Redo2Icon,
  SparklesIcon,
  StrikethroughIcon,
  Table2Icon,
  Trash2Icon,
  Undo2Icon,
  type LucideIcon,
} from "lucide-react"

import { toast } from "sonner"

import {
  AiImageDialog,
  type AiImageConfirmPayload,
} from "@/components/ai-image-dialog"
import { MarkdownCodeBlock } from "@/components/markdown-code-block"
import { MarkdownImage } from "@/components/markdown-image-block"
import { BlockMath, InlineMath } from "@/components/markdown-math"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Textarea } from "@/components/ui/textarea"
import { useI18n } from "@/lib/i18n"
import {
  createIllustrationJobId,
  generatingImageSrc,
  listIllustrationJobs,
  removeIllustrationJob,
  startIllustrationJob,
  subscribeIllustrationJobs,
} from "@/lib/illustration-jobs"
import type {
  GenerateImageRequest,
  GeneratedMedia,
  SuggestImagePromptRequest,
  SuggestedImagePrompt,
} from "@/lib/types"
import { cn } from "@/lib/utils"

export type EditorMode = "wysiwyg" | "markdown"
type EmbedKind = "image" | "link"

export type EditorHeading = {
  id: string
  level: 1 | 2 | 3
  text: string
  pos: number
}

type DocumentReference = {
  id: string
  title: string
  status: "draft" | "published"
}

type MarkdownEditorProps = {
  value: string
  disabled?: boolean
  onChange: (value: string) => void
  documentTitle?: string
  onImageUpload: (image: File) => Promise<string>
  onImageGenerate?: (input: GenerateImageRequest) => Promise<GeneratedMedia>
  onSuggestImagePrompt?: (
    input: SuggestImagePromptRequest,
    signal?: AbortSignal
  ) => Promise<SuggestedImagePrompt>
  onEditorReady?: (editor: Editor | null) => void
  onHeadingsChange?: (headings: EditorHeading[]) => void
  documentReferences?: DocumentReference[]
  currentDocumentId?: string
  titleSlot?: ReactNode
  headerSlot?: ReactNode
  returnDocumentLabel?: string
  sourceLabel?: string
  insertMathLabel?: string
  markdownLabel: string
  placeholder: string
  commandsLabel: string
  insertLinkLabel: string
  insertDocumentLinkLabel: string
  insertImageLabel: string
  uploadImageFileLabel: string
  generateImageLabel?: string
  dropImageHintLabel: string
  imageUploadingLabel: string
  imageUploadFailedLabel: string
  insertUrlLabel: string
  insertLabel: string
  cancelLabel: string
  searchDocumentsLabel: string
  noReferenceDocumentsLabel: string
  draftLabel: string
  tableAddRowLabel: string
  tableAddColLabel: string
  tableDeleteRowLabel: string
  tableDeleteColLabel: string
  tableDeleteTableLabel: string
}

type SlashCommand = {
  id: string
  label: string
  description: string
  keywords: string
  icon: LucideIcon
  run: (
    editor: Editor,
    helpers: { pickImageFile: () => void; openAiImageDialog: () => void }
  ) => void
}

type SlashMenu = {
  from: number
  query: string
  top: number
  left: number
}

const WorkspaceStarterKit = StarterKit.extend({
  addExtensions() {
    const parent = this.parent?.() ?? []
    return parent.map((extension) => {
      if (extension.name !== "codeBlock") return extension
      return (
        extension as unknown as {
          extend: (config: Record<string, unknown>) => typeof extension
        }
      ).extend({
        addNodeView() {
          return ReactNodeViewRenderer(MarkdownCodeBlock)
        },
      })
    })
  },
})

const slashCommands: SlashCommand[] = [
  {
    id: "text",
    label: "Text",
    description: "Plain paragraph / 正文段落",
    keywords: "text paragraph p 正文 段落",
    icon: PilcrowIcon,
    run: (editor) => editor.chain().focus().setParagraph().run(),
  },
  {
    id: "heading-1",
    label: "Heading 1",
    description: "Large section heading / 一级标题",
    keywords: "h1 heading 1 title 标题 一级标题",
    icon: Heading1Icon,
    run: (editor) => editor.chain().focus().toggleHeading({ level: 1 }).run(),
  },
  {
    id: "heading-2",
    label: "Heading 2",
    description: "Medium section heading / 二级标题",
    keywords: "h2 heading 2 subtitle 标题 二级标题",
    icon: Heading2Icon,
    run: (editor) => editor.chain().focus().toggleHeading({ level: 2 }).run(),
  },
  {
    id: "heading-3",
    label: "Heading 3",
    description: "Small section heading / 三级标题",
    keywords: "h3 heading 3 标题 三级标题",
    icon: Heading3Icon,
    run: (editor) => editor.chain().focus().toggleHeading({ level: 3 }).run(),
  },
  {
    id: "bulleted-list",
    label: "Bulleted list",
    description: "Unordered list / 无序列表",
    keywords: "ul bullet list 无序列表 列表",
    icon: ListIcon,
    run: (editor) => editor.chain().focus().toggleBulletList().run(),
  },
  {
    id: "numbered-list",
    label: "Numbered list",
    description: "Ordered list / 有序列表",
    keywords: "ol ordered numbered list 有序列表 编号",
    icon: ListOrderedIcon,
    run: (editor) => editor.chain().focus().toggleOrderedList().run(),
  },
  {
    id: "task-list",
    label: "To-do list",
    description: "Checkable tasks / 待办清单",
    keywords: "todo task checklist 待办 任务 清单",
    icon: ListChecksIcon,
    run: (editor) => editor.chain().focus().toggleTaskList().run(),
  },
  {
    id: "quote",
    label: "Quote",
    description: "Call out a quotation / 引用块",
    keywords: "quote blockquote 引用",
    icon: QuoteIcon,
    run: (editor) => editor.chain().focus().toggleBlockquote().run(),
  },
  {
    id: "code",
    label: "Code block",
    description: "Code block / 代码块",
    keywords: "code pre 代码 代码块",
    icon: FileCode2Icon,
    run: (editor) => editor.chain().focus().toggleCodeBlock().run(),
  },
  {
    id: "mermaid",
    label: "Mermaid diagram",
    description: "Flowchart or sequence diagram / Mermaid 图表",
    keywords: "mermaid diagram flowchart graph 图表 流程图",
    icon: Code2Icon,
    run: (editor) =>
      editor.chain().focus().setCodeBlock({ language: "mermaid" }).run(),
  },
  {
    id: "math",
    label: "Math formula",
    description: "KaTeX equation block / 数学公式块",
    keywords: "math katex latex formula equation 公式 数学",
    icon: SigmaIcon,
    run: (editor) =>
      editor
        .chain()
        .focus()
        .insertContent({ type: "blockMath", attrs: { latex: "" } })
        .run(),
  },
  {
    id: "table",
    label: "Table",
    description: "Three-column table / 表格",
    keywords: "table grid 表格",
    icon: Table2Icon,
    run: (editor) =>
      editor
        .chain()
        .focus()
        .insertTable({ rows: 3, cols: 3, withHeaderRow: true })
        .run(),
  },
  {
    id: "image",
    label: "Upload image",
    description: "Upload PNG, JPEG, GIF, or WebP / 上传图片",
    keywords: "image img photo picture upload 图片 上传",
    icon: ImageUpIcon,
    run: (_editor, helpers) => helpers.pickImageFile(),
  },
  {
    id: "ai-image",
    label: "AI illustration",
    description: "Insert explanatory illustration / AI 插入说明图",
    keywords: "ai image illustration diagram explain generate draw art 插图 说明图 示意图 生成 画图",
    icon: SparklesIcon,
    run: (_editor, helpers) => helpers.openAiImageDialog(),
  },
  {
    id: "divider",
    label: "Divider",
    description: "Horizontal rule / 分割线",
    keywords: "hr divider rule line 分割线",
    icon: MinusIcon,
    run: (editor) => editor.chain().focus().setHorizontalRule().run(),
  },
]

function markdownFromEditor(editor: Editor) {
  return editor.getMarkdown().replace(/\n$/, "")
}

function extractHeadings(editor: Editor): EditorHeading[] {
  const headings: EditorHeading[] = []
  let index = 0
  editor.state.doc.descendants((node, pos) => {
    if (node.type.name === "heading") {
      const rawLevel = Number(node.attrs.level ?? 1)
      const level = (rawLevel === 1 || rawLevel === 2 || rawLevel === 3
        ? rawLevel
        : 3) as 1 | 2 | 3
      const text = node.textContent.trim()
      if (text) {
        headings.push({
          id: `heading-${index++}-${pos}`,
          level,
          text,
          pos,
        })
      }
    }
  })
  return headings
}

function findSlashMenu(editor: Editor): SlashMenu | null {
  const { from, empty } = editor.state.selection
  if (!empty) return null

  const start = Math.max(1, from - 48)
  const text = editor.state.doc.textBetween(start, from, "\n", "\0")
  const match = /(?:^|\s)\/([\p{L}\p{N}-]*)$/u.exec(text)
  if (!match) return null

  const slashOffset = match[0].lastIndexOf("/")
  const position = start + text.length - match[0].length + slashOffset
  const coordinates = editor.view.coordsAtPos(from)
  const menuWidth = 288
  const menuHeight = 344
  const top =
    coordinates.bottom + menuHeight < window.innerHeight
      ? coordinates.bottom + 8
      : Math.max(12, coordinates.top - menuHeight - 8)

  return {
    from: position,
    query: match[1].toLocaleLowerCase(),
    top,
    left: Math.min(
      Math.max(12, coordinates.left),
      window.innerWidth - menuWidth - 12
    ),
  }
}

function EditorButton({
  active = false,
  label,
  onClick,
  children,
}: {
  active?: boolean
  label: string
  onClick: () => void
  children: ReactNode
}) {
  return (
    <Button
      type="button"
      variant={active ? "secondary" : "ghost"}
      size="icon-sm"
      aria-label={label}
      aria-pressed={active}
      title={label}
      onMouseDown={(event) => event.preventDefault()}
      onClick={onClick}
    >
      {children}
    </Button>
  )
}

function ToolbarSeparator() {
  return <span aria-hidden="true" className="mx-0.5 h-4 w-px bg-border" />
}

function imageFromDataTransfer(transfer: DataTransfer): File | null {
  const fromItems =
    Array.from(transfer.items)
      .find((item) => item.kind === "file" && item.type.startsWith("image/"))
      ?.getAsFile() ?? null
  if (fromItems) return fromItems
  return (
    Array.from(transfer.files).find((file) => file.type.startsWith("image/")) ??
    null
  )
}

export function MarkdownEditor({
  value,
  disabled = false,
  documentTitle = "",
  onChange,
  onImageUpload,
  onImageGenerate,
  onSuggestImagePrompt,
  onEditorReady,
  onHeadingsChange,
  documentReferences = [],
  currentDocumentId,
  titleSlot,
  headerSlot,
  returnDocumentLabel = "Back to document",
  sourceLabel,
  insertMathLabel = "Insert math block",
  markdownLabel,
  placeholder,
  commandsLabel,
  insertLinkLabel,
  insertDocumentLinkLabel,
  insertImageLabel,
  uploadImageFileLabel,
  generateImageLabel,
  dropImageHintLabel,
  imageUploadingLabel,
  imageUploadFailedLabel,
  insertUrlLabel,
  insertLabel,
  cancelLabel,
  searchDocumentsLabel,
  noReferenceDocumentsLabel,
  draftLabel,
  tableAddRowLabel,
  tableAddColLabel,
  tableDeleteRowLabel,
  tableDeleteColLabel,
  tableDeleteTableLabel,
}: MarkdownEditorProps) {
  const [mode, setMode] = useState<EditorMode>("wysiwyg")
  const [embedKind, setEmbedKind] = useState<EmbedKind | null>(null)
  const [embedUrl, setEmbedUrl] = useState("")
  const [isDocumentPickerOpen, setIsDocumentPickerOpen] = useState(false)
  const [documentQuery, setDocumentQuery] = useState("")
  const [slashMenu, setSlashMenu] = useState<SlashMenu | null>(null)
  const [selectedSlashIndex, setSelectedSlashIndex] = useState(0)
  const [imageUploadCount, setImageUploadCount] = useState(0)
  const [imageUploadFailed, setImageUploadFailed] = useState(false)
  const [isDraggingImage, setIsDraggingImage] = useState(false)
  const { t } = useI18n()
  const [isAiImageDialogOpen, setIsAiImageDialogOpen] = useState(false)
  const [aiImageContext, setAiImageContext] =
    useState<SuggestImagePromptRequest | null>(null)
  const pendingAiImageSelectionRef = useRef<
    | { mode: "wysiwyg"; from: number; to: number }
    | { mode: "markdown"; start: number; end: number }
    | null
  >(null)
  const valueRef = useRef(value)

  const fileInputRef = useRef<HTMLInputElement | null>(null)
  const textareaRef = useRef<HTMLTextAreaElement | null>(null)
  const slashMenuRef = useRef<SlashMenu | null>(null)
  const filteredCommandsRef = useRef<SlashCommand[]>([])
  const selectedSlashIndexRef = useRef(0)
  const runSlashCommandRef = useRef<(command: SlashCommand) => void>(() => {})
  const lastSyncedValueRef = useRef(value)
  const onChangeRef = useRef(onChange)
  const onEditorReadyRef = useRef(onEditorReady)
  const onHeadingsChangeRef = useRef(onHeadingsChange)

  useEffect(() => {
    valueRef.current = value
  }, [value])

  useEffect(() => {
    onChangeRef.current = onChange
    onEditorReadyRef.current = onEditorReady
    onHeadingsChangeRef.current = onHeadingsChange
  }, [onChange, onEditorReady, onHeadingsChange])

  const filteredCommands = useMemo(() => {
    const query = slashMenu?.query ?? ""
    return slashCommands.filter(
      (command) =>
        (command.id !== "ai-image" || Boolean(onImageGenerate)) &&
        `${command.label} ${command.description} ${command.keywords}`
          .toLocaleLowerCase()
          .includes(query)
    )
  }, [onImageGenerate, slashMenu?.query])

  useEffect(() => {
    slashMenuRef.current = slashMenu
  }, [slashMenu])

  const clampedSlashIndex =
    filteredCommands.length > 0
      ? Math.min(selectedSlashIndex, filteredCommands.length - 1)
      : 0

  useEffect(() => {
    filteredCommandsRef.current = filteredCommands
  }, [filteredCommands])

  useEffect(() => {
    selectedSlashIndexRef.current = clampedSlashIndex
  }, [clampedSlashIndex])

  const editor = useEditor(
    {
      extensions: [
        WorkspaceStarterKit.configure({
          heading: { levels: [1, 2, 3, 4, 5, 6] },
          link: {
            autolink: true,
            defaultProtocol: "https",
            openOnClick: false,
            HTMLAttributes: { rel: "noreferrer" },
          },
          underline: false,
        }),
        Markdown.configure({ indentation: { style: "space", size: 2 } }),
        MarkdownImage.configure({ allowBase64: false, inline: false }),
        BlockMath,
        InlineMath,
        TaskList,
        TaskItem.configure({ nested: true }),
        Table.configure({ resizable: false }),
        TableRow,
        TableHeader,
        TableCell,
        Placeholder.configure({ placeholder }),
        Typography,
      ],
      editorProps: {
        handleKeyDown: (_view, event) => {
          const menu = slashMenuRef.current
          const commands = filteredCommandsRef.current
          if (!menu || commands.length === 0) return false
          if (event.key === "ArrowDown") {
            event.preventDefault()
            setSelectedSlashIndex((index) => (index + 1) % commands.length)
            return true
          }
          if (event.key === "ArrowUp") {
            event.preventDefault()
            setSelectedSlashIndex(
              (index) => (index - 1 + commands.length) % commands.length
            )
            return true
          }
          if (event.key === "Enter" || event.key === "Tab") {
            event.preventDefault()
            const chosen = commands[selectedSlashIndexRef.current] ?? commands[0]
            if (chosen) runSlashCommandRef.current(chosen)
            return true
          }
          if (event.key === "Escape") {
            event.preventDefault()
            setSlashMenu(null)
            return true
          }
          return false
        },
      },
      content: value,
      contentType: "markdown",
      editable: !disabled,
      immediatelyRender: false,
      onUpdate: ({ editor: currentEditor, transaction }) => {
        if (!transaction.docChanged) return
        const nextMarkdown = markdownFromEditor(currentEditor)
        lastSyncedValueRef.current = nextMarkdown
        onChangeRef.current(nextMarkdown)
        setSlashMenu((prev) => { const next = findSlashMenu(currentEditor); if (prev?.query !== next?.query) setSelectedSlashIndex(0); return next })
        onHeadingsChangeRef.current?.(extractHeadings(currentEditor))
      },
      onSelectionUpdate: ({ editor: currentEditor }) => {
        setSlashMenu((prev) => { const next = findSlashMenu(currentEditor); if (prev?.query !== next?.query) setSelectedSlashIndex(0); return next })
      },
    },
    [placeholder]
  )

  useEffect(() => {
    onEditorReadyRef.current?.(editor)
    if (editor) onHeadingsChangeRef.current?.(extractHeadings(editor))
    return () => onEditorReadyRef.current?.(null)
  }, [editor])

  const editorState = useEditorState({
    editor,
    selector: ({ editor: currentEditor }) => ({
      bold: currentEditor?.isActive("bold") ?? false,
      italic: currentEditor?.isActive("italic") ?? false,
      strike: currentEditor?.isActive("strike") ?? false,
      code: currentEditor?.isActive("code") ?? false,
      heading1: currentEditor?.isActive("heading", { level: 1 }) ?? false,
      heading2: currentEditor?.isActive("heading", { level: 2 }) ?? false,
      heading3: currentEditor?.isActive("heading", { level: 3 }) ?? false,
      bulletList: currentEditor?.isActive("bulletList") ?? false,
      orderedList: currentEditor?.isActive("orderedList") ?? false,
      taskList: currentEditor?.isActive("taskList") ?? false,
      blockquote: currentEditor?.isActive("blockquote") ?? false,
      codeBlock: currentEditor?.isActive("codeBlock") ?? false,
      inTable: currentEditor?.isActive("table") ?? false,
      canUndo: currentEditor?.can().undo() ?? false,
      canRedo: currentEditor?.can().redo() ?? false,
    }),
  })

  useEffect(() => {
    if (!editor || mode !== "wysiwyg") return
    if (value === lastSyncedValueRef.current) return
    lastSyncedValueRef.current = value
    if (markdownFromEditor(editor) === value) return
    editor.commands.setContent(value, {
      contentType: "markdown",
      emitUpdate: false,
    })
    onHeadingsChangeRef.current?.(extractHeadings(editor))
  }, [editor, mode, value])

  useEffect(() => {
    editor?.setEditable(!disabled, false)
  }, [disabled, editor])

  useEffect(() => {
    const clearSlashMenu = () => setSlashMenu(null)
    window.addEventListener("resize", clearSlashMenu)
    window.addEventListener("scroll", clearSlashMenu, true)
    return () => {
      window.removeEventListener("resize", clearSlashMenu)
      window.removeEventListener("scroll", clearSlashMenu, true)
    }
  }, [])

  const referenceDocuments = useMemo(() => {
    const query = documentQuery.trim().toLocaleLowerCase()
    return documentReferences.filter(
      (document) =>
        document.id !== currentDocumentId &&
        document.title.toLocaleLowerCase().includes(query)
    )
  }, [currentDocumentId, documentQuery, documentReferences])

  const pickImageFile = useCallback(() => {
    if (disabled) return
    fileInputRef.current?.click()
  }, [disabled])

  const openAiImageDialog = useCallback(() => {
    if (disabled || !onImageGenerate) return
    if (mode === "markdown") {
      const element = textareaRef.current
      const start = element?.selectionStart ?? value.length
      const end = element?.selectionEnd ?? value.length
      pendingAiImageSelectionRef.current = { mode: "markdown", start, end }
      setAiImageContext({
        title: documentTitle,
        before: value.slice(0, start),
        after: value.slice(end),
      })
    } else if (editor) {
      const { from, to } = editor.state.selection
      pendingAiImageSelectionRef.current = { mode: "wysiwyg", from, to }
      setAiImageContext({
        title: documentTitle,
        before: editor.state.doc.textBetween(0, from, "\n\n"),
        after: editor.state.doc.textBetween(
          to,
          editor.state.doc.content.size,
          "\n\n"
        ),
      })
    } else {
      pendingAiImageSelectionRef.current = null
      setAiImageContext({
        title: documentTitle,
        before: value,
        after: "",
      })
    }
    setIsDocumentPickerOpen(false)
    setEmbedKind(null)
    setIsAiImageDialogOpen(true)
  }, [disabled, documentTitle, editor, mode, onImageGenerate, value])

  const startBackgroundImageGeneration = useCallback(
    (payload: AiImageConfirmPayload) => {
      if (!onImageGenerate) return
      const target = pendingAiImageSelectionRef.current
      pendingAiImageSelectionRef.current = null
      const jobId = createIllustrationJobId()
      const placeholderSrc = generatingImageSrc(jobId)

      startIllustrationJob(
        {
          id: jobId,
          prompt: payload.prompt,
          alt: payload.alt,
          size: payload.size,
          quality: payload.quality,
        },
        onImageGenerate,
        (settled) => {
          if (settled.status === "succeeded") {
            toast.success(t("editorGenerateImageReadyToast"))
          } else if (settled.status === "failed") {
            toast.error(settled.error || t("editorGenerateImageFailed"))
          }
        }
      )

      if (mode === "markdown") {
        const currentValue = valueRef.current
        const start =
          target?.mode === "markdown"
            ? Math.min(target.start, currentValue.length)
            : currentValue.length
        const end =
          target?.mode === "markdown"
            ? Math.min(Math.max(target.end, start), currentValue.length)
            : currentValue.length
        const beforeText = currentValue.slice(0, start)
        const afterText = currentValue.slice(end)
        const leading =
          beforeText.length > 0 && !beforeText.endsWith("\n") ? "\n\n" : ""
        const trailing =
          afterText.length > 0 && !afterText.startsWith("\n") ? "\n\n" : ""
        const snippet = `${leading}![${payload.alt}](${placeholderSrc})${trailing}`
        const nextValue = `${beforeText}${snippet}${afterText}`
        onChange(nextValue)
        const nextCursor = start + snippet.length
        window.requestAnimationFrame(() => {
          const element = textareaRef.current
          if (!element) return
          element.focus()
          element.setSelectionRange(nextCursor, nextCursor)
        })
        return
      }

      if (!editor) return
      const docSize = editor.state.doc.content.size
      const range =
        target?.mode === "wysiwyg"
          ? {
              from: Math.min(target.from, docSize),
              to: Math.min(target.to, docSize),
            }
          : editor.state.selection
      const trailingText = editor.state.doc
        .textBetween(range.to, docSize, "\n")
        .trim()
      const nodes =
        trailingText.length === 0
          ? [
              {
                type: "image",
                attrs: { src: placeholderSrc, alt: payload.alt },
              },
              { type: "paragraph" },
            ]
          : {
              type: "image",
              attrs: { src: placeholderSrc, alt: payload.alt },
            }
      editor.chain().focus().insertContentAt(range, nodes).run()
    },
    [editor, mode, onChange, onImageGenerate, t]
  )

  useEffect(() => {
    if (mode !== "markdown") return
    const reconcileMarkdownPlaceholders = () => {
      let current = valueRef.current
      let updated = false
      const completedIds: string[] = []
      const element = textareaRef.current
      const isFocused = element !== null && document.activeElement === element
      let selectionStart = element?.selectionStart ?? 0
      let selectionEnd = element?.selectionEnd ?? 0

      for (const job of listIllustrationJobs()) {
        if (job.status !== "succeeded" || !job.media) continue
        const placeholder = generatingImageSrc(job.id)
        const index = current.indexOf(placeholder)
        if (index === -1) continue
        const delta = job.media.url.length - placeholder.length
        current =
          current.slice(0, index) +
          job.media.url +
          current.slice(index + placeholder.length)
        if (isFocused) {
          if (selectionStart > index) {
            selectionStart = Math.max(index, selectionStart + delta)
          }
          if (selectionEnd > index) {
            selectionEnd = Math.max(index, selectionEnd + delta)
          }
        }
        updated = true
        completedIds.push(job.id)
      }

      if (!updated) return
      valueRef.current = current
      onChangeRef.current(current)
      for (const id of completedIds) {
        removeIllustrationJob(id)
      }
      if (isFocused && element) {
        const start = selectionStart
        const end = selectionEnd
        window.requestAnimationFrame(() => {
          element.setSelectionRange(start, end)
        })
      }
    }

    reconcileMarkdownPlaceholders()
    return subscribeIllustrationJobs(reconcileMarkdownPlaceholders)
  }, [mode])

  const runSlashCommand = useCallback(
    (command: SlashCommand) => {
      if (!editor || !slashMenu) return
      editor
        .chain()
        .focus()
        .deleteRange({ from: slashMenu.from, to: editor.state.selection.from })
        .run()
      setSlashMenu(null)
      command.run(editor, { pickImageFile, openAiImageDialog })
    },
    [editor, openAiImageDialog, pickImageFile, slashMenu]
  )

  useEffect(() => {
    runSlashCommandRef.current = runSlashCommand
  }, [runSlashCommand])

  const uploadImage = useCallback(
    (image: File, onUploaded: (url: string) => void) => {
      setImageUploadFailed(false)
      setImageUploadCount((count) => count + 1)
      void onImageUpload(image)
        .then(onUploaded)
        .catch(() => setImageUploadFailed(true))
        .finally(() => setImageUploadCount((count) => count - 1))
    },
    [onImageUpload]
  )

  const insertImageFileAtSelection = useCallback(
    (image: File) => {
      if (disabled) return
      if (mode === "markdown") {
        const element = textareaRef.current
        const start = element?.selectionStart ?? value.length
        const end = element?.selectionEnd ?? value.length
        uploadImage(image, (url) => {
          onChange(`${value.slice(0, start)}![](${url})${value.slice(end)}`)
        })
        return
      }
      if (!editor) return
      const { from, to } = editor.state.selection
      uploadImage(image, (url) => {
        editor
          .chain()
          .focus()
          .insertContentAt(
            { from, to },
            { type: "image", attrs: { src: url, alt: "" } }
          )
          .run()
      })
    },
    [disabled, editor, mode, onChange, uploadImage, value]
  )

  const handleFileInputChange = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0]
    event.target.value = ""
    if (!file || !file.type.startsWith("image/")) return
    insertImageFileAtSelection(file)
  }

  const insertEmbed = () => {
    const url = embedUrl.trim()
    if (!editor || !embedKind || !url) return
    const chain = editor.chain().focus()
    if (embedKind === "image") chain.setImage({ src: url, alt: "" })
    else if (editor.state.selection.empty) {
      chain.insertContent({
        type: "text",
        text: url,
        marks: [
          {
            type: "link",
            attrs: { href: url, target: null, rel: "noreferrer" },
          },
        ],
      })
    } else chain.setLink({ href: url, target: null, rel: "noreferrer" })
    chain.run()
    setEmbedUrl("")
    setEmbedKind(null)
  }

  const insertDocumentReference = (document: DocumentReference) => {
    if (!editor || document.status !== "published") return
    editor
      .chain()
      .focus()
      .insertContent({
        type: "text",
        text: document.title,
        marks: [
          {
            type: "link",
            attrs: {
              href: `/p/${document.id}`,
              target: null,
              rel: "noreferrer",
            },
          },
        ],
      })
      .run()
    setDocumentQuery("")
    setIsDocumentPickerOpen(false)
  }

  const pasteImageInEditor = useCallback(
    (event: ClipboardEvent<HTMLDivElement>) => {
      const image = imageFromDataTransfer(event.clipboardData)
      if (!editor || !image || disabled) return
      event.preventDefault()
      insertImageFileAtSelection(image)
    },
    [disabled, editor, insertImageFileAtSelection]
  )

  const pasteImageInMarkdown = useCallback(
    (event: ClipboardEvent<HTMLTextAreaElement>) => {
      const image = imageFromDataTransfer(event.clipboardData)
      if (!image || disabled) return
      event.preventDefault()
      insertImageFileAtSelection(image)
    },
    [disabled, insertImageFileAtSelection]
  )

  const handleDragOver = (event: DragEvent<HTMLDivElement>) => {
    if (disabled) return
    if (Array.from(event.dataTransfer.types).includes("Files")) {
      event.preventDefault()
      setIsDraggingImage(true)
    }
  }

  const handleDragLeave = (event: DragEvent<HTMLDivElement>) => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
      setIsDraggingImage(false)
    }
  }

  const handleDrop = (event: DragEvent<HTMLDivElement>) => {
    setIsDraggingImage(false)
    if (disabled) return
    const image = imageFromDataTransfer(event.dataTransfer)
    if (!image) return
    event.preventDefault()
    insertImageFileAtSelection(image)
  }

  const openEmbedForm = (kind: EmbedKind) => {
    setIsDocumentPickerOpen(false)
    setEmbedKind(kind)
  }

  const openDocumentPicker = () => {
    setEmbedKind(null)
    setIsDocumentPickerOpen(true)
  }

  if (!editor || !editorState) return null

  return (
    <div
      className={cn(
        "markdown-editor relative flex h-full min-h-0 min-w-0 flex-col",
        isDraggingImage && "ring-2 ring-primary/50"
      )}
      data-mode={mode}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
    >
      <input
        ref={fileInputRef}
        type="file"
        accept="image/png,image/jpeg,image/gif,image/webp"
        className="sr-only"
        aria-hidden="true"
        tabIndex={-1}
        onChange={handleFileInputChange}
      />
      <div
        role="toolbar"
        aria-label={commandsLabel}
        aria-orientation="horizontal"
        className="markdown-editor__toolbar"
      >
        <div className="flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto">
          {mode === "wysiwyg" ? (
            <>
              <EditorButton
                label="Undo"
                onClick={() => editor.chain().focus().undo().run()}
              >
                <Undo2Icon />
              </EditorButton>
              <EditorButton
                label="Redo"
                onClick={() => editor.chain().focus().redo().run()}
              >
                <Redo2Icon />
              </EditorButton>
              <ToolbarSeparator />
              <EditorButton
                active={editorState.heading1}
                label="Heading 1"
                onClick={() =>
                  editor.chain().focus().toggleHeading({ level: 1 }).run()
                }
              >
                <Heading1Icon />
              </EditorButton>
              <EditorButton
                active={editorState.heading2}
                label="Heading 2"
                onClick={() =>
                  editor.chain().focus().toggleHeading({ level: 2 }).run()
                }
              >
                <Heading2Icon />
              </EditorButton>
              <EditorButton
                active={editorState.heading3}
                label="Heading 3"
                onClick={() =>
                  editor.chain().focus().toggleHeading({ level: 3 }).run()
                }
              >
                <Heading3Icon />
              </EditorButton>
              <ToolbarSeparator />
              <EditorButton
                active={editorState.bold}
                label="Bold"
                onClick={() => editor.chain().focus().toggleBold().run()}
              >
                <BoldIcon />
              </EditorButton>
              <EditorButton
                active={editorState.italic}
                label="Italic"
                onClick={() => editor.chain().focus().toggleItalic().run()}
              >
                <span className="font-serif text-base italic">I</span>
              </EditorButton>
              <EditorButton
                active={editorState.strike}
                label="Strikethrough"
                onClick={() => editor.chain().focus().toggleStrike().run()}
              >
                <StrikethroughIcon />
              </EditorButton>
              <EditorButton
                active={editorState.code}
                label="Inline code"
                onClick={() => editor.chain().focus().toggleCode().run()}
              >
                <Code2Icon />
              </EditorButton>
              <ToolbarSeparator />
              <EditorButton
                active={editorState.bulletList}
                label="Bulleted list"
                onClick={() => editor.chain().focus().toggleBulletList().run()}
              >
                <ListIcon />
              </EditorButton>
              <EditorButton
                active={editorState.orderedList}
                label="Numbered list"
                onClick={() => editor.chain().focus().toggleOrderedList().run()}
              >
                <ListOrderedIcon />
              </EditorButton>
              <EditorButton
                active={editorState.taskList}
                label="To-do list"
                onClick={() => editor.chain().focus().toggleTaskList().run()}
              >
                <ListChecksIcon />
              </EditorButton>
              <EditorButton
                active={editorState.blockquote}
                label="Quote"
                onClick={() => editor.chain().focus().toggleBlockquote().run()}
              >
                <QuoteIcon />
              </EditorButton>
              <EditorButton
                active={editorState.codeBlock}
                label="Code block"
                onClick={() => editor.chain().focus().toggleCodeBlock().run()}
              >
                <FileCode2Icon />
              </EditorButton>
              <EditorButton
                label="Table"
                onClick={() =>
                  editor
                    .chain()
                    .focus()
                    .insertTable({ rows: 3, cols: 3, withHeaderRow: true })
                    .run()
                }
              >
                <Table2Icon />
              </EditorButton>
              <EditorButton
                label={insertMathLabel}
                onClick={() =>
                  editor
                    .chain()
                    .focus()
                    .insertContent({ type: "blockMath", attrs: { latex: "" } })
                    .run()
                }
              >
                <SigmaIcon />
              </EditorButton>
              <ToolbarSeparator />
              <EditorButton
                label={insertLinkLabel}
                onClick={() => openEmbedForm("link")}
              >
                <LinkIcon />
              </EditorButton>
              <EditorButton
                active={isDocumentPickerOpen}
                label={insertDocumentLinkLabel}
                onClick={openDocumentPicker}
              >
                <FileTextIcon />
              </EditorButton>
              <EditorButton label={uploadImageFileLabel} onClick={pickImageFile}>
                <ImageUpIcon />
              </EditorButton>
              {onImageGenerate ? (
                <EditorButton
                  active={isAiImageDialogOpen}
                  label={generateImageLabel ?? "AI illustration"}
                  onClick={openAiImageDialog}
                >
                  <SparklesIcon />
                </EditorButton>
              ) : null}
              <EditorButton
                label={insertImageLabel}
                onClick={() => openEmbedForm("image")}
              >
                <ImageIcon />
              </EditorButton>
            </>
          ) : (
            <div className="flex items-center gap-1">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={disabled}
                onClick={pickImageFile}
              >
                <ImageUpIcon data-icon="inline-start" />
                {uploadImageFileLabel}
              </Button>
              {onImageGenerate ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={disabled}
                  onClick={openAiImageDialog}
                >
                  <SparklesIcon data-icon="inline-start" />
                  {generateImageLabel ?? "AI illustration"}
                </Button>
              ) : null}
            </div>
          )}
        </div>
        <div className="ml-auto flex shrink-0 items-center gap-1 border-l pl-2">
          {imageUploadCount > 0 ? (
            <span
              role="status"
              aria-label={imageUploadingLabel}
              title={imageUploadingLabel}
            >
              <LoaderCircleIcon className="size-3.5 animate-spin" />
            </span>
          ) : null}
          <Button
            type="button"
            size="sm"
            variant={mode === "markdown" ? "secondary" : "ghost"}
            className="gap-1.5 text-xs"
            aria-pressed={mode === "markdown"}
            onClick={() =>
              setMode((current) =>
                current === "markdown" ? "wysiwyg" : "markdown"
              )
            }
          >
            <FileCode2Icon className="size-3.5" />
            {mode === "markdown"
              ? returnDocumentLabel
              : (sourceLabel ?? markdownLabel)}
          </Button>
        </div>
      </div>

      {mode === "wysiwyg" && editorState.inTable ? (
        <div className="flex flex-wrap items-center gap-1 border-b bg-muted/40 px-2 py-1 text-xs">
          <Button
            type="button"
            variant="ghost"
            size="xs"
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => editor.chain().focus().addRowAfter().run()}
          >
            <PlusIcon className="size-3" />
            {tableAddRowLabel}
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="xs"
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => editor.chain().focus().addColumnAfter().run()}
          >
            <PlusIcon className="size-3" />
            {tableAddColLabel}
          </Button>
          <ToolbarSeparator />
          <Button
            type="button"
            variant="ghost"
            size="xs"
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => editor.chain().focus().deleteRow().run()}
          >
            {tableDeleteRowLabel}
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="xs"
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => editor.chain().focus().deleteColumn().run()}
          >
            {tableDeleteColLabel}
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="xs"
            className="text-destructive hover:text-destructive"
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => editor.chain().focus().deleteTable().run()}
          >
            <Trash2Icon className="size-3" />
            {tableDeleteTableLabel}
          </Button>
        </div>
      ) : null}

      {isDraggingImage ? (
        <div className="pointer-events-none absolute inset-0 z-20 flex items-center justify-center rounded-md bg-background/80 backdrop-blur-[1px]">
          <div className="flex items-center gap-2 rounded-lg border border-dashed border-primary bg-background px-4 py-2 text-sm font-medium text-primary shadow-sm">
            <ImageUpIcon className="size-4" />
            {dropImageHintLabel}
          </div>
        </div>
      ) : null}

      {imageUploadFailed ? (
        <p
          role="alert"
          className="border-b bg-destructive/5 px-3 py-2 text-sm text-destructive"
        >
          {imageUploadFailedLabel}
        </p>
      ) : null}

      {embedKind ? (
        <div className="markdown-editor__embed-form">
          <Input
            autoFocus
            aria-label={insertUrlLabel}
            placeholder={insertUrlLabel}
            value={embedUrl}
            disabled={disabled}
            onChange={(event) => setEmbedUrl(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") insertEmbed()
              if (event.key === "Escape") setEmbedKind(null)
            }}
          />
          <Button
            type="button"
            size="sm"
            disabled={!embedUrl.trim() || disabled}
            onClick={insertEmbed}
          >
            {insertLabel}
          </Button>
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={() => setEmbedKind(null)}
          >
            {cancelLabel}
          </Button>
        </div>
      ) : null}

      {isDocumentPickerOpen ? (
        <div className="border-b bg-muted px-3 py-2">
          <div className="flex flex-wrap items-center gap-2">
            <Input
              autoFocus
              aria-label={searchDocumentsLabel}
              placeholder={searchDocumentsLabel}
              value={documentQuery}
              disabled={disabled}
              onChange={(event) => setDocumentQuery(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") setIsDocumentPickerOpen(false)
              }}
            />
            <Button
              type="button"
              size="sm"
              variant="ghost"
              onClick={() => setIsDocumentPickerOpen(false)}
            >
              {cancelLabel}
            </Button>
          </div>
          <div
            aria-label={insertDocumentLinkLabel}
            className="mt-2 max-h-56 overflow-y-auto rounded-md border bg-background p-1"
          >
            {referenceDocuments.length === 0 ? (
              <p className="px-2 py-2 text-sm text-muted-foreground">
                {noReferenceDocumentsLabel}
              </p>
            ) : (
              referenceDocuments.map((document) => {
                const isPublished = document.status === "published"
                return (
                  <Button
                    key={document.id}
                    type="button"
                    variant="ghost"
                    disabled={!isPublished || disabled}
                    className="h-auto w-full justify-between gap-3 px-2 py-2 text-left"
                    onClick={() => insertDocumentReference(document)}
                  >
                    <span className="min-w-0 truncate">{document.title}</span>
                    {!isPublished ? (
                      <span className="shrink-0 text-xs text-muted-foreground">
                        {draftLabel}
                      </span>
                    ) : null}
                  </Button>
                )
              })
            )}
          </div>
        </div>
      ) : null}

      {mode === "wysiwyg" ? (
        <div
          className="min-h-0 flex-1 overflow-y-auto"
          onClick={(event) => {
            if (event.target === event.currentTarget && !disabled) {
              editor.commands.focus("end")
            }
          }}
        >
          <div className="mx-auto w-full max-w-[72ch] px-6 pt-10 pb-28 sm:px-10">
            {titleSlot}
            {headerSlot}
            <EditorContent
              editor={editor}
              className="markdown-editor__canvas"
              onPaste={pasteImageInEditor}
            />
          </div>
          <BubbleMenu
            editor={editor}
            shouldShow={({ state }) => !state.selection.empty}
            className="markdown-editor__bubble-menu"
          >
            <EditorButton
              active={editorState.bold}
              label="Bold"
              onClick={() => editor.chain().focus().toggleBold().run()}
            >
              <BoldIcon />
            </EditorButton>
            <EditorButton
              active={editorState.italic}
              label="Italic"
              onClick={() => editor.chain().focus().toggleItalic().run()}
            >
              <span className="font-serif text-base italic">I</span>
            </EditorButton>
            <EditorButton
              active={editorState.strike}
              label="Strikethrough"
              onClick={() => editor.chain().focus().toggleStrike().run()}
            >
              <StrikethroughIcon />
            </EditorButton>
            <EditorButton
              active={editorState.code}
              label="Inline code"
              onClick={() => editor.chain().focus().toggleCode().run()}
            >
              <Code2Icon />
            </EditorButton>
            <EditorButton
              label={insertLinkLabel}
              onClick={() => openEmbedForm("link")}
            >
              <LinkIcon />
            </EditorButton>
          </BubbleMenu>
          {slashMenu && filteredCommands.length > 0
            ? createPortal(
                <div
                  role="listbox"
                  aria-label={commandsLabel}
                  className="markdown-editor__slash-menu"
                  style={{ top: slashMenu.top, left: slashMenu.left }}
                >
                  <p className="px-3 pt-2.5 pb-1 text-xs font-medium text-muted-foreground">
                    {commandsLabel}
                  </p>
                  <div className="max-h-72 overflow-y-auto px-1.5 pb-1.5">
                    {filteredCommands.map((command, index) => {
                      const Icon = command.icon
                      const isSelected = index === clampedSlashIndex
                      return (
                        <Button
                          key={command.id}
                          type="button"
                          role="option"
                          aria-selected={isSelected}
                          variant={isSelected ? "secondary" : "ghost"}
                          className="h-auto w-full justify-start gap-2 px-2 py-2 text-left"
                          onMouseEnter={() => setSelectedSlashIndex(index)}
                          onMouseDown={(event) => event.preventDefault()}
                          onClick={() => runSlashCommand(command)}
                        >
                          <span className="grid size-7 shrink-0 place-items-center rounded-md bg-muted">
                            <Icon className="size-3.5" />
                          </span>
                          <span className="min-w-0">
                            <span className="block text-sm font-medium">
                              {command.label}
                            </span>
                            <span className="block truncate text-xs font-normal text-muted-foreground">
                              {command.description}
                            </span>
                          </span>
                        </Button>
                      )
                    })}
                  </div>
                </div>,
                document.body
              )
            : null}
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
          <div className="mx-auto flex min-h-full w-full max-w-[72ch] flex-col px-6 pt-10 pb-28 sm:px-10">
            {titleSlot}
            {headerSlot}
            <Textarea
              ref={textareaRef}
              aria-label={markdownLabel}
              className={cn(
                "markdown-editor__source min-h-[28rem] flex-1 resize-none rounded-none border-0 bg-transparent px-0 font-mono text-sm leading-6 shadow-none focus-visible:ring-0",
                disabled && "cursor-not-allowed"
              )}
              value={value}
              disabled={disabled}
              placeholder={placeholder}
              onPaste={pasteImageInMarkdown}
              onChange={(event) => onChange(event.target.value)}
            />
          </div>
        </div>
      )}
      {onImageGenerate ? (
        <AiImageDialog
          open={isAiImageDialogOpen}
          context={aiImageContext}
          onOpenChange={setIsAiImageDialogOpen}
          onSuggestPrompt={onSuggestImagePrompt}
          onConfirm={startBackgroundImageGeneration}
        />
      ) : null}
    </div>
  )
}
