import type {
  DetectionModel,
  InpaintingModel,
  OcrModel,
  PipelineConfig,
  Stage,
} from '@koharu/bridge/protocol'

export type PipelineModel = DetectionModel | OcrModel | InpaintingModel
export type ModelStage = Exclude<Stage, 'translation'>
export type ModelName = PipelineModel['model']

export const modelOptions = {
  detection: ['koharu-layout-3'],
  ocr: ['manga-ocr-charspot'],
  inpainting: ['lama'],
} satisfies Record<ModelStage, ModelName[]>

export const modelNames: Record<ModelName, string> = {
  'koharu-layout-3': 'koharu-layout-3-rc',
  'manga-ocr-charspot': 'manga-ocr-charspot-v2-base',
  lama: 'lama-halo',
}

export function defaultModel(model: ModelName): PipelineModel {
  switch (model) {
    case 'koharu-layout-3':
      return {
        model,
        onomatopoeia: false,
        dilation: null,
        text_threshold: null,
        onomatopoeia_threshold: null,
      }
    case 'manga-ocr-charspot':
    case 'lama':
      return { model }
  }
}

export function stageModel(config: PipelineConfig, stage: ModelStage): PipelineModel {
  const selected =
    stage === 'detection' ? config.detection : stage === 'ocr' ? config.ocr : config.inpainting
  if (selected) {
    const profile = config.processor?.[selected.model as keyof typeof config.processor]
    return profile ? ({ model: selected.model, ...profile } as PipelineModel) : selected
  }
  return defaultModel(modelOptions[stage][0]!)
}

export function replaceStage(
  config: PipelineConfig,
  stage: ModelStage,
  model: PipelineModel,
): PipelineConfig {
  switch (stage) {
    case 'detection':
      return {
        ...config,
        detection: model as DetectionModel,
        processor: {
          ...config.processor,
          'koharu-layout-3':
            model.model === 'koharu-layout-3'
              ? {
                  onomatopoeia: model.onomatopoeia ?? false,
                  dilation: model.dilation ?? null,
                  text_threshold: model.text_threshold ?? null,
                  onomatopoeia_threshold: model.onomatopoeia_threshold ?? null,
                }
              : (config.processor?.['koharu-layout-3'] ?? null),
        },
      }
    case 'ocr':
      return { ...config, ocr: model as OcrModel }
    case 'inpainting':
      return { ...config, inpainting: model as InpaintingModel }
  }
}
