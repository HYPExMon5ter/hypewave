# Stream and record with HYPEWave

Open **Stream & record** in the sidebar. Pick the app you use, then choose what you want people to hear. If you're trying this for the first time, choose **Record a video**. You can listen to a short file without going live.

![The app picker offers OBS Studio, Streamlabs Desktop, Meld Studio, XSplit Broadcaster, PRISM Live Studio, vMix and another app.](stream-apps.png)

## Get sound into your app

1. Play a game sound and speak. In **Mixer**, the Game and Microphone meters should move. If a channel is empty, click it and choose **Add source**. Start the game before looking for it.
2. Pick a goal in **Stream & record**. A *mix* is a set of sounds with their own volume controls. Keep **Personal Mix** for your headphones. You can hear something privately even when your audience can't.
3. Choose how to connect. A *virtual cable* is software that sends a mix to another app. You don't need a physical cable.
4. Click **Channels** to choose which sounds belong in each mix. Review the device names and changes, then choose **Apply to HYPEWave**. Skip this step for **No cable**. Adding sources and creating temporary cables have their own controls and take effect immediately.
5. Follow **Connect** in your streaming app. The middle column tells you exactly which device to select. **Copy steps** puts your instructions on the clipboard. **More below** shows the rest of a long page.
6. Choose **Test my sound**, then make a short local recording in your app. The guide never starts a broadcast or records a video for you.

| Choose | When it helps | What to do in the other app |
| --- | --- | --- |
| **One cable** | You want a complete mix, including HYPEWave effects, for streaming or recording. | Add the cable as a microphone. For music-free replays, use a clean mix and add the music app separately. For editing, use a mix without your voice and add the physical mic separately. |
| **Two cables** | You need two independent mixes in the same app, or want to keep HYPEWave mic effects on a separate voice track. | Add one input per cable. Use the track numbers, labels or bus letters on the Connect page. |
| **No cable** | You want to start immediately using the app's own sound controls. | Add your mic and apps directly. This bypasses HYPEWave mixing and effects. Separating music from game audio requires separate sources in the other app. |

**Which end do I choose?** HYPEWave sends to the playback end, such as **Speakers (HYPEWave Cable 1)**. The other app listens to **Microphone (HYPEWave Cable 1)**. With VB-CABLE, HYPEWave sends to **CABLE Input** and the other app listens to **CABLE Output**. Seeing the same name at both ends is normal on some systems.

![Two independent routes with the playback and recording device names, channel selections and a review button.](stream-audio.png)

### I don't see a cable

Choose **Set up cables** to see what's available. Use **Apply cables** when temporary cables are supported, close the panel, then refresh the cable list. The suggested number accounts for connections that are already available.

- **Windows** can use installed cables. Creating HYPEWave's temporary cables needs the USB/IP transport. Installing that optional component requires administrator approval and may require a restart. You can decline and use **No cable**.
- **macOS** can use an installed loopback device such as BlackHole. Two independent stereo mixes in this guide require two independently selectable devices.
- **Linux** can create temporary cables in a local PulseAudio or PipeWire Pulse session with `pactl`. Pick the named cable source in OBS.
- **Match by hand** is for a known pair of connected playback and recording devices. Choosing unrelated speakers and a microphone won't send a digital mix.

Use a separate cable for each mix. Keep cables that feed mixer channels separate from the ones sending sound out. That avoids a loop. HYPEWave can hold five mixes. If they're all in use, select a suitable existing mix or a setup requiring fewer mixes.

## Choose a goal

| I want to… | App guides in HYPEWave |
| --- | --- |
| Go live, record locally, or do both with one mix | OBS Studio, Streamlabs Desktop, Meld Studio, XSplit Broadcaster, PRISM Live Studio, vMix |
| Keep music in my live stream and out of the saved Twitch replay | OBS Studio, Streamlabs Desktop, Meld Studio |
| Record one mix on my computer and send another live | OBS Studio, Streamlabs Desktop, vMix |
| Edit my voice separately from game sound | OBS Studio, Streamlabs Desktop, Meld Studio, XSplit Broadcaster |
| Use another app with a microphone input | Choose **Another app** for a stream or recording with one mix. |

A Twitch replay is also called a **VOD**. A separate local recording is a file on your computer. Choosing a recording track alone doesn't change what Twitch saves. Use a separate music player. Music embedded in a game, shared browser tab, desktop capture or microphone can't be removed by excluding another channel. Follow the [Twitch music guidelines](https://legal.twitch.com/legal/music/) for what you can broadcast.

### Pick the channels that play music

On the **Audio** step for Twitch replays, click **Choose music**. HYPEWave already leaves out dedicated music channels. If you play music through a channel named Spotify, for example, select that channel too. Click **Done** and check the list under **Left out of the replay**. This choice is saved with the setup. It leaves your channel names and headphone mix alone.

![Choose music shows the channels in your mixer. A check mark means that the channel will be left out of the replay mix.](stream-music.png)

In a two-cable OBS or Streamlabs setup, check **Channels** on the live mix to include what viewers should hear. In a two-cable Meld setup, the second cable carries music alone. With one cable, add the player separately in the streaming app. With **No cable**, select all your sources in that app.

## OBS Studio

**Windows, macOS and Linux.** If you want a manual setup, choose **Sources → + → Audio Input Capture** for each cable. Select its recording name. On Linux look for the PulseAudio input. Use the Audio Mixer gear to open **Advanced Audio Properties**. Each numbered checkbox sends that source to one audio track.

### Let HYPEWave help with OBS

1. In OBS, select the scene you want to use. Stop streaming, recording and Replay Buffer.
2. In HYPEWave's **Connect** step, choose **Set up in OBS → OBS audio settings**. In OBS, open **Tools → WebSocket Server Settings** and enable the server with authentication. Enter the local port and password in HYPEWave. Close Settings to return to the guide.
3. Choose **Refresh OBS** if you've edited anything. For missing cable inputs, choose **Preview new sources**. Check the scene name and devices before clicking **Add to OBS**. HYPEWave creates the inputs hidden, checks each device and track assignment, then enables them. Use each source once. Skip the manual add step if it's already present.
4. For existing cable inputs, review the before and after track numbers. **Apply OBS tracks** saves an OBS audio backup, updates only the relevant checkboxes and reads them back. The same source can appear in multiple scenes. Its track settings apply everywhere it's used.
5. Finish the output settings in OBS. If the guide lists a separate mic or music app, add it by hand. Switch scenes and check the sound in each.

![OBS preview showing a target scene, two cable sources and their track numbers before the user confirms.](stream-obs-add.png)

The optional connection uses the [OBS WebSocket v5 protocol](https://github.com/obsproject/obs-websocket/blob/master/docs/generated/protocol.md) on this computer. The password stays out of backups. HYPEWave does not change stream destinations, keys, recording folders, encoders, global device choices or unrelated sources. If several sources use the same device, or OBS can't confirm a device, resolve that in OBS before trying again. If setup stops partway through, inspect the scene for incomplete or hidden sources before refreshing.

### Which boxes should I check?

| Goal | Source assignments | Output settings |
| --- | --- | --- |
| One mix | Full mix on 1 | Use 1 for the stream, recording or both. |
| Twitch replay with two cables | Full live mix on 1 only, clean mix on 2 only within those two columns | Set live to 1 and enable Twitch VOD Track on 2. |
| Twitch replay with one cable or direct sources | Clean mix or mic and game on 1 and 2. Separate music on 1 only | Set live to 1 and Twitch VOD Track to 2. |
| Different local recording | Live on 1, recording on 2 | Stream 1 and select only 2 in Recording. |
| Voice and game for editing | Voice on 1 and 2. Other sounds on 1 and 3 | Record 1, 2 and 3. Play 1 for the complete mix or mute 1 and edit 2 and 3. |

In **Settings → Output**, use **Advanced** for numbered recording tracks. Choose **Recording**, select an MKV file and check the desired tracks. For Twitch select **Twitch** under **Settings → Stream**, then enable **Twitch VOD Track** in the streaming output settings. Follow the [OBS Twitch guide](https://obsproject.com/kb/twitch-vod-track-guide) and [multitrack recording guide](https://obsproject.com/kb/advanced-recording-guide-and-multi-track-audio/).

For a cable-free setup, available sources depend on your operating system. See [Windows application audio](https://obsproject.com/kb/application-audio-capture-guide) and [macOS audio capture](https://obsproject.com/kb/macos-desktop-audio-capture-guide). Turn off duplicate desktop capture when you capture the same apps separately.

## Streamlabs Desktop

**Windows and macOS.** Under **Sources**, add **Audio Input Capture** for each cable. Use the gear above Mixer to open **Advanced Audio Options**. Match the Stream Track numbers in HYPEWave. The numbered assignments in the OBS table also apply here. For Twitch, select Twitch as a destination and enable **Twitch VOD** under **Settings → Output**. For a local multitrack file, choose **Advanced → Recording**, select MKV and enable the tracks you need. See [Streamlabs Twitch VOD](https://support.streamlabs.com/hc/en-us/articles/27708339226779-How-to-use-Twitch-VOD-Track-in-Streamlabs-Desktop) and [recording multiple tracks](https://support.streamlabs.com/hc/en-us/articles/4413174859291-How-to-use-multi-track-recording-in-Streamlabs-Desktop).

## Meld Studio

**Windows and macOS.** Click **+** next to Audio Mixer. At the bottom of each track, choose **Input Devices** for a cable or physical mic, or **Application Audio** for a music player.

### Keep music live and out of Twitch replays

1. Select **Meld Studio → Keep music out of Twitch replays**. For a first setup with one cable, use **One cable**. Check that your mic and game belong to **Without music**, then review and apply.
2. Add an Audio Mixer track in Meld. Choose **Input Devices** and the recording name HYPEWave shows for **Live + replay**.
3. Add a second track. For one cable, choose **Application Audio** and your music player. For two cables, choose **Input Devices** and the recording name for **Music Only**.
4. On just the music track, choose **EDIT → Exclude from VOD Track**. Look for **VOD-EXCL**. Keep voice and game included.
5. Speak and play music, then make a local recording. Check the Master Mix and VOD Track. If both contain music, check whether System Audio or a screen capture also includes your player.

![The one-cable guide for Meld Studio shows the exact recording input, the separate music app and the VOD-EXCL setting.](stream-meld.png)

### Record separate tracks for editing

Use two custom recording tracks. Stop recording first. Open **Settings → General → Recording** and enable two tracks. In the mixer's **EDIT** controls, send the voice to one and other sounds to the other. Use Master for normal playback.

Check linked tracks and scene changes. See [Meld audio controls](https://meldstudio.co/docs/audio/) and [Meld multitrack recording](https://meldstudio.co/docs/recording/multitrack-recording/).

## XSplit Broadcaster

**Windows.** Choose **Add Source → Audio Device** for a mixed cable. **Stream Only** avoids playing the input through System Sound. Check for duplicate captures. For separate voice and game tracks, use the direct path. Select the mic and System Sound under **Tools → Settings → Audio**. In **Record**, open the settings for **Active Scene** and enable multitrack recording of microphone and system audio. See [XSplit audio devices](https://support.xsplit.com/en/article/audio-device-1lff9z/) and [recording settings](https://support.xsplit.com/en/article/setting-up-recordings-and-screenshots-1sd5jx6/).

## PRISM Live Studio

**Windows and macOS.** Choose **Sources → + → Audio Input Capture**, select the recording end, and make sure its meter moves. Use **Start Recording** in Controls to make a private test. Check for a second copy of your mic or desktop audio. See [PRISM Desktop setup](https://guide.prismlive.com/desktop/guides/getting-started-with-prism-desktop).

## vMix

**Windows.** Choose **Add Input → Audio Input**. Pick the recording end and a stereo pair. **M** is the main mix viewers hear. To save a different mix, enable **A** in **Settings → Audio Outputs**. Send the live cable to M only and the recording cable to A only. Set Channels to Master for streaming and Audio to A for recording. With direct sources, send your mic and game to both, then music to M only. See [vMix audio input](https://www.vmix.com/help29/AudioInput.html) and [output mixes](https://www.vmix.com/help29/OutputAudioChannels.html).

## Listen before you go live

1. On **Test my sound**, choose one of your mixes. Speak and play a game sound. The bar should move.
2. Choose **Record test**, then **Stop** or wait ten seconds. Use headphones to play the sample back. Try each mix separately. The sample stays in memory and checks the stereo mix before the cable volume and the other app. Direct setups skip this test.
3. Record a short video in your other app. For a Twitch replay test, save both tracks locally. Speak, play a game sound and play some permitted music. Switch the audio track in your player or open the file in an editor. Voice and game should be on both tracks, music only on live.
4. Check the actual published replay after your first stream. A local file can't confirm a platform's delivery.

| What happened? | What to check |
| --- | --- |
| I can hear myself, but my viewers can't. | Headphone monitoring is independent. Check the mic in the live column, the cable's recording end in the other app, and the stream track. |
| The meter is quiet. | Start playback, unmute the channel and mix, check the source, then check the cable volume. In OBS, turn off Monitor Only for any input the audience needs. |
| I hear an echo. | Look for the same mic, game or desktop captured twice. Turn off duplicate monitoring. |
| Both tracks sound identical. | Check whether you're switching tracks in your player. Make sure desktop audio or another copy of the music isn't sent to the replay. |
| The device disappeared. | Keep HYPEWave open. It connects your cables when it opens. If they're missing, check **Virtual devices**. Choose **Continue setup** in **Stream & record**, refresh, and confirm the devices in both apps. |

HYPEWave remembers the last confirmed setup on this computer. Checkmarks are for the current walkthrough. **Settings → General → Restore previous mixer** can undo the last HYPEWave mixer change during this session. In OBS remove new scene inputs to undo their creation. To undo track changes to existing inputs, review **Before stream setup** under **Settings → OBS Studio** and restore only the fields you need.
