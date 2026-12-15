//! Opt-in native integration fixture. Only synthetic devices, no audio or user workspace.
use super::*;
use gpui::{AsyncApp, WindowHandle};
use std::path::{Path, PathBuf};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

// Only collect while an isolated render is active. Names constructed by an
// ordinary desktop session must never be captured even in a test build.
thread_local! {
    static CONTROLS: RefCell<Option<BTreeSet<String>>> = const { RefCell::new(None) };
}
pub fn control(label: &str) {
    CONTROLS.with_borrow_mut(|set| {
        if let Some(names) = set {
            names.insert(label.to_owned());
        }
    });
}

pub fn sample() -> Studio {
    let mut s = Studio::default();
    s.simulated = true;
    s.bank = panels::soundboard::sample_board();
    s.w.setup_done = true;
    s.w.wave_answered = true;
    s.inventory
        .inputs
        .push(device("mic", "Mic In (Elgato Wave:3)"));
    s.inventory
        .outputs
        .push(device("headphones", "Headphones (2- Arctis Nova 7X)"));
    for name in ["Browser", "Game", "Music", "Voice chat"] {
        s.inventory.outputs.push(device(
            &format!("out-{name}"),
            &format!("{name} (Virtual Audio)"),
        ))
    }
    let p = &mut s.w.profile;
    p.monitor = Some(s.inventory.outputs[0].clone());
    p.auto.enabled = true;
    p.channels[0].bus.name = "Elgato Wave:3".into();
    p.channels[0]
        .bus
        .devices
        .push(s.inventory.inputs[0].clone());
    p.channels[0].effects.high_pass = true;
    p.channels[0].effects.compressor = true;
    for (i, name) in [
        (2, "Game audio"),
        (3, "Discord"),
        (4, "Firefox"),
        (6, "Spotify"),
    ] {
        let d = device(&format!("app:{i}"), name);
        s.inventory.apps.push(d.clone());
        p.channels[i].bus.devices.push(d)
    }
    for i in [4, 6] {
        p.channels[i].sends[1] = Some(hypewave::dsp::Level {
            gain: 0.8,
            mute: true,
        })
    }
    for (i, ch) in p.channels.iter_mut().enumerate() {
        ch.bus.level.gain = [1., 0.77, 0.65, 1., 0.81, 0.74, 0.93][i]
    }
    s.status.running = true;
    s.status.peaks.channels = vec![
        [0.12, 0.07],
        [0., 0.],
        [0.023, 0.014],
        [0., 0.],
        [0., 0.],
        [0., 0.],
        [0.21, 0.13],
    ];
    s.status.peaks.mixes = vec![[0.17, 0.12], [0.12, 0.07], [0.1, 0.08], [0.12, 0.07]];
    s.cables = Some(hypewave::virtuals::CableStatus {
        supported: true,
        count: 0,
        message: "Virtual cables are available for this session.".into(),
        #[cfg(windows)]
        installer: None,
    });
    s.sync();
    s
}
pub async fn run(h: WindowHandle<Mixer>, path: PathBuf, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let result = async {
        render(h, &path, cx).await?;
        gestures(h, cx).await
    }
    .await;
    if let Err(e) = &result {
        eprintln!("Render failed: {e:?}");
        std::process::exit(1)
    }
    cx.update(|cx| cx.quit());
    result
}
async fn render(h: WindowHandle<Mixer>, dir: &Path, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let mut controls = BTreeMap::new();
    std::fs::create_dir_all(dir)?;
    h.update(cx, |_, w, _| w.resize(size(px(1320.), px(808.))))?;
    cx.background_executor()
        .timer(Duration::from_millis(170))
        .await;
    for (name, page, panel) in [
        ("mixer", Page::Mixer, None),
        ("listen", Page::Mixer, None),
        ("new-source", Page::Mixer, Some(Panel::NewSource)),
        ("remove-channel", Page::Mixer, Some(Panel::Remove(false, 0))),
        ("remove-mix", Page::Mixer, Some(Panel::Remove(true, 1))),
        ("reset", Page::Mixer, Some(Panel::Reset)),
        ("offer", Page::Mixer, Some(Panel::Offer)),
        ("monitor", Page::Mixer, None),
        ("effects", Page::Mixer, Some(Panel::Channel(0, true))),
        ("effect-options", Page::Mixer, Some(Panel::Channel(0, true))),
        (
            "effects-selected",
            Page::Mixer,
            Some(Panel::Channel(0, true)),
        ),
        ("ducking", Page::Mixer, Some(Panel::Ducking(6, 0))),
        ("smart-switch", Page::Mixer, None),
        ("route-options", Page::Mixer, None),
        ("compact-horizontal", Page::Mixer, None),
        ("channel", Page::Mixer, Some(Panel::Channel(0, false))),
        ("rename", Page::Mixer, Some(Panel::Channel(0, false))),
        ("plugins", Page::Mixer, Some(Panel::Plugins(0))),
        ("parameters", Page::Mixer, Some(Panel::Parameters(0, 0))),
        ("eq-controls", Page::Mixer, Some(Panel::Parameters(0, 4))),
        ("mix", Page::Mixer, Some(Panel::Mix(0))),
        ("source", Page::Mixer, Some(Panel::Source(1))),
        ("settings", Page::Mixer, Some(Panel::Settings)),
        ("graphite", Page::Mixer, None),
        ("settings-deck", Page::Mixer, Some(Panel::Settings)),
        ("settings-updates", Page::Mixer, Some(Panel::Settings)),
        ("update-offer", Page::Mixer, None),
        ("settings-network", Page::Mixer, Some(Panel::Settings)),
        ("network-active", Page::Mixer, Some(Panel::Settings)),
        ("network-mixer", Page::Mixer, None),
        ("network-flow", Page::Flow, None),
        ("hardware", Page::Mixer, Some(Panel::Hardware)),
        ("hardware-effects", Page::Mixer, Some(Panel::Hardware)),
        ("hardware-settings", Page::Mixer, Some(Panel::Hardware)),
        ("network-receive", Page::Mixer, Some(Panel::Settings)),
        ("network-send", Page::Mixer, Some(Panel::Settings)),
        ("settings-effects", Page::Mixer, Some(Panel::Settings)),
        ("settings-devices", Page::Mixer, Some(Panel::Settings)),
        ("settings-backups", Page::Mixer, Some(Panel::Settings)),
        ("settings-obs", Page::Mixer, Some(Panel::Settings)),
        ("settings-help", Page::Mixer, Some(Panel::Settings)),
        ("session-log", Page::Mixer, Some(Panel::Log)),
        ("notices", Page::Mixer, Some(Panel::Licenses)),
        ("settings-ducking", Page::Mixer, Some(Panel::Settings)),
        ("auto", Page::Mixer, Some(Panel::Auto)),
        ("cables", Page::Mixer, Some(Panel::Cables)),
        ("files", Page::Mixer, Some(Panel::Files)),
        ("setup", Page::Mixer, Some(Panel::Wizard)),
        ("connect", Page::Mixer, Some(Panel::Wizard)),
        ("review", Page::Mixer, Some(Panel::Wizard)),
        ("import", Page::Mixer, Some(Panel::Preview)),
        ("flow", Page::Flow, None),
        ("flow-trace", Page::Flow, None),
        ("flow-issues", Page::Flow, None),
        ("guides", Page::Guides, None),
        ("board", Page::Board, None),
        ("pad-editor", Page::Board, None),
        ("compact", Page::Mixer, None),
        ("stream-apps", Page::Broadcast, None),
        ("stream-tasks", Page::Broadcast, None),
        ("stream-audio", Page::Broadcast, None),
        ("stream-empty", Page::Broadcast, None),
        ("stream-choices", Page::Broadcast, None),
        ("stream-music", Page::Broadcast, None),
        ("stream-cables", Page::Broadcast, None),
        ("stream-review", Page::Broadcast, None),
        ("stream-obs", Page::Broadcast, None),
        ("stream-obs-tools", Page::Broadcast, None),
        ("stream-obs-add", Page::Broadcast, None),
        ("stream-obs-match", Page::Broadcast, None),
        ("stream-sl", Page::Broadcast, None),
        ("stream-meld", Page::Broadcast, None),
        ("stream-xsplit", Page::Broadcast, None),
        ("stream-vmix", Page::Broadcast, None),
        ("stream-prism", Page::Broadcast, None),
        ("stream-other", Page::Broadcast, None),
        ("stream-test", Page::Broadcast, None),
        ("stream-done", Page::Broadcast, None),
        ("narrow", Page::Mixer, None),
        ("narrow-settings", Page::Mixer, Some(Panel::Settings)),
        ("narrow-effects", Page::Mixer, Some(Panel::Channel(0, true))),
        ("narrow-board", Page::Board, None),
        ("narrow-pad-editor", Page::Board, None),
        ("narrow-mixes", Page::Mixer, None),
        ("narrow-stream-apps", Page::Broadcast, None),
        ("narrow-stream-audio", Page::Broadcast, None),
        ("narrow-stream-obs", Page::Broadcast, None),
        ("narrow-stream-obs-add", Page::Broadcast, None),
        ("narrow-stream-test", Page::Broadcast, None),
    ] {
        CONTROLS.with_borrow_mut(|s| *s = Some(BTreeSet::new()));
        h.update(cx, |v, w, cx| {
            v.navigate(page);
            if page==Page::Broadcast {v.preview_broadcast(name)}
            if name=="narrow" {v.s=sample();v.broadcast=Default::default();}
            v.board_ui=Default::default();
            v.panel = panel;
            v.s.w.profile.compact = name == "compact";
            v.compact_horizontal=false;
            v.compact_mix=None;
            v.flow_trace=None;
            v.flow_issues=false;
            v.fx_selection.clear();
            v.settings_page=Default::default();
            v.updates=Default::default();
            if matches!(name, "settings-updates" | "update-offer") {
                v.updates.preview();
                v.settings_page = panels::SettingsPage::Updates;
            }
            v.s.w.graphite=name=="graphite";
            if name=="settings-deck"{v.settings_page=panels::SettingsPage::Deck;}
            v.peers=Default::default();
            match name {
                "hardware"|"hardware-effects"|"hardware-settings"=>v.preview_hardware(name),
                "network-active"|"network-mixer"|"network-flow"=>{
                    v.peers.preview_active();
                    v.settings_page=panels::SettingsPage::Network;
                }
                "settings-network"|"network-receive"|"network-send"=>{
                    v.settings_page=panels::SettingsPage::Network;
                    if name=="network-receive" {v.choose_receiver(1,cx)}
                    if name=="network-send" {v.peers.preview_sender()}
                }
                "pad-editor"|"narrow-pad-editor"=>v.preview_pad(cx),
                "listen"=>v.menu=Some(Menu::Listen),
                "effects-selected"=>v.fx_selection=vec![0,2],
                "settings-effects"=>v.settings_page=panels::SettingsPage::Effects,
                "settings-devices"=>v.settings_page=panels::SettingsPage::Devices,
                "settings-backups"=>v.settings_page=panels::SettingsPage::Backups,
                "settings-obs"=>v.settings_page=panels::SettingsPage::Obs,
                "settings-help"=>v.settings_page=panels::SettingsPage::Help,
                "settings-ducking"=>v.settings_page=panels::SettingsPage::Ducking,
                "effects" => {
                    for name in ["Noise Removal","Renegate","Compressor","De-Esser"] {
                        v.s.w.profile.channels[0].inserts.push(Fx::new(name.into()));
                    }
                },
                "effect-options"=>v.fx_selection=vec![2],
                "compact-horizontal"=>{v.compact_horizontal=true;v.compact_mix=Some(0);v.s.w.profile.compact=true;},
                "flow-trace"=>v.flow_trace=Some(mixer::Trace::Mix(1)),
                "flow-issues"=>v.flow_issues=true,
                "smart-switch"=>v.menu=Some(Menu::SmartSwitch),
                "route-options"=>v.menu=Some(Menu::Route(Route::Send(0,1),722,208)),
                "rename" => v.start_text(Field::Name(false,0),w,cx),
                "plugins" => v.s.plugins=vec!["Studio EQ.vst3".into(),"Example compressor.vst3".into()],
                "parameters" => {
                    v.s.w.profile.channels[0].inserts.push(Fx::new("Studio EQ.vst3".into()));
                    v.params=vec![serde_json::json!({"name":"Input gain","id":1,"readOnly":false,"default":0.5}),serde_json::json!({"name":"Dry / Wet","id":2,"readOnly":false,"default":0.75})];
                }
                "eq-controls" => {
                    v.s.w.profile.channels[0].inserts[4]=Fx::new("ElgatoEq.vst3".into());
                    v.params=vec![
                        serde_json::json!({"name":"Band 1 Filter Type","id":3,"steps":4,"readOnly":false,"current":0.0,"display":"highPass"}),
                        serde_json::json!({"name":"Band 1 Filter Frequency","id":1,"readOnly":false,"current":0.75,"display":"15005 Hz"}),
                        serde_json::json!({"name":"Band 1 Filter Bypass","id":4,"steps":1,"readOnly":false,"current":0.0,"choices":["Off","On"]}),
                    ];
                }
                "connect"|"review" => {
                    v.wizard.layout=Some(Layout::Stream);v.wizard.draft=Profile::new(Layout::Stream);v.wizard.review=name=="review";
                }
                "import" => v.preview=Some(Preview{profile:Some(v.s.p().clone()),bank:None,overlap:true,warnings:Vec::new(),wave:true}),
                "narrow-mixes"=>v.s.w.profile.add(true),
                _=>{}
            }
            v.obs_tick(cx);
            if name == "monitor" {
                v.menu = Some(Menu::Monitor)
            }
            if name == "narrow" {
                w.resize(size(px(830.), px(545.)))
            }
            w.refresh();
            cx.notify()
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(if name == "narrow" {
                150
            } else {
                18
            }))
            .await;
        cx.update_window(h.into(), |_, w, cx| w.draw(cx).clear(cx))?;
        if page == Page::Broadcast {
            // Overflow controls use the measured viewport from the first pass.
            cx.update_window(h.into(), |_, w, cx| w.draw(cx).clear(cx))?;
        }
        // The native Linux backend does not expose framebuffer readback.
        // Still exercise the window, layout and real input dispatch there.
        #[cfg(windows)]
        {
            let image = cx.update_window(h.into(), |_, w, _| w.render_to_image())??;
            image.save(dir.join(format!("{name}.png")))?;
            println!("Captured {name} ({} × {})", image.width(), image.height());
        }
        #[cfg(not(windows))]
        println!("Drew {name}");
        controls.insert(
            name,
            CONTROLS
                .with_borrow_mut(Option::take)
                .expect("capture in progress"),
        );
    }
    std::fs::write(
        dir.join("rendered-controls.json"),
        serde_json::to_vec_pretty(&controls)?,
    )?;
    Ok(())
}
async fn gestures(h: WindowHandle<Mixer>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    use gpui::{point, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
    h.update(cx, |v, w, cx| {
        v.navigate(Page::Mixer);
        v.broadcast = Default::default();
        v.board_ui = Default::default();
        v.s = sample();
        w.resize(size(px(1320.), px(808.)));
        cx.notify()
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(180))
        .await;
    let click = |x: f32, y: f32, end: f32, cx: &mut AsyncApp| -> anyhow::Result<()> {
        cx.update_window(h.into(), |_, w, cx| {
            let position = point(px(x), px(y));
            let button = MouseButton::Left;
            w.draw(cx).clear(cx);
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
            w.draw(cx).clear(cx);
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    button,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            w.draw(cx).clear(cx);
            let position = point(px(end), px(y));
            if x != end {
                w.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: Some(button),
                        modifiers: Default::default(),
                    }),
                    cx,
                );
            }
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button,
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                }),
                cx,
            );
        })?;
        Ok(())
    };
    let press = |key: &str, shift: bool, cx: &mut AsyncApp| -> anyhow::Result<()> {
        let keystroke = gpui::Keystroke {
            key: key.into(),
            modifiers: gpui::Modifiers {
                shift,
                ..Default::default()
            },
            ..Default::default()
        };
        cx.update_window(h.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
            w.dispatch_event(
                PlatformInput::KeyDown(gpui::KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            w.draw(cx).clear(cx);
            w.dispatch_event(PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
            w.draw(cx).clear(cx);
        })?;
        Ok(())
    };
    macro_rules! input {
        ($x:expr,$y:expr,$end:expr,$label:literal,$accept:expr) => {{
            click($x, $y, $end, cx)?;
            for _ in 0..100 {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                if h.update(cx, |v, _, _| v.busy.is_empty())? {
                    break;
                }
            }
            let (passed, error) = h.update(cx, |v, _, _| {
                let test: fn(&Mixer) -> bool = $accept;
                let passed = test(v);
                if !passed {
                    eprintln!("Panel {:?}, parameter overrides {:?}", v.panel, v.overrides);
                }
                (passed, v.error.clone())
            })?;
            anyhow::ensure!(passed && error.is_empty(), "{} failed: {}", $label, error);
            println!("Passed {}", $label);
        }};
    }
    use hardware::Control;
    input!(78., 96., 78., "select Wave:3 in sidebar", |v| v.panel
        == Some(Panel::Hardware));
    input!(388., 334., 388., "mute hardware mic", |v| v
        .hardware
        .preview()
        .0);
    input!(388., 334., 388., "unmute hardware mic", |v| !v
        .hardware
        .preview()
        .0);
    input!(388., 380., 388., "mute headphone jack", |v| v
        .hardware
        .preview()
        .1);
    input!(388., 380., 388., "unmute headphone jack", |v| !v
        .hardware
        .preview()
        .1);
    input!(1033., 472., 1033., "toggle Clipguard", |v| !v
        .hardware
        .preview()
        .2);
    input!(
        725.,
        334.,
        530.,
        "stage gain without changing device",
        |v| v.hardware.saved_level(Control::Input) == 0.55
    );
    input!(1015., 334., 1015., "apply simulated gain", |v| v
        .hardware
        .saved_level(Control::Input)
        < 0.42);
    input!(866., 380., 555., "stage headphone trim", |v| v
        .hardware
        .saved_level(Control::Headphones)
        == 0.8);
    input!(1015., 380., 1015., "apply simulated headphone level", |v| v
        .hardware
        .saved_level(Control::Headphones)
        < 0.5);
    input!(698., 426., 806., "stage direct monitoring mix", |v| v
        .hardware
        .saved_level(Control::Monitor)
        == 0.5);
    input!(
        1015.,
        426.,
        1015.,
        "apply simulated direct monitoring mix",
        |v| v.hardware.saved_level(Control::Monitor) > 0.6
    );
    input!(430., 225., 430., "hardware effects tab", |v| v
        .hardware
        .preview()
        .5);
    input!(1032., 313., 1032., "toggle hardware low cut", |v| v
        .hardware
        .preview()
        .3);
    input!(505., 226., 505., "hardware settings tab", |v| v
        .hardware
        .preview()
        .6);
    input!(898., 338., 898., "select headphones dial", |v| v
        .hardware
        .preview()
        .4
        == 2);
    input!(1008., 338., 1008., "select direct monitor dial", |v| v
        .hardware
        .preview()
        .4
        == 3);
    input!(814., 338., 814., "select gain dial", |v| v
        .hardware
        .preview()
        .4
        == 1);
    input!(322., 225., 322., "return to hardware levels", |v| !v
        .hardware
        .preview()
        .6);
    input!(1001., 273., 1001., "refresh simulated device", |v| v
        .hardware
        .preview()
        .2);
    input!(1052., 104., 1052., "close hardware details", |v| v
        .panel
        .is_none());
    input!(
        580.,
        207.,
        580.,
        "connect microphone to personal mix",
        |v| v.s.p().channels[0].sends[0].is_some()
    );
    input!(522., 207., 522., "mute route", |v| v.s.p().channels[0]
        .sends[0]
        .unwrap()
        .mute);
    input!(522., 207., 522., "unmute route", |v| !v.s.p().channels[0]
        .sends[0]
        .unwrap()
        .mute);
    // The click above focused this button. Each key press must act exactly once
    // and leave focus in place for the next one.
    for (key, muted) in [("space", true), ("enter", false)] {
        press(key, false, cx)?;
        let now = h.update(cx, |v, _, _| {
            v.s.p().channels[0].sends[0].is_some_and(|l| l.mute)
        })?;
        anyhow::ensure!(now == muted, "{key} did not toggle the route once");
    }
    println!("Passed toggle route from the keyboard");
    input!(612., 207., 574., "drag route fader", |v| (0.38..0.52)
        .contains(&v.s.p().channels[0].sends[0].unwrap().gain));
    input!(662., 207., 662., "disconnect route", |v| v.s.p().channels
        [0]
    .sends[0]
        .is_none());
    input!(1020., 74., 1020., "open monitor menu", |v| v.menu
        == Some(Menu::Monitor));
    input!(933., 249., 933., "choose output", |v| v
        .s
        .p()
        .monitor
        .as_ref()
        .is_some_and(|m| m.id == "out-Game"));
    input!(465., 206., 465., "open effect chain", |v| v.panel
        == Some(Panel::Channel(0, true)));
    input!(598., 308., 598., "toggle high-pass", |v| !v.s.p().channels
        [0]
    .effects
    .high_pass);
    input!(1005., 698., 1005., "dismiss effects", |v| v.panel.is_none());
    input!(349., 683., 349., "add channel while mixing", |v| v
        .s
        .status
        .running
        && v.s.p().channels.len() == 8
        && v.panel == Some(Panel::Channel(7, false)));
    input!(655., 585., 655., "review removal", |v| v.panel
        == Some(Panel::Remove(false, 7)));
    input!(640., 421., 640., "remove channel while mixing", |v| v
        .s
        .status
        .running
        && v.s.p().channels.len() == 7
        && v.panel.is_none());
    h.update(cx, |v, _, cx| {
        v.dismiss();
        cx.notify()
    })?;
    input!(90., 226., 90., "audio flow", |v| v.page == Page::Flow);
    input!(90., 267., 90., "soundboard", |v| v.page == Page::Board);
    input!(389., 286., 389., "open sound editor", |v| v
        .editing_pad()
        .is_some());
    input!(446., 255., 446., "loop sound", |v| v
        .editing_pad()
        .is_some_and(
            |c| c.settings.mode == hypewave::board::PlaybackMode::Loop
        ));
    input!(522., 255., 522., "restart sound", |v| v
        .editing_pad()
        .is_some_and(
            |c| c.settings.mode == hypewave::board::PlaybackMode::Restart
        ));
    input!(589., 255., 589., "overlap sound", |v| v
        .editing_pad()
        .is_some_and(
            |c| c.settings.mode == hypewave::board::PlaybackMode::Multi
        ));
    input!(366., 255., 366., "play stop sound", |v| v
        .editing_pad()
        .is_some_and(
            |c| c.settings.mode == hypewave::board::PlaybackMode::PlayStop
        ));
    input!(248., 130., 248., "cancel pad edit", |v| v
        .editing_pad()
        .is_none());
    input!(90., 306., 90., "guides", |v| v.page == Page::Guides);
    input!(90., 779., 90., "settings", |v| v.panel
        == Some(Panel::Settings));
    use panels::SettingsPage;
    input!(323., 215., 323., "audio device preferences", |v| v
        .settings_page
        == SettingsPage::Devices);
    input!(323., 255., 323., "plugin manager", |v| v.settings_page
        == SettingsPage::Effects);
    #[cfg(windows)]
    {
        input!(1033., 315., 1033., "request fixed VST3 scale", |v| v
            .s
            .w
            .fixed_editor_scale);
        input!(1033., 315., 1033., "restore automatic VST3 scaling", |v| !v
            .s
            .w
            .fixed_editor_scale);
    }
    let notify_y = if cfg!(windows) { 360. } else { 315. };
    input!(1033., notify_y, 1033., "enable plugin scan notices", |v| v
        .s
        .w
        .known_plugins
        .is_some());
    input!(1033., notify_y, 1033., "disable plugin scan notices", |v| v
        .s
        .w
        .known_plugins
        .is_none());
    input!(323., 296., 323., "ducking preferences", |v| v.settings_page
        == SettingsPage::Ducking);
    input!(323., 336., 323., "OBS setup", |v| v.settings_page
        == SettingsPage::Obs);
    input!(323., 378., 323., "backup list", |v| v.settings_page
        == SettingsPage::Backups);
    input!(323., 418., 323., "help", |v| v.settings_page
        == SettingsPage::Help);
    input!(323., 458., 323., "network audio preferences", |v| v
        .settings_page
        == SettingsPage::Network);
    h.update(cx, |v, _, cx| {
        v.peers.preview_active();
        cx.notify()
    })?;
    input!(485., 318., 485., "mute network send", |v| v
        .peers
        .path(true)
        .is_some_and(|p| p.muted));
    input!(485., 318., 485., "unmute network send", |v| v
        .peers
        .path(true)
        .is_some_and(|p| !p.muted));
    input!(484., 438., 484., "mute network receiver", |v| v
        .peers
        .path(false)
        .is_some_and(|p| p.muted));
    input!(624., 438., 624., "disconnect network receiver", |v| v
        .peers
        .path(false)
        .is_none()
        && v.peers.path(true).is_some());
    input!(588., 318., 588., "disconnect network sender", |v| v
        .peers
        .path(true)
        .is_none());
    input!(323., 500., 323., "Stream Deck profile export", |v| v
        .settings_page
        == SettingsPage::Deck);
    input!(880., 368., 880., "select Stream Deck Plus", |v| v
        .deck
        .preview()
        .0
        == 3);
    input!(1033., 501., 1033., "include personal mix sends", |v| v
        .deck
        .preview()
        .1
        == 2);
    input!(1033., 501., 1033., "remove personal mix sends", |v| v
        .deck
        .preview()
        .1
        == 1);
    input!(323., 540., 323., "update preferences", |v| v.settings_page
        == SettingsPage::Updates);
    h.update(cx, |v, _, cx| {
        v.panel = None;
        v.settings_page = SettingsPage::General;
        v.updates.preview();
        cx.notify();
    })?;
    input!(1192., 134., 1192., "review the update while mixing", |v| v
        .panel
        == Some(Panel::Settings)
        && v.settings_page == SettingsPage::Updates
        && v.s.status.running);
    input!(627., 305., 627., "skip this version", |v| v
        .s
        .w
        .updates
        .skipped
        .is_some());
    input!(1044., 454., 1044., "opt in to updates on quit", |v| v
        .s
        .w
        .updates
        .mode
        == updates::Mode::Automatic);
    input!(1044., 454., 1044., "ask before downloading", |v| v
        .s
        .w
        .updates
        .mode
        == updates::Mode::Ask);
    input!(1044., 406., 1044., "manual update checks", |v| v
        .s
        .w
        .updates
        .mode
        == updates::Mode::Manual);
    input!(1044., 406., 1044., "restore update prompts", |v| v
        .s
        .w
        .updates
        .mode
        == updates::Mode::Ask);
    h.update(cx, |v, _, _| {
        v.updates = Default::default();
        v.s.w.updates = Default::default();
    })?;
    input!(323., 172., 323., "general preferences", |v| v.settings_page
        == SettingsPage::General);
    input!(1007., 426., 1007., "switch to graphite", |v| v.s.w.graphite);
    input!(938., 426., 938., "switch to purple", |v| !v.s.w.graphite);
    #[cfg(windows)]
    {
        input!(
            1036.,
            469.,
            1036.,
            "simulate launch on login",
            |v| matches!(v.s.login, Some(Ok(true)))
        );
        input!(
            1036.,
            469.,
            1036.,
            "simulate disabling launch on login",
            |v| matches!(v.s.login, Some(Ok(false)))
        );
    }
    let launch_y = if cfg!(windows) { 514. } else { 469. };
    input!(1036., launch_y, 1036., "enable start minimized", |v| v
        .s
        .w
        .start_minimized);
    input!(1036., launch_y, 1036., "disable start minimized", |v| !v
        .s
        .w
        .start_minimized);
    input!(1052., 104., 1052., "close settings", |v| v.panel.is_none());
    h.update(cx, |v, _, cx| {
        v.navigate(Page::Mixer);
        for name in ["EQ", "Gate", "Compressor", "Limiter"] {
            v.s.w.profile.channels[0].inserts.push(Fx::new(name.into()));
        }
        cx.notify();
    })?;
    input!(465., 206., 465., "reopen channel effects", |v| v.panel
        == Some(Panel::Channel(0, true)));
    input!(709., 220., 709., "bypass insert", |v| v.s.p().channels[0]
        .inserts[0]
        .bypass);
    input!(709., 220., 709., "enable insert", |v| !v.s.p().channels[0]
        .inserts[0]
        .bypass);
    input!(1036., 327., 1036., "effect commands", |v| v.fx_selection
        == [2]);
    input!(819., 376., 819., "move effect up", |v| v.s.p().channels[0]
        .inserts[1]
        .name
        == "Compressor");
    input!(1036., 327., 1036., "select effect", |v| v.fx_selection
        == [2]);
    input!(693., 469., 693., "copy effect", |v| v
        .fx_clipboard
        .first()
        .is_some_and(|fx| fx.name == "Gate"));
    h.update(cx, |v, _, cx| {
        v.info.clear();
        cx.notify()
    })?;
    input!(1022., 184., 1022., "paste effect with unique name", |v| v
        .s
        .p()
        .channels[0]
        .inserts[4]
        .name
        == "Gate (2)");
    input!(1052., 104., 1052., "close rack", |v| v.panel.is_none());
    h.update(cx, |v, _, cx| {
        v.open(Panel::Ducking(6, 0));
        cx.notify()
    })?;
    input!(496., 239., 496., "duck music from mic", |v| v
        .s
        .p()
        .channels[6]
        .ducking[0]
        .as_ref()
        .is_some_and(
            |r| r.triggers == [v.s.p().channels[0].uid.clone()]
        ));
    input!(913., 54., 913., "close ducking", |v| v.panel.is_none());
    h.update(cx, |v, _, cx| {
        v.open(Panel::Parameters(0,0));
        v.params = vec![
            serde_json::json!({"name":"Filter type","id":1,"readOnly":false,"steps":4,"current":0.}),
            serde_json::json!({"name":"Bypass","id":2,"readOnly":false,"steps":1,"current":0.}),
        ];
        v.overrides.clear();
        cx.notify()
    })?;
    input!(581., 423., 736., "drag and snap plugin choice", |v| v
        .overrides
        .get(&1)
        == Some(&0.75));
    input!(775., 464., 775., "switch plugin bypass", |v| v
        .overrides
        .get(&2)
        == Some(&1.));
    input!(915., 423., 915., "reset one parameter", |v| !v
        .overrides
        .contains_key(&1)
        && v.overrides.len() == 1);
    input!(568., 530., 568., "clear parameter overrides", |v| v
        .overrides
        .is_empty());
    input!(685., 423., 685., "set effect parameter", |v| v
        .overrides
        .get(&1)
        == Some(&0.5));
    input!(849., 530., 849., "apply plugin controls", |v| v.panel
        == Some(Panel::Channel(0, true))
        && v.s.p().channels[0].inserts[0].parameters.get(&1)
            == Some(&0.5));
    h.update(cx, |v, _, cx| {
        v.navigate(Page::Mixer);
        v.preview_broadcast("stream-audio");
        v.broadcast = Default::default();
        v.error.clear();
        v.info.clear();
        cx.notify();
    })?;
    input!(74., 349., 74., "open Stream & record", |v| v.page
        == Page::Broadcast
        && v.broadcast.screen() == "apps");
    input!(358., 257., 358., "choose OBS Studio", |v| v
        .broadcast
        .screen()
        == "OBS Studio");
    input!(971., 375., 971., "recommend separate Twitch mixes", |v| v
        .broadcast
        .screen()
        == "Two cables");
    input!(255., 225., 255., "use one cable", |v| v.broadcast.screen()
        == "One cable");
    input!(439., 225., 439., "choose no cable", |v| v
        .broadcast
        .screen()
        == "No cable");
    input!(
        1220.,
        744.,
        1220.,
        "open direct capture guide without changing mixer",
        |v| v.broadcast.screen() == "connect" && v.s.p().mixes.len() == 4 && v.s.last.is_none()
    );
    input!(250., 744., 250., "return to audio", |v| v
        .broadcast
        .screen()
        == "No cable");
    input!(352., 225., 352., "switch back to two cables", |v| v
        .broadcast
        .screen()
        == "Two cables");
    input!(538., 225., 538., "open music channel picker", |v| v
        .broadcast
        .screen()
        == "pick");
    input!(326., 471., 326., "mark an additional music channel", |v| v
        .broadcast
        .extra_music()
        == 1);
    input!(326., 471., 326., "undo the extra music selection", |v| v
        .broadcast
        .extra_music()
        == 0);
    input!(1247., 744., 1247., "return from music selection", |v| v
        .broadcast
        .screen()
        == "Two cables");
    input!(864., 497., 864., "open replay channels", |v| v
        .broadcast
        .screen()
        == "pick");
    input!(355., 549., 355., "protect replay from music", |v| v
        .broadcast
        .edits()
        == 0);
    input!(355., 390., 355., "exclude voice chat from replay", |v| v
        .broadcast
        .edits()
        == 1);
    input!(
        1250.,
        744.,
        1250.,
        "review draft with channel changes",
        |v| v.broadcast.screen() == "Two cables"
    );
    input!(1209., 744., 1209., "preview routing before applying", |v| v
        .broadcast
        .screen()
        == "review"
        && v.s.p().mixes.len() == 4);
    input!(
        1209.,
        744.,
        1209.,
        "apply wizard routing and keep old mixer",
        |v| v.broadcast.screen() == "connect"
            && v.s.p().mixes.len() == 5
            && v.s.last.is_some()
            && v.s.p().channels[3].sends[4].is_none()
            && v.s.p().channels[6].sends[4].is_none()
    );
    input!(1060., 354., 1060., "show OBS setup options", |v| v
        .broadcast
        .showing_obs());
    input!(1060., 354., 1060., "hide OBS setup options", |v| !v
        .broadcast
        .showing_obs());
    input!(266., 414., 266., "check first connection step", |v| v
        .broadcast
        .checked()
        == 1);
    input!(266., 414., 266., "undo guide check", |v| v
        .broadcast
        .checked()
        == 0);
    input!(978., 744., 978., "page to remaining instructions", |v| v
        .broadcast
        .moved_down());
    input!(1205., 744., 1205., "open stereo mix test", |v| v
        .broadcast
        .screen()
        == "test");
    input!(907., 245., 907., "choose replay for test", |v| v
        .broadcast
        .selected_test()
        == 1);
    input!(1217., 744., 1217., "finish stream setup", |v| v
        .broadcast
        .screen()
        == "done");
    input!(1055., 744., 1055., "choose another app", |v| v
        .broadcast
        .screen()
        == "apps");
    input!(365., 237., 365., "resume saved connections", |v| v
        .broadcast
        .screen()
        == "connect"
        && v.s.p().mixes.len() == 5);
    h.update(cx, |v, _, cx| {
        v.preview_broadcast("stream-apps");
        cx.notify();
    })?;
    input!(1018., 261., 1018., "choose Meld Studio", |v| v
        .broadcast
        .screen()
        == "Meld Studio");
    input!(
        949.,
        383.,
        949.,
        "open Meld replay setup with no installed cables",
        |v| v.broadcast.screen() == "One cable"
    );
    input!(1203., 744., 1203., "offer temporary cable setup", |v| v
        .panel
        == Some(Panel::Cables)
        && v.count == 1);
    for back in [false, true] {
        for _ in 0..40 {
            press("tab", back, cx)?;
            let inside = h.update(cx, |v, w, cx| v.dialog_focus.contains_focused(w, cx))?;
            anyhow::ensure!(inside, "Tab left the open dialog");
        }
    }
    println!("Passed keep keyboard focus inside a dialog");
    press("escape", false, cx)?;
    let closed = h.update(cx, |v, w, _| v.panel.is_none() && v.focus.is_focused(w))?;
    anyhow::ensure!(closed, "Closing a dialog did not return keyboard focus");
    println!("Passed return keyboard focus to the page");
    Ok(())
}
