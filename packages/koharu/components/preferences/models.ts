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
  detection: ['koharu-layout-highres'],
  ocr: ['hayai-ocr'],
  inpainting: ['lama'],
} satisfies Record<ModelStage, ModelName[]>

export const modelNames: Record<ModelName, string> = {
  'koharu-layout-highres': 'Koharu Layout HighRes',
  'hayai-ocr': 'Hayai OCR',
  lama: 'LaMa',
}

export function defaultModel(model: ModelName): PipelineModel {
  switch (model) {
    case 'koharu-layout-highres':
      return {
        model,
        text_threshold: null,
        onomatopoeia_threshold: null,
        bubble_threshold: null,
        panel_threshold: null,
      }
    case 'hayai-ocr':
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
          'koharu-layout-highres':
            model.model === 'koharu-layout-highres'
              ? {
                  text_threshold: model.text_threshold ?? null,
                  onomatopoeia_threshold: model.onomatopoeia_threshold ?? null,
                  bubble_threshold: model.bubble_threshold ?? null,
                  panel_threshold: model.panel_threshold ?? null,
                }
              : (config.processor?.['koharu-layout-highres'] ?? null),
        },
      }
    case 'ocr':
      return { ...config, ocr: model as OcrModel }
    case 'inpainting':
      return { ...config, inpainting: model as InpaintingModel }
  }
}
