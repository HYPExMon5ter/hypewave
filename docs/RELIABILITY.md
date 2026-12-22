# Check your setup

**HYPEWave 0.1.0 · Windows and Linux evaluation builds · December 12, 2026**

Start with a local recording. Use headphones at low volume and keep your existing working profile. If you already have HYPEWave settings, export a complete backup before importing another mixer. You can skip both the setup wizard and the Wave Link offer.

## First listen

1. **Check the microphone.** Add your mic to one channel. Leave all outputs empty at first. Mixing starts automatically. Speak and check the meter, choose headphones under **Listening to**, then connect your mic row to the monitored mix at low volume. Listen for crackles, echo and delay. Mute the send immediately if you hear feedback. Avoid sending a cable back into its own recording end.
2. **Check one app.** Play a local clip you own. Select the app under Sources. Direct capture copies the sound, so you might also hear the original. Check the intended mix on its own. Stop and reopen the source app. The other channels should keep working. For a manual assignment, open the channel, refresh and select **Reconnect** if a single matching app is offered. Check its mutes and volume. The [routing guide](../README.md#platform-support) explains the Windows 10 fallback.
3. **Try the included sounds.** Create the board with `cargo run --manifest-path src-tauri/Cargo.toml --no-default-features --example soundboard -- Chimes.hypewave`, then open it and add its three pads. Check that your mixer and any existing pads are still present. Play a pad and press **Stop all**. Try muting its send immediately before the next pad. A disabled mix should stay silent.
4. **Try one trusted stereo VST3.** Save first, then add the effect. Compare the same source with the effect enabled and bypassed. Use **Keep effect**, fully quit and reopen to check persistence. If a plugin stops responding, look for its warning and verify that unprocessed audio still gets through. Try **Retry effects** in that channel’s Audio effects tab.
5. **Run your normal workload.** Keep a call or game, a local recording and the mixer running together for 20–30 minutes. Note the counters under **Settings → Audio devices** before exiting. If practical, test a spare headset disconnect or sleep and resume while offline. An interrupted route should be identified. If every output fails, the meters should stay live. Reconnect the device. HYPEWave should reopen it within a few seconds without **Refresh devices**.

No driver installation or change to your system default is needed for the checks above. Leave experimental Windows USB attachment off during this pass.

## Windows effects and monitoring

> The hardware and installed-plugin measurements below were taken before the GPUI migration. The new interface was checked with simulated devices, a generated tone and a disposable gain plugin. Recheck physical monitoring and each imported effect before a live session.

Open the channel’s **Audio effects** tab while speaking. **Audio changed** means a recent matching VST3 response differed from the input. A delayed signal can also differ. **Passing audio unchanged** means the effect returned substantially identical samples. **Waiting for signal** means the check has no recent active signal to compare. **Dry fallback** means the helper failed. Use **Retry effects** to reload just that channel’s chain. No audio recordings are created by this check.

On the Windows 11 test machine, the mixer’s previous wait method repeatedly missed its 5 ms deadlines and then processed several blocks together. That reproduced the VST3 timeout with a generated source. The revised mixer sleeps until each scheduled block. The timeout and dry fallback remain active.

- The packaged Windows executable loaded all four installed VST3 effects with their saved Wave Link component settings. With synthetic input and Wave Link open, Elgato Noise Removal and Auburn Sounds Renegate changed the samples. Elgato Compressor and Elgato De-Esser returned identical samples across 500 blocks each, including loud and high-frequency segments. Both also passed through separate sample-rate and block-size probes without changing their input. Their audible effect remains unverified. HYPEWave’s built-in compressor is an independent option.
- The Arctis playback test sent silence to the device and processed the generated source inside the mixer. It changed the monitored mix 12 times, created and removed six channels and reloaded the four-effect chain twice. The mixer reported no plugin failures or device glitches. Three 50 ms observation windows around the reloads showed no signal. One run alongside release compilation recorded one buffer underrun. Repeating the 62-second check after compilation produced zero underruns, dropped frames, device glitches or plugin faults. Inspect counters under **Settings → Audio devices** with the actual mic and normal workload.
- An isolated Linux check added and removed a recording input during playback on PulseAudio and PipeWire. The selected mix received the generated signal and the excluded mix stayed silent. One PulseAudio run alongside builds recorded one mixer underrun and one receiver underrun. That run took 50 seconds. This test uses virtual audio under WSL.

## Check live and replay tracks

Use **Stream & record** and choose **Keep music out of Twitch replays**. Send the microphone and game to both mixes. Send a distinctive, licensed music clip to Live only. In OBS, assign each mix to its own recording track and check for duplicate desktop, application or microphone sources. With only one cable, keep music separate in the broadcaster and assign that source to Live only. See the [streaming setup](STREAMING.md) for other options.

Record locally for 30 seconds. Speak while playing the music, trigger a sound pad, then mute the music and speak again. Play back each track independently in a player that lets you switch audio tracks. Confirm that speech and game audio are present on both tracks and music is absent throughout the replay. Stop here if a source is doubled or the tracks sound identical. A broadcaster's actual published replay still needs its own check.

## Reading a warning

| Indicator | Meaning | What to check |
| --- | --- | --- |
| Dropped frames | A queue overflowed or the reader skipped stale audio to catch up. | Check whether the count continues rising during steady playback. Temporarily bypass effects and compare one output at a time. |
| Buffer underruns | A reader ran out of audio and had to refill. | A paused app can run dry. Recheck with a continuously playing source. |
| Device glitches | The audio backend reported a recoverable interruption. | Listen for a click or dropout. A repeated count on one device is useful when diagnosing a driver or buffering issue. |
| App or device unavailable | A capture ended or an endpoint failed. | The affected path falls silent. Check other paths, then refresh and select the right device or process. |

If music or an instrument fades out on a microphone channel, Windows 11 may be removing it as background noise. In Windows, open **Settings → System → Sound**, choose the microphone and turn off **Audio enhancements**.

A meter shows activity inside HYPEWave. Verify the recording at the receiving end. For a useful report include the OS build, device names and sample rates, source type, which outputs were enabled, whether a plugin was involved, the counter changes and the shortest way to reproduce the problem. No private audio or complete profile is needed.

## Streaming and recording checks

The [streaming guide](STREAMING.md) uses the mixer’s own routing code. Tests cover 65 combinations of apps, goals and connection methods. The external menus still require hands-on checks in each app. HYPEWave's ten-second preview checks the mix before the output volume and external recorder.

**Replay separation.** An [isolated OBS Studio test](../scripts/test-linux-streaming.sh) deliberately starts with the music going to both tracks. The wizard removes that route. The test then records two stereo tracks, decodes each channel and checks for voice on both and at least 40 dB less music on the replay. The two starting conditions cover an existing scene collection and creating sources in a blank scene. These tests use generated tones. They cannot predict what a public stream or a specific microphone will sound like.

**Virtual cable input timing.** HYPEWave now reserves an extra 5 ms only when reading its own PulseAudio cable sources. A simulated test reproduces paired 10 ms audio packets at 44.1, 48 and 96 kHz. On the [isolated PulseAudio release runs](benchmarks/streaming-cables.csv), two of three baseline runs had receiver underruns. After the change, eight of eight runs had zero dropped frames, underruns or excluded signal during playback. The extra buffer can add about 5 ms when using these cables as HYPEWave inputs. Physical microphones, playback devices, PipeWire and the receiving app’s own buffers are unchanged.

## Automated evidence

- **Mix isolation.** A test generated a left-only tone, then played a Windows-created soundboard into two open Linux outputs. The three pads went to the second cable, both cables, then the first cable. Switching a send off in the same block as playback originally leaked 223–224 samples. The revised mixer closes a zeroed or muted route on the first frame of the affected block. Already-buffered sound can still play. Moving between audible levels retains a short ramp.
- **Audio servers.** In Ubuntu 24.04 under WSL, three isolated PipeWire runs and three isolated PulseAudio runs each created five cable pairs, reduced to two, verified stereo routing and released the modules. No samples above 0.001 full scale reached an excluded destination. Each intended pad delivered over 5,000 stereo frames above 0.01 full scale on both sides. Every final mixer reported zero dropped frames and zero underruns in these six runs. In one PulseAudio run each test receiver recorded two underruns. Earlier runs with competing builds had more interruptions.
- **Buffering.** With the original 10 ms PulseAudio playback request, the three repeats reported 17,447–21,129 dropped mixer frames. A 20 ms request cleared these losses in the repeats. This can add monitoring delay for PulseAudio users. Its capture request stays at 10 ms. Native PipeWire, Windows and macOS use their own device periods. Linux application capture separately reserves an extra 15 ms for uneven deliveries.
- **Clock drift.** The original test flagged gaps or lost frames in 9 of 20 clock combinations. All 20 passed after the queue changes. An extended run covered 84 combinations of rates from 32 to 96 kHz, callback sizes between 64 and 4,096 frames, ±300 ppm drift and up to 1.6 ms of simulated scheduling variation. Across 42 minutes of simulated time there were no recorded drops or underruns. The sample continuity check starts after the first second of each case.
- **Treble.** Following a device's clock and converting other sample rates used to lower treble by about 2 dB at 10 kHz and 5 dB at 15 kHz. Now a 15 kHz tone stays within 1.5 dB in every 10 ms window, with inputs at 44.1, 48 and 96 kHz that drift by 100 ppm.
- **A busy CPU.** With other work saturating a core, two Windows runs lost about 7,000 samples each while device callbacks ran at normal priority. Two runs at the mixer's priority lost none.
- **Windows voice cleanup.** Windows 11 removes background noise from microphones. It used to do this to the recording end of each cable, and a steady tone faded to silence within a second. The recording end is now a line input, and the same tone arrives at its original level.
- **Cables while mixing.** On the isolated PulseAudio server, a recording of one cable had no silent or damaged samples while other cables were added and removed in the app's window. Previously this restarted the mixer. On Windows 11, a recording of one real cable stayed whole for 18 seconds while the other was pulled out and reconnected.
- **Apps and plugins.** On Windows 11 a generated child renderer was captured directly and automatically. Each path showed signal in all 24 observation windows. Closing the renderer silenced its path while a second signal stayed active for all ten checks. The same exit check passed on isolated PipeWire. A disposable Windows VST3 tested gain, state, parameter edits, a crash, a six-second stall and invalid samples. The latter three cases switched to time-aligned dry audio.
- **Interface.** Twenty-five Chromium tests used a simulated native bridge. They include automatic startup, offline output recovery, live channel and effect edits, rollback after an invalid device, a delayed mute followed by playback, cancelling a waiting pad, two apps with the same name, an oversized automatic list, output loss, backup scope, onboarding, VOD settings and agent controls. USBip cases cover dismissal, progress across dialogs, failure, retry and the reminder to choose cables after a restart. See [what has been tested](DEVELOPMENT.md#what-has-been-tested) for pending checks.

The [per-run cable measurements](benchmarks/routing.csv) include the earlier 10 ms PulseAudio runs, the six repeat checks and a separate optimized PipeWire run. That last run also measured zero excluded signal, dropped frames and underruns. The tone count covers left-channel samples above 0.02 full scale. The pad counts use the stereo threshold above. The receiver counters exclude the time spent reading the archive and opening outputs.

## Render timing

The same Windows 11 PC ran the earlier and revised HYPEWave release probes in five pairs, alternating order. Each row shows the median of five run medians in microseconds per 240-frame stereo block. The last column is the median of the five revised 99th percentiles. Lower is faster.

| Channels × mixes | Active | Effects | Earlier µs | Revised µs | Time saved | Revised p99 µs |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| 7 × 4 | 7 | Off | 36.0 | 24.6 | 31.7% | 46.1 |
| 7 × 4 | 7 | All | 74.5 | 38.5 | 48.3% | 144.0 |
| 8 × 5 | 8 | All | 90.1 | 45.2 | 49.8% | 174.6 |
| 32 × 5 | 32 | All | 345.2 | 166.2 | 51.9% | 507.6 |
| 7 × 4 | 1 | Off | 36.8 | 8.2 | 77.7% | 27.8 |
| 7 × 4 | 0 | All | 43.6 | 5.6 | 87.2% | 7.4 |
| 32 × 5 | 0 | All | 203.7 | 13.1 | 93.6% | 20.6 |

Each fully active case used 500 warm-up blocks and 10,000 measured blocks per run. Sparse and silent cases started with a signal, warmed up for 2,000 blocks to let filters settle, then measured 2,000 blocks. Three of 230,000 earlier renders exceeded 5 ms. None of the 230,000 revised renders did. This covers the mixer calculation alone. Device delays, plugin processes, screen updates and app capture are outside this measurement.

[All 70 results](benchmarks/reliability.csv) · [Paired test script](../scripts/Compare-Render.ps1) · [Separate Wave Link process measurements](COMPARISON.md)

The tests here do not establish end-to-end latency, broadcast readiness or a speed advantage over Wave Link. Windows 10, native Linux desktops, macOS, extended microphone monitoring, physical device changes, listening tests with third-party plugins and a published replay still need hands-on confirmation.
