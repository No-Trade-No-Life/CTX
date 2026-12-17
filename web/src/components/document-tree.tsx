import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import {
  DndContext,
  DragOverlay,
  MouseSensor,
  TouchSensor,
  closestCenter,
  useDraggable,
  useDroppable,
  useSensor,
  useSensors,
  type DragEndEvent,
  type DragMoveEvent,
  type DragStartEvent,
} from "@dnd-kit/core"
import { useMutation, useQueryClient } from "@tanstack/react-query"
import {
  ChevronRightIcon,
  CopyIcon,
  ExternalLinkIcon,
  FileTextIcon,
  LockIcon,
  MoreHorizontalIcon,
  PlusIcon,
  Trash2Icon,
} from "lucide-react"
import { toast } from "sonner"

import { Button } from "@/components/ui/button"
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu"
import { request, type AuthSdk } from "@/lib/api"
import { useI18n } from "@/lib/i18n"
import type { Document, DocumentDetail } from "@/lib/types"
import { cn } from "@/lib/utils"

type DropZone = "before" | "inside" | "after"

type TreeItem = {
  document: Document
  depth: number
  childCount: number
}

type Placement = { parentId: string | null; afterId: string | null }

const EMPTY_SET: ReadonlySet<string> = new Set()

export function DocumentTree({
  documents,
  auth,
  activeDocumentId,
  searchQuery = "",
  onSelect,
  onCreateChild,
  onViewPublic,
  onDeleteRequest,
}: {
  documents: Document[]
  auth: AuthSdk
  activeDocumentId?: string
  searchQuery?: string
  onSelect: (documentId: string) => void
  onCreateChild: (parentId: string) => void
  onViewPublic: (documentId: string) => void
  onDeleteRequest?: (document: Document) => void
}) {
  const { t } = useI18n()
  const queryClient = useQueryClient()
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(EMPTY_SET)
  const [dismissedAncestors, setDismissedAncestors] =
    useState<ReadonlySet<string>>(EMPTY_SET)
  const [activeId, setActiveId] = useState<string | null>(null)
  const [dropTarget, setDropTarget] = useState<{
    id: string
    zone: DropZone
  } | null>(null)
  const rowElementsRef = useRef<Map<string, HTMLDivElement>>(new Map())
  const lastScrolledKeyRef = useRef<string | null>(null)

  const trimmedQuery = searchQuery.trim().toLocaleLowerCase()
  const isSearching = trimmedQuery.length > 0

  const index = useMemo(() => childrenIndex(documents), [documents])
  const parentById = useMemo(() => {
    const map = new Map<string, string | null>()
    for (const document of documents) map.set(document.id, document.parent_id)
    return map
  }, [documents])

  const activeAncestorList = useMemo(() => {
    const ancestors: string[] = []
    const seen = new Set<string>()
    if (!activeDocumentId) return ancestors
    let cursor = parentById.get(activeDocumentId) ?? null
    while (cursor && !seen.has(cursor)) {
      seen.add(cursor)
      ancestors.push(cursor)
      cursor = parentById.get(cursor) ?? null
    }
    return ancestors
  }, [activeDocumentId, parentById])

  const activeAncestors = useMemo(
    () => new Set(activeAncestorList),
    [activeAncestorList]
  )

  const focusKey = activeDocumentId
    ? `${activeDocumentId}:${activeAncestorList.join(",")}`
    : ""
  const [prevFocusKey, setPrevFocusKey] = useState(focusKey)
  if (prevFocusKey !== focusKey) {
    setPrevFocusKey(focusKey)
    if (dismissedAncestors.size > 0) {
      setDismissedAncestors(EMPTY_SET)
    }
  }

  const effectiveExpanded = useMemo(() => {
    if (activeAncestors.size === 0) return expanded
    const next = new Set(expanded)
    for (const id of activeAncestors) {
      if (!dismissedAncestors.has(id)) next.add(id)
    }
    return next
  }, [activeAncestors, dismissedAncestors, expanded])

  const items = useMemo(() => {
    if (isSearching) {
      return documents
        .filter((document) =>
          document.title.toLocaleLowerCase().includes(trimmedQuery)
        )
        .sort(sortKeyOrder)
        .map((document) => ({ document, depth: 0, childCount: 0 }))
    }
    return flattenTree(index, effectiveExpanded)
  }, [documents, effectiveExpanded, index, isSearching, trimmedQuery])

  const isActiveInItems = useMemo(
    () =>
      Boolean(
        activeDocumentId &&
          items.some((item) => item.document.id === activeDocumentId)
      ),
    [activeDocumentId, items]
  )

  const scrollKey =
    !isSearching && activeDocumentId && isActiveInItems
      ? activeDocumentId
      : null

  useEffect(() => {
    if (!scrollKey) {
      lastScrolledKeyRef.current = null
      return
    }
    if (lastScrolledKeyRef.current === scrollKey) return
    const row = rowElementsRef.current.get(scrollKey)
    if (!row) return

    const frame = window.requestAnimationFrame(() => {
      const scroller = findVerticalScrollParent(row)
      if (!scroller) {
        row.scrollIntoView({ block: "center", inline: "nearest" })
        lastScrolledKeyRef.current = scrollKey
        return
      }
      const scrollerRect = scroller.getBoundingClientRect()
      if (scrollerRect.height <= 0) return

      lastScrolledKeyRef.current = scrollKey
      const rowRect = row.getBoundingClientRect()
      const padding = 8
      const alreadyVisible =
        rowRect.top >= scrollerRect.top + padding &&
        rowRect.bottom <= scrollerRect.bottom - padding
      if (alreadyVisible) return

      const targetTop =
        scroller.scrollTop +
        (rowRect.top - scrollerRect.top) -
        (scrollerRect.height - rowRect.height) / 2
      scroller.scrollTo({
        top: Math.max(0, targetTop),
        behavior: "auto",
      })
    })

    return () => window.cancelAnimationFrame(frame)
  }, [scrollKey])

  const registerRowElement = useCallback(
    (id: string, element: HTMLDivElement | null) => {
      if (element) rowElementsRef.current.set(id, element)
      else rowElementsRef.current.delete(id)
    },
    []
  )

  const invalidTargets = useMemo(
    () =>
      new Set(
        activeId ? [activeId, ...collectSubtreeIds(index, activeId)] : []
      ),
    [index, activeId]
  )
  const activeDocument =
    documents.find((document) => document.id === activeId) ?? null

  const move = useMutation({
    mutationFn: (input: {
      id: string
      parentId: string | null
      afterId: string | null
    }) =>
      request<DocumentDetail>(`/api/v1/documents/${input.id}/move`, auth, {
        method: "POST",
        body: JSON.stringify({
          parent_id: input.parentId,
          after_id: input.afterId,
        }),
      }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
    },
    onError: (error) => {
      toast.error(error.message)
      void queryClient.invalidateQueries({ queryKey: ["documents"] })
    },
  })

  const sensors = useSensors(
    useSensor(MouseSensor, { activationConstraint: { distance: 6 } }),
    useSensor(TouchSensor, {
      activationConstraint: { delay: 220, tolerance: 6 },
    })
  )

  const toggle = (id: string) => {
    const currentlyExpanded = effectiveExpanded.has(id)
    if (currentlyExpanded) {
      setExpanded((previous) => {
        if (!previous.has(id)) return previous
        const next = new Set(previous)
        next.delete(id)
        return next
      })
      if (activeAncestors.has(id)) {
        setDismissedAncestors((previous) => {
          if (previous.has(id)) return previous
          const next = new Set(previous)
          next.add(id)
          return next
        })
      }
      return
    }

    setExpanded((previous) => {
      if (previous.has(id)) return previous
      const next = new Set(previous)
      next.add(id)
      return next
    })
    if (dismissedAncestors.has(id)) {
      setDismissedAncestors((previous) => {
        if (!previous.has(id)) return previous
        const next = new Set(previous)
        next.delete(id)
        return next
      })
    }
  }

  const resetDrag = () => {
    setActiveId(null)
    setDropTarget(null)
  }

  const handleDragStart = (event: DragStartEvent) => {
    setActiveId(String(event.active.id))
    setDropTarget(null)
  }

  const handleDragMove = (event: DragMoveEvent) => {
    const over = event.over
    const translated = event.active.rect.current.translated
    if (!over || !translated || invalidTargets.has(String(over.id))) {
      setDropTarget(null)
      return
    }
    const center = translated.top + translated.height / 2
    const ratio = (center - over.rect.top) / over.rect.height
    const zone: DropZone =
      ratio < 0.28 ? "before" : ratio > 0.72 ? "after" : "inside"
    const id = String(over.id)
    setDropTarget((previous) =>
      previous && previous.id === id && previous.zone === zone
        ? previous
        : { id, zone }
    )
  }

  const handleDragEnd = (event: DragEndEvent) => {
    const target = dropTarget
    const id = String(event.active.id)
    resetDrag()
    if (!target) return
    const moving = documents.find((document) => document.id === id)
    const over = documents.find((document) => document.id === target.id)
    if (!moving || !over) return
    const placement = placementFor(index, moving, over, target.zone)
    if (!placement) return
    if (
      placement.parentId === moving.parent_id &&
      placement.afterId === previousSiblingId(index, moving)
    ) {
      return
    }
    if (target.zone === "inside") {
      setExpanded((previous) => {
        if (previous.has(over.id)) return previous
        const next = new Set(previous)
        next.add(over.id)
        return next
      })
    }
    move.mutate({ id, ...placement })
  }

  if (items.length === 0 && isSearching) {
    return (
      <p className="px-3 py-6 text-center text-xs text-muted-foreground">
        {t("workspaceNoSearchResults")}
      </p>
    )
  }

  return (
    <DndContext
      sensors={sensors}
      collisionDetection={closestCenter}
      onDragStart={handleDragStart}
      onDragMove={handleDragMove}
      onDragEnd={handleDragEnd}
      onDragCancel={resetDrag}
    >
      <div className="flex flex-col gap-0.5 py-1">
        {items.map((item) => (
          <TreeRow
            key={item.document.id}
            item={item}
            isActive={item.document.id === activeDocumentId}
            dragDisabled={move.isPending || isSearching}
            isDragging={item.document.id === activeId}
            isCollapsed={!effectiveExpanded.has(item.document.id)}
            dropZone={
              dropTarget && dropTarget.id === item.document.id
                ? dropTarget.zone
                : null
            }
            onRegisterElement={registerRowElement}
            onToggle={toggle}
            onSelect={onSelect}
            onViewPublic={onViewPublic}
            onCreateChild={onCreateChild}
            onDeleteRequest={onDeleteRequest}
          />
        ))}
      </div>
      <DragOverlay dropAnimation={null}>
        {activeDocument ? (
          <div className="flex w-56 items-center gap-2 rounded-md border bg-background px-2.5 py-1.5 shadow-lg">
            <FileTextIcon className="size-3.5 shrink-0 text-muted-foreground" />
            <span className="truncate text-sm">{activeDocument.title}</span>
          </div>
        ) : null}
      </DragOverlay>
    </DndContext>
  )
}

function TreeRow({
  item,
  isActive,
  dragDisabled,
  isDragging,
  isCollapsed,
  dropZone,
  onRegisterElement,
  onToggle,
  onSelect,
  onViewPublic,
  onCreateChild,
  onDeleteRequest,
}: {
  item: TreeItem
  isActive: boolean
  dragDisabled: boolean
  isDragging: boolean
  isCollapsed: boolean
  dropZone: DropZone | null
  onRegisterElement: (id: string, element: HTMLDivElement | null) => void
  onToggle: (id: string) => void
  onSelect: (id: string) => void
  onViewPublic: (id: string) => void
  onCreateChild: (id: string) => void
  onDeleteRequest?: (document: Document) => void
}) {
  const { t } = useI18n()
  const { listeners, setNodeRef: setDraggableNode } = useDraggable({
    id: item.document.id,
    disabled: dragDisabled,
  })
  const { setNodeRef: setDroppableNode } = useDroppable({
    id: item.document.id,
    disabled: dragDisabled,
  })
  const setNodeRefs = (node: HTMLDivElement | null) => {
    setDraggableNode(node)
    setDroppableNode(node)
    onRegisterElement(item.document.id, node)
  }

  const isPublished = item.document.status === "published"
  const isPrivate = isPublished && item.document.visibility === "private"
  const hasUnpublishedChanges =
    isPublished &&
    item.document.published_revision_id !== item.document.current_revision_id

  const copyLink = () => {
    const url = `${window.location.origin}/p/${item.document.id}`
    void navigator.clipboard
      .writeText(url)
      .then(() => toast.success(t("workspaceLinkCopied")))
      .catch((error: Error) => toast.error(error.message))
  }

  return (
    <div
      ref={setNodeRefs}
      data-document-id={item.document.id}
      className="relative"
    >
      {dropZone === "before" ? (
        <div className="absolute inset-x-2 top-0 z-10 h-0.5 rounded-full bg-primary" />
      ) : null}
      <div
        {...listeners}
        className={cn(
          "group flex items-center gap-0.5 rounded-md py-1 pr-1 text-sm select-none transition-colors",
          isActive
            ? "bg-accent font-medium text-accent-foreground"
            : "text-foreground/85 hover:bg-muted/70",
          isDragging && "opacity-40",
          dropZone === "inside" && "bg-primary/10 ring-1 ring-primary/30"
        )}
        style={{ paddingLeft: `${0.375 + item.depth * 0.9}rem` }}
      >
        {item.childCount > 0 ? (
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            className="size-5 shrink-0 text-muted-foreground hover:bg-background/60"
            aria-expanded={!isCollapsed}
            aria-label={t("toggleSubDocuments")}
            onClick={(event) => {
              event.stopPropagation()
              onToggle(item.document.id)
            }}
          >
            <ChevronRightIcon
              className={cn(
                "size-3.5 transition-transform",
                !isCollapsed && "rotate-90"
              )}
            />
          </Button>
        ) : (
          <span className="size-5 shrink-0" />
        )}
        <button
          type="button"
          className="flex min-w-0 flex-1 items-center gap-1.5 py-0.5 text-left outline-none"
          onClick={() => onSelect(item.document.id)}
        >
          {isPrivate ? (
            <LockIcon className="size-3.5 shrink-0 text-muted-foreground" />
          ) : (
            <FileTextIcon className="size-3.5 shrink-0 text-muted-foreground" />
          )}
          <span className="min-w-0 flex-1 truncate">{item.document.title}</span>
          {hasUnpublishedChanges ? (
            <span
              className="size-1.5 shrink-0 rounded-full bg-amber-500"
              title={t("workspaceHasUnpublishedChanges")}
              aria-label={t("workspaceHasUnpublishedChanges")}
            />
          ) : isPublished ? (
            <span
              className="size-1.5 shrink-0 rounded-full bg-emerald-500"
              title={
                isPrivate
                  ? t("workspacePublishedPrivateLabel")
                  : t("workspacePublishedPublicLabel")
              }
              aria-label={
                isPrivate
                  ? t("workspacePublishedPrivateLabel")
                  : t("workspacePublishedPublicLabel")
              }
            />
          ) : null}
        </button>
        <div
          className={cn(
            "flex shrink-0 items-center gap-0.5 transition-opacity",
            isActive
              ? "opacity-100"
              : "opacity-0 group-focus-within:opacity-100 group-hover:opacity-100"
          )}
        >
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            className="size-6 text-muted-foreground hover:bg-background/80"
            aria-label={t("newSubDocument")}
            title={t("newSubDocument")}
            onClick={(event) => {
              event.stopPropagation()
              onCreateChild(item.document.id)
            }}
          >
            <PlusIcon className="size-3.5" />
          </Button>
          <DropdownMenu>
            <DropdownMenuTrigger
              render={
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  className="size-6 text-muted-foreground hover:bg-background/80"
                  aria-label={t("workspaceMoreActions")}
                  onClick={(event) => event.stopPropagation()}
                />
              }
            >
              <MoreHorizontalIcon className="size-3.5" />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-44">
              <DropdownMenuItem onClick={() => onCreateChild(item.document.id)}>
                <PlusIcon className="size-3.5" />
                {t("newSubDocument")}
              </DropdownMenuItem>
              {isPublished ? (
                <>
                  <DropdownMenuItem
                    onClick={() => onViewPublic(item.document.id)}
                  >
                    <ExternalLinkIcon className="size-3.5" />
                    {t(isPrivate ? "viewPrivateArticle" : "viewPublicArticle")}
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={copyLink}>
                    <CopyIcon className="size-3.5" />
                    {t("workspaceCopyLink")}
                  </DropdownMenuItem>
                </>
              ) : null}
              {onDeleteRequest ? (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem
                    variant="destructive"
                    onClick={() => onDeleteRequest(item.document)}
                  >
                    <Trash2Icon className="size-3.5" />
                    {t("deleteDocument")}
                  </DropdownMenuItem>
                </>
              ) : null}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>
      {dropZone === "after" ? (
        <div className="absolute inset-x-2 bottom-0 z-10 h-0.5 rounded-full bg-primary" />
      ) : null}
    </div>
  )
}

export function firstTreeDocument(documents: Document[]): Document | null {
  if (documents.length === 0) return null
  const index = childrenIndex(documents)
  const roots = index.get(null) ?? []
  if (roots.length > 0) return roots[0]
  const ids = new Set(documents.map((document) => document.id))
  const orphans = documents
    .filter((document) => !document.parent_id || !ids.has(document.parent_id))
    .sort(sortKeyOrder)
  return orphans[0] ?? [...documents].sort(sortKeyOrder)[0] ?? null
}

function findVerticalScrollParent(element: HTMLElement): HTMLElement | null {
  let current = element.parentElement
  while (current) {
    const overflowY = window.getComputedStyle(current).overflowY
    if (
      overflowY === "auto" ||
      overflowY === "scroll" ||
      overflowY === "overlay"
    ) {
      return current
    }
    current = current.parentElement
  }
  return null
}

function sortKeyOrder(left: Document, right: Document): number {
  if (left.sort_key !== right.sort_key) {
    return left.sort_key < right.sort_key ? -1 : 1
  }
  if (left.id === right.id) return 0
  return left.id < right.id ? -1 : 1
}

function childrenIndex(documents: Document[]): Map<string | null, Document[]> {
  const index = new Map<string | null, Document[]>()
  for (const document of documents) {
    const siblings = index.get(document.parent_id)
    if (siblings) siblings.push(document)
    else index.set(document.parent_id, [document])
  }
  for (const siblings of index.values()) siblings.sort(sortKeyOrder)
  return index
}

function flattenTree(
  index: Map<string | null, Document[]>,
  expanded: ReadonlySet<string>
): TreeItem[] {
  const items: TreeItem[] = []
  const visit = (parentId: string | null, depth: number) => {
    for (const document of index.get(parentId) ?? []) {
      items.push({
        document,
        depth,
        childCount: (index.get(document.id) ?? []).length,
      })
      if (expanded.has(document.id)) visit(document.id, depth + 1)
    }
  }
  visit(null, 0)
  return items
}

function collectSubtreeIds(
  index: Map<string | null, Document[]>,
  id: string
): string[] {
  return (index.get(id) ?? []).flatMap((child) => [
    child.id,
    ...collectSubtreeIds(index, child.id),
  ])
}

function previousSiblingId(
  index: Map<string | null, Document[]>,
  document: Document
): string | null {
  const siblings = index.get(document.parent_id) ?? []
  const position = siblings.findIndex((sibling) => sibling.id === document.id)
  const previous = siblings[position - 1]
  return previous ? previous.id : null
}

function placementFor(
  index: Map<string | null, Document[]>,
  moving: Document,
  over: Document,
  zone: DropZone
): Placement | null {
  if (zone === "inside") {
    const children = (index.get(over.id) ?? []).filter(
      (child) => child.id !== moving.id
    )
    const last = children[children.length - 1]
    return { parentId: over.id, afterId: last ? last.id : null }
  }
  if (zone === "after") {
    if (over.id === moving.id) return null
    return { parentId: over.parent_id, afterId: over.id }
  }
  const siblings = index.get(over.parent_id) ?? []
  const position = siblings.findIndex((sibling) => sibling.id === over.id)
  const previous = siblings
    .slice(0, position)
    .filter((sibling) => sibling.id !== moving.id)
    .pop()
  return { parentId: over.parent_id, afterId: previous ? previous.id : null }
}
