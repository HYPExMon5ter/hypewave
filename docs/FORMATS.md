# VST2 and Audio Unit effects

HYPEWave hosts stereo effects in separate worker processes at 48 kHz, 240 frames per block. **Windows VST2** passed local processing and editor tests. **Linux VST2** passed the generated stereo test under Ubuntu in WSL. The macOS plugin module passed an isolated Apple Silicon type check and Clippy. It still needs a runtime test on a Mac.

## Add an effect

1. Open **Settings → Effects** and select **Check for plugins**. If your VST2 files are elsewhere, select **Choose VST2 folder** and pick the dedicated plugin directory. **Clear folder** removes this extra location. It is a local preference and stays out of shared mixer backups.
2. Open the channel's audio effects and choose a trusted plugin. Start at low volume. You can preview a plugin before adding it.
3. On Windows, open the active VST2 effect's editor and close the window to save. Use **Effect options → Parameters** to see individual controls. Parameters are also available for effects without a compatible editor.
4. To stop using a problem plugin across channels, block it in **Settings → Effects**. After unblocking it, enable the desired instances again.

A VST2 scan lists filename candidates without executing them. A support library can appear beside an effect. An incompatible file may fail when opened. A worker isolates plugin crashes but still runs with your user's permissions. Only load code you trust.

## Compatibility

| Format | Search locations | Editor and state |
| --- | --- | --- |
| Windows VST2 | `%ProgramFiles%\VSTPlugins`, `%ProgramFiles%\Steinberg\VSTPlugins`, `%CommonProgramFiles%\VST2`, `%LOCALAPPDATA%\Programs\Common\VST2` | Vendor editor where available, per-program state or exposed parameters |
| macOS VST2 | `/Library/Audio/Plug-Ins/VST`, `~/Library/Audio/Plug-Ins/VST` | Exposed parameters |
| Linux VST2 | `/usr/lib/vst`, `/usr/local/lib/vst`, `~/.vst` | Exposed parameters |
| macOS Audio Units | AudioToolbox registry, effect components (`aufx`) | Exposed parameters |

VST2 files must match the app's CPU architecture and export `VSTPluginMain`. The host supports single-precision replacing effects with a stereo input and output. Up to two additional input pins receive silence. It does not provide a sidechain route, MIDI, instruments, shell selection, a 32-bit bridge or tempo synchronization. The scan skips symlinks and VST3 packages, with limits of eight levels and 10,000 entries per directory root.

A Windows VST2 program snapshot is limited to 512 KiB including its identifier. If the plugin does not supply a usable snapshot, HYPEWave stores exposed changes. Effects may normalize switches to zero or one on reload. Up to 1,024 controls are inspected, with up to 128 parameter overrides per effect. A parameter-only save cannot preserve settings the plugin keeps private.

The Audio Unit worker supports synchronous instantiation, stereo noninterleaved floating-point audio and readable global parameters. Vendor windows, complete AU presets and components requiring asynchronous creation remain unsupported. See Apple's [Audio Unit properties](https://developer.apple.com/documentation/audiotoolbox/general-audio-unit-properties) and [rendering API](https://developer.apple.com/documentation/audiotoolbox/audiounitrender%28_%3A_%3A_%3A_%3A_%3A_%3A%29).

## Repeat the checks

Run these commands from the repository root. They generate audio in memory and do not select a system playback or capture device.

```powershell
cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --lib plugins::legacy::tests
rustc --crate-type cdylib --edition 2021 tests/fixtures/legacy_gain.rs -o src-tauri/target/legacy_gain.dll
cargo run --locked --manifest-path src-tauri/Cargo.toml --no-default-features --example format_probe -- src-tauri/target/legacy_gain.dll --editor
```

On Linux or macOS, use `.so` or `.dylib` in both commands and omit `--editor`. On macOS, also run the Apple Low Pass check. It compares the processed peaks of a 6 kHz signal at two cutoff settings.

```sh
cargo run --locked --manifest-path src-tauri/Cargo.toml --no-default-features --example format_probe -- --apple-lowpass
```

For an installed Windows plugin, replace the example filename with a trusted effect. This opens its native interface briefly and closes the host window automatically. Omit `--editor` for processing only.

```powershell
cargo run --locked --manifest-path src-tauri/Cargo.toml --no-default-features --example format_probe -- --installed "TDR Nova.dll" --editor
```

### Local results

On Windows and Ubuntu in WSL, the synthetic stereo fixture reproduced gains of 0.50, 0.25 and 0.50. Both builds rejected invalid parameter IDs, incompatible state and a path outside the selected directory.

On Windows the fixture editor changed live gain to 0.25 in both the parameter-only and program-state tests. The probe measured 13 to 15 intervals at that gain while the window was open, then verified it again after reloading the saved effect. A plugin without an editor kept processing at the configured 0.030 peak. An intentional worker exit (code 27) reported a plugin fault while the mixer continued at the original 0.040 peak.

Three separately installed Windows effects processed 80 blocks apiece, opened and closed a native window, and restored a changed normalized control at 0.65 in a fresh instance.

| Effect | Exposed controls | Restored control | Saved state |
| --- | ---: | --- | --- |
| Auburn Sounds Renegate | 31 | Threshold | Parameter |
| T-De-Esser | 18 | Knee | Program |
| TDR Nova | 74 | Band 1 Gain | Program |

These tests cover plugin lifecycle and selected controls. They do not validate every vendor button, independent platform builds or live microphone behavior. No third-party effect binaries are included.

### Distribution note

Steinberg [discontinued its VST2 SDK](https://forums.steinberg.net/t/vst-2-sdk-discontinued/201774) and [RustAudio deprecated its VST2 crate](https://github.com/RustAudio/vst-rs). This host uses a small independently written binary interface and `libloading`. It contains no Steinberg VST2 SDK files. Review distribution and trademark requirements before publishing binaries.
