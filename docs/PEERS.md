# Network audio between two HYPEWave computers

Open **Settings → Network audio** on both computers. You can send one stereo mix and receive one stereo source at the same time. No account, hosted relay or extra driver is needed for this connection. Wired Ethernet is preferable when timing matters.

Both computers need a HYPEWave build with this feature. Elgato’s [Wave Cast setup](https://help.elgato.com/hc/en-us/articles/39838608608017-Elgato-Wave-Cast-System-Requirements) describes the dual-PC streaming and optional microphone return workflows. HYPEWave uses its own protocol and cannot pair with Wave Cast. Pairing is manual. There is no network discovery, remote mixer control, vendor activation or automatic creation of a system microphone.

## Send game audio to a streaming computer

![Receive audio in a dedicated channel with selectable network buffering](network-receive.png)

If you also want to send a mic back, set up the mic-only mix on the streaming computer **before pairing**. Adding or removing a mix rebuilds the mixer and ends both links. You can add an input channel, change sends, switch a device or adjust a fader while connected.

1. On the streaming computer choose **Receive audio → New channel**. A new channel starts with its sends disconnected so you choose who hears it. You can also select an existing channel. Network audio will blend with its other sources before effects.
2. Check this computer’s private IPv4 address. If you have several adapters, choose the Ethernet or Wi-Fi address on the sender’s network. The suggestion follows the operating system’s routing choice and may identify a VPN. Leave **Balanced** selected to start.
3. Choose **Create invitation** and then **Copy invitation**. The receiving computer listens on this adapter for two minutes. Transfer the invitation privately to the sending computer.
4. On the gaming computer, route only your intended sources to a HYPEWave mix. Choose **Send a mix → Paste invitation**. Confirm the receiver’s address, select the mix, review its channels and choose **Start sending**. The mix master controls the outgoing signal. Changes to that mix also reach the other computer.
5. On the streaming computer, open **Mixer** and connect the receiving channel to your desired mixes by clicking the empty cells. Use headphones at low volume first. Check both the channel meter and a short recording in the receiving app.
6. Click the network indicator in the bottom bar to return to **Network audio**. **Mute** keeps the link alive. **Disconnect** releases that route. The two directions are independent.

The matrix labels active network inputs and outputs. In **Audio Flow**, select **Network audio** to trace its route, or click the pencil to return to network settings. The issues list identifies a muted network direction and a blocked feedback path.

A changing packet count confirms data transfer. A silent mix still sends packets. For a silent destination, check the source mix, its master mute, the receiver’s independent mute, the channel’s sends and the final output device.

## Return a microphone

On the gaming computer, create a new receiving channel and invitation. On the streaming computer, paste this invitation and send the mic-only mix you prepared earlier. Route the result to an existing virtual cable if a voice-chat application needs a microphone input.

Keep each incoming channel disconnected from its outgoing mix. HYPEWave sends silence if that direct return path is connected, even if the send is muted. Remove the connection to resume. External cables or other applications can still create feedback.

## Privacy and lifetime

- Network audio starts off. Selecting a receiver channel asks the OS for a suggested local address. Only **Create invitation** starts the receiver. Only **Start sending** starts a sender.
- Treat the invitation as a temporary private key. Anyone with it can race to pair first. Share it only with the intended computer and clear clipboard history where appropriate. The app copies it only on request and excludes it from profiles, usage counts, backups, logs and agent commands.
- Pairing requires a private IPv4 or loopback address. No public relay, IPv6 or automatic firewall changes are provided. If pairing fails, check the address, private network permissions, VPNs and Wi-Fi client isolation. Create a fresh invitation after an error.
- After the first authenticated handshake, the receiver accepts only the paired address, port and sender session. A new sender must obtain a fresh invitation. Both directions stop after a three-second loss of authenticated traffic or acknowledgements. An expired, disconnected or failed link requires re-pairing.
- Fully closing HYPEWave, rebuilding its mixer or removing a channel ends active links. This prevents an old connection from following a shifted channel index. A newly created channel remains as a local routing choice.

## Transport and verification

Each five-millisecond block contains 240 stereo frames at 48 kHz. The UDP payload is 1,005 bytes including the header and authentication tag. A continuous stream uses about 1.61 Mbit/s per direction before IP and link overhead. Audio is quantized to signed 16-bit PCM. The Fast, Balanced and Stable options add 0, 10 and 25 ms of receiver buffering to the adaptive clock-matching reader. These values exclude the underlying audio graph, device buffers and network transit.

The receiver generates a 256-bit random invitation secret. The sender chooses a fresh 128-bit salt. HKDF-SHA256 binds the packet key to the session and receiver address. The [ring AEAD implementation](https://docs.rs/ring/0.17.14/ring/aead/index.html) uses ChaCha20-Poly1305 with separate nonce domains for handshake requests, replies and audio. Each packet authenticates its type, salt and increasing sequence number. The sender waits for an authenticated reply before tapping a mix. The shared invitation provides no forward secrecy. There has been no independent protocol audit.

Network threads handle packet conversion, encryption and socket I/O. The mixer uses bounded queues, skips contended access and keeps processing other devices. Reordered or duplicate packets are discarded. The receiver inserts up to three silence blocks for a gap. **Skipped** includes packet gaps or discarded queue data. **Underruns** counts times the adaptive reader ran out of audio. Try Stable if these counters rise on Wi-Fi. To change buffering, disconnect and create another invitation.

Run `cargo test --manifest-path src-tauri/Cargo.toml --locked --lib peers::tests` from the project root. Tests use generated samples, loopback sockets and isolated in-memory mixers. They cover a two-way signal, each mute, feedback prevention, changed channel indices, cancellation during pairing, repeated pairing, connection timeout, second sender rejection, malformed samples and packets, wrong keys, forged replies and replayed counters. Six simulated 30-second receiver runs cover ±200 ppm clock offset across the three buffer settings with delayed packet bursts on Balanced and Stable. These checks do not measure household network reliability, acoustic latency, physical interfaces or a live stream.
