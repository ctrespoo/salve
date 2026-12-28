# Releasing Salve

The website and the Web client are static files. The Windows app gets signed updates from GitHub Releases. Neither path runs a Salve messaging service. For local development use the [build guide](development.md).

## Verify a published release

Download the installer from [Salve releases](https://github.com/ctrespoo/salve/releases/latest). Compare its SHA-256 with the value in the release notes before running it. You can compute it on Windows with `Get-FileHash .\Salve-win-Setup.exe -Algorithm SHA256`. The installer does not currently carry a Windows publisher certificate.

To verify the update independently, use a trusted copy of the [public update key](update.pub). Download `update.win.json`, `update.win.json.minisig` and the `.tar.zst` package into one directory. From the source checkout, set `$download` to that directory and run the command below. It checks the signature and then the size and SHA-256 of the package.

```powershell
cargo run --locked -p xtask -- verify --feed "$download/update.win.json" --pubkey docs/update.pub --app Salve
```

## Verify a local package

On Windows x64 with the desktop prerequisites, run the following from the repository root.

```powershell
./scripts/release.ps1 -TestPackage
```

This command generates disposable keys, runs checks, builds the Windows release, packs the installer, signs the update feed and checks the signature, package size, hash, Windows version information and every file inside the finished installer. Everything specific to this run stays under `target/pack-*/` (or `CARGO_TARGET_DIR`). This mode cannot upload or read release keys. Never distribute test packages. The optional `-SkipTests` flag speeds up repeated local checks. Draft uploads always run the checks.

### Test the installer and updater without installing Salve

On Windows with Node.js, run the following commands.

```powershell
./scripts/setup.ps1
node scripts/test-update.mjs
```

The test packs a small application twice with a unique ID and a disposable signing key. It installs that application for the current user, without a desktop icon, and uninstalls it at the end. Keys and installers stay under `target/probe-*` locally and in the runner’s temporary directory in CI. A local HTTP server redirects the latest release URLs to test assets. The test covers a truncated installer, a repair, the startup preference, an altered feed with a complete cached package, damaged downloads, reuse of a verified package, a restart on version 2.0.0, an older installer over a newer version and removal without leftovers. It never contacts a GitHub release.

## Build paths and privacy

Use a dedicated release environment with a generic account name and paths for the checkout, Cargo cache, build output and temporary files. The release profile uses [Cargo path trimming](https://doc.rust-lang.org/cargo/reference/profiles.html#trim-paths) for Rust code. Native code compiled by dependencies can still embed absolute paths in diagnostic strings. In particular, the Windows executable can contain paths from AWS-LC and CXX. Check the final executable before publication. Keep local review binaries, build logs, debug symbols, Cargo path maps and installer staging directories private.

## First official release

1. Confirm that repository links and the download URL in `apps/site` point to the public project. The defaults are `ctrespoo/salve` and `https://ctrespoo.github.io/salve/`. A fork should change them along with the release script's `-Repository` and `-PublicUrl` values. Update the [Open Graph](https://ogp.me/) URLs in `apps/site/index.html`, the bundled notices and custom Matrix identifiers before distributing a fork. The social preview uses the desktop landing page. To refresh it after a redesign, run `scripts/test-site.mjs` with `SALVE_SCREENSHOTS=1` on Windows, review `target/site-en-1440.png` and copy it to `design/previews/site.png`. Rebuild the site and rerun the check.
2. Decide on a dedicated HTTPS origin for the Web client. GitHub Pages can serve it at a nested path. Every project hosted under one origin shares browser storage, including Matrix session data. Use a dedicated domain or an account with no other sites or untrusted content. Review [privacy](privacy.md) before inviting testers.
3. Choose **GitHub Actions** as the source under **Settings → Pages**. Review deployment approvals in the `github-pages` environment. If it allows selected branches and tags, allow the default branch for manual runs and add a separate tag rule for release versions (for example `v[0-9]*.[0-9]*.[0-9]*`). A [release event](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#release) runs on the tag. Configure private vulnerability reporting before advertising the [security policy](../SECURITY.md). See [GitHub's custom workflow guide](https://docs.github.com/en/pages/getting-started-with-github-pages/using-custom-workflows-with-github-pages).
4. Check for existing signing keys. Installed clients pin the public key. Preserve that key pair across releases. If a previous release used a different update URL, keep it available long enough to deliver a signed migration build to those installations.
5. Only for a new signing identity, use the key generator below. Keep the directory private, preferably outside the checkout, with a separate protected backup. For an encrypted private key provide `SALVE_UPDATE_KEY_PASSWORD` from a local secret manager to the generator and signing script. Without this variable the generator writes an unencrypted key. Never put passwords in command-line arguments or a public workflow.

```powershell
$keys = Join-Path $HOME "SalveSigning"
cargo build --locked -p xtask
./target/debug/xtask.exe keygen --dir $keys
```

The command creates `update.key` and `update.pub` and refuses to replace either. For existing keys, `./target/debug/xtask.exe check-key --key "$keys/update.key" --pubkey "$keys/update.pub"` verifies the pair without signing a file. The release script runs this check automatically. For a fork with a new signing identity, replace `docs/update.pub` with your own public verification key before uploading a draft. Keep the private key outside version control. The release script accepts `-KeyDirectory $keys`. Its compatibility default is the ignored `deploy/keys` directory. No environment file, container registry or Docker service is required.

## Prepare and review a version

1. Choose a plain `major.minor.patch` workspace version greater than the last stable version. Refresh `Cargo.lock` and the [third-party notices](../THIRD_PARTY.md) if dependencies changed. Review license files, installation size, feature availability and known limitations. Use the [testing checklist](product.md).
2. Build and inspect both outputs. With neither `-Draft` nor `-TestPackage`, the release script signs local files only. Its default output is `dist/github/v<version>/`. Add `-Notes <file>` to put a UTF-8 text file in the signed feed. Settings shows it as plain text before the restart.
3. Commit the intended source and confirm that the release commit exists on the intended GitHub repository. Review the staged files with `git status`. Keep personal data, debug logs, access tokens, signing keys and generated bundles out of the commit.

```powershell
./scripts/web.ps1 -Pages
node scripts/test-site.mjs
./scripts/release.ps1 -KeyDirectory $keys
```

Only when a remote draft is intended, run `./scripts/release.ps1 -KeyDirectory $keys -Draft` with an authenticated GitHub CLI. The script requires a clean checkout, checks the signing key against `docs/update.pub`, enforces version growth over the latest stable release and creates a draft for the exact commit. Review the release notes, target commit and these four files together.

| Release asset | Use |
| --- | --- |
| `Salve-win-Setup.exe` | Initial Windows installation linked from the landing page |
| `Salve-<version>-win-x64.tar.zst` | Complete Windows update, including bundled notices |
| `update.win.json` | Version, package name, size and SHA-256 |
| `update.win.json.minisig` | Detached signature for the exact feed bytes, app ID and platform |

The feed signature protects updates for clients that already trust the embedded key. It does not sign the installer with a Windows Authenticode certificate. The default script does not supply one. Review installer provenance and Windows reputation warnings separately before public distribution.

## How the installer works

[salve-setup](../apps/setup) is one program with two names. `Salve-win-Setup.exe` carries the package after its last PE section, so it can be code signed once complete. Opening it installs Salve for the current user without questions, turns on startup at Windows sign-in for a new installation and opens the app. The copy named `Update.exe` stays in the installation to apply updates and uninstall.

| Location | Contents |
| --- | --- |
| `%LOCALAPPDATA%\Salve\current` | Application files. A new version is extracted next to it and replaces the whole directory. If anything fails, the previous version stays |
| `%LOCALAPPDATA%\Salve\packages` | Downloaded updates |
| `%APPDATA%\Salve` | Accounts and preferences. The installer never touches them |
| `%TEMP%\Salve-setup.log` | Installer, update and removal errors |

The current user's registry holds the entry in Windows Settings and the startup command. Running the same installer again repairs the files and keeps the startup choice. An installer older than the installed version only opens the app. For managed computers, `--silent` installs without a window and without opening the app, and `--no-desktop-shortcut` omits the desktop icon. `Update.exe uninstall --silent` removes everything except accounts and preferences.

The installed `Update.exe` applies the next version. Keep its `update` arguments compatible, as described in [salve-package](../crates/salve-package/src/update.rs).

## Publish and validate

Publish the reviewed draft as the latest stable release. The Windows client uses the [latest-release download path](https://docs.github.com/en/repositories/releasing-projects-on-github/linking-to-releases) and verifies the feed with the embedded public key. It checks at startup, periodically while open and on request. On each launch the updater needs a signed online feed before it can reuse a cached package. It compares the file size and SHA-256 with the signed metadata before reusing the file and again before restarting. If the provider is offline, Salve opens the installed version. If the network is slow the splash screen can finish before the download. Test the upgrade from an older signed installation and check that preferences and account data survive a restart. A development binary outside an installation has updates disabled.

The [Web workflow](../.github/workflows/pages.yml) tests relevant pushes and pull requests. Only a published stable release or a manual dispatch can upload a Pages artifact and deploy it. The deploy job alone receives Pages write and OIDC permissions. Keep release signing keys off the runner.

For a Web-only fix, let the default branch's Web check finish, then select **Actions → Web → Run workflow** on the same revision. This publishes the site. Leave existing version tags and desktop assets intact. An exact match for the browser client's inputs reuses the tested client from the default branch. If the cache is missing or expired, the workflow builds from source. Both paths assemble the current landing page and licenses, run the browser tests and keep the Pages upload for one day. To force a clean client build, remove the corresponding `salve-pages-` entry under **Actions → Caches** before dispatching.

Verify the public landing page, both translations, `web/`, the OAuth return page `web/oauth.html`, WebAssembly, media worker, license links, installer and all update assets. Check the final URLs from a signed-out browser. For a failed deployment redeploy a known good site. For a broken desktop release ship a higher version with corrected contents and a new valid signature. Never edit the bytes of a published feed or silently replace a package.
