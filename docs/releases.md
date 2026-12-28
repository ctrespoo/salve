# Releasing Salve

The website and the Web client are static files. The Windows app gets signed updates from GitHub Releases. Neither path runs a Salve messaging service. For local development use the [build guide](development.md).

## Verify a published release

Download the installer from [Salve releases](https://github.com/ctrespoo/salve/releases/latest). Compare its SHA-256 with the value in the release notes before running it. You can compute it on Windows with `Get-FileHash .\Salve-win-Setup.exe -Algorithm SHA256`. The installer does not currently carry a Windows publisher certificate.

To verify the update independently, use a trusted copy of the [public update key](update.pub). Download `releases.win.json`, `releases.win.json.minisig` and the corresponding full package into one directory. From the source checkout, set `$download` to that directory and run the commands below.

```powershell
cargo run --locked -p xtask -- verify --feed "$download/releases.win.json" --pubkey docs/update.pub --app Salve
if ($LASTEXITCODE) { throw "Invalid update signature" }
$asset = (Get-Content -Raw -LiteralPath "$download/releases.win.json" | ConvertFrom-Json).Assets[0]
$package = Get-Item -LiteralPath (Join-Path $download $asset.FileName)
if ($package.Length -ne $asset.Size -or (Get-FileHash -LiteralPath $package.FullName -Algorithm SHA256).Hash -ne $asset.SHA256) {
    throw "Package does not match the signed update"
}
```

## Verify a local package

On Windows x64 with the desktop prerequisites and the .NET SDK, run the following from the repository root.

```powershell
./scripts/release.ps1 -TestPackage
```

This command generates disposable keys, runs checks, builds the Windows release, runs Velopack, signs the update feed and checks the signature, package size, hash, Windows version information and contents of the packaged executable and notices. Everything specific to this run stays under `target/pack-*/` (or `CARGO_TARGET_DIR`). This mode cannot upload or read release keys. Never distribute test packages. The optional `-SkipTests` flag speeds up repeated local checks. Draft uploads always run the checks.

### Test the updater without installing Salve

On Windows with Node.js, run the following commands.

```powershell
./scripts/setup.ps1 -Package
node scripts/test-update.mjs
```

The test builds a small portable application twice with a unique ID and a disposable signing key. It uses `target/probe-*` locally and the runner’s temporary directory in CI to keep keys and installers out of the build cache. A local HTTP server redirects the latest release URLs to test assets. The test rejects an altered feed even with a complete cached package, rejects damaged downloads, retries, reuses a verified package and checks that the app restarts on version 2.0.0 with a local preferences file intact. It never runs the installer or contacts a GitHub release.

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
2. Build and inspect both outputs. With neither `-Draft` nor `-TestPackage`, the release script signs local files only. Its default output is `dist/github/v<version>/`.
3. Commit the intended source and confirm that the release commit exists on the intended GitHub repository. Review the staged files with `git status`. Keep personal data, debug logs, access tokens, signing keys and generated bundles out of the commit.

```powershell
./scripts/web.ps1 -Pages
node scripts/test-site.mjs
./scripts/release.ps1 -KeyDirectory $keys
```

Only when a remote draft is intended, run `./scripts/release.ps1 -KeyDirectory $keys -Draft` with an authenticated GitHub CLI. The script requires a clean checkout, checks the previous stable feed against the public key if present, enforces version growth and creates a draft for the exact commit. Review the release notes, target commit and these four files together.

| Release asset | Use |
| --- | --- |
| `Salve-win-Setup.exe` | Initial Windows installation linked from the landing page |
| `Salve-<version>-full.nupkg` or the full package name from the feed | Complete Windows update, including bundled notices |
| `releases.win.json` | Velopack metadata, package size and SHA-256 |
| `releases.win.json.minisig` | Detached signature for the exact feed bytes, app ID and Windows channel |

The feed signature protects updates for clients that already trust the embedded key. It does not sign the installer with a Windows Authenticode certificate. The default script does not supply one. Review installer provenance and Windows reputation warnings separately before public distribution.

## Publish and validate

Publish the reviewed draft as the latest stable release. The Windows client uses the [latest-release download path](https://docs.github.com/en/repositories/releasing-projects-on-github/linking-to-releases) and verifies the feed with the embedded public key. It checks at startup, periodically while open and on request. On each launch the updater needs a signed online feed before it can reuse a cached package. It compares the file size and SHA-256 with the signed metadata before reusing the file and again before restarting. If the provider is offline, Salve opens the installed version. If the network is slow the splash screen can finish before the download. Test the upgrade from an older signed installation and check that preferences and account data survive a restart. A development binary outside a Velopack installation has updates disabled.

The [Web workflow](../.github/workflows/pages.yml) tests relevant pushes and pull requests. Only a published stable release or a manual dispatch can upload a Pages artifact and deploy it. The deploy job alone receives Pages write and OIDC permissions. Keep release signing keys off the runner.

For a Web-only fix, let the default branch's Web check finish, then select **Actions → Web → Run workflow** on the same revision. This publishes the site. Leave existing version tags and desktop assets intact. An exact match for the browser client's inputs reuses the tested client from the default branch. If the cache is missing or expired, the workflow builds from source. Both paths assemble the current landing page and licenses, run the browser tests and keep the Pages upload for one day. To force a clean client build, remove the corresponding `salve-pages-` entry under **Actions → Caches** before dispatching.

Verify the public landing page, both translations, `web/`, the OAuth return page `web/oauth.html`, WebAssembly, media worker, license links, installer and all update assets. Check the final URLs from a signed-out browser. For a failed deployment redeploy a known good site. For a broken desktop release ship a higher version with corrected contents and a new valid signature. Never edit the bytes of a published feed or silently replace a package.
