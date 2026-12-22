<img src="assets/hypewave.svg" width="56" height="56" alt="">

# HYPEWave

HYPEWave is a free, open-source audio mixer for Windows, macOS and Linux. Give your microphone, games, music, chat and sound pads their own volume, then send a different mix to your headphones, voice chat, stream and replays. It runs on your computer, with no account or hosted service.

- **Mix and route:** up to 32 channels and 5 independent mixes, with a volume and mute on every connection.
- **Set up a stream:** step-by-step guides for OBS Studio, Streamlabs Desktop, Meld Studio, XSplit Broadcaster, PRISM Live Studio and vMix. Keep music out of Twitch replays.
- **Shape your sound:** a built-in EQ, noise gate, compressor and ducking, plus VST3, VST2 and Audio Unit plugins.
- **Play and control:** a soundboard with shareable files, a Stream Deck plugin and network audio between two computers.
- **Switch easily:** import a Wave Link 3 setup without changing the original.

HYPEWave is an independent project and is not affiliated with Elgato.

> **Project status:** version 0.1.0 is in active development and has no packaged download yet. To try it now, [build it from source](#build-and-test). It is tested most on Windows 11. Linux is tested under WSL. Windows 10 and macOS still need testing on real computers. See [platform support](#platform-support).

![HYPEWave mixer with seven input rows and independent Personal, Discord, Stream and Chat mix columns.](docs/mixer.png)

*Example layout with simulated device names. Choose your own inputs and outputs before listening.*

## Guides

| I want to… | Read |
| --- | --- |
| Set up my first mix | [First mix](#first-mix) |
| Stream or record | [Streaming and recording guide](docs/STREAMING.md) |
| Use plugins, a Stream Deck or a Wave:3 | [Plugin formats](docs/FORMATS.md), [Stream Deck](docs/STREAM-DECK.md), [microphone controls](docs/HARDWARE.md) |
| Send audio to a second computer | [Network audio](docs/PEERS.md) |
| Control the mixer from a script or agent | [Local control](docs/automation.md) |
| See what is sent online | [Privacy and usage counts](docs/analytics.md), [updates](docs/UPDATES.md) |
| Compare it with Wave Link | [Comparison](docs/COMPARISON.md), [feature audit](docs/PARITY.md) |
| Check what has been tested | [Reliability results](docs/RELIABILITY.md) |
| Work on the code | [Contributing](CONTRIBUTING.md), [developer guide](docs/DEVELOPMENT.md) |

## Around the app

- Mixing starts when HYPEWave opens. Minimize it to keep mixing. Quit to release your audio devices.
- The sidebar switches between Mixer, Audio Flow, Soundboard, Guides and Stream & record.
- Choose a microphone in the sidebar for **Input & monitoring**, **Effects** and **Settings**. On a supported Wave:3, device switches affect every application. The mixer’s channel mute only affects routes in HYPEWave.
- Use **Settings → Stream Deck** to save the bundled plugin and build a button profile. Enable local control separately if you want the keys to control the mixer.
- Use **Settings → Network audio** on two HYPEWave computers for a private stereo send or microphone return. Pairing with Elgato Wave Cast is unavailable.
- **Settings → Updates** checks GitHub for stable releases and asks before downloading. Updates install when you quit, so they never interrupt a mix.
- In **Settings → General**, choose Purple or Graphite, start minimized or opt into Windows startup. **Settings → Help → Save health report** saves counters without device names, application names or recordings.

## First mix

1. Open HYPEWave. If it finds a Wave Link 3 profile, choose **Review Wave Link settings** or **No thanks**. Both import and decline are remembered. **Settings → Import or export** remains available.
2. Choose **Everyday & calls**, **Stream & replay**, **Soundboard**, **Full mixer** or **Skip setup**. Review your connections before applying a layout. Reopen setup from **Guides** or **Settings**. Use **Settings → Restore previous mixer** to undo the latest layout replacement during this session.
3. Each row is a channel and each column is a mix. Click a row name to choose inputs or playing apps. Click a column heading to choose destinations. Click an empty cell to connect a channel. Each connected cell has its own volume and mute.
4. Choose headphones at low volume and choose the mix under **Listening to**. To hear yourself, connect your microphone row to that mix. A moving input meter alone does not send audio to your headphones. The test tone plays continuously while assigned. For a silent meter check, leave outputs empty.
5. Use **Create channel**, choose your sources and use **Send to mixes** to connect the new row. New channels start disconnected. You can change sources, destinations, monitoring and effects while mixing. Applying a full layout or changing the number of mixes briefly reconnects audio. **Audio Flow** shows which channels feed each destination.

App capture copies audio. The original app still plays through its own output. Sending the copy to the same headphones can cause an echo. On Windows, capturing an app also captures the programs it starts. Capturing Steam, for example, includes the games you launch from it, so a game captured on its own channel would be heard twice. Capture the game, not its launcher. For exclusive control, select a separate cable in the source app and bring the recording side of that cable into HYPEWave. Never feed a cable back to itself. Use headphones when monitoring a mic.

**Auto-detect** starts off. Enable it globally and choose games, browsers, music or voice chat individually. Select a channel or use automatic matching by channel or exclusive destination name. Add app names in advance and exclude others. While enabled, a background check looks for active audio sessions every five seconds. It uses app names and recognized game folders without crawling game libraries. Manual selections take priority. If an assigned app restarts, refresh its channel. Choose **Reconnect** when a single matching app is available. With multiple matches, check the process and select it manually. The mixer reserves space for manual sources and reports skipped matches when it reaches the 48-source limit.

## Monitoring, ducking and Sound Check

If a microphone, headset or other device in your mixer disconnects, HYPEWave reopens it shortly after it comes back, while everything else keeps playing. A device that is still connected but stopped working is retried with growing pauses, up to ten minutes apart. Open the monitoring menu to set output priorities with **Smart Switch**. While automatic switching is enabled, HYPEWave follows that list as devices come and go. Manual selection remembers it. Per-output mute and volume affect HYPEWave playback only.

Right-click the music send in the stream column, choose **Ducking**, and select your microphone. Speak and listen for the music to drop. Adjust sensitivity, depth and recovery under **Settings → Ducking**. Other sends keep their own settings.

In **Audio effects → Sound Check**, choose the playback device, record up to ten seconds, stop, then play the take. This records the processed channel in memory. Record again after changing effects. Closing the panel discards the take. A virtual playback device can still forward sound outside HYPEWave, so choose headphones for private listening.

## Back up or share

Under **Settings → Backups**, the three most recent automatic snapshots are retained locally. Edits settle for eight seconds and automatic saves are limited to one per five minutes per session. Nothing is saved when the mixer and sounds match the last snapshot. Manual backups remain until deleted. If HYPEWave finds damaged settings at startup, it keeps the newest automatic snapshot with your manual ones. A damaged soundboard is moved aside, and the sounds that still read correctly are restored. Choose **Review** to inspect a backup and choose the sections to restore.

**Settings → OBS Studio** connects to OBS on this computer. Take an audio backup before changing devices. Review and select changes to existing sources before restoring. OBS backups are separate from HYPEWave files. Automatic OBS saves require opt-in for each session.

Open **Settings → Import or export** or use the two-arrow toolbar button. Choose what to save, then send the single `.hypewave` file by any file transfer method.

| Export | Included | On import |
| --- | --- | --- |
| Soundboard only | Pads, categories, playback modes, shortcuts, trims, fades, volume and embedded audio | Append or replace. The mixer stays unchanged. |
| Mixer only | Channels, levels, mutes, mixes, device selections, app assignments, rules, layout and effect settings | Replaces the mixer. Keeps the current board and its overlap preference. |
| Everything | Both sections | Restores the mixer. Choose whether to replace, add or keep pads. |

Use **Open a .hypewave file**, review the contents and select **Import selection**. Adding pads keeps the recipient’s overlap setting. Replacing pads takes the file’s setting. A board does not change its destination channel. If your layout has no soundboard source, choose one under **Soundboard → Output**. Click a pad or press **1–9** with Soundboard open.

Use the pad menu to edit duration, fades, level, color, emoji and shortcut. **Preview** uses the listening device. **Play on** sends the sound to the channel’s mixes. Loop, Play / Stop, Restart and Multi control retriggering. Windows global shortcuts are optional for each session.

- Supports WAV, MP3, FLAC and Ogg Vorbis. Up to 32 pads, 60 seconds per sound and 5 minutes total.
- A versioned ZIP contains a JSON manifest and compressed 48 kHz stereo float samples, preserving the decoded playback audio. The original sound files can be moved or removed. Imported clips are saved in HYPEWave’s local app data. No arbitrary archive paths are extracted.
- Only the soundboard export omits the entire mixer, device names, app assignments and plugin information. Review pad names and audio before sharing. Files are unencrypted.
- Mixer backups save app assignments by name. Confirm reconnection on import, and review any missing outputs. Mixer exports can contain plugin state. Plugin binaries, licenses, system settings and virtual devices are never bundled.

## Bring over Wave Link

HYPEWave looks for a local Wave Link 3 settings file. You can also select a Wave Link 3 `Settings.json` manually. Import reads the source without modifying it. The review covers channel order, mix assignments, volumes, mutes, apps, device matches and effect availability. Check monitor volume and destinations before confirming the import. The routes take effect immediately. An app-owned virtual mix may require a separate cable.

The importer targets the Windows Wave Link 3 format. It reads recognized local sound files and compatible pad settings. Manually selected JSON never opens other files by reference. Review imported shortcuts, app assignments and trims. Hardware controls, network destinations, unsupported artwork and vendor-specific processing may need manual setup. Individual output trim is capped at 100%.

The mixer includes an 80 Hz high-pass filter, two shelving EQ controls, a noise gate and a compressor. HYPEWave supports stereo VST3 and VST2 effects, plus parameter-based Audio Units on macOS. The Mac host still needs testing on a Mac. Wave Link imports match unique installed filenames and can restore compatible component presets. Imported effects start bypassed unless enabled during review or in the channel editor.

Choose **Audio effects → Add effect**. Click the plugin name to add it, or use the play icon for a temporary preview. **Keep effect** saves a preview to the chain. Only load plugins you trust. Each active effect runs in its own worker with your permissions. All effects on a channel together add 5 ms, or more if they need longer to process.

**Double-click an enabled effect** or click its sliders button to open the plugin’s own interface. Changes reach the active processor. Close the plugin window to save the preset before quitting HYPEWave or changing the chain. HYPEWave reminds you once if you quit with a plugin window open. If an editor is unavailable, choose **⋮ → Parameters** to inspect and adjust individual values. Clearing overrides returns to the last stored preset or plugin defaults. [Agent control](docs/automation.md#configure-a-plugin) can apply overrides too.

On Windows, **Elgato EQ** now opens its own window by default. **Parameters** remains available from the effect menu. Use **Settings → Effects** to choose a VST2 directory, adjust automatic VST3 scaling or opt into new-plugin notifications. [Plugin support](docs/FORMATS.md) varies by platform. See the [editor tests and limits](docs/PARITY.md).

Drag effects to reorder them. Right-click a row to rename, copy or remove it. Select several with Ctrl or Shift. Paste copies the preset and parameter values. **Settings → Effects** scans for installed plugins and manages blocked files. Blocking bypasses existing copies. Unblock and enable them explicitly to resume processing.

If a worker fails or stops responding for a second, its input continues as dry audio. Review **Settings → Help → View session log** and choose **Audio effects → Retry effects**. A failed live chain replacement leaves the previous chain active.

Under **Audio effects**, each active insert shows whether its recent output differs from its input. **Passing audio unchanged** can be normal when a compressor or gate has no work to do. **Waiting for signal** means there is no recent non-silent comparison. Check the [Windows plugin test notes](docs/RELIABILITY.md#windows-effects-and-monitoring) before relying on an imported preset.

## Local automation and usage preferences

**Settings → General → Local agent control** enables trusted local programs to read the mixer, edit routing, set effects and trigger pads. It starts off. Keep HYPEWave open and close any dialogs. An agent can use the same executable with `--control help` for JSON commands or `--mcp` for a stdio server. [Connect an agent and try a read-only request](docs/automation.md).

**Settings → General → Share basic usage counts** controls the optional reporting client. Standard builds have no collector address and send no usage data. In a build made with one, the switch is on by default and the app waits for you to save a choice before the first check-in. [See the data fields, retention and cost limits](docs/analytics.md).

## Stream, record and keep music out of replays

**Stream & record** uses your current mixer. Choose a goal, check the channels in each mix, and review the proposed changes. For Twitch replays, use **Choose music** to exclude any extra music channels by name. The guide shows the exact input names to select in the other app. Use **Test my sound** to hear a ten-second, in-memory sample of each HYPEWave mix. Record a short video in the other app to check the whole path.

**Stream & replay** creates Personal, Live and VOD mixes. Music initially feeds Personal and Live only. A warning appears if the music channel is connected to VOD. Give music its own source. Music already inside a game, desktop capture or microphone cannot be separated by a routing rule.

- **Two cables** — feed Live and VOD into two distinct audio inputs in the broadcaster. Assign Live only to track 1 and VOD only to track 2.
- **One cable** — feed the clean VOD mix to tracks 1 and 2. Capture the music app separately on track 1 only.
- **No cables** — add the microphone, game and music directly as separate broadcaster sources if supported. Send mic and game to both tracks and music only to the live track.
- In [OBS Studio](https://obsproject.com/kb/twitch-vod-track-guide) and [Streamlabs Desktop](https://support.streamlabs.com/hc/en-us/articles/27708339226779-How-to-use-Twitch-VOD-Track-in-Streamlabs-Desktop), enable Twitch VOD Track and verify the actual track numbers. In [Meld Studio](https://meldstudio.co/docs/audio/), use **Exclude from VOD Track** on a separate music track.

For **OBS Studio**, choose **Set up in OBS** if you want to preview and add cable inputs to the current scene or apply track settings to matched inputs. You confirm each action. Output settings and separate app sources are manual. The other apps use guided setup. See the [app instructions and troubleshooting](docs/STREAMING.md). Use music you have permission to broadcast and check [Twitch’s music guidelines](https://legal.twitch.com/legal/music/).

## Platform support

| Platform | How audio reaches other applications |
| --- | --- |
| Windows 11 | WASAPI audio devices and per-app loopback. Select an installed virtual playback device for a mix and its matching recording device in the receiving app. |
| Windows 10 | Device routing and existing cables are the fallback. [Microsoft’s loopback sample](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/) lists build 20348 or newer. HYPEWave tries the API and reports a failure when unavailable. |
| macOS 14.2+ | Core Audio devices and process capture require the appropriate permissions. Use an installed loopback device such as BlackHole to feed another application. |
| Linux | PipeWire or PulseAudio. Local cable creation uses `pactl` with PulseAudio or pipewire-pulse. A working desktop audio server is required. |

### Set up Windows virtual cables

Use a cable to send a whole mix to the microphone input in OBS, Discord or another app. Headphone monitoring, effects and existing devices work without USB/IP. HYPEWave checks locally for the client when it opens. Choose **Hide cable reminder** to dismiss the offer on this computer. **Virtual devices** remains available in the sidebar.

1. **Finish recordings, calls and USB file transfers first.** The [USBip installation notes](https://github.com/vadimgrn/usbip-win2#install-usbip) recommend a restore point. Setup briefly disconnects devices on USB 3 hubs, including USB microphones and keyboards.
2. Choose **Set up cables → Download and install**. The same button appears in **Virtual devices**. HYPEWave downloads the [official usbip-win2 0.9.8.1 installer](https://github.com/vadimgrn/usbip-win2/releases/tag/v.0.9.8.1) for Windows 10 version 1903 or newer on x64, or Windows 11 on ARM64. It checks the exact file size, SHA-256 and Windows signature before requesting administrator approval.
3. Check the Windows prompt for **Cloudyne Systems (Scheibling Consulting AB)**. Approve the installer to set up the client and drivers automatically. You can cancel and retry later. HYPEWave leaves the Windows restart to you.
4. After restarting Windows, open HYPEWave. Select **Set up cables** or **Virtual devices**, set the count to **1** to start, then choose **Apply cables**. The mixer keeps playing meanwhile. Windows may switch to a new cable as your default device for a moment, and HYPEWave switches it back. The first connection of each cable takes a few extra seconds while Windows sets it up.
5. Assign the cable’s playback side to a mix output. In the receiving app, select the matching recording side as the microphone. Test with a short local recording. Keep the same cable out of that mix’s inputs to avoid feedback.

HYPEWave can create up to five cables. Closing HYPEWave releases them, and it connects the same number again the next time it opens. That takes a few seconds, but the rest of the mixer works right away. Mixes that used a cable then send to it again. USBip stays installed until you remove it through Windows **Installed apps**. If USBip was installed manually, use **Check virtual devices**. HYPEWave checks the default `C:\Program Files\USBip\usbip.exe` and registered installation folders. For a custom path set `USBIP_EXE` to the full path of `usbip.exe` before opening HYPEWave. Correct or remove an invalid override before trying setup again.

Windows cable creation is experimental. A build you make yourself identifies its cables as [1209:0001, an ID reserved for private testing](https://pid.codes/1209/0001/). That is fine on your own computer, but do not share that build. See [the USB product ID](docs/DEVELOPMENT.md#windows-usb-product-id) before distributing one.

## Build and test

Install Rust through rustup. The repository pins the toolchain in `rust-toolchain.toml`. GPUI builds directly with Cargo. The default application runs without Node, WebView2 or a browser server.

- **Windows** requires the MSVC C++ build tools and Windows SDK.
- **Linux** needs a graphical session, GPU support for GPUI, development headers for ALSA, PipeWire, PulseAudio, X11/Wayland, Vulkan, Fontconfig, OpenSSL and Clang. See the [Ubuntu package list](.github/workflows/ci.yml).
- **macOS** requires Xcode. Run `bash scripts/build-macos.sh` on a Mac to build the local app bundle with audio and microphone permission descriptions. The script applies a local ad hoc signature. Distribution signing and notarization are separate.

```sh
cargo run --locked --manifest-path src-tauri/Cargo.toml --bin hypewave
cargo build --release --locked --manifest-path src-tauri/Cargo.toml --bin hypewave
cargo test --locked --manifest-path src-tauri/Cargo.toml --all-targets
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo run --release --manifest-path src-tauri/Cargo.toml --no-default-features --example probe
cargo run --manifest-path src-tauri/Cargo.toml --no-default-features --example soundboard -- Chimes.hypewave
```

If you already use npm, the equivalent GPUI commands are `npm run dev`, `npm run build`, `npm test` and `npm run test:gpui`.

The Windows release is `src-tauri/target/release/hypewave.exe`. On Linux the binary is `src-tauri/target/release/hypewave`. It requires `libxkbcommon-x11.so.0` and `libpipewire-0.3.so.0` even if your current audio server is PulseAudio. Check for missing libraries with `ldd ./hypewave`. See the [native interface checks](docs/DEVELOPMENT.md#native-interface-checks) for an isolated run with simulated devices. The optional WebView compatibility build and its Playwright tests remain available for migration work. Rust tests exercise the mixer, conversion, routing, import and archive code directly. The soundboard example generates three chimes and verifies them after removing the original audio. The default probe measures DSP only. Add `-- --own-process` to the probe command to open the default playback device and capture only the probe’s own very quiet child renderer. Use `-- --wave-preview` instead for a read-only local migration summary. On Windows, `pwsh -NoProfile -File tests/fixtures/check-vst3.ps1` builds a disposable gain plugin and tests preset handling, crashes, stalls and invalid samples. See [the reliability checks](docs/RELIABILITY.md) for receiver tests, the clock simulation and paired render timings.

The engine processes 240 stereo frames every 5 ms at 48 kHz. Device buffering, resampling, OS scheduling and effects add latency. Limits are 32 channels, 5 mixes, 48 sources, 16 destinations and 32 plugin instances.

## Contributing and support

Report bugs and suggest features in [GitHub Issues](https://github.com/HYPExMon5ter/hypewave/issues). Read [CONTRIBUTING.md](CONTRIBUTING.md) before sending a change. Report security problems privately by following [SECURITY.md](SECURITY.md).

## License

HYPEWave source is provided under the [MIT license](LICENSE). Bundled icon and input code include the [Lucide](src-tauri/src/native/LICENSE-LUCIDE) and [GPUI](src-tauri/src/native/LICENSE-GPUI) notices. Dependencies, external drivers, plugins and imported audio retain their respective licenses.
