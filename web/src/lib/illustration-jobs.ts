import { useSyncExternalStore } from "react"

import type {
  GeneratedImageQuality,
  GeneratedImageSize,
  GeneratedMedia,
  GenerateImageRequest,
} from "@/lib/types"

export const GENERATING_IMAGE_PREFIX = "urn:docs:generating:"

export type IllustrationJobStatus = "generating" | "succeeded" | "failed"

export type IllustrationJob = {
  id: string
  prompt: string
  alt: string
  size: GeneratedImageSize
  quality: GeneratedImageQuality
  status: IllustrationJobStatus
  media?: GeneratedMedia
  error?: string
}

type StoredIllustrationJob = {
  snapshot: IllustrationJob
  run: (input: GenerateImageRequest) => Promise<GeneratedMedia>
  onSettled?: (job: IllustrationJob) => void
}

const jobs = new Map<string, StoredIllustrationJob>()
const listeners = new Set<() => void>()

function emit() {
  for (const listener of listeners) {
    listener()
  }
}

export function generatingImageSrc(id: string): string {
  return `${GENERATING_IMAGE_PREFIX}${id}`
}

export function parseGeneratingImageId(src: string): string | null {
  if (!src.startsWith(GENERATING_IMAGE_PREFIX)) return null
  const id = src.slice(GENERATING_IMAGE_PREFIX.length).trim()
  return id.length > 0 ? id : null
}

export function createIllustrationJobId(): string {
  if (
    typeof crypto !== "undefined" &&
    typeof crypto.randomUUID === "function"
  ) {
    return crypto.randomUUID()
  }
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`
}

function executeJob(id: string) {
  const entry = jobs.get(id)
  if (!entry) return
  const { prompt, size, quality } = entry.snapshot
  void entry
    .run({ prompt, size, quality })
    .then((media) => {
      const current = jobs.get(id)
      if (!current) return
      const next: IllustrationJob = {
        ...current.snapshot,
        status: "succeeded",
        media,
        error: undefined,
      }
      current.snapshot = next
      emit()
      current.onSettled?.(next)
    })
    .catch((caught: unknown) => {
      const current = jobs.get(id)
      if (!current) return
      const message =
        caught instanceof Error && caught.message
          ? caught.message
          : "Failed to generate illustration."
      const next: IllustrationJob = {
        ...current.snapshot,
        status: "failed",
        error: message,
      }
      current.snapshot = next
      emit()
      current.onSettled?.(next)
    })
}

export function startIllustrationJob(
  input: {
    id?: string
    prompt: string
    alt: string
    size: GeneratedImageSize
    quality: GeneratedImageQuality
  },
  run: (request: GenerateImageRequest) => Promise<GeneratedMedia>,
  onSettled?: (job: IllustrationJob) => void
): IllustrationJob {
  const id = input.id ?? createIllustrationJobId()
  const snapshot: IllustrationJob = {
    id,
    prompt: input.prompt,
    alt: input.alt,
    size: input.size,
    quality: input.quality,
    status: "generating",
  }
  jobs.set(id, { snapshot, run, onSettled })
  emit()
  executeJob(id)
  return snapshot
}

export function retryIllustrationJob(id: string): boolean {
  const entry = jobs.get(id)
  if (!entry || entry.snapshot.status === "generating") return false
  entry.snapshot = {
    ...entry.snapshot,
    status: "generating",
    error: undefined,
  }
  emit()
  executeJob(id)
  return true
}

export function removeIllustrationJob(id: string) {
  if (!jobs.delete(id)) return
  emit()
}

export function getIllustrationJob(id: string): IllustrationJob | undefined {
  return jobs.get(id)?.snapshot
}

export function listIllustrationJobs(): IllustrationJob[] {
  return Array.from(jobs.values(), (entry) => entry.snapshot)
}

export function subscribeIllustrationJobs(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function useIllustrationJob(
  id: string | null
): IllustrationJob | undefined {
  return useSyncExternalStore(
    subscribeIllustrationJobs,
    () => (id ? jobs.get(id)?.snapshot : undefined),
    () => undefined
  )
}
