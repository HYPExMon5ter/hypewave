# Engineering and verification guide

HYPEWave 0.1.0 is a local desktop application. The Rust engine owns audio and native I/O. The [GPUI desktop](../src-tauri/src/native/main.rs) owns the editable profile and sends changes directly to the Rust session. The previous WebView is an optional compatibility target. Playback and routing work with no web service. See [first mix](../README.md#first-mix), [agent control](automation.md), [usage reporting](analytics.md) and [measurement notes](COMPARISON.md).

## Signal path

```text
Playing app ──────────┐
Input device ─────────┼─→ channel sum → plugin chain → built-in processing → channel level
Pads and test source ─┘                                                       │
                      outputs ← mix master ← sum of sends ← per-mix gain and mute
```

The monitor duplicates the chosen mix to an additional device. A source has one owner and a destination belongs to one mix. Multiple sends from a channel are independent. Volume changes ramp within a block. A linear gain of 1 passes unity. Each mix master limits its output to the available sample range. Reduce upstream levels if meters stay high. The engine has no automatic loudness normalization or compensation for different plugin delays.

| Area | Source | Design |
| --- | --- | --- |
| Editable state | [Model](../src-tauri/src/native/profile.rs), [studio](../src-tauri/src/native/studio.rs) | Start on launch. Coalesce level changes and drain updates that reference old row indices before a structural edit. Reopen for a complete profile or a different mix count. |
| Live edits | [Inputs](../src-tauri/src/engine/inputs.rs), [outputs](../src-tauri/src/engine/outputs.rs) | Prepare captures, effect chains and destinations on command workers. Apply edits at a block boundary and retire replaced resources on the worker. A rejected edit keeps the last confirmed assignment. Recovery works the same way and opens only the devices that failed, came back or changed. Shift automatic source targets with their channels. |
| I/O | [Audio](../src-tauri/src/audio.rs), [app capture](../src-tauri/src/apps.rs) | CPAL device callbacks exchange stereo frames with bounded single-producer, single-consumer queues. Readers adapt to clock drift, and convert other sample rates with a [windowed sinc filter](../src-tauri/src/resample.rs). Native app capture copies a selected process. |
| Discovery | [Devices](../src-tauri/src/audio/devices.rs), [category rules](../src-tauri/src/native/detection.rs), [automatic capture](../src-tauri/src/automatic.rs) | Look at audio devices when Windows reports a change, or every three seconds on macOS and Linux. Independently, match running audio clients and custom names only when enabled. Refresh those about every five seconds. Manual selections win. |
| Render | [Engine](../src-tauri/src/engine.rs), [DSP](../src-tauri/src/dsp.rs) | One mixer thread renders 240 stereo frames at 48 kHz per block. Apply pending levels before starting queued pads, with bounded work and a nonblocking lock. Ramp audible level changes. Zeroed and removed routes close at the first frame. Expose peaks, drops, underruns, device glitches and effect faults. Device callbacks do not call the UI. |
| Plugins | [Plugin workers](../src-tauri/src/plugins.rs) | Discover filenames before loading. A child process handles each enabled stereo insert and hands its result straight to the next one. The mixer collects a block from the end of the chain one block later, or more if the chain can't keep up. Missing or invalid results use time-aligned dry samples. |
| Virtual devices | [Cable ownership](../src-tauri/src/virtuals/mod.rs) | The user chooses the count. The desktop app saves it and attaches that many in the background once audio runs. When the system lists them, it points saved routes at cables whose IDs changed and opens only those. Changing the count closes the cables that go and opens the new ones in the same way. Normal exit releases owned resources. Windows offers [USBip client setup](../src-tauri/src/virtuals/windows/setup.rs). Linux uses the local PulseAudio socket. macOS uses external devices. |
| Transfers | [Import review](../src-tauri/src/native/storage.rs), [Wave Link](../src-tauri/src/wave.rs), [archive](../src-tauri/src/archive.rs), [file controls](../src-tauri/src/native/panels.rs) | Parse into a pending import. Confirm in the UI before replacing the current state. Resolve plugin names locally. Board-only imports leave the mixer untouched. |
| Agents | [Typed orders](../src-tauri/src/control.rs), [live controls](../src-tauri/src/native/agent.rs) | CLI and MCP share a typed command set. The running UI applies changes to the same model used by the editor. IPC uses a local named pipe on Windows or a Unix socket in a private directory. |
| Optional counts | [Client](../src-tauri/src/native/usage.rs), [collector](../analytics/worker.mjs) | A build-time HTTPS origin and saved preference are both required. The audio engine has no dependency on the collector. |

### Persistence

GPUI stores the mixer and local preferences in `native-workspace.json` and the board in `native-soundboard.hypewave` under the application data directory `app.hypewave.mixer`. On Windows this is `%APPDATA%/app.hypewave.mixer`. Writes are serialized, staged and atomically replaced. A previous `soundboard.hypewave` is read when the native board is absent. Use a `.hypewave` export to migrate WebView mixer changes. The mixer opens saved routes at launch. Offline devices remain in the profile without being redirected. Exit releases the session before removing owned cables. Device identities and running processes can change between sessions. The engine compares timely VST3 responses to the corresponding input block. The activity check keeps counters and holds a measured change for 750 ms. A delay alone can change samples. Missing sources require review. A manually assigned process may require reconnection after relaunch.

A version 1 `.hypewave` document is a ZIP with `manifest.json` and optional `audio/0.f32`, `audio/1.f32` and subsequent entries. Audio is interleaved stereo little-endian float at 48 kHz. Imports read named entries directly. They do not unpack user-provided paths. Files are capped at 128 MiB, manifests at 3 MiB, and audio at five minutes of decoded material. A pad may last up to 60 seconds. A temporary file in the destination directory is synced and persisted before replacing a saved board.

Mixer backups omit absolute plugin paths and store manual app assignments as names. They may contain app names, device information and plugin state. Only share a board-only export for a portable collection of sounds. A soundboard has 32 pads and up to 16 simultaneous voices. The mixer has 32 channels, 5 mixes, 48 sources, 16 destinations and 32 active plugin instances.

## Local development and testing

See [Desktop updates](UPDATES.md) for the release tag policy, file naming and a local packaging rehearsal. Run `node --test tests/release.test.mjs` to test the tag and asset rules. The native test suite exercises update decisions and replacement using temporary executables. The GPUI visual test keeps the update service offline.

Use the [build instructions](../README.md#build-and-test) and the checked-in dependency locks. The [desktop workflow](../.github/workflows/ci.yml) builds and tests Windows, Linux, Apple silicon and Intel Mac on every push and pull request.

```sh
npm ci
npm run build:web
npm run test:usage
npx playwright install chromium
npm run test:web
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --all-targets --locked
cargo build --manifest-path src-tauri/Cargo.toml --bin hypewave --release --locked
```

For macOS use `bash scripts/build-macos.sh` so the microphone and system audio permission descriptions are included. For a local offline reading copy of the documentation run `pwsh -NoProfile -File scripts/Build-Guide.ps1`.

### Desktop integrations

Read the [host delta](../src-tauri/vendor/vst3-host/HYPEWAVE.md) before upgrading vst3-host. The app hosts an editor on its live worker. The scaling option travels with the open command and never rebuilds the audio chain. Test the [VST2 and Audio Unit adapters](FORMATS.md) independently of VST3.

The [microphone panel](../src-tauri/src/native/hardware.rs) uses background jobs. Device state, [network pairing](PEERS.md) and [Stream Deck export choices](STREAM-DECK.md) stay outside portable profiles. The device tests opt into reads only. Changes use an in-memory transport. The Windows startup preference registers the current quoted path on a user click. Its tests exercise path validation and ownership without editing the registry.

### Native interface checks

The GPUI executable owns the title bar, sidebar, routing matrix and all dialogs. UI work stays on the foreground executor. Device enumeration, session edits, archive I/O, plugin inspection and driver setup run in the background. Meter updates are limited to roughly 30 frames per second while active and slow down when the window is inactive. They repaint only a [layer of meters](../src-tauri/src/native/meters.rs) over the window as it was last drawn.

```sh
cargo run --locked --manifest-path src-tauri/Cargo.toml --features visual-test --bin hypewave -- --visual-test artifacts/native-check
```

Use a graphical desktop, or Xvfb with a working software renderer on Linux. The fixture builds a hidden window with simulated devices, omits workspace and audio initialization, and dispatches GPUI mouse events. Windows saves PNGs at regular and minimum window sizes. Linux draws the views and checks input without reading back images. Both checks fail if an expected action does not update the mixer. The standard Rust test suite also starts a real session with a generated tone and zero hardware endpoints.

To check the previous UI, build the existing front end with `npm ci` and `npm run build:web`, then run `cargo check --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features custom-protocol --bin hypewave-web`. WebView tests only cover that optional target. Keep the old binary available while exporting its settings.

### Additional checks

**Windows cable setup.** Only the desktop UI exposes the setup command. The native code chooses the package for the OS architecture, checks for existing installations before downloading and again before elevation, and holds a read lock on the verified installer through process exit. Discovery does no network I/O. The mixer stays unelevated. The [upstream installer](https://github.com/vadimgrn/usbip-win2/blob/v.0.9.8.1/userspace/innosetup/setup.iss) runs with the compact client components, progress and cancellation available, and automatic app closure and reboot disabled. A restart result is distinct from immediate availability. A detected client does not prove driver readiness or a working audio path.

Each cable describes its recording end as a [line input](../src-tauri/src/virtuals/windows.rs). Windows 11 runs its Voice Clarity effect on microphones and treats music as background noise. Keep this description when updating the USB library.

Run `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib verify_release_downloads_only -- --ignored --nocapture` for the Windows network check. It fetches both pinned assets, checks the bytes, Authenticode signature, read lock and cleanup, and substitutes a simulated restart result for the installer launch. It never requests elevation. When updating the pins, review the [release assets](https://github.com/vadimgrn/usbip-win2/releases/tag/v.0.9.8.1), publisher shown in [CableSetup](../src/CableSetup.svelte), minimum OS versions, registration key, components, [setup arguments](https://jrsoftware.org/ishelp/topic_setupcmdline.htm) and [exit codes](https://jrsoftware.org/ishelp/topic_setupexitcodes.htm) together.

For an isolated PipeWire release check on Ubuntu 24.04, run `bash scripts/test-pipewire.sh artifacts/Chimes.hypewave` from the project root, substituting the location of the supplied or generated board. This [test](../scripts/test-pipewire.sh) uses Bubblewrap with unprivileged user namespaces, D-Bus, PipeWire, pipewire-pulse, WirePlumber, pactl, Python 3 and GCC. It exposes only virtual audio and a private runtime directory to the audio processes. It fails if the sandbox cannot start. The separate PulseAudio test runs without PipeWire.

- Run `node tests/fixtures/check-control.mjs src-tauri/target/release/hypewave.exe` on Windows while local access is disabled. On Linux remove the file extension. The fixture checks CLI JSON, schema errors, access refusal, MCP initialization and discovery. Its optional edit mode is confined to a separate benchmark build and an isolated, device-free test profile.
- On Windows run `pwsh -NoProfile -File tests/fixtures/check-vst3.ps1`. The [fixture](../tests/fixtures/check-vst3.ps1) builds a disposable example effect under the target directory. It runs the actual mixer clock with a generated tone and confirms live replacement, failure rollback, stereo gain, state restore, parameter overrides and dry bypass for helper crashes, hangs and invalid samples without loading the user's installed effects.
- On Windows with USBip installed, close HYPEWave and run `cargo test --locked --manifest-path src-tauri/Cargo.toml --bin hypewave real_cables -- --ignored --nocapture`. The desktop app's own code connects two real cables, changes their number and releases them while a tone keeps playing. Each cable's recording end must carry the tone. Other apps can see the cables for a few seconds.
- On Linux with PulseAudio utilities and a user-mode PulseAudio daemon executable, run `bash scripts/test-linux-audio.sh` as a normal user. This [test runner](../scripts/test-linux-audio.sh) starts a private server with an empty module list except for its local socket. It creates and removes temporary cable pairs, verifies channel separation, checks three generated pads with live changes across two open outputs and checks module cleanup. Then the desktop app's own code reconnects two cables from a crashed session, changes their number and releases them, while one sound keeps playing. It expects `pactl` in `/usr/bin`. Pass a path to a three-pad Chimes file for the cross-platform check. The default test suite skips these tests because they require isolation.
- Run the [probe](../src-tauri/examples/probe.rs) with no arguments for offline DSP timing. The optional `--own-process` mode opens a playback stream and captures a very quiet, generated child signal. Manual and automatic capture each run after discovery. The first-signal measurement includes initialization and polling. The automatic test starts from a discovered app, so it excludes the normal category polling interval.
- For the 42-minute virtual clock run, use `cargo test --manifest-path src-tauri/Cargo.toml --locked --release --no-default-features --lib jittered_device_soak -- --ignored --nocapture`. It requires no audio devices.
- For a paired timing run, build each revision using `cargo build --release --locked --no-default-features --manifest-path src-tauri/Cargo.toml --example probe`. Keep separate copies of the two probe binaries with matching `--extended` workloads. Run `pwsh -NoProfile -File scripts/Compare-Render.ps1 -Before <old-probe> -After <new-probe> -Output <results.csv>`. See the [measurements](RELIABILITY.md#render-timing) for the procedure and scope.
- Use `--wave-preview` instead of `--own-process` for a read-only summary of a local Wave Link configuration. Never check in personal settings, sound clips or preset blobs.

For release timing on Linux, use `HYPEWAVE_TEST_RELEASE=1 bash scripts/test-linux-audio.sh`. Supply the bundled `Chimes.hypewave` as an optional argument to test the same three clips on multiple machines. The two receiver counters describe HYPEWave reading its own temporary cable inputs. They are separate from the mixer counters and from any external recorder.

## Testing stream and recording setup

The [native wizard](../src-tauri/src/native/broadcast.rs) drafts a routing plan, validates the current devices again before applying it and stores only the most recently confirmed setup in the local workspace. The [app catalog](../src-tauri/src/native/broadcast/catalog.rs) lists supported combinations. The same routing table supplies the instructions, clipboard text and optional OBS track changes. Follow the [user guide](STREAMING.md) when checking a new app version.

Run `cargo test --locked --manifest-path src-tauri/Cargo.toml --bin hypewave -- broadcast:: obs::`. The tests cover 65 app, goal and connection combinations, independent stereo output, cable selection and session changes. They also exercise custom music exclusions after channel reordering and preserve recording cables during a change to simultaneous streaming. They exercise OBS WebSocket v5 on a loopback fixture with temporary storage. The desktop visual fixture also navigates the guide using simulated audio and actual GPUI input dispatch.

The [isolated recording test](../scripts/test-linux-streaming.sh) exercises real OBS Studio. On Ubuntu 24.04 it needs OBS 30 with obs-plugins, an X11 virtual display with xauth, PulseAudio and its utilities, FFmpeg, Python 3, iproute2 and permission to create unprivileged user and network namespaces. The test requires loopback as the only interface and creates a temporary home, blank scene and private audio daemon. It starts and stops a **local test recording** in that dedicated process. The desktop wizard never issues those recording commands.

```bash
bash scripts/test-linux-streaming.sh
HYPEWAVE_LAB_EMPTY=1 bash scripts/test-linux-streaming.sh
```

The first run starts with two existing global cable inputs. The second starts with an empty scene, creates and verifies both capture sources, and rejects a repeated preview. Both runs start with music intentionally routed into the replay. One uses a dedicated music channel. The other uses **Choose music** to exclude a custom channel called Player. Both update the track boxes, record an MKV and restore the original track state. The test decodes both 48 kHz stereo tracks, measures 440 Hz and 880 Hz in 100 ms windows and excludes the first and last 400 ms. It requires the voice tone on both tracks, a level ratio between 0.75 and 1.25, and at least 40 dB less music tone on track two for both channels. The tones represent source separation. They do not measure perceived sound quality, round-trip latency or Twitch delivery.

## What has been tested

See [reliability results](RELIABILITY.md) for the current Windows and Linux runs and the [Wave Link audit](PARITY.md) for interface and plugin editor checks. These areas still need confirmation on real systems:

| Area | Covered by automated or simulated checks | Still needed |
| --- | --- | --- |
| Windows 11 | Engine, interface, plugin isolation, updater and app capture | Long sessions on physical devices, unplugging, sleep and signed distribution |
| Windows virtual cables | Download, signature check, cancellation, retry and simulated restart. On one Windows 11 PC, two real cables connecting, carrying sound, reconnecting and going away | Driver installation on other PCs, sleep and long sessions |
| Windows 10 | Fallback device paths | A real installation with existing cables |
| Linux | Engine, interface, app capture and cable separation under WSL | Physical devices, native desktops and sustained playback |
| macOS | Compiled and tested in CI | Permission prompts, process capture, loopback devices, plugins and signing |
| Streaming apps | A real OBS recording on Linux with separated tracks | Live broadcasts and the other supported apps |
| Usage collector | Local Worker, database and client tests | A real deployment |

## Windows USB product ID

Each Windows cable is a virtual USB audio device with vendor ID `1209` from [pid.codes](https://pid.codes/). Without `HYPEWAVE_USB_PID`, a build uses product ID `0001`. That ID is [reserved for private testing](https://pid.codes/1209/0001/) and must not be used in a build you give to anyone else.

Official builds read the assigned ID from the `HYPEWAVE_USB_PID` repository variable, written in hexadecimal. The Windows release job stops without it. If you distribute a fork, [request your own ID](https://pid.codes/howto/) and set the variable when building.

## Moving from the WebView build

The desktop app uses GPUI. An earlier version used a WebView. To keep its mixer, export **Mixer only** or **Everything** there before closing it. Start the GPUI build, skip setup and choose **Import or export → Open a .hypewave file**. Review the app and effect switches before applying the file. Importing from Wave Link again would miss changes made only in HYPEWave.

The desktop app saves to a separate workspace and leaves the WebView profile and original board untouched. It can read an existing HYPEWave soundboard on first use. Choose **Keep current board** if you already see your sounds, and check your local permissions in Settings afterward.

## Before a public release

1. Test one input and one output at low level. Record the clean VOD and full live tracks locally and listen to each. Check that a desktop capture cannot duplicate music on the clean track.
2. Test long sessions with different device clocks and sample rates, source restarts, missing devices and plugins, and an overloaded effect. Record frame losses, routing errors and CPU per workload. Do not infer hardware latency from the 5 ms block size.
3. Test the areas listed under [what has been tested](#what-has-been-tested), and set the [USB product ID](#windows-usb-product-id).
4. Include third-party license notices with the binaries. Check installation, signing and upgrades for each platform. Decide whether to publish the standard offline build or set up the optional usage collector.
