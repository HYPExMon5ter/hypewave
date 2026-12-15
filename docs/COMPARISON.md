# HYPEWave and Wave Link 3.5

> **Measurement scope** — The application resource measurements below predate the GPUI conversion. They describe the previous WebView executable. Re-run paired measurements with the current binary before drawing a conclusion about GPUI CPU or memory use.

**Decision guide for HYPEWave 0.1.0** · December 12, 2026

Try HYPEWave if you want to change your own mixer code, share a soundboard independently of the mixer, automate routing or experiment with Linux audio. Keep a working Wave Link installation available until your own setup passes a listening test. Wave Link integrates its virtual devices, licensed features and hardware family. HYPEWave has a separate Stream Deck plugin and its own two-computer audio transport.

Both applications are free to use. The reasons to switch are the workflow and the platform. The performance results below are a first measurement on one PC, with different audio workloads.

## At a glance

| Need | HYPEWave 0.1.0 | Elgato Wave Link 3.5 |
| --- | --- | --- |
| Source and customization | [MIT source](../LICENSE), local builds and local agent interface | Free vendor application with a supported hardware ecosystem |
| Platform | Windows 11 x64 tested, Linux x64 built and audio tested under WSL. Windows 10 and macOS 14.2+ are targets awaiting native confirmation. | [Wave Link 3 requirements](https://www.elgato.com/ww/en/s/wave-link-app) list Windows 11 and macOS 15 or later. Linux and Windows 10 are absent from that list. |
| See what goes where | Rows for sources, columns for up to five mixes, compact view, collapsible sidebar, Audio Flow and independent send mutes | Horizontal matrix, up to five mixes and interactive [Audio Flow](https://help.elgato.com/hc/en-us/articles/52924923512977-Elgato-Wave-Link-3-5-Windows-Release-Notes) |
| Add applications | Pick playing apps or enable category matching for games, browsers, chat and music. Include and exclude by name. Smart Switch for monitor outputs. | App grouping and Smart Switch for preferred outputs |
| Send audio to other programs | Existing devices and cables, temporary Linux cables, experimental USB/IP transport on Windows and [HYPEWave network audio](PEERS.md) between two mixers | Integrated virtual audio devices and [Wave Cast for dual-PC setups](https://help.elgato.com/hc/en-us/articles/52924923512977-Elgato-Wave-Link-3-5-Windows-Release-Notes) |
| Effects | High-pass, shelving EQ, compressor and gate. Native VST3 and Windows VST2 editors. [Parameter controls](FORMATS.md) for Linux and Mac VST2 and Mac Audio Units. Mac runtime pending. | [VST3 on Windows and Audio Units on Mac](https://www.elgato.com/ww/en/s/wave-link-app), Marketplace and hardware integration |
| Streaming | [Six app walkthroughs](STREAMING.md), live and replay mixes, separate editing tracks and in-memory mix checks. Optional OBS input creation, track setup, audio backup and selective restore. | Dedicated mixes, Stream Deck actions and [OBS audio backup on Windows](https://help.elgato.com/hc/en-us/articles/52924923512977-Elgato-Wave-Link-3-5-Windows-Release-Notes) |
| Soundboards and backup | Offline, self-contained board with append or replace, mixer-only file or combined backup. Local snapshots, editable pads and shortcuts. Windows global keys are opt-in per session. | Built-in pads, shortcuts and Stream Deck. Wave Link 3.5 includes [automatic and manual backups](https://help.elgato.com/hc/en-us/articles/52924923512977-Elgato-Wave-Link-3-5-Windows-Release-Notes). |
| Automation | [Local MCP and JSON commands](automation.md), [Stream Deck keys and dials](STREAM-DECK.md) and [Wave:3 controls](HARDWARE.md) | Hardware and Stream Deck controls |

This comparison concerns the current 3.x generation. Requirements for older versions differ. Check the [Windows release notes](https://help.elgato.com/hc/en-us/articles/52924923512977-Elgato-Wave-Link-3-5-Windows-Release-Notes) and [macOS release notes](https://help.elgato.com/hc/en-us/articles/52925055811601-Elgato-Wave-Link-3-5-macOS-Release-Notes) for platform differences.

### What Windows 10 users should expect

Use existing input and output devices. For separate app control, choose a cable in the source app and select the recording end in HYPEWave. [Microsoft documents process loopback starting at build 20348](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/). Do not depend on that API being available on Windows 10. The fallback needs an installed route and a source app capable of using it.

## What the measurements show

**In two visible-meter runs totaling 207.13 seconds, HYPEWave averaged 0.658% of machine CPU and 118.43 MiB of private resident memory. Wave Link averaged 0.903% and 147.53 MiB.** The observed gaps were 0.245 percentage points of CPU and 29.10 MiB of memory, approximately 27% and 20% below the respective Wave Link figures in these samples.

**These percentages are not a speedup estimate for matched audio work.** HYPEWave mixed a generated signal with no attached outputs. Wave Link stayed in the background with its existing configuration. A copy of the user's complete signal chain, equal device buffers, equal active effects and a common measured output would be needed to attribute a difference to the engines. No end-to-end latency, dropout rate under live load, or sound quality advantage was established.

### Simultaneous Windows process measurements

These process readings and the original render table below were collected before the audio queue and DSP changes. The [five paired runs](RELIABILITY.md#render-timing) compare two HYPEWave revisions. They do not change what the separate application measurements establish.

Each pair is **HYPEWave / Wave Link**. CPU is a percentage of all 24 logical processors. Both memory columns are MiB. The earlier builds preceded the automation and usage settings. These results predate automatic mixing. The last row measured an earlier build with mixing stopped. It does not estimate the idle cost of the current automatic mixer.

| HYPEWave condition and samples | Time | Machine CPU | Private resident | Private committed |
| --- | ---: | ---: | ---: | ---: |
| [Stopped, 15 intervals](benchmarks/stopped.csv) | 35.63 s | 0.119 / 0.746 | 102.40 / 186.81 | 247.88 / 426.28 |
| [Visible meters, 30 intervals](benchmarks/metering.csv) | 69.18 s | 0.553 / 0.846 | 116.69 / 147.41 | 257.34 / 426.10 |
| [Visible meters, 60 intervals](benchmarks/metering-repeat.csv) | 137.94 s | 0.711 / 0.932 | 119.31 / 147.58 | 260.47 / 426.42 |
| [Minimized, 30 intervals](benchmarks/background.csv) | 69.76 s | 0.570 / 1.612 | 126.41 / 148.77 | 280.33 / 426.78 |
| [Updated build stopped, 20 intervals](benchmarks/stopped-final.csv) | 46.81 s | 0.014 / 0.672 | 102.81 / 146.25 | 256.67 / 435.76 |

The pooled result uses the two visible-meter runs only. Stopped and minimized runs use different conditions. The background run includes a late Wave Link CPU spike and there was other activity on the PC during testing. The final stopped sample is a regression reference, not a live mixing comparison.

### Method

- Windows 11 Home, build 26300, Ryzen 9 3900X, 12 cores, 24 logical processors, 32 GB RAM. HYPEWave release profile under an isolated app identifier. Existing Wave Link 3.5.0.5259 left untouched.
- Seven HYPEWave channels and four mixes. A 440 Hz test source fed two mixes, with no monitor, output, auto-detection or third-party plugin active. Wave Link's readable configuration had seven channels, four mixes, 35 app assignments and six effect entries. Active processing on that side was not independently instrumented.
- [Measure-Mixers.ps1](../scripts/Measure-Mixers.ps1) samples both process trees together using Windows raw performance counters. Seven HYPEWave processes include WebView2. Two Wave Link processes include the standalone enabler service. Unrelated hardware utilities, shared Windows audio processing, kernel drivers and GPU memory are outside the totals.
- The script checks process IDs and creation times in memory and rejects an unstable tree. Each interval waits two seconds plus query overhead. CPU is 100 × total processor seconds ÷ measured wall seconds ÷ logical processor count. Memory is the arithmetic mean of the per-interval sums. Private resident memory counts private pages present in RAM. Private committed memory includes allocation that may be paged out. Do not add the two.

Recompute the pooled estimate in PowerShell 7 from the repository or an extracted package. The second command records a new trace only when both apps are already running and stable.

```powershell
pwsh -NoProfile -File ./scripts/Summarize-Mixers.ps1
pwsh -NoProfile -File ./scripts/Measure-Mixers.ps1 -Scenario my-run -Intervals 60 -PeriodSeconds 2
```

### Original HYPEWave processing time

The [offline probe](../src-tauri/examples/probe.rs) timed only the render step of a fully connected matrix at 48 kHz stereo. Each group used 500 warm-up blocks followed by 10,000 measured blocks of 240 frames. The 5 ms interval is the engine's block budget. Device buffers, app capture, plugins, IPC and screen drawing are outside the probe. [Raw results](benchmarks/dsp.csv).

| Channels × mixes | Built-in effects | Median | 95th percentile | 99th percentile | Blocks over 5 ms |
| --- | --- | ---: | ---: | ---: | ---: |
| 7 × 4 | Off | 37.0 µs | 46.0 µs | 89.4 µs | 0 |
| 7 × 4 | All | 75.6 µs | 95.8 µs | 226.9 µs | 0 |
| 8 × 5 | All | 90.8 µs | 114.0 µs | 252.0 µs | 0 |
| 32 × 5 | All | 349.9 µs | 549.9 µs | 974.9 µs | **6** |

Seven fully processed channels used about 1.5% of the block budget at the median. At the 32-channel limit, six renders exceeded the budget. A real device buffer might absorb some delays. Sustained hardware load still needs testing.

### A fair next comparison

Feed identical, licensed test material into equal input counts at the same device sample rate and buffer sizes. Fix output routing, effect settings, UI visibility, process versions and power policy. Warm up each mixer, alternate the run order and repeat at least five times. Record CPU and private memory alongside missed buffers, peak clipping, and the distribution of loopback delay from a known signal to a recorded output. Report cold startup separately from sustained playback. Keep the existing traces as a baseline for this specific PC.
