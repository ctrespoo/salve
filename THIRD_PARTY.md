# Salve third-party notices

The [MIT License](LICENSE) covers Salve's original code. The components below retain their own terms. This file is an index of the material included in the project and the distribution. View the [source repository](https://github.com/ctrespoo/salve) for linked source paths.

| Component | Details and notices |
| --- | --- |
| Rust dependencies | [Versioned list, source archives, credits and notice texts](licenses/Rust.txt). The list identifies the Windows and Web targets for each component. Exact revisions and checksums are in [Cargo.lock](Cargo.lock). |
| Web media | The compiled LiveKit client and media worker come from [the Web bridge](crates/salve-calls/js/) and its [Bun lockfile](crates/salve-calls/js/bun.lock). See the [JavaScript notices](licenses/JavaScript.txt). |
| Web text rendering | [Patched gpui_platform_web](vendor/README.md), [Apache 2.0](vendor/gpui_platform_web/LICENSE-APACHE). |
| Windows media | The Windows installation includes the libwebrtc redistribution notice under `licenses/LICENSE.md`. The [setup script](scripts/setup.ps1) pins the downloaded archive. |
| Windows updates | The Velopack Rust client, installer and update tools use the [upstream distribution terms](licenses/upstream/velopack.txt). |
| Manrope | The original font, its static instances and embedded data are distributed with the [SIL Open Font License](design/fonts/OFL.txt). |
| Lucide and Feather | The SVG subset and adapted illustrations include [ISC and MIT notices](design/icons/LICENSE). |
| Emojibase | Localized emoji names and search terms from `emojibase-data` 18.0.0, [MIT](crates/salve-ui/EMOJIBASE-LICENSE). |

See [asset provenance](design/ASSETS.md) for the original artwork, generated demo material and sounds. The names of other messaging services refer to use cases and interoperability. Salve is an independent client.

## Finding source code

The Rust notice file links to the exact published source of each registry crate, including the MPL components. A `.crate` file is a gzip-compressed tar archive. The source of the local GPUI patch is in the same checkout as this document. In a packaged installation open `licenses/Rust.txt`. The Web distribution also has `licenses/JavaScript.txt`. Reuse and redistribution should account for the selected components' terms, including the [Mozilla source availability guidance](https://www.mozilla.org/en-US/MPL/2.0/FAQ/).

## Updating the inventory

The inventories are checked in so developers can build either target independently. Maintainers can regenerate them with Python 3.10 or later and Cargo. For the Web bridge, run `bun install --frozen-lockfile` in `crates/salve-calls/js` first. From the repository root run `python scripts/notices.py` and then `python scripts/notices.py --check`. Select `--only Rust` or `--only JavaScript` to work on one inventory.

The script reads Cargo's normal dependency trees for both release targets, package metadata, license files, additional notices in [licenses/upstream](licenses/upstream/) and the installed Web media packages. The result is an inventory of dependencies, including packages that the linker may discard. Review changes for additional attribution, file-specific terms, native libraries, generated data and required source links. Refresh upstream notices when those versions change. The script cannot make legal decisions about a new dependency.
