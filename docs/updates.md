# Zero for Windows · Updates

## Install an update

Open **Settings → About → Check for updates**. If a newer stable build is available, choose **Install and restart**. Zero fetches the installer, verifies its signature and version, then hands it to the per-user Windows installer. The installer shows progress and reopens Zero.

Checks run on demand. Zero checks the release again before downloading. If the version changes, check again to see the new offer. If a task is running at either safety check, finish or stop it before retrying. A connection error, missing release feed or invalid signature keeps the current version in place.

The update signature protects the in-app upgrade path. It is separate from Windows Authenticode. Until a publisher certificate is added, Windows may show an unknown-publisher warning on a first installation. Use the official [Windows releases](https://github.com/pandacover/otter/releases).

## Build and release

The [Windows workflow](../.github/workflows/windows.yml) builds a current-user NSIS installer on Windows x64. Branch builds and pull requests produce a workflow artifact only. A manual dispatch on a branch also runs the build without publishing.

1. Bump the stable version in the desktop configuration, Rust package and root JavaScript package. Regenerate the Rust lockfile and keep Bun's lockfile current.
2. Verify locally with `bun install --frozen-lockfile`, `bun run check`, `bun run test`, `bun run build`, `cargo test --locked --workspace` and `bun run package:windows`.
3. Tag the reviewed commit with the matching stable version, for example `v0.1.0`. Pushing that tag starts the Windows release job. A manual dispatch against an existing version tag can retry a failed build before publication.
4. The fresh release runner downloads only the installer artifact. It checks the version against existing releases, verifies the signer package checksums, and uses Tauri's CLI to sign the installer and its exact app version. Only the signing step receives the private key.
5. Verify the published assets include `Zero_<version>_x64-setup.exe`, its `.sig`, `latest.json` and `SHA256SUMS.txt`. Check that [the stable feed](https://github.com/pandacover/otter/releases/latest/download/latest.json) points to the same repository, tag and installer. Use a clean Windows profile with the previous build to confirm the installed version, restart and retention of local conversations.

The update feed uses the Tauri [static release format](https://v2.tauri.app/plugin/updater/) for `windows-x86_64`. Keep repository, product name and asset naming synchronized with the validation in [the updater](../src-tauri/src/updates.rs). An unversioned signature fails validation. When upgrading the signing CLI, update both pinned tarball hashes using the integrity values of the reviewed CLI and Windows native packages.

## Signing continuity and recovery

The repository contains a public key. GitHub Actions holds the matching private key as the `TAURI_SIGNING_PRIVATE_KEY` repository secret. The initial Windows maintainer profile has a separate recovery copy encrypted with Windows DPAPI at `%LOCALAPPDATA%\ZeroReleaseKeys\otter.key.dpapi`. This copy is tied to that Windows user and machine. Back it up in a secure vault before replacing the host. Keep key material out of Git, build artifacts and logs.

If the GitHub secret is deleted, confirm the adjacent `otter.key.pub` matches the public key in the desktop configuration. From the original Windows account, restore the secret without echoing it.

~~~powershell
$directory = Join-Path $env:LOCALAPPDATA ZeroReleaseKeys
$config = Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json
$public = (Get-Content (Join-Path $directory otter.key.pub) -Raw).Trim()
if ($public -cne $config.plugins.updater.pubkey) { throw 'Wrong recovery key' }
$key = Get-Content (Join-Path $directory otter.key.dpapi) | ConvertTo-SecureString
[System.Net.NetworkCredential]::new('', $key).Password | gh secret set TAURI_SIGNING_PRIVATE_KEY -R pandacover/otter
if ($LASTEXITCODE -ne 0) { throw 'Secret restoration failed' }
~~~

Rotate a healthy signing key through a bridge release signed by the old key and containing the new public key. Keep a compatible upgrade path for clients that skip versions. If the key is lost or compromised, stop publishing updates on that trust chain. Recovery can require a separately verified installer. For a normal release regression, ship a new higher patch version containing the fix and preserve database compatibility. Never replace the bytes behind a published release tag.
