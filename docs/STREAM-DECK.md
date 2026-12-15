# Stream Deck controls

Use Stream Deck to mute an input, adjust one send, or play a sound while HYPEWave is in the background. The plugin talks to the app on this computer. It requires no account, hosted service, manual executable path, or separate Node.js installation for users.

## First connection

1. Install Stream Deck software 7.1 or newer on Windows or macOS. Open HYPEWave.
2. In **Settings → Stream Deck**, choose **Save Stream Deck plugin**. Open the saved `HYPEWave.streamDeckPlugin` file and review the Stream Deck installation prompt. This is the same installer included in the [source package](../stream-deck/HYPEWave.streamDeckPlugin).
3. Enable **Local agent control** in General. This permission also allows other programs running as your OS user to read mixer and application names and send commands. See [the access model](automation.md) before enabling it.
4. In Stream Deck, drag **HYPEWave → Mute & Volume** onto a key, choose **Channel**, then select a microphone by name. Close HYPEWave’s Settings dialog. Press the key twice and check that the mute indicator changes and returns to its original state.
5. Keep HYPEWave open while using the plugin. Turn off Local agent control to disconnect it. Access stays enabled between launches until disabled.

When Local agent control is enabled, exporting a profile is optional. Controls use unique names. If you rename a channel, mix, or pad, select the new name in the action inspector or export a new profile.

## Export a layout

![Profile builder in Settings with five device layouts](settings-deck.png)

Under **Stream Deck**, choose the target model. Select any combination of **Channel and mix levels**, individual **Sends to …** pages, and **Soundboard pads**. Choose **Export Stream Deck profile** and open the resulting `.streamDeckProfile` file in Stream Deck. Review the import before changing your active profile.

- The model options are 15 keys, Mini, XL, Stream Deck + and Neo. A Stream Deck + layout adds volume dials for the displayed mixer controls.
- Mixer keys toggle mute. The inspector also offers fixed levels, step changes, explicit mute or unmute, and individual send control. Each selected send page includes the mix master and currently connected sends. Connecting a route later does not add a key automatically.
- Soundboard pages contain the names of existing pads and a Stop All Sounds key. Send the matching [HYPEWave soundboard archive](../README.md) separately when sharing sounds. Profile exports contain selected labels and commands and omit audio samples, device addresses, secrets and plugin presets.
- The exporter reserves space for page navigation and enforces Stream Deck’s [ten-page limit](https://help.elgato.com/hc/en-us/articles/4410312027277-Elgato-Stream-Deck-Pages). Split a large mixer into separate profiles if needed.
- Exports are ordinary local files. HYPEWave never writes to the Stream Deck profile store, imports files, switches profiles or enables Local agent control on your behalf.

## Actions

| Action | What it does |
| --- | --- |
| Mute & Volume | Toggle mute, mute, unmute, adjust by 1–25 percentage points, or set 0–150% for a channel, mix master, or connected send. Turn a dial for volume. Press or tap to toggle mute. |
| Connect Send | Connect or disconnect a single channel from a mix. Disconnecting clears that send and its level. Reconnecting starts at 100% and unmuted. |
| Toggle Effect | Toggle the built-in compressor or high-pass filter on a channel. |
| Play Sound | Trigger one named pad using its current playback mode. |
| Stop All Sounds | Stop all currently playing HYPEWave pads. |

A channel mute affects all its sends. For a change confined to a stream or recording, choose **Channel in mix** and check both names. The key for a send starts with the first three characters of the mix name.

## Troubleshooting

| Indication | What to check |
| --- | --- |
| Offline | Open HYPEWave on the same computer under the same user account and check Local agent control. Use **Refresh choices** in the action inspector. |
| Stopped or warning triangle | Check mixing status. Close open dialogs and wait for pending edits to finish. A lost acknowledgement may mean a change already applied. Inspect the mixer before pressing the key again. |
| Choose, Missing, Duplicate | Select the action’s target, or rename duplicate entries. Missing choices are retained until you replace them. |
| Unlinked | Connect the send in the mixer or use **Connect Send**. Adjusting volume alone cannot create a route. |

The plugin reads one shared snapshot about every 1.5 seconds while actions are visible and backs off when the mixer is offline. It serializes changes, reads fresh state before toggling, combines adjacent queued dial ticks, and never retries a failed write. Concurrent edits from another client or the desktop can still race a read followed by a write. No audio enters Stream Deck through this plugin.

## Building and verification

The [official Node.js SDK](https://docs.elgato.com/streamdeck/sdk/introduction/getting-started/) and [Stream Deck CLI](https://docs.elgato.com/streamdeck/sdk/introduction/distribution/) are pinned in the plugin’s own lockfile. The installer is included at compile time, so a normal Rust build needs no plugin build step. To regenerate the installer after changing its source, use Node.js 24 from the repository root and rebuild HYPEWave afterward.

```sh
npm --prefix stream-deck ci --ignore-scripts
npm --prefix stream-deck run pack
cargo test --locked --manifest-path src-tauri/Cargo.toml --bin hypewave stream_deck::tests
```

The pack task builds the SDK bundle, tests it, runs Elgato’s validator, and saves the installer. The Windows integration test launches the bundled JavaScript with a simulated Stream Deck WebSocket and a temporary mixer pipe. It checks registration, key and dial feedback, property-inspector choices, settings changes, busy handling and a deliberately lost sound-trigger acknowledgement. The bridge uses the same per-user socket protocol as HYPEWave’s CLI. It never launches another copy of HYPEWave.

Profile generation follows the Windows Stream Deck 7.6.1.23033 default profile manifests and a [community description of the page directory encoding](https://github.com/tajchert/deckout/blob/main/stream_deck_profile_docs.md). The Rust tests verify known page identifiers, action references against the packaged plugin, page navigation, key and dial bounds for all five templates, and rejection of ambiguous names or oversized exports. Elgato documents [profile creation and export](https://docs.elgato.com/streamdeck/sdk/guides/profiles/). Generated archive compatibility still requires a real import check. The tests did not install the plugin, write to personal profiles, operate hardware or validate macOS. Linux builds can export files for a supported desktop.
