# Microphone controls

Choose the microphone under **Audio devices** on the left. **Channel settings** opens the software mixer for the assigned channel. To hear yourself over headphones, connect the microphone row to the mix you are listening to. Start at low volume. Monitoring through both the microphone jack and the software mixer can create an echo.

![Wave:3 input and monitoring panel in the simulated workspace](hardware.png)

## First-generation Elgato Wave:3

The device pane reads the current settings on open and on **Refresh levels**. It releases the USB interface between actions. No service, driver installer or background polling is required. This is independent of the USB/IP option for creating virtual cables.

| Tab | Controls | Effect |
| --- | --- | --- |
| Input & monitoring | Input gain, headphone level and Mic / PC mix | Drag to stage a value, then select **Apply** on that row. Direct monitoring affects the microphone jack. |
| Input & monitoring | Microphone mute, headphone mute and Clipguard | Changes immediately on the device. These settings can affect other applications. |
| Input & monitoring | Sound Check | A short local recording and playback test for a microphone assigned to a mixer channel. |
| Effects | Enhanced low cut | Changes on the device. Use the software effects section for channel processing and installed plugins. |
| Settings | Firmware version, front dial assignment, connected endpoints | Choose Gain, Headphones or Mic / PC mix to change what the physical dial controls. |

The direct controls target one first-generation Wave:3, USB 0fd9:0070, interface 3, API 5.3 and firmware 1.2.2. Other firmware with a compatible record can display values read-only. If two units are connected, the program declines to select one by guesswork. A change reopens the device, checks its identity and current record, modifies the requested field and compares a fresh read with the intended result. A stale or uncertain result requires a refresh. HYPEWave never retries a device write automatically. Avoid making changes in another mixer at the same time.

Windows can also expose ordinary endpoint level and mute controls. Those values follow the Windows audio endpoint and can differ from a physical gain knob. HYPEWave looks up the selected endpoint by ID and verifies capture or playback direction. It never substitutes a default device. On other platforms use system sound settings if USB access is unavailable. HYPEWave does not detach audio drivers.

## Verification and limits

The Windows check read the connected Wave:3 version, validated its 16-byte configuration and independently read the microphone and headphone endpoints while Wave Link was running. No device writes were made. Simulated tests cover level conversion, preserving unknown fields, the on-screen controls, stale snapshots and a write that the device does not confirm. Physical writes and USB access on macOS and Linux still need testing.

The [Wave:3 configuration observations](https://github.com/davidboulay/Pipemic/blob/main/docs/wave3-protocol.md) and the [independent protocol notes](https://github.com/LukasParke/wave3-research/blob/main/WAVE3_PROTOCOL_SUMMARY.md) differ on several fields. The adapter uses the documented API 5.3 fixed-point layout, keeps the final three bytes unchanged and leaves LED direction, gain lock and firmware updates to the manufacturer. No firmware-interface requests are issued. Other Wave models, XLR hardware and licensed Voice Focus processing remain outside this adapter.

The two opt-in tests below read a real Wave:3. They do not open a recording stream or issue device writes.

```powershell
cargo test --manifest-path src-tauri/Cargo.toml --locked --bin hypewave wave3_usb_readback -- --ignored
cargo test --manifest-path src-tauri/Cargo.toml --locked --bin hypewave wave3_endpoint_readback -- --ignored
```
