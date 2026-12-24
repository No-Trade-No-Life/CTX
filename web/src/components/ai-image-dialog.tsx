import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from "react"
import {
  AlertCircleIcon,
  LoaderCircleIcon,
  RefreshCwIcon,
  SparklesIcon,
} from "lucide-react"

import { Alert, AlertDescription } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Field, FieldDescription, FieldLabel } from "@/components/ui/field"
import { Input } from "@/components/ui/input"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { Skeleton } from "@/components/ui/skeleton"
import { Textarea } from "@/components/ui/textarea"
import { useI18n } from "@/lib/i18n"
import type {
  GeneratedImageQuality,
  GeneratedImageSize,
  SuggestImagePromptRequest,
  SuggestedImagePrompt,
} from "@/lib/types"

export type AiImageConfirmPayload = {
  prompt: string
  alt: string
  size: GeneratedImageSize
  quality: GeneratedImageQuality
}

type AiImageDialogProps = {
  open: boolean
  context: SuggestImagePromptRequest | null
  onOpenChange: (open: boolean) => void
  onSuggestPrompt?: (
    input: SuggestImagePromptRequest,
    signal?: AbortSignal
  ) => Promise<SuggestedImagePrompt>
  onConfirm: (payload: AiImageConfirmPayload) => void
}

function defaultAltFromPrompt(prompt: string): string {
  const collapsed = prompt.replace(/\s+/g, " ").trim()
  if (collapsed.length <= 60) return collapsed
  return `${collapsed.slice(0, 60).trimEnd()}…`
}

function hasArticleContext(context: SuggestImagePromptRequest | null): boolean {
  if (!context) return false
  return Boolean(
    context.title.trim() || context.before.trim() || context.after.trim()
  )
}

function AiImageDialogBody({
  context,
  onClose,
  onSuggestPrompt,
  onConfirm,
}: {
  context: SuggestImagePromptRequest | null
  onClose: () => void
  onSuggestPrompt?: (
    input: SuggestImagePromptRequest,
    signal?: AbortSignal
  ) => Promise<SuggestedImagePrompt>
  onConfirm: (payload: AiImageConfirmPayload) => void
}) {
  const { t } = useI18n()
  const contextAvailable = hasArticleContext(context)
  const shouldAutoSuggest = Boolean(onSuggestPrompt && contextAvailable)

  const [prompt, setPrompt] = useState("")
  const [altText, setAltText] = useState("")
  const [size, setSize] = useState<GeneratedImageSize>("1536x1024")
  const [quality, setQuality] = useState<GeneratedImageQuality>("medium")
  const [isSuggesting, setIsSuggesting] = useState(shouldAutoSuggest)
  const [suggestedModel, setSuggestedModel] = useState<string | null>(null)
  const [suggestError, setSuggestError] = useState<string | null>(null)

  const abortRef = useRef<AbortController | null>(null)
  const promptRef = useRef<HTMLTextAreaElement | null>(null)

  const applySuggestion = useCallback((suggested: SuggestedImagePrompt) => {
    setPrompt(suggested.prompt)
    setAltText(suggested.alt || defaultAltFromPrompt(suggested.prompt))
    if (
      suggested.size === "1536x1024" ||
      suggested.size === "1024x1024" ||
      suggested.size === "1024x1536" ||
      suggested.size === "auto"
    ) {
      setSize(suggested.size)
    }
    setSuggestedModel(suggested.model)
    window.requestAnimationFrame(() => promptRef.current?.focus())
  }, [])

  useEffect(() => {
    if (!shouldAutoSuggest || !onSuggestPrompt || !context) {
      promptRef.current?.focus()
      return
    }
    const controller = new AbortController()
    abortRef.current = controller
    void onSuggestPrompt(context, controller.signal)
      .then((suggested) => {
        if (controller.signal.aborted) return
        applySuggestion(suggested)
      })
      .catch((caught: unknown) => {
        if (controller.signal.aborted) return
        setSuggestError(
          caught instanceof Error && caught.message
            ? caught.message
            : t("editorGenerateImageSuggestFailed")
        )
      })
      .finally(() => {
        if (!controller.signal.aborted) {
          setIsSuggesting(false)
        }
      })
    return () => {
      controller.abort()
      abortRef.current = null
    }
  }, [applySuggestion, context, onSuggestPrompt, shouldAutoSuggest, t])

  const handleRedraft = () => {
    if (!onSuggestPrompt || !context || !contextAvailable || isSuggesting) {
      return
    }
    abortRef.current?.abort()
    const controller = new AbortController()
    abortRef.current = controller
    setIsSuggesting(true)
    setSuggestError(null)
    void onSuggestPrompt(context, controller.signal)
      .then((suggested) => {
        if (controller.signal.aborted) return
        applySuggestion(suggested)
      })
      .catch((caught: unknown) => {
        if (controller.signal.aborted) return
        setSuggestError(
          caught instanceof Error && caught.message
            ? caught.message
            : t("editorGenerateImageSuggestFailed")
        )
      })
      .finally(() => {
        if (!controller.signal.aborted) {
          setIsSuggesting(false)
        }
      })
  }

  const handleConfirm = () => {
    const trimmed = prompt.trim()
    if (!trimmed) return
    const cleanAlt = (altText.trim() || defaultAltFromPrompt(trimmed))
      .replace(/[\r\n]+/g, " ")
      .replace(/[[\]]/g, "")
    abortRef.current?.abort()
    abortRef.current = null
    onConfirm({
      prompt: trimmed,
      alt: cleanAlt,
      size,
      quality,
    })
    onClose()
  }

  const handlePromptKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
      event.preventDefault()
      handleConfirm()
    }
  }

  const showPromptSkeleton = isSuggesting && !prompt.trim()

  return (
    <DialogContent className="flex max-h-[90vh] flex-col sm:max-w-xl">
      <DialogHeader>
        <DialogTitle className="flex items-center gap-2">
          <SparklesIcon className="size-4" />
          {t("editorGenerateImageTitle")}
        </DialogTitle>
        <DialogDescription>
          {t("editorGenerateImageDescription")}
        </DialogDescription>
      </DialogHeader>

      <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto pr-0.5">
        <Field>
          <div className="flex items-center justify-between gap-2">
            <FieldLabel htmlFor="ai-image-prompt">
              {t("editorGenerateImagePromptLabel")}
            </FieldLabel>
            <div className="flex items-center gap-1.5">
              {suggestedModel && !isSuggesting ? (
                <Badge variant="outline" className="font-mono text-[11px]">
                  {suggestedModel}
                </Badge>
              ) : null}
              {onSuggestPrompt && contextAvailable ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  className="h-6 gap-1 px-2 text-xs text-muted-foreground"
                  disabled={isSuggesting}
                  onClick={handleRedraft}
                >
                  {isSuggesting ? (
                    <LoaderCircleIcon className="size-3 animate-spin" />
                  ) : (
                    <RefreshCwIcon className="size-3" />
                  )}
                  {isSuggesting
                    ? t("editorGenerateImageSuggestingShort")
                    : t("editorGenerateImageSuggestRegenerate")}
                </Button>
              ) : null}
            </div>
          </div>

          {showPromptSkeleton ? (
            <div
              role="status"
              aria-label={t("editorGenerateImageSuggesting")}
              className="space-y-2.5 rounded-md border border-input bg-muted/20 p-3"
            >
              <div className="flex items-center gap-2 text-xs text-muted-foreground">
                <LoaderCircleIcon className="size-3.5 animate-spin text-foreground" />
                <span>{t("editorGenerateImageSuggesting")}</span>
              </div>
              <Skeleton className="h-3.5 w-full" />
              <Skeleton className="h-3.5 w-11/12" />
              <Skeleton className="h-3.5 w-3/4" />
            </div>
          ) : (
            <Textarea
              ref={promptRef}
              id="ai-image-prompt"
              rows={4}
              value={prompt}
              placeholder={t("editorGenerateImagePromptPlaceholder")}
              onChange={(event) => setPrompt(event.target.value)}
              onKeyDown={handlePromptKeyDown}
            />
          )}

          <FieldDescription>
            {contextAvailable
              ? t("editorGenerateImageShortcutHint")
              : t("editorGenerateImageEmptyContextHint")}
          </FieldDescription>
        </Field>

        {suggestError ? (
          <Alert variant="destructive">
            <AlertCircleIcon className="size-4" />
            <AlertDescription>{suggestError}</AlertDescription>
          </Alert>
        ) : null}

        <Field>
          <FieldLabel htmlFor="ai-image-alt">
            {t("editorGenerateImageAltLabel")}
          </FieldLabel>
          <Input
            id="ai-image-alt"
            value={altText}
            disabled={showPromptSkeleton}
            placeholder={t("editorGenerateImageAltPlaceholder")}
            onChange={(event) => setAltText(event.target.value)}
          />
        </Field>

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <Field>
            <FieldLabel htmlFor="ai-image-size">
              {t("editorGenerateImageSizeLabel")}
            </FieldLabel>
            <Select
              value={size}
              onValueChange={(value) => setSize(value as GeneratedImageSize)}
            >
              <SelectTrigger id="ai-image-size" className="w-full">
                <SelectValue>
                  {size === "1536x1024"
                    ? t("editorGenerateImageSizeLandscape")
                    : size === "1024x1024"
                      ? t("editorGenerateImageSizeSquare")
                      : size === "1024x1536"
                        ? t("editorGenerateImageSizePortrait")
                        : t("editorGenerateImageSizeAuto")}
                </SelectValue>
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="1536x1024">
                  {t("editorGenerateImageSizeLandscape")}
                </SelectItem>
                <SelectItem value="1024x1024">
                  {t("editorGenerateImageSizeSquare")}
                </SelectItem>
                <SelectItem value="1024x1536">
                  {t("editorGenerateImageSizePortrait")}
                </SelectItem>
                <SelectItem value="auto">
                  {t("editorGenerateImageSizeAuto")}
                </SelectItem>
              </SelectContent>
            </Select>
          </Field>

          <Field>
            <FieldLabel htmlFor="ai-image-quality">
              {t("editorGenerateImageQualityLabel")}
            </FieldLabel>
            <Select
              value={quality}
              onValueChange={(value) =>
                setQuality(value as GeneratedImageQuality)
              }
            >
              <SelectTrigger id="ai-image-quality" className="w-full">
                <SelectValue>
                  {quality === "medium"
                    ? t("editorGenerateImageQualityMedium")
                    : quality === "low"
                      ? t("editorGenerateImageQualityLow")
                      : quality === "high"
                        ? t("editorGenerateImageQualityHigh")
                        : t("editorGenerateImageQualityAuto")}
                </SelectValue>
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="medium">
                  {t("editorGenerateImageQualityMedium")}
                </SelectItem>
                <SelectItem value="low">
                  {t("editorGenerateImageQualityLow")}
                </SelectItem>
                <SelectItem value="high">
                  {t("editorGenerateImageQualityHigh")}
                </SelectItem>
                <SelectItem value="auto">
                  {t("editorGenerateImageQualityAuto")}
                </SelectItem>
              </SelectContent>
            </Select>
          </Field>
        </div>
      </div>

      <DialogFooter className="gap-2 sm:justify-between">
        <Button type="button" variant="ghost" onClick={onClose}>
          {t("cancel")}
        </Button>
        <Button
          type="button"
          disabled={!prompt.trim() || showPromptSkeleton}
          onClick={handleConfirm}
        >
          <SparklesIcon data-icon="inline-start" />
          {t("editorGenerateImageSubmit")}
        </Button>
      </DialogFooter>
    </DialogContent>
  )
}

export function AiImageDialog({
  open,
  context,
  onOpenChange,
  onSuggestPrompt,
  onConfirm,
}: AiImageDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      {open ? (
        <AiImageDialogBody
          context={context}
          onClose={() => onOpenChange(false)}
          onSuggestPrompt={onSuggestPrompt}
          onConfirm={onConfirm}
        />
      ) : null}
    </Dialog>
  )
}
