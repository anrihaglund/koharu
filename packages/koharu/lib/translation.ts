import type { Model, ModelSelection, Provider, ProviderPreference } from '@koharu/bridge/protocol'

export function providerName(entries: ProviderPreference[], provider: Provider): string {
  return entries.find((entry) => entry.config.provider === provider)?.name ?? provider
}

export function modelKey(model: Model | ModelSelection): string {
  return `${model.provider}:${model.model ?? ''}`
}

export function modelSelection(model: Model): ModelSelection {
  return {
    provider: model.provider,
    model: model.model,
    vision: model.vision,
    reasoning: model.reasoning,
  }
}
