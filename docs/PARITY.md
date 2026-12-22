# Wave Link 3.5 feature audit

**Development build · Windows reference 3.5.0.5259 · Marketplace excluded**

HYPEWave implements the main mixer workflow and native Windows effect editing. The remaining differences include Wave Cast interoperability, hardware coverage, some application preferences and platform-specific editors. Keep your current setup until you have checked your own routing.

This audit compares the installed Windows app with the Rust GPUI desktop. HYPEWave retains its purple theme, routing guides, app detection rules, standalone soundboard archives and opt-in local automation. The older WebView client has a separate interface and settings file.

## Try an imported plugin

1. Open the input’s waveform button. Check the installed effect’s name and enable it if you trust it. A missing effect needs a matching local installation.
2. Double-click the effect name or use the sliders icon. A compatible VST3 or Windows VST2 opens its own interface, including its advanced controls. Try a small change, then close the plugin window to store the new state.
3. Reopen the editor and verify the value. For a plugin without a usable window, right-click its row and choose **Parameters**. Unmodified values come from the saved preset when available. Manual overrides take precedence.
4. Use **Sound Check** with headphones to compare short takes. Record again after changing processing. Playback goes to the chosen device independently of mixer sends. Avoid a cable that another application is recording.
5. If an effect stops responding, review **Settings → Help → View session log**. Retry the chain or bypass the affected insert. Confirm the sound at the receiving end before streaming.

![HYPEWave channel editor showing input level, built-in processing, Sound Check and four simulated software inserts](effects.png)

The editor belongs to the installed plugin. HYPEWave hosts the live instance in its worker. The mixer continues while the editor is open. Close it before switching the audio configuration or quitting. A plugin that supplies only exposed parameters cannot provide a complete snapshot. An editor failure leaves the previously stored preset intact.

**Windows EQ retest.** The native Elgato EQ window is back as the default. The host defers the throwaway editor probe that preceded the worker crash. Elgato Compressor needs its early initialization so the first window preserves the restored threshold. The [host changes](../src-tauri/vendor/vst3-host/HYPEWAVE.md) document that exception. Parameters remain available even when a plugin has no compatible view.

In **Parameters**, use the arrow keys to move by one choice or by 1% on a continuous control. Hold Shift for 0.1% steps on a continuous control. Double-click a slider to restore its preset value. **Apply changes** reloads the chain. A plugin can supply labels for its settings. Continuous edits may show a percentage until you apply and reopen. Only writable parameters are shown, with a maximum of 128 overrides per effect.

![Optional EQ parameter editor with three sample settings and a pinned footer](eq-controls.png)

## Coverage by workflow

| Wave Link surface | HYPEWave path and working behavior | Difference or verification boundary |
| --- | --- | --- |
| Main window | Sidebar, device entry, Mixer, Audio Flow, Soundboard, Settings, listening mix, monitor selection and shortcuts | Purple styling and additional guides, status counters and import tools. No separate tray lifecycle or vendor account flows. |
| Mixer matrix | Click empty cells to connect. Drag a gain, mute, disconnect, right-click for commands, edit a channel or mix and change the order. | Changing the order or layout can reopen streams. The workflow tests cover live channel addition and removal. |
| Compact controls | Compact layout, horizontal and vertical controls, mix focus, show sliders on hover | In-window layouts. Orientation and focus are session preferences. |
| Monitoring | Select an output or enable Smart Switch and order preferred endpoints. Set gain and mute separately on each output. | Follows devices as they come and go. macOS and Linux check every three seconds. Fixed destinations retain ownership. Output trim is local and capped at 100%. A physical unplug test remains open. |
| App audio | Select active apps, manually reconnect assignments or opt into category rules. Use a dedicated cable to isolate an app. | Capture can leave the original program audible. HYPEWave does not rewrite every application’s system output. |
| Audio Flow | Trace sources, channels, mixes, devices and paired network routes. Select a path, check issues, clear a trace and edit routing. | Simulated network paths and local loopback. No remote mixer editing. |
| Ducking | Right-click a send, choose triggers and adjust shared sensitivity, amount and speed. The affected send has its own enable switch. | Uses a local envelope and thresholds. Numerical equivalence with the vendor’s processor is unmeasured. |
| Channel processing | Two-column editor, high-pass, gate, compressor, bass, treble, insert chain, signal status and Wave:3 low cut | Licensed Voice Focus and the full family of vendor DSP controls remain unavailable. |
| Insert management | Scan, add, preview, keep, bypass, rename, move, copy, paste, multi-select, remove, block and retry. Optional scan notifications, Windows VST3 scaling and VST2 folder picker. | [VST2 and Audio Units](FORMATS.md) have different editor and state support. Native AU and non-Windows VST2 windows remain open. |
| Sound Check | Capture up to ten seconds in memory and play on a selected output. The recording is discarded when leaving the editor. | Captures post-processing audio. Changing effects does not reprocess a prior take. |
| Soundboard | Add files, edit color and emoji, category, volume, trim, fades and shortcut. Shuffle, select, reorder, replace, stop and choose Play / Stop, Loop, Restart or Multi. | Image crop/import and Stream Deck drag export are missing. Windows global shortcuts require session opt-in. Maximum 32 pads, one minute each, five minutes total and 16 active voices. |
| Streaming | Personal, Live and VOD setup, independent levels, VOD music warning and guided routing | Verify final track assignments in the streaming software. A mixer warning cannot determine what the platform recorded. |
| OBS Studio | [Stream & record](STREAMING.md) can add cable inputs to the current scene or change selected tracks after review. Separate audio backup and selective restore tools are in Settings. | Tested using real OBS 30.0.2 on an isolated Linux display and audio server. The optional integration uses a local WebSocket connection. Restore skips missing inputs. |
| Streaming and recording guides | Guided setup for OBS Studio, Streamlabs Desktop, Meld Studio, XSplit Broadcaster, PRISM Live Studio, vMix and generic microphone inputs. | HYPEWave prepares its own mixes. Outside OBS, users configure the destination app with the displayed device names and track instructions. |
| Backups | Three rotating local snapshots, manual saves, filters, review and delete. Import or export mixer, soundboard or both. | Snapshots run after edits settle and at most once per five minutes per session. Files use the HYPEWave format. No Wave Link restore writer or pre-update hook. |
| Devices | [Wave:3 controls](HARDWARE.md), Windows endpoint levels, defaults and optional virtual transports | No firmware updates, LED direction, gain lock, full XLR controls, default-device locking or system-wide endpoint hiding. Only device reads verified on hardware. |
| Settings and Help | Purple and Graphite themes, Windows startup, minimized launch, [GitHub updates](UPDATES.md) with prompts or automatic installation on quit, session log, anonymous local health report, guides and notices | Stable releases only. Public delivery and Mac updates need live tests. Language selection, community links and some notifications remain open. Windows startup was simulated. |
| Network audio | [HYPEWave pairing](PEERS.md), encrypted stereo send and receive, buffer choice, mute, status, disconnect and feedback prevention | HYPEWave peers only. Wave Cast discovery, compatibility, licensing and remote mixer controls are unavailable. Still needs a physical two-computer test. |
| Stream Deck | [Bundled plugin and profile export](STREAM-DECK.md) for five models. Includes levels, mute, sends, pads and effect actions. | Tested SDK and simulated host. Needs physical keys and dials. No vendor account or profile store changes. |

![Example of the four-column audio routing view](flow.png)

![A sample sound pad with playback mode, categories, shortcut, waveform, trim, fades, volume and monitoring controls](pad-editor.png)

## How the comparison was checked

The reference was the installed Windows desktop package. The [Wave Link 3.5 release notes](https://help.elgato.com/hc/en-us/articles/52924923512977-Elgato-Wave-Link-3-5-Windows-Release-Notes) and [setup guide](https://help.elgato.com/hc/en-us/articles/46941178829585-Wave-Link-3-0-Software-Initial-Setup) supplied public workflow context. Direct observation included the mixer, microphone effects list, Elgato Compressor and Advanced Settings, General, Audio devices, Effects, OBS Studio, Backups and Help. No live audio preferences, accounts, driver installation or firmware actions were exercised.

The Reverse Engineer Anything plugin inspected managed Windows metadata. The focused recheck covered 609 methods in seven device, lighting, visibility and Wave Cast view models. Eight additional request and handler types contained 104 methods. The [inventory script](../scripts/Audit-WaveLink.ps1) cross-checked the installed assemblies. The original three hashes, 1,439 types, 5,477 candidates and 498 named fields reproduced exactly. A case-insensitive interface filter also dropped classes beginning with Input and Item. Correcting it added 39 types and 67 candidates, including ten named fields. All original entries remain in the expanded inventory.

| Evidence | Result | Interpretation |
| --- | --- | --- |
| Static inventory | 1,478 types and 5,544 candidates across three assemblies, including 508 named fields | The wider set includes handlers, properties and internal state. Dynamic controls can be absent. |
| GPUI fixture | 89 layouts per platform. Windows 11 passed 127 input assertions. Ubuntu under WSL passed 123. | Windows produced 670 distinct control labels or IDs. Linux used Xvfb and software rendering. Windows-only checks cover the startup toggle and VST3 scaling. Rendered names include off-screen and background elements. |
| Rust tests | Windows 150 passed and Ubuntu 142 passed, zero standard failures. Four tests excluded by default on each platform. | The Windows clock simulation, private Linux audio test and isolated OBS recordings ran separately. Hardware reads and installer verification are earlier evidence. No drivers were installed or hardware settings changed. |
| Audio timing | 84 virtual-clock cases of 30 simulated seconds each, zero gaps | A model of jitter and clock drift. Physical device latency and reliability under streaming load require a separate test. |
| Linux audio | Isolated PulseAudio and PipeWire passed cable creation, release, live channel changes, output switching and stereo separation. | Under PipeWire both manual and automatic app capture had signal in 24 of 24 windows, zero drops and zero underruns. Hardware and the normal desktop audio server were excluded. |
| Streaming guide | 65 supported combinations of apps, goals and connection methods. Custom music exclusions, source reordering, session recovery and independent mix output tested. | Menu steps for external apps use vendor documentation. Only the OBS integration was exercised with a real broadcaster. |
| OBS | Simulated failures and WebSocket exchange. Real Linux OBS tests with existing inputs and a blank scene, two stereo AAC tracks, signal measurements and restoration. | Generated tones and isolated virtual cables. Windows and macOS OBS sessions, other recording apps, and published Twitch replays still need hands-on checks. |
| Windows VST3 | Elgato Compressor, De-Esser, EQ, Noise Removal and Auburn Sounds Renegate opened, saved and reloaded. Both five-effect chain runs passed. The final EQ stress run passed 48 opens across 12 workers, alternating automatic and fixed scaling on reopen. | Synthetic input. No proof of every vendor control, all DPI configurations or performance on a physical recording. |
| Wave:3 | Inspected Input & monitoring, Effects, Settings and the LED direction menu in Wave Link. Read both Windows endpoints and validated the API 5.3 configuration on firmware 1.2.2. | Changes to gain, mute, monitor balance, dial mode, Clipguard and low cut were tested against simulated devices. No LED, gain lock or firmware writes. |
| Other plugins | Three installed Windows VST2 editors reopened with saved controls. Linux passed the generated gain fixture. The isolated plugin module passed Apple Silicon type and lint checks. | macOS desktop build, AU runtime and vendor editors on other platforms need native testing. |

The Windows EQ parameter test changed the high-pass cutoff from 20 Hz to 15,005 Hz. The median test-tone peak fell from 0.040010 to 0.000015 and recovered to 0.040007 or 0.040008 after reset. The synthetic editor also tested a real gesture, restoration from component state, removal while editing, worker failure, missing-editor fallback and uninterrupted dry audio.

The [Windows release render probe](benchmarks/verified-render.csv) measured 30.9 µs median and 62.3 µs at the 99th percentile over 10,000 five-millisecond blocks with seven active channels, four mixes and all built-in effects. No block exceeded 5 ms in that run. The probe measures internal rendering, excluding drivers, capture, UI work, plugin workers and end-to-end latency. No matched Wave Link timing run was performed.

The [control comparison script](../scripts/Compare-WaveLinkControls.ps1) linked 134 named fields to a related rendered control and three others to an input assertion. Seventeen rows carry a specific passed gesture. Another 244 fields represent metadata or presentation state. The remaining 121 gap rows and six context-dependent rows can refer to the same feature more than once. The other 3,549 handlers and 1,487 view states have no one-to-one behavioral mapping.

Counting static names and rendered controls cannot establish a parity percentage. Testing every button would also require conditional dialogs, specific hardware, multiple computers and accounts. The audit leaves those paths open.

## Repeatable checks

Run these commands from the repository root with the pinned Rust toolchain. The render fixture uses fake sources and omits normal workspace initialization.

```powershell
New-Item -ItemType Directory -Force artifacts/diagnostics
cargo test --manifest-path src-tauri/Cargo.toml --locked --all-targets
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets --features visual-test -- -D warnings
cargo run --manifest-path src-tauri/Cargo.toml --locked --features visual-test --bin hypewave -- --visual-test artifacts/diagnostics/parity-images | Tee-Object -FilePath artifacts/diagnostics/parity-images.out.log
cargo test --manifest-path src-tauri/Cargo.toml --release --locked --lib audio::tests::jittered_device_soak -- --ignored
cargo run --manifest-path src-tauri/Cargo.toml --release --locked --example probe -- --extended
pwsh -NoProfile -File scripts/Audit-WaveLink.ps1
pwsh -NoProfile -File scripts/Compare-WaveLinkControls.ps1 -GestureLog artifacts/diagnostics/parity-images.out.log
pwsh -NoProfile -File tests/fixtures/check-vst3.ps1 -Editor
```

The inventory requires the Windows app. With trusted locally installed effects, add `-InstalledEditors` to the last command to test five native windows. Run `-EqStress` separately to open the EQ four times on each worker. Use `-EqParameters` for the parameter fallback. The probes use real plugin code with generated audio. The [engineering guide](DEVELOPMENT.md) covers platform prerequisites and audio test isolation.

For a listening test, close any older HYPEWave build first. Start with headphones at a low level, one microphone and one receiving mix. Test the mic dry, switch one effect on, reopen its settings, then check a second mix with different gain and mute. Check a short local recording in the receiving app, including the music-free track. Stop if signal is duplicated or feedback is audible.
