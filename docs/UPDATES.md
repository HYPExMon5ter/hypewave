# Desktop updates

HYPEWave gets stable GPUI releases from [HYPExMon5ter/hypewave](https://github.com/HYPExMon5ter/hypewave/releases). You only need to download an updater-enabled copy once. Older builds without an Updates page need that first manual upgrade.

## Choose how updates work

![Updates page showing the default prompt and an example release.](settings-updates.png)

*The example version and download size are simulated.*

Open **Settings → Updates**. The default is to ask before downloading. A banner appears above the mixer when a newer release is available. You can keep mixing, open the release notes or dismiss the banner.

| Preference | What happens |
| --- | --- |
| Automatic checks on, installation off | Select **Review update**, then **Install on quit**. The download starts immediately. |
| Both switches on | HYPEWave downloads eligible releases in the background. **Cancel install** keeps your current version and skips that update. |
| Automatic checks off | Select **Check now** when you want to look for an update. You decide whether to install it. |

Wait for **ready to install** before closing. Quit normally after the session, then reopen HYPEWave. Minimizing keeps the mixer running. Closing during a download discards the partial file. **Skip version** applies to one release. You can still check manually and install a skipped release. Changing to a less automatic mode cancels a pending install.

Checks begin after startup, away from the mixer and audio threads. A successful check normally lasts 24 hours across restarts. An unanswered offer can return on the next launch. A connection failure retries after an hour while the app stays open. **Check now** bypasses the wait.

The updater replaces the executable on Windows and Linux, or the whole app bundle on macOS. Keep the application in a folder you can write to. Store personal files outside the app bundle. Your mixer workspace, plugins, driver installation, Stream Deck plugin and exported soundboards stay separate.

## If something goes wrong

- **No public stable release** can mean the repository is private or has only drafts or previews. The app sends no GitHub credentials.
- **Download unavailable** can mean the current OS or processor has no matching release file, or GitHub has not supplied its SHA-256 digest. Check again after publication finishes.
- **Verification failed** means the bytes did not match the expected release. Keep using the existing version. Check the official release before trying again.
- **Can't update in this folder** usually means the app lives in a protected directory. Use the GitHub Releases link for a manual installation. The updater never requests elevation.
- After a normal update, **Settings → Updates** shows the installed version. An interrupted or failed swap is reported at the next launch when the local update receipt is available.

## Publish a version

The [desktop workflow](../.github/workflows/ci.yml) runs checks for normal pushes and pull requests. Publishing requires a **pushed stable version tag** in the original repository, GitHub Actions enabled, and permission for the publish job to write repository contents. Public distribution requires a public repository. No separate server, personal access token or app-specific API key is needed.

1. Review the [pre-release checklist](DEVELOPMENT.md#before-a-public-release). Use a higher stable version such as `0.1.1`. Change `version` in `src-tauri/Cargo.toml` and run `cargo check --manifest-path src-tauri/Cargo.toml` to refresh the lockfile. Keep package metadata, the legacy Tauri version and release documentation consistent.
2. Test and commit the intended source, workflow, version and lockfile changes. Push that commit to GitHub. The tag must point to the tested commit.
3. For the example version, run `git tag -a v0.1.1 -m "HYPEWave 0.1.1"` and `git push origin v0.1.1` when ready to publish.
4. The workflow verifies that the tag matches Cargo, runs desktop checks and builds all four targets. The final job uses [GitHub CLI](https://cli.github.com/manual/gh_release_create) to publish the tested assets together with generated release notes. Review notes and assets on GitHub. Always publish fixes as a newer version.
5. Use **Check now** on a previous updater-enabled build. Verify the offered version and release notes. Download it, quit, reopen and confirm the version, mixer and soundboard.

| Target | Required release asset |
| --- | --- |
| Windows x64 | `HYPEWave-windows-x86_64.exe` |
| Linux x64 | `HYPEWave-linux-x86_64` |
| Apple silicon | `HYPEWave-macos-aarch64.zip` |
| Intel Mac | `HYPEWave-macos-x86_64.zip` |

For a local packaging rehearsal, build the native release first. On macOS use `bash scripts/build-macos.sh`. Then run `node scripts/prepare-release.mjs v0.1.0` with the actual Cargo version. This writes to `artifacts/release/<tag>/` without publishing. A manually downloaded Linux binary needs executable permission. The in-app updater preserves the existing executable mode.

## Verification for 0.1.0

On Windows 11 and Ubuntu under WSL, 14 updater tests passed per platform. The replacement test copied a running test executable to a disposable folder, queued a changed copy, installed it at shutdown and launched the replacement. Other tests covered version ordering, platform selection, skipped releases, connection failure, cancellation, damaged files and restart receipts. Both GPUI runs exercised the update banner and preferences with simulated releases.

The local workflow rehearsal used a stand-in for GitHub CLI. It accepted a first release and a newer release, and rejected missing files and an older version. A separate packaging check rejected a tag that disagreed with Cargo. Public delivery, Windows 10 and macOS still need live validation. The WSL run used an isolated desktop environment that supplied `libxkbcommon-x11.so.0` and `libpipewire-0.3.so.0`. The Linux download relies on the host's desktop libraries.

## Integrity and privacy

The app requests GitHub's [latest stable release](https://docs.github.com/en/rest/releases/releases#get-the-latest-release) over HTTPS, compares semantic versions, and selects one uploaded file by exact name. It accepts neither preview builds nor downgrades. It checks the [asset size and SHA-256 digest](https://docs.github.com/en/rest/releases/assets#get-a-release-asset) during download and again on quit. The download limit is 160 MiB. Windows and Linux check executable architecture. macOS checks bundle identity, version, architecture and the local code signature before swapping the bundle.

This design trusts the GitHub repository and its publishers. A digest from GitHub detects mismatched files but cannot independently authenticate the publisher. Protect tag creation and release permissions, and consider [immutable GitHub Releases](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases). Windows publisher signing and Apple Developer ID signing and notarization remain separate distribution steps. macOS builds currently use ad hoc signatures.

GitHub receives ordinary network request details, including the IP address and HYPEWave version. Asset requests identify the target platform. Checks send no installation identifier, profile, device names or audio. These requests are independent of the optional usage counter. See [privacy and counts](analytics.md).
