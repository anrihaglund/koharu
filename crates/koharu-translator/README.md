# Koharu Translator

koharu-translator provides one segment-preserving translation interface for
OpenAI-compatible servers, the only provider in this build.

Model metadata is provider-neutral: each model has a stable provider ID and a
display name. Every provider module owns its connection config, defaults,
request mapping, and model discovery.

The crate owns only provider connectivity. Provider settings such as base URLs
are persisted under `[providers]`; credentials remain in the platform keychain.
Translation model selection, instructions, and generation options belong to the
caller; the direction is always Japanese to English. `koharu-pipeline` owns those values as the
configuration of its translation processor.

`Translator` is an execution engine. A caller supplies a `ModelSelection`,
`GenerationConfig`, and `TranslationRequest` for each operation. The engine
reads live provider connection settings without owning workflow configuration.
