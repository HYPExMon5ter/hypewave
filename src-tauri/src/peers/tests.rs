use super::*;
use crate::engine::{ChannelEdit, Plan, Session};
use std::time::{Duration, Instant};

fn session(source: &str) -> Session {
    let level = serde_json::json!({"gain":1.0,"mute":false});
    let plan: Plan = serde_json::from_value(serde_json::json!({
       "inputs":[{"sources":[source]},{"sources":[]}],
       "outputs":[[],[]],
       "levels":{
          "channels":[{"level":level,"sends":[level,null],"effects":{}},
                      {"level":level,"sends":[null,level],"effects":{}}],
          "masters":[level,level]
       }
    }))
    .unwrap();
    Session::start(plan).unwrap()
}

fn wait_for(mut condition: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(4);
    while !condition() {
        assert!(
            Instant::now() < until,
            "Expected network audio state was never reached"
        );
        thread::sleep(Duration::from_millis(15));
    }
}

#[test]
fn invitations_are_bounded_and_reject_non_lan_destinations() {
    let token = Invitation::generate("127.0.0.1:24422".parse().unwrap()).unwrap();
    let text = token.text();
    assert_eq!(Invitation::parse(&text).unwrap().address, token.address);
    for bad in [
        "",
        "bad token",
        "hypewave1:127.0.0.1:20000:abc",
        &text.replace("127.0.0.1", "198.51.100.1"),
        &text.replace("24422", "443"),
        &".".repeat(500),
    ] {
        assert!(Invitation::parse(bad).is_err());
    }
}

#[test]
fn packets_authenticate_contents_direction_and_counter() {
    let addr = "127.0.0.1:22002".parse().unwrap();
    let token = Invitation::generate(addr).unwrap();
    let wrong = Invitation::generate(addr).unwrap();
    let tx = wire::Cipher::sender(&token).unwrap();
    let mut buffer = [0u8; wire::SIZE];
    let mut hello = tx.seal(1, wire::HELLO, None, &mut buffer).unwrap().to_vec();
    let rx = wire::Cipher::receiver(&token, &hello).unwrap();
    assert!(wire::Cipher::receiver(&wrong, &hello)
        .unwrap()
        .open(&mut hello.clone(), 0)
        .is_none());
    assert!(rx.open(&mut hello, 0).is_some());
    let expected = [[0.33, -0.72]; FRAMES];
    tx.seal(2, wire::AUDIO, Some(&expected), &mut buffer)
        .unwrap();
    for i in [0, 5, 20, 27, 52, wire::SIZE - 1] {
        let mut tampered = buffer;
        tampered[i] ^= 1;
        assert!(rx.open(&mut tampered, 1).is_none())
    }
    assert!(rx.open(&mut buffer, 2).is_none());
    let (kind, seq, pcm) = rx.open(&mut buffer, 1).unwrap();
    assert_eq!((kind, seq), (wire::AUDIO, 2));
    assert!(wire::decode(pcm)
        .zip(expected)
        .all(|(a, b)| (a[0] - b[0]).abs() < 0.0001 && (a[1] - b[1]).abs() < 0.0001));
    let malformed = [[f32::INFINITY, f32::NAN]; FRAMES];
    tx.seal(3, wire::AUDIO, Some(&malformed), &mut buffer)
        .unwrap();
    for len in [0, 3, 21, 31, wire::SIZE - 1] {
        assert!(rx.open(&mut buffer[..len], 2).is_none());
    }
    let (_, _, decoded) = rx.open(&mut buffer, 2).unwrap();
    assert!(wire::decode(decoded).all(|frame| frame == [0.; 2]));
}

#[test]
fn paired_invitation_cannot_attach_a_second_sender_and_timeout_stops_delivery() {
    let source = session("tone");
    let other = session("tone");
    let sink = session("board");
    let dest = sink.input_control().unwrap().peers.clone();
    let rx = dest.receive(1, Ipv4Addr::LOCALHOST, Buffer::Fast).unwrap();
    let invite = rx.invitation().unwrap().to_string();
    let tx = source
        .input_control()
        .unwrap()
        .peers
        .send(0, Invitation::parse(&invite).unwrap())
        .unwrap();
    wait_for(|| rx.snapshot().packets > 10);
    let second = other
        .input_control()
        .unwrap()
        .peers
        .send(0, Invitation::parse(&invite).unwrap())
        .unwrap();
    thread::sleep(Duration::from_millis(120));
    assert_eq!(second.snapshot().packets, 0);
    assert!(tx.snapshot().packets > 10);
    drop(tx);
    wait_for(|| {
        matches!(rx.snapshot().phase, Phase::Ended(_))
            && matches!(second.snapshot().phase, Phase::Ended(_))
    });
    assert_eq!(second.snapshot().packets, 0);
    sink.status();
    thread::sleep(Duration::from_millis(80));
    assert_eq!(sink.status().peaks.mixes[1], [0.; 2]);
}

#[test]
fn isolated_dual_pc_signal_mute_and_channel_removal() {
    let sender = session("tone");
    let receiver = session("board");
    let src = sender.input_control().unwrap().peers.clone();
    let dst = receiver.input_control().unwrap().peers.clone();
    let rx = dst
        .receive(1, Ipv4Addr::LOCALHOST, Buffer::Balanced)
        .unwrap();
    let invite = rx.invitation().unwrap().to_owned();
    let tx = src.send(0, Invitation::parse(&invite).unwrap()).unwrap();
    assert!(src.send(1, Invitation::parse(&invite).unwrap()).is_err());
    wait_for(|| matches!(tx.snapshot().phase, Phase::Streaming(_)) && rx.snapshot().packets > 24);
    assert!(rx.invitation().is_none());
    let status = receiver.status();
    assert_eq!(status.peaks.mixes[0], [0.; 2]);
    assert!(status.peaks.mixes[1][0] > 0.035);
    tx.mute(true);
    thread::sleep(Duration::from_millis(220));
    receiver.status();
    thread::sleep(Duration::from_millis(120));
    assert_eq!(receiver.status().peaks.mixes[1], [0.; 2]);
    tx.mute(false);
    wait_for(|| receiver.status().peaks.mixes[1][0] > 0.035);
    rx.mute(true);
    thread::sleep(Duration::from_millis(30));
    receiver.status();
    thread::sleep(Duration::from_millis(80));
    assert_eq!(receiver.status().peaks.mixes[1], [0.; 2]);
    rx.mute(false);
    wait_for(|| receiver.status().peaks.mixes[1][0] > 0.035);
    receiver
        .input_control()
        .unwrap()
        .edit(ChannelEdit::Remove { index: 0 })
        .unwrap();
    assert!(matches!(rx.snapshot().phase, Phase::Ended(_)));
    receiver.status();
    thread::sleep(Duration::from_millis(80));
    assert_eq!(receiver.status().peaks.mixes[1], [0.; 2]);
    drop(sender);
    assert!(matches!(tx.snapshot().phase, Phase::Ended(_)));
}
#[test]
fn pending_pair_never_transmits_pcm_and_can_be_replaced() {
    let source = session("tone");
    let port = source.input_control().unwrap().peers.clone();
    let (socket, invitation) = transport::destination(Ipv4Addr::LOCALHOST).unwrap();
    let cipher = wire::Cipher::sender(&invitation).unwrap();
    let pending = port.send(0, invitation).unwrap();
    let mut bytes = [0; wire::SIZE];
    let mut hellos = 0;
    // Watch for a while from the first packet on. A busy computer can take its
    // time to send that one.
    let mut deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if let Ok((n, addr)) = socket.recv_from(&mut bytes) {
            if hellos == 0 {
                deadline = Instant::now() + Duration::from_millis(650);
            }
            assert!(n < wire::SIZE);
            assert_eq!(bytes[20], wire::HELLO);
            hellos += 1;
            // A reply encrypted with an unrelated salt must not start delivery.
            socket
                .send_to(
                    cipher.seal(hellos, wire::ACK, None, &mut bytes).unwrap(),
                    addr,
                )
                .unwrap();
        }
    }
    assert!(hellos > 0);
    assert_eq!(pending.snapshot().packets, 0);
    drop(pending);
    let sink = session("board");
    let dest = sink.input_control().unwrap().peers.clone();
    for _ in 0..2 {
        let rx = dest
            .receive(1, Ipv4Addr::LOCALHOST, Buffer::Stable)
            .unwrap();
        let tx = port
            .send(0, Invitation::parse(rx.invitation().unwrap()).unwrap())
            .unwrap();
        wait_for(|| rx.snapshot().packets >= 10 && sink.status().peaks.mixes[1][0] > 0.03);
        drop(rx);
        drop(tx);
        thread::sleep(Duration::from_millis(60));
        sink.status();
        thread::sleep(Duration::from_millis(80));
        assert_eq!(sink.status().peaks.mixes[1], [0.; 2]);
    }
}

#[test]
fn two_way_return_excludes_the_incoming_channel_and_blocks_feedback() {
    let a = session("tone");
    let b = session("tone");
    let pa = a.input_control().unwrap().peers.clone();
    let pb = b.input_control().unwrap().peers.clone();
    let ra = pa.receive(1, Ipv4Addr::LOCALHOST, Buffer::Fast).unwrap();
    let rb = pb.receive(1, Ipv4Addr::LOCALHOST, Buffer::Fast).unwrap();
    let ta = pa
        .send(0, Invitation::parse(rb.invitation().unwrap()).unwrap())
        .unwrap();
    let tb = pb
        .send(0, Invitation::parse(ra.invitation().unwrap()).unwrap())
        .unwrap();
    wait_for(|| a.status().peaks.mixes[1][0] > 0.035 && b.status().peaks.mixes[1][0] > 0.035);
    assert!(!ta.snapshot().feedback && !tb.snapshot().feedback);
    let level = serde_json::json!({"gain":1.0,"mute":false});
    let mut next: Levels = serde_json::from_value(serde_json::json!({
        "channels":[{"level":level,"sends":[level,null],"effects":{}},
        {"level":level,"sends":[level,level],"effects":{}}],"masters":[level,level]
    }))
    .unwrap();
    a.update(next.clone()).unwrap();
    wait_for(|| ta.snapshot().feedback);
    thread::sleep(Duration::from_millis(200));
    b.status();
    thread::sleep(Duration::from_millis(100));
    let peaks = b.status().peaks.mixes;
    assert_eq!(peaks[1], [0.; 2]);
    assert!(peaks[0][0] > 0.035);
    next.channels[1].sends[0] = None;
    a.update(next).unwrap();
    wait_for(|| !ta.snapshot().feedback && b.status().peaks.mixes[1][0] > 0.035);
}

#[test]
fn unpairing_during_handshake_releases_the_endpoint_and_fails_closed() {
    let sink = session("board");
    let dest = sink.input_control().unwrap().peers.clone();
    let rx = dest.receive(1, Ipv4Addr::LOCALHOST, Buffer::Fast).unwrap();
    let address = Invitation::parse(rx.invitation().unwrap()).unwrap().address;
    let agent = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let fake = Invitation::generate(address).unwrap();
    let fake = wire::Cipher::sender(&fake).unwrap();
    let mut buf = [0; wire::SIZE];
    for seq in 1..=5 {
        agent
            .send_to(
                fake.seal(seq, wire::HELLO, None, &mut buf).unwrap(),
                address,
            )
            .unwrap();
        agent.send_to(&buf[..21], address).unwrap();
        agent
            .send_to(
                fake.seal(seq, wire::AUDIO, Some(&[[0.9, 0.4]; FRAMES]), &mut buf)
                    .unwrap(),
                address,
            )
            .unwrap();
    }
    thread::sleep(Duration::from_millis(100));
    assert!(matches!(rx.snapshot().phase, Phase::Waiting(_)));
    assert_eq!(sink.status().peaks.mixes[1], [0.; 2]);
    drop(rx);
    wait_for(|| std::net::UdpSocket::bind(address).is_ok());
}

#[test]
fn adaptive_reader_handles_independent_network_clocks_and_bursts() {
    for (buffer, delay) in [
        (Buffer::Fast, 0),
        (Buffer::Balanced, 1),
        (Buffer::Stable, 2),
    ] {
        for speed in [999_800, 1_000_200] {
            let health = Health::default();
            let (mut feed, mut reader) = audio::pipe(RATE, RATE, &health);
            reader.reserve_network_blocks(buffer.extra_blocks());
            let mut phase = 0u64;
            for tick in 0..6_000 {
                phase += speed;
                if tick % 43 >= delay {
                    while phase >= 1_000_000 {
                        feed.write([[0.25, -0.375]; FRAMES].into_iter());
                        phase -= 1_000_000;
                    }
                }
                let block = reader.take(FRAMES);
                if tick > 16 {
                    let expected = [[0.25, -0.375]; FRAMES];
                    assert_eq!(block, expected, "{buffer:?} at {speed}, block {tick}");
                }
            }
            assert_eq!(health.lost.load(Ordering::Relaxed), 0);
            assert_eq!(health.underruns.load(Ordering::Relaxed), 0);
        }
    }
}
