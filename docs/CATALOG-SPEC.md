# Catalog Format (`usbuddy.catalog/v1`)

Defines the curated model catalog schema enforced by `usbuddy-core` and [`schemas/catalog.schema.json`](../schemas/catalog.schema.json).

## Root object

```json
{
  "schema": "usbuddy.catalog/v1",
  "runtime": { "min": "0.1.0", "max": "0.1.99" },
  "models": [],
  "advisories": [],
  "generated_at": "2026-06-01T00:00:00Z",
  "source": "https://github.com/skullzarmy/USBuddy"
}
```

| Field | Required | Description |
| --- | --- | --- |
| `schema` | yes | Must be `usbuddy.catalog/v1`. Unknown schemas fail hard. |
| `runtime.min` / `max` | yes | Inclusive semver range allowed to load this catalog. |
| `models` | yes | Array of model entries. |
| `advisories` | yes | Array of security/deprecation advisories. |
| `generated_at` | no | ISO-8601 generation timestamp. |
| `source` | no | Origin URL (distinguishes custom catalogs in the UI). |

## Model entry

```json
{
  "id": "qwen2.5-7b-instruct-q4_k_m",
  "family_id": "qwen2.5-7b-instruct",
  "display_name": "Qwen 2.5 7B Instruct Q4_K_M",
  "version": "v1.0",
  "file_name": "qwen2.5-7b-instruct-q4_k_m.gguf",
  "sha256": "...",
  "size_bytes": 4683074272,
  "prompt_template": "chatml",
  "capabilities": ["chat", "function_calling"],
  "aliases": [],
  "profile": "aligned",
  "mmproj": null,
  "license": {
    "spdx": "Apache-2.0",
    "title": "Apache License 2.0",
    "url": "https://huggingface.co/Qwen/Qwen2.5-7B-Instruct/blob/main/LICENSE",
    "sha256": "...",
    "requires_attribution": true
  },
  "source": {
    "kind": "huggingface",
    "url": "https://huggingface.co/Qwen/Qwen2.5-7B-Instruct-GGUF/resolve/main/qwen2.5-7b-instruct-q4_k_m.gguf"
  },
  "auth": null
}
```

| Field | Description |
| --- | --- |
| `id` | Stable unique model slug. Renames preserve old IDs in `aliases`. |
| `family_id` | Non-unique picker grouping key across quant variants. |
| `file_name` | Filename under `models/`. |
| `sha256` | Verified after download and before launch. |
| `size_bytes` | Expected file size used by the picker and RAM advisor. |
| `capabilities` | Tags such as `chat`, `function_calling`, `vision`, `audio`, `code`, `reasoning`, `long_context`, `systemone`. |
| `mmproj` | Optional multimodal projector sidecar (`file_name`, `sha256`, `size_bytes`, `source`). |
| `profile` | Content profile (see below). |
| `license` | SPDX ID, URL, license-text `sha256` (re-prompts if upstream license changes), and `requires_attribution`. |
| `auth` | `null` or `{ "type": "hf_token", "gate_url": "..." }` for gated models. |

### Content profiles

| Profile | Meaning |
| --- | --- |
| `aligned` | Standard instruct-tuned model. |
| `code` | Coding-specialized model. |
| `minimally-aligned` | Reduced-refusal instruct variant. |
| `uncensored` | Abliterated or uncensored variant. |
| `base` | Base foundation model without instruct tuning. |
| `community-unverified` | Applied at runtime to drop-in `.gguf` files not present in `catalog.json`. |

## Advisory entry

```json
{
  "id": "USB-2026-001",
  "severity": "high",
  "summary": "Short description of the issue.",
  "recommended_action": "Action to take.",
  "affects": {
    "models": ["model-id"],
    "runtime_versions": [],
    "llama_server": []
  }
}
```

Advisories display at launch for matching models or runtime versions and never delete files automatically. Dismissals persist in `.usbuddy/advisories-seen.json`.

## Regenerating the official catalog

`fixtures/catalog/official.catalog.json` is built from `fixtures/catalog/seed.toml` via Hugging Face LFS pointer metadata (no weight downloads):

```sh
cargo run -p xtask -- catalog-fetch
HF_TOKEN=hf_xxx cargo run -p xtask -- catalog-fetch
```
