//! Private, session-only HYPEWave LAN pairing. Nothing from this UI is part
//! of the profile, telemetry, logs, backups, or the local command interface.
use super::*;
use gpui::ClipboardItem;
use hypewave::peers::{Buffer, Invitation, Link, Phase, Snapshot};
use std::net::{Ipv4Addr, UdpSocket};

struct Connection {
    index: usize,
    // Drop closed sockets and queues while keeping the final status for review.
    link: Option<Link>,
    state: Snapshot,
}
#[derive(Clone, Copy)]
pub(super) struct NetworkPath {
    pub index: usize,
    pub muted: bool,
    pub feedback: bool,
}
impl NetworkPath {
    pub fn caption(self, sending: bool) -> &'static str {
        if self.feedback {
            "Feedback guard"
        } else if self.muted {
            "Network muted"
        } else if sending {
            "Network send"
        } else {
            "Network input"
        }
    }
}
impl Connection {
    fn new(index: usize, link: Link) -> Self {
        let state = link.snapshot();
        Self {
            index,
            link: Some(link),
            state,
        }
    }
}

#[derive(Default)]
pub(super) struct PeerUi {
    sending: bool,
    incoming: Option<Connection>,
    outgoing: Option<Connection>,
    destination: Option<String>,
    address: Option<Entity<text::TextInput>>,
    buffer: Buffer,
    pending: Option<(Invitation, Instant)>,
    mix: Option<(usize, String)>,
    refresh: Option<Instant>,
}

impl PeerUi {
    pub(super) fn path(&self, sending: bool) -> Option<NetworkPath> {
        let conn = if sending {
            self.outgoing.as_ref()
        } else {
            self.incoming.as_ref()
        }?;
        if !matches!(conn.state.phase, Phase::Streaming(_))
            || conn.link.as_ref().is_some_and(|link| !link.connected())
        {
            return None;
        }
        Some(NetworkPath {
            index: conn.index,
            muted: conn.state.muted || conn.state.feedback,
            feedback: conn.state.feedback,
        })
    }
    #[cfg(any(test, feature = "visual-test"))]
    pub(super) fn preview_active(&mut self) {
        let sample = |index, port| Connection {
            index,
            link: None,
            state: Snapshot {
                phase: Phase::Streaming(std::net::SocketAddrV4::new(
                    Ipv4Addr::new(192, 168, 1, 42),
                    port,
                )),
                packets: 1250,
                skipped: 0,
                underruns: 0,
                feedback: false,
                muted: false,
            },
        };
        self.incoming = Some(sample(1, 52349));
        self.outgoing = Some(sample(3, 52171));
    }

    #[cfg(any(test, feature = "visual-test"))]
    pub(super) fn preview_sender(&mut self) {
        self.sending = true;
        self.pending = Some((
            Invitation::parse(
                "hypewave1:192.168.1.42:52171:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            )
            .unwrap(),
            Instant::now(),
        ));
        self.mix = Some((2, "Stream Mix".into()));
    }

    pub(super) fn tick(&mut self) -> bool {
        if self.pending.is_none() && self.incoming.is_none() && self.outgoing.is_none() {
            return false;
        }
        self.tick_at(Instant::now())
    }

    fn tick_at(&mut self, now: Instant) -> bool {
        if self.refresh.is_some_and(|t| now < t) {
            return false;
        }
        self.refresh = Some(now + Duration::from_millis(500));
        let mut changed = false;
        if self
            .pending
            .as_ref()
            .is_some_and(|(_, t)| now.duration_since(*t) >= Duration::from_secs(120))
        {
            self.pending = None;
            changed = true;
        }
        for link in [&mut self.incoming, &mut self.outgoing]
            .into_iter()
            .flatten()
        {
            let Some(active) = &link.link else { continue };
            let next = active.snapshot();
            if matches!(next.phase, Phase::Ended(_)) {
                link.link = None;
            }
            changed |= next != link.state;
            link.state = next;
        }
        changed
    }

    pub(super) fn indicator(&self) -> Option<(&'static str, u32)> {
        if let Some(c) = self.outgoing.as_ref() {
            match c.state.phase {
                Phase::Ended(_) => (),
                Phase::Paired(_) | Phase::Streaming(_) if c.state.muted || c.state.feedback => {
                    return Some(("Send muted", AMBER))
                }
                // The first acknowledgement completes pairing. Audio may
                // already be leaving while we wait for a delivery report.
                Phase::Paired(_) if c.state.packets > 0 => return Some(("Sending audio", PURPLE)),
                Phase::Streaming(_) => return Some(("Sending audio", PURPLE)),
                _ => return Some(("Pairing", AMBER)),
            }
        }
        if let Some(c) = self.incoming.as_ref() {
            match c.state.phase {
                Phase::Ended(_) => (),
                Phase::Streaming(_) if c.state.muted => return Some(("Receive muted", AMBER)),
                Phase::Streaming(_) => return Some(("Receiving audio", MINT)),
                _ => return Some(("Waiting for audio", AMBER)),
            }
        }
        (self.incoming.is_some() || self.outgoing.is_some()).then_some(("Pairing ended", AMBER))
    }
}

// Ask the OS for its local routing choice. UDP connect only assigns a peer
// and sends no datagram. Manual address entry remains available for VPNs
// or multiple adapters. Called only after a real user chooses a destination.
fn address_hint() -> Option<String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(10, 0, 0, 1), 9)).ok()?;
    let std::net::SocketAddr::V4(endpoint) = socket.local_addr().ok()? else {
        return None;
    };
    endpoint
        .ip()
        .is_private()
        .then(|| endpoint.ip().to_string())
}

impl Mixer {
    pub(super) fn peer_settings(&self, cx: &Cx) -> Div {
        let ui = &self.peers;
        let mut body=col().gap(px(10.)).child(section("Network audio"))
            .child(note("Connect two computers running HYPEWave on the same private network. Start on the computer that will receive audio."));
        for (sending, conn) in [(true, &ui.outgoing), (false, &ui.incoming)] {
            if let Some(c) = conn {
                body = body.child(self.peer_connection(c, sending, cx));
            }
        }
        if ui.incoming.is_some() && ui.outgoing.is_some() {
            return body;
        }
        let sending = ui.incoming.is_some() || (ui.sending && ui.outgoing.is_none());
        let mut tabs = row().gap(px(8.)).flex_wrap();
        for (send, name) in [(false, "Receive audio"), (true, "Send a mix")] {
            if (send && ui.outgoing.is_some()) || (!send && ui.incoming.is_some()) {
                continue;
            }
            tabs = tabs.child(action(cx, name, "", send == sending, move |v, _, _| {
                v.peers.sending = send;
                v.error.clear();
                v.info.clear();
                if !send {
                    v.peers.pending = None
                }
            }));
        }
        body.child(tabs)
            .child(if sending {self.peer_sender(cx)} else {self.peer_receiver(cx)})
            .child(note("Stereo · 48 kHz · 16-bit PCM. For a mic return, create a mic-only mix before pairing. Closing HYPEWave, adding or removing a mix or removing a channel ends both links."))
    }

    fn peer_connection(&self, c: &Connection, sending: bool, cx: &Cx) -> Div {
        let p = self.s.p();
        let name = if sending {
            p.mixes.get(c.index).map(|m| m.name.as_str())
        } else {
            p.channels.get(c.index).map(|ch| ch.bus.name.as_str())
        };
        let state = &c.state;
        let desc = match &state.phase {
            Phase::Waiting(addr) => format!("Waiting on {addr} · invitation valid for two minutes"),
            Phase::Connecting(addr) => format!("Contacting {addr}…"),
            Phase::Paired(addr) if sending && state.packets > 0 => {
                format!("Sending to {addr} · awaiting delivery confirmation")
            }
            Phase::Paired(addr) => format!("Paired with {addr} · waiting for audio"),
            Phase::Streaming(addr) => format!(
                "Connected to {addr} · {} packets · {} skipped · {} underruns",
                state.packets, state.skipped, state.underruns
            ),
            Phase::Ended(reason) => reason.clone(),
        };
        let ended = matches!(state.phase, Phase::Ended(_));
        let direction = if sending { "Send" } else { "Receive" };
        let target = if ended {
            "Disconnected"
        } else {
            name.unwrap_or("Unavailable")
        };
        let mut group = card()
            .child(bold(format!("{direction}  ·  {target}")))
            .child(note(desc).text_color(rgb(if ended { RED } else { MINT })));
        if state.feedback && !ended {
            group=group.child(note("Sending silence to prevent feedback. Disconnect the incoming channel from this mix to resume.").text_color(rgb(AMBER)))
        }
        if !sending
            && !ended
            && p.channels
                .get(c.index)
                .is_some_and(|ch| ch.sends.iter().all(Option::is_none))
        {
            group=group.child(note("This channel has no sends. In Mixer, click an empty cell in its row to hear it.").text_color(rgb(AMBER)));
        }
        let mut actions = row().gap(px(6.)).flex_wrap();
        if matches!(state.phase, Phase::Waiting(_)) {
            group=group.child(note("Share only with the other computer through a private channel. Anyone with the invitation can pair first. Clear your clipboard after sharing."));
            actions = actions.child(action(cx, "Copy invitation", "copy", true, |v, _, cx| {
                if let Some(token) = v
                    .peers
                    .incoming
                    .as_ref()
                    .and_then(|c| c.link.as_ref()?.invitation())
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(token.to_owned()));
                    v.info = "Invitation copied. On the other computer, choose Send a mix.".into();
                } else {
                    v.error = "This invitation is no longer available.".into()
                }
            }));
        }
        if !ended {
            let label = if state.muted { "Unmute" } else { "Mute" };
            actions = actions.child(action(
                cx,
                format!("{label} {}", if sending { "send" } else { "receiver" }),
                "",
                false,
                move |v, _, _| {
                    let slot = if sending {
                        &mut v.peers.outgoing
                    } else {
                        &mut v.peers.incoming
                    };
                    if let Some(c) = slot {
                        if let Some(active) = &c.link {
                            active.mute(!c.state.muted);
                            c.state = active.snapshot()
                        } else if v.s.simulated {
                            c.state.muted = !c.state.muted;
                        }
                    }
                },
            ));
        }
        actions = actions.child(action(
            cx,
            format!(
                "{} {}",
                if ended { "Clear" } else { "Disconnect" },
                if sending { "sender" } else { "receiver" }
            ),
            "",
            false,
            move |v, _, _| {
                if sending {
                    v.peers.outgoing = None
                } else {
                    v.peers.incoming = None
                }
                v.peers.sending = sending;
                v.info.clear();
                v.error.clear();
            },
        ));
        group.child(actions)
    }

    fn peer_sender(&self, cx: &Cx) -> Div {
        let ui = &self.peers;
        let p = self.s.p();
        let mut form = card()
            .child(bold("1. Get an invitation from the receiver"))
            .child(note(
                "Copy its private invitation on this computer, then paste it below.",
            ))
            .child(row().gap(px(8.)).flex_wrap().child(action(
                cx,
                "Paste invitation",
                "",
                false,
                |v, _, cx| {
                    if v.s.simulated {
                        return;
                    }
                    v.peers.pending = None;
                    let data = cx
                        .read_from_clipboard()
                        .and_then(|item| item.text())
                        .unwrap_or_default();
                    match Invitation::parse(&data) {
                        Ok(token) => {
                            v.peers.pending = Some((token, Instant::now()));
                            v.error.clear();
                        }
                        Err(e) => v.error = e,
                    }
                },
            )));
        if let Some((token, _)) = &ui.pending {
            form = form.child(
                note(format!(
                    "Receiver at {}. Check that this address belongs to the intended computer.",
                    token.address
                ))
                .text_color(rgb(MINT)),
            );
        }
        form = form.child(bold("2. Choose the mix to send"));
        let mut choices = row().gap(px(6.)).flex_wrap();
        let selected = ui
            .mix
            .as_ref()
            .and_then(|(i, name)| p.mixes.get(*i).filter(|m| &m.name == name).map(|_| *i));
        for (index, m) in p.mixes.iter().enumerate() {
            choices = choices.child(peer_choice(
                cx,
                format!("Send mix {index}"),
                m.name.clone(),
                selected == Some(index),
                move |v, _| {
                    v.peers.mix = Some((index, v.s.p().mixes[index].name.clone()));
                },
            ))
        }
        form = form.child(choices);
        if let Some(index) = selected.filter(|_| ui.pending.is_some()) {
            let members = p
                .channels
                .iter()
                .filter(|ch| ch.sends[index].is_some())
                .map(|c| c.bus.name.as_str())
                .collect::<Vec<_>>();
            form = form
                .child(note(if members.is_empty() {
                    "This mix has no connected channels yet.".into()
                } else {
                    format!(
                        "Included channels · {}. Changes to this mix also reach the receiver.",
                        members.join(", ")
                    )
                }))
                .child(row().child(action(
                    cx,
                    "Start sending",
                    "radio",
                    true,
                    move |v, _, cx| {
                        // Keep the one-use invitation until pairing really starts.
                        if v.s.simulated || !v.accepts_work() {
                            return;
                        }
                        let Some((token, _)) = v.peers.pending.take() else {
                            return;
                        };
                        v.work(
                            "Pairing…",
                            cx,
                            move |s| s.peer_port()?.send(index, token),
                            move |v, link, _| {
                                v.peers.outgoing = Some(Connection::new(index, link));
                            },
                        )
                    },
                )));
        }
        form
    }

    fn peer_receiver(&self, cx: &Cx) -> Div {
        let ui = &self.peers;
        let p = self.s.p();
        let selected = p
            .channels
            .iter()
            .position(|ch| Some(&ch.uid) == ui.destination.as_ref());
        let mut choices = row().gap(px(6.)).flex_wrap();
        for (i, ch) in p.channels.iter().enumerate() {
            choices = choices.child(peer_choice(
                cx,
                format!("Receive into {i}"),
                ch.bus.name.clone(),
                selected == Some(i),
                move |v, cx| v.choose_receiver(i, cx),
            ));
        }
        if p.channels.len() < 32 {
            choices = choices.child(action(cx, "New channel", "plus", false, |v, _, cx| {
                let mut p = v.s.p().clone();
                let index = p.channels.len();
                p.add(false);
                p.channels[index].bus.name = format!("Network {}", index + 1);
                p.channels[index].sends.fill(None);
                v.work(
                    "Adding channel…",
                    cx,
                    move |s| s.apply(p, Edit::Add),
                    move |v, _, cx| {
                        v.changed();
                        v.choose_receiver(index, cx);
                    },
                )
            }));
        }
        let mut form=card().child(bold("1. Choose a receiving channel"))
            .child(note("Incoming audio blends with this channel’s existing sources before effects. A new channel starts disconnected for private setup."))
            .child(choices);
        let Some((index, field)) = selected.zip(ui.address.as_ref()) else {
            return form;
        };
        form=form.child(bold("2. Check this computer’s LAN IPv4 address"))
            .child(note("Use the Ethernet or Wi-Fi adapter shared with the sender. Check the suggested address if you use a VPN."))
            .child(field.clone());
        let mut buffers = row().gap(px(6.)).flex_wrap().child(small("Buffer"));
        for (choice, label) in [
            (Buffer::Fast, "Fast"),
            (Buffer::Balanced, "Balanced"),
            (Buffer::Stable, "Stable"),
        ] {
            buffers = buffers.child(action(
                cx,
                label,
                "",
                ui.buffer == choice,
                move |v, _, _| v.peers.buffer = choice,
            ))
        }
        form.child(buffers).child(row().child(action(
            cx,
            "Create invitation",
            "radio",
            true,
            move |v, _, cx| {
                if v.s.simulated {
                    return;
                }
                let Some(address) = v
                    .peers
                    .address
                    .as_ref()
                    .and_then(|f| f.read(cx).content.trim().parse().ok())
                else {
                    v.error = "Enter the private IPv4 address of this computer.".into();
                    return;
                };
                let buffer = v.peers.buffer;
                v.work(
                    "Opening receiver…",
                    cx,
                    move |s| s.peer_port()?.receive(index, address, buffer),
                    move |v, link, _| {
                        v.peers.incoming = Some(Connection::new(index, link));
                    },
                );
            },
        )))
    }

    pub(super) fn choose_receiver(&mut self, index: usize, cx: &mut Cx) {
        self.peers.destination = Some(self.s.p().channels[index].uid.clone());
        if self.peers.address.is_none() {
            let address = if self.s.simulated {
                "192.168.1.42".to_string()
            } else {
                address_hint().unwrap_or_default()
            };
            self.peers.address = Some(text::field(address, cx));
        }
    }
}

fn peer_choice(
    cx: &Cx,
    id: String,
    name: String,
    selected: bool,
    choose: impl Fn(&mut Mixer, &mut Cx) + 'static,
) -> Stateful<Div> {
    tap(
        cx,
        id,
        row()
            .h(px(32.))
            .max_w(px(190.))
            .px(px(11.))
            .rounded(px(8.))
            .bg(rgb(if selected { PURPLE } else { BG }))
            .text_color(rgb(if selected { INK } else { TEXT }))
            .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(TEXT)))
            .child(txt(name)),
        move |v, _, cx| choose(v, cx),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_invitation_expires_without_exposing_a_route() {
        let mut ui = PeerUi::default();
        assert!(!ui.tick());
        ui.preview_sender();
        let pasted = ui.pending.as_ref().unwrap().1;
        assert!(!ui.tick_at(pasted + Duration::from_secs(119)));
        assert!(ui.pending.is_some());
        assert!(ui.path(true).is_none() && ui.indicator().is_none());
        assert!(ui.tick_at(pasted + Duration::from_secs(120)));
        assert!(ui.pending.is_none());
    }

    #[test]
    fn status_prioritizes_sending_and_drops_ended_routes() {
        let mut ui = PeerUi::default();
        ui.preview_active();
        assert_eq!(ui.path(true).unwrap().index, 3);
        assert_eq!(ui.path(false).unwrap().index, 1);
        assert_eq!(ui.indicator(), Some(("Sending audio", PURPLE)));
        ui.outgoing.as_mut().unwrap().state.feedback = true;
        assert!(ui.path(true).unwrap().muted);
        assert_eq!(ui.path(true).unwrap().caption(true), "Feedback guard");
        assert_eq!(ui.indicator(), Some(("Send muted", AMBER)));
        let state = &mut ui.outgoing.as_mut().unwrap().state;
        state.feedback = false;
        state.phase = Phase::Paired("127.0.0.1:52171".parse().unwrap());
        assert_eq!(ui.indicator(), Some(("Sending audio", PURPLE)));
        assert!(ui.path(true).is_none());
        ui.outgoing.as_mut().unwrap().state.phase = Phase::Ended("Disconnected".into());
        assert_eq!(ui.indicator(), Some(("Receiving audio", MINT)));
        assert!(ui.path(true).is_none());
        ui.incoming.as_mut().unwrap().state.phase = Phase::Ended("Disconnected".into());
        assert!(ui.path(false).is_none());
        assert_eq!(ui.indicator(), Some(("Pairing ended", AMBER)));
    }
}
