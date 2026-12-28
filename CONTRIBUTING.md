# Contributing to Salve

You can write issues, pull requests and reviews in English or Brazilian Portuguese. New contributors can start by reproducing a bug in the offline demo, testing a narrow window or reviewing a [translation](docs/translations.md). Please follow the [code of conduct](CODE_OF_CONDUCT.md) and use the [security policy](SECURITY.md) for sensitive reports.

## Getting started

1. Read the [product goals](docs/product.md) and the relevant section of the [architecture](docs/architecture.md).
2. Follow the [development guide](docs/development.md) for your target. The materials for Windows, Web, packaging and integration tests are separate. No production credentials are needed.
3. Start a branch from the default branch. Keep each pull request focused on a user need. For a large change to the protocol, storage or build process, discuss its scope in an issue first.

## What helps a review

- Describe how the change affects someone using Salve. Include a short reproduction and a test for the old failure when possible.
- Keep Matrix identifiers and SDK types behind the appropriate boundary. Validate untrusted data, preserve useful errors and keep device access explicit. Add no dependency on a Salve-operated service.
- Reuse the palette, typography and components. Check both themes, wide and compact layouts, long display names and keyboard use. Use only fictional conversations when sharing screenshots.
- Write new identifiers and technical explanations in English. Keep user-facing app strings in both built-in catalogs. See the [translator guide](docs/translations.md) for additional languages.
- Prefer borrowed inputs and move owned values when possible. Avoid deep copies in audio and video loops. Explain each unsafe operation with a `// SAFETY:` comment. The [local Rust guide](.agents/skills/koten-rust/SKILL.md) expands on these conventions in Portuguese.
- Include source and license information for new assets or dependencies. Keep generated files reproducible. Explain changes to checked-in Web bundles or vendored code.

## Before opening a pull request

Run the applicable [checks](docs/development.md#run-checks). For a catalog-only contribution, run `cargo test --locked -p salve-i18n` and check the demo. Community languages can start with a few screens. The [coverage tool](docs/translations.md#start-small) lists missing entries. For a call, authentication, encryption or sync change, use isolated accounts in the [local lab](infra/dev/README.md). Describe what you could test and anything you could not verify.

Remove tokens, recovery codes, private keys, local account directories, identifiers and personal conversation content from patches and logs. Review `git status --short` and `git diff --check`. The Pages workflow and the release signing keys are unnecessary for a contribution.

By submitting a contribution you agree that it can be distributed under the project's [MIT License](LICENSE). Third-party material keeps its own terms.
