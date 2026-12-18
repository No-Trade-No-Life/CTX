import { useEffect, useState, type KeyboardEvent } from "react"
import {
  AlertCircleIcon,
  CheckIcon,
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
import { Textarea } from "@/components/ui/textarea"
import { useI18n } from "@/lib/i18n"
import type {
  GenerateImageRequest,
  GeneratedImageQuality,
  GeneratedImageSize,
  GeneratedMedia,
} from "@/lib/types"

type AiImageDialogProps = {
  open: boolean
  onOpenChange: (open: boolean) => void
  onGenerate: (input: GenerateImageRequest) => Promise<GeneratedMedia>
  onInsert: (media: GeneratedMedia, alt: string) => void
}

function defaultAltFromPrompt(prompt: string): string {
  const collapsed = prompt.replace(/\s+/g, " ").trim()
  if (collapsed.length <= 80) return collapsed
  return `${collapsed.slice(0, 80).trimEnd()}…`
}

export function AiImageDialog({
  open,
  onOpenChange,
  onGenerate,
  onInsert,
}: AiImageDialogProps) {
  const { t } = useI18n()
  const [prompt, setPrompt] = useState("")
  const [size, setSize] = useState<GeneratedImageSize>("1536x1024")
  const [quality, setQuality] = useState<GeneratedImageQuality>("medium")
  const [altText, setAltText] = useState("")
  const [isGenerating, setIsGenerating] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [result, setResult] = useState<GeneratedMedia | null>(null)

  useEffect(() => {
    if (!open) {
      setError(null)
    }
  }, [open])

  const handleGenerate = async () => {
    const trimmed = prompt.trim()
    if (!trimmed || isGenerating) return
    setIsGenerating(true)
    setError(null)
    try {
      const generated = await onGenerate({ prompt: trimmed, size, quality })
      setResult(generated)
      setAltText((current) =>
        current.trim() ? current : defaultAltFromPrompt(trimmed)
      )
    } catch (caught) {
      setError(
        caught instanceof Error && caught.message
          ? caught.message
          : t("editorGenerateImageFailed")
      )
    } finally {
      setIsGenerating(false)
    }
  }

  const handlePromptKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
      event.preventDefault()
      void handleGenerate()
    }
  }

  const handleInsert = () => {
    if (!result) return
    const cleanAlt = (altText.trim() || defaultAltFromPrompt(prompt))
      .replace(/[\r\n]+/g, " ")
      .replace(/[[\]]/g, "")
    onInsert(result, cleanAlt)
    setPrompt("")
    setAltText("")
    setResult(null)
    setError(null)
    onOpenChange(false)
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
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
            <FieldLabel htmlFor="ai-image-prompt">
              {t("editorGenerateImagePromptLabel")}
            </FieldLabel>
            <Textarea
              id="ai-image-prompt"
              rows={3}
              value={prompt}
              disabled={isGenerating}
              placeholder={t("editorGenerateImagePromptPlaceholder")}
              onChange={(event) => setPrompt(event.target.value)}
              onKeyDown={handlePromptKeyDown}
            />
            <FieldDescription>
              {t("editorGenerateImageShortcutHint")}
            </FieldDescription>
          </Field>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Field>
              <FieldLabel htmlFor="ai-image-size">
                {t("editorGenerateImageSizeLabel")}
              </FieldLabel>
              <Select
                value={size}
                disabled={isGenerating}
                onValueChange={(value) =>
                  setSize(value as GeneratedImageSize)
                }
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
                disabled={isGenerating}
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

          {error ? (
            <Alert variant="destructive">
              <AlertCircleIcon className="size-4" />
              <AlertDescription>{error}</AlertDescription>
            </Alert>
          ) : null}

          {isGenerating ? (
            <div
              role="status"
              className="flex min-h-44 flex-col items-center justify-center gap-2 rounded-lg border border-dashed bg-muted/30 p-6 text-center text-sm text-muted-foreground"
            >
              <LoaderCircleIcon className="size-5 animate-spin text-foreground" />
              <span>{t("editorGenerateImageGenerating")}</span>
            </div>
          ) : result ? (
            <div className="flex flex-col gap-3 rounded-lg border bg-muted/20 p-3">
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-medium text-muted-foreground">
                  {t("editorGenerateImagePreview")}
                </span>
                <Badge variant="outline" className="font-mono text-[11px]">
                  {result.model}
                </Badge>
              </div>
              <div className="overflow-hidden rounded-md border bg-background">
                <img
                  src={result.url}
                  alt={altText || defaultAltFromPrompt(prompt)}
                  className="max-h-52 w-full object-contain"
                />
              </div>
              {result.revised_prompt ? (
                <p className="line-clamp-3 text-xs leading-5 text-muted-foreground">
                  <span className="font-medium text-foreground">
                    {t("editorGenerateImageRevisedPrompt")}
                  </span>{" "}
                  {result.revised_prompt}
                </p>
              ) : null}
              <Field>
                <FieldLabel htmlFor="ai-image-alt">
                  {t("editorGenerateImageAltLabel")}
                </FieldLabel>
                <Input
                  id="ai-image-alt"
                  value={altText}
                  placeholder={t("editorGenerateImageAltPlaceholder")}
                  onChange={(event) => setAltText(event.target.value)}
                />
              </Field>
            </div>
          ) : null}
        </div>

        <DialogFooter className="gap-2 sm:justify-between">
          <Button
            type="button"
            variant="ghost"
            disabled={isGenerating}
            onClick={() => onOpenChange(false)}
          >
            {t("cancel")}
          </Button>
          <div className="flex flex-wrap items-center justify-end gap-2">
            {result ? (
              <>
                <Button
                  type="button"
                  variant="outline"
                  disabled={isGenerating || !prompt.trim()}
                  onClick={() => void handleGenerate()}
                >
                  <RefreshCwIcon data-icon="inline-start" />
                  {t("editorGenerateImageRegenerate")}
                </Button>
                <Button
                  type="button"
                  disabled={isGenerating}
                  onClick={handleInsert}
                >
                  <CheckIcon data-icon="inline-start" />
                  {t("editorGenerateImageInsert")}
                </Button>
              </>
            ) : (
              <Button
                type="button"
                disabled={isGenerating || !prompt.trim()}
                onClick={() => void handleGenerate()}
              >
                {isGenerating ? (
                  <LoaderCircleIcon
                    className="animate-spin"
                    data-icon="inline-start"
                  />
                ) : (
                  <SparklesIcon data-icon="inline-start" />
                )}
                {isGenerating
                  ? t("editorGenerateImageGeneratingShort")
                  : t("editorGenerateImageSubmit")}
              </Button>
            )}
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
