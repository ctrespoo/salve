# Translating Salve

The Windows and Web interfaces use the same compiled [catalogs](../crates/salve-i18n/locales). Contributors can add a language by opening a pull request with a TOML file. No translation server or registration in Rust is needed.

## Start small

The build requires complete `en.toml` and `pt-BR.toml` catalogs. A community translation can start with part of the app. Create a new file such as `crates/salve-i18n/locales/fr.toml` with the language's own name, time and date preferences and at least one translated message.

```toml
name = "Français"
clock = "24h"
date = "dmy"

[messages]
cancel = "Annuler"
send = "Envoyer"
```

Omitted messages use English. Blank strings, incorrect placeholders and unknown keys fail validation. The picker shows the percentage of message keys supplied for incomplete catalogs. Please leave an untranslated key out instead of copying the English value to raise the percentage. When a feature adds a message, existing community catalogs continue to work until someone translates it.

Check coverage or print the missing keys and their English source values from the repository root. The commands only read files.

```sh
cargo run --quiet --locked -p salve-i18n --example missing
cargo run --quiet --locked -p salve-i18n --example missing -- fr
```

## Add or update a language

1. Use [en.toml](../crates/salve-i18n/locales/en.toml) as the reference. Choose a BCP 47 filename such as `es.toml` or `fr-CA.toml`. Use UTF-8 and keep the file extension lowercase. If your language is already listed, edit its catalog.
2. Put the language's own name in `name`. Choose `12h` or `24h` for `clock` and `dmy`, `mdy` or `ymd` for the short date. Keep the booleans, identifiers and Matrix field names outside user-facing messages unchanged.
3. Translate values under `[messages]`. Keep the original key names, all occurrences of `{}` and each named placeholder such as `{name}`. They may move. Escape quotes and newlines according to [TOML](https://toml.io/en/). Keep `mention_room` as `@room` or `@sala`, the two tokens the composer recognizes. The `/` menu uses translated descriptions. Its command names and aliases are defined in [shortcuts.rs](../crates/salve-ui/src/shortcuts.rs).
4. Translate the labels in `[verification]`. Keep the 64 keys exactly as shown, use distinct labels and check the object shown in each emoji. You may omit this entire table to use the Matrix SDK's English labels. The app never relies on translated text to confirm a device.
5. Run `cargo test --locked -p salve-i18n`. The build checks for missing built-in messages, extra keys, blank values, conflicting filenames, inconsistent placeholders and incomplete verification labels. The CI job named `translations` runs this check independently of the desktop and browser builds.
6. On Windows start `cargo run --locked -p salve-ui --example demo -- fr` with your catalog tag. The interface follows the tag. The demo uses fictional messages that stay in their original language. You can also select your language in Settings → Appearance or from the globe on the sign-in screen. Check the chat, a channel, member details, notification settings and a narrow window. Include a screenshot using only the demo and mention any labels you are unsure about.

On a fresh installation Salve checks the Windows locale or browser language. It prefers an exact match and then tries less specific tags. Unsupported languages use English. When locale information is missing, the client uses its configured default. A manual choice takes precedence. The saved preference is a language tag, so adding another language cannot change a previous selection.

## Writing style

Use everyday language and short, specific verbs. Direct conversations are chats. Communities contain channels. A provider hosts a Matrix account. Explain what a person can do before naming a protocol. Preserve user names, account identifiers, product names, links and keyboard shortcuts. Avoid grammatical assumptions about the gender of another person.

Keep warnings, permission requests, recovery prompts, encryption status and the scope of public profile information precise. Test long names and plural forms. For the calendar, use standalone month names and keep the seven `weekday_*` labels short enough to fit side by side in a narrow window. The initial catalog supports the date orders above and simple placeholders. It does not provide full CLDR plural rules or automatic right-to-left layout. Please flag grammar and layout problems separately so contributors can address them for all languages.

## Additional surfaces

The landing page, Web loading and OAuth screens run before the app starts. They use separate dictionaries in [apps/site](../apps/site/) and [apps/web/static](../apps/web/static/). These surfaces fall back to English for unsupported locales. The emoji picker has a separate search index. New application catalogs work independently of these extras.

See [Contributing](../CONTRIBUTING.md) for the review process.
