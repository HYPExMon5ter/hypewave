# Control HYPEWave from an agent

HYPEWave includes a local Model Context Protocol (MCP) server and a JSON command-line interface. An agent with permission to run local commands can use the CLI immediately after you enable access. An MCP client can discover the same operations as tools. Both speak to the open mixer. Neither requires a skill, a second install, a cloud account or screen control.

## One-time setup

1. Open HYPEWave, finish or skip setup, and turn on **Local agent control** under **Settings → General**. Close Settings.
2. Keep HYPEWave open. Audio runs automatically while the app is open. Close any open dialogs.
3. For a command-capable agent, give it the path to the executable and ask it to use `--control help`. For an MCP client, add the executable as a **stdio** server with the single argument `--mcp`. Set the executable path to the copy you actually run. Here is a common client configuration.

```json
{
  "mcpServers": {
    "hypewave": {
      "command": "C:\\Apps\\HYPEWave\\HYPEWave.exe",
      "args": ["--mcp"]
    }
  }
}
```

On Linux use the full path to `hypewave`. On macOS use the executable inside the app bundle, typically `HYPEWave.app/Contents/MacOS/HYPEWave`. Launch the GUI separately. The server handles requests over standard input and output. It never launches a second mixer.

**Trust boundary.** Access starts off. The switch persists locally until disabled and applies to other programs running as you. A connected process can see device, app, effect and pad names, start capture on a selected source, send audio to a device and play sounds. A remote AI provider may receive the text your agent reads. Only enable this for a trusted session. Turn the switch off to close the listener. Closing the app also ends access. The protocol has no audio download, shell, plugin installation, file import or OS audio settings command.

## Try a safe first request

> Read my HYPEWave mix. Tell me which channels feed my stream and my VOD. Leave everything as it is.

For a change, name the destination and what must stay unchanged.

> Set Game to 55% only on Stream Mix. Leave Personal Mix alone. Read the settings back and show me what changed.

The agent calls `get_mixer` with `{}` and uses the exact channel and mix names in its response. The `configure_mixer` tool takes one object called `order`. For an existing send, its arguments could look like this.

```json
{"order":{"action":"route","channel":"Game","mix":"Stream Mix","gain":0.55}}
```

A successful change is accepted by the mixer model. Verify with `get_mixer` and check the actual output before broadcasting. A missing route has a null level. Create it with `connected: true`. Disconnect with `connected: false` alone. Disconnecting discards the old level. Muting retains it.

## Use the CLI without registering a server

Run these from the extracted Windows folder in PowerShell. The first two commands only read data. Use the last command only if your current layout includes the named send. Pipes make the GUI executable's JSON output visible on Windows.

```powershell
& .\HYPEWave.exe --control help | ConvertFrom-Json
'{"action":"snapshot"}' | & .\HYPEWave.exe --control - | ConvertFrom-Json
'{"action":"route","channel":"Game","mix":"Stream Mix","gain":0.55}' | & .\HYPEWave.exe --control - | ConvertFrom-Json
```

On Linux or macOS, pass a JSON argument directly or pipe UTF-8 JSON to stdin.

```sh
./hypewave --control '{"action":"snapshot"}'
```

CLI input is the order itself. It accepts at most 16 KiB, prints one JSON result and exits with code 1 on error. The schema in `--control help` is generated from the same Rust types used by MCP.

## Available actions

| Action | Fields and behavior |
| --- | --- |
| `snapshot` | Returns channel sends, levels, effect slots, mix outputs, available inputs and outputs, pads and transport status. `dropped` counts lost frames, `underruns` counts queue refills after starvation and `glitches` counts device-reported discontinuities. `faults` separates mixer, device, app and plugin warnings. Check these alongside `running` before assuming a route is healthy. |
| `route` | `channel`, `mix`, optional `connected`, `gain` and `mute`. Only changes this intersection. |
| `channel` or `mix` | Supply the matching name field, then `gain` and/or `mute`. Gain is linear from 0 to 1.5. Unity is 1. |
| `effects` | `channel` and any of `high_pass`, `compressor` (booleans), `gate` (−75 to −12 dB or 0 to disable), `bass` and `treble` (−12 to +12 dB). |
| `source` | Supply `channel`, `source` and `attach` (boolean). Use a unique input or app name. |
| `output` | Supply `mix`, `output` and `attach`. The monitor is selected separately in the UI. |
| `plugin_parameters` | Inspect the enabled plugin at `channel`, `slot`. Slot numbers begin at 1. |
| `set_parameter` | Supply `channel`, `slot`, numeric `parameter` ID and normalized `value` from 0 to 1. Applies immediately and persists across launches. |
| `pad` | While mixing, supply a unique pad `name` to play, or omit it to stop all pads. |

## Configure a plugin

Select a trusted, installed effect in **Audio effects** and choose **Keep effect**. Leave it enabled. Ask the agent to inspect its exposed controls and report their units before making changes. Inspection briefly loads the effect in a helper process. Up to 1,024 controls are returned, with defaults and saved overrides. A default may differ from the value in an imported preset. Adjusting a temporary selection for the first time also saves it to the channel. **Reset** beside that effect clears the overrides.

For example, if the selected effect on **Microphone** reports a writable parameter with ID 7, the two MCP requests would use these arguments.

```json
{"order":{"action":"plugin_parameters","channel":"Microphone","slot":1}}
```
```json
{"order":{"action":"set_parameter","channel":"Microphone","slot":1,"parameter":7,"value":0.6}}
```

The ID and scale belong to the plugin. A normalized value of 0.6 does not imply 0.6 dB. Save up to 128 overrides per insert. Existing component state loads before overrides. Inspect the overrides after the change. Some effects require their own editor or license and may be incompatible.

## When a command fails

- **Unavailable**. Open the matching copy, check the switch, and run the client under the same OS user. A sandbox or remote machine may lack access to the local socket.
- **Ambiguous name or missing output**. Read a fresh snapshot and rename duplicate items in the app. Reassign stale processes or refresh the device list.
- **Busy**. Close the wizard or editor. Wait for startup, shutdown or import to finish.
- **Timed out**. Read the live state before another operation. A timeout can occur after a change reached the mixer. Avoid repeating a pad trigger automatically.

The original Windows smoke test used an output-free test profile. It discovered the two tools, rejected an out-of-range gain, changed one send, confirmed the new value over the CLI, restored it, and verified access was denied again after switch-off. A separate fixture exercised actual VST3 processing. The UI tests also cover live device and parameter edits with a simulated agent bridge. No agent client configuration is modified by installing or launching HYPEWave.
