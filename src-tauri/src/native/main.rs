#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Native GPUI entry point. Engine, device and plugin work stay outside render.
mod agent;
mod backups;
mod broadcast;
#[path = "../control.rs"]
mod control;
mod detection;
mod diagnostics;
mod ducking;
mod editor;
mod effects;
mod guides;
mod hardware;
mod icons;
mod jobs;
mod meters;
mod mixer;
mod obs;
mod panels;
mod peers;
mod preferences;
mod profile;
mod sound_check;
mod storage;
mod stream_deck;
mod studio;
mod text;
mod updates;
mod usage;
#[cfg(feature = "visual-test")]
mod visual;
mod widgets;
use gpui::{
    div, prelude::*, px, rgba, size, Bounds, Context, Div, Entity, FocusHandle, FontWeight,
    MouseButton, SharedString, Stateful, TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use hypewave::{audio::Watch, plugins, Device};
use jobs::background;
use meters::{meter, Meter, Shape};
use profile::*;
use serde_json::Value;
use std::time::{Duration, Instant};
use storage::{BoardAction, Import, Preview};
use studio::{Edit, Studio};
use widgets::*;

const ID: &str = "app.hypewave.mixer";
fn main() {
    plugins::run_worker_if_requested();
    control::run_if_requested(ID);
    #[cfg(feature = "visual-test")]
    let images = std::env::args_os().skip(1).collect::<Vec<_>>();
    #[cfg(feature = "visual-test")]
    let qa = (images.len() == 2 && images[0] == "--visual-test")
        .then(|| std::path::PathBuf::from(&images[1]));
    #[cfg(not(feature = "visual-test"))]
    let qa: Option<std::path::PathBuf> = None;
    // Held until exit. A second copy would capture and play everything twice
    // and overwrite this one's settings.
    let Ok(_claim) = (if qa.is_some() {
        Ok(None)
    } else {
        storage::claim()
    }) else {
        rfd::MessageDialog::new()
            .set_title("HYPEWave")
            .set_description("HYPEWave is already running. Switch to its open window.")
            .show();
        return;
    };
    gpui_platform::application()
        .with_assets(icons::Icons)
        .run(move |cx| {
            text::bind(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let testing = qa.is_some();
            let viewport = cx
                .primary_display()
                .map(|d| d.bounds().size)
                .unwrap_or_else(|| size(px(1440.), px(920.)));
            let initial = if testing {
                size(px(1320.), px(808.))
            } else {
                size(
                    px(1320.).min(viewport.width - px(26.)),
                    px(808.).min(viewport.height - px(72.)),
                )
            };
            let bounds = Bounds::centered(None, initial, cx);
            let opening = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(830.), px(545.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("HYPEWave".into()),
                        appears_transparent: cfg!(any(windows, target_os = "macos")),
                        traffic_light_position: None,
                    }),
                    app_id: Some(ID.to_owned()),
                    show: !testing,
                    focus: !testing,
                    ..Default::default()
                },
                move |window, cx| cx.new(|cx| Mixer::new(window, cx, testing)),
            );
            #[cfg(feature = "visual-test")]
            if let Some(path) = qa {
                cx.spawn(async move |cx| {
                    let handle = opening.await?;
                    visual::run(handle, path, cx).await
                })
                .detach_and_log_err(cx);
                return;
            }
            opening.detach_and_log_err(cx);
            cx.activate(true);
        });
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Page {
    #[default]
    Mixer,
    Flow,
    Board,
    Guides,
    Broadcast,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Panel {
    Hardware,
    Channel(usize, bool),
    Mix(usize),
    Source(usize),
    Plugins(usize),
    Parameters(usize, usize),
    Ducking(usize, usize),
    Remove(bool, usize),
    NewSource,
    Settings,
    Log,
    Licenses,
    Reset,
    Auto,
    Cables,
    Files,
    Preview,
    Offer,
    Wizard,
    ConfirmPad(u32),
    DeleteBackup(usize),
}
#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Listen,
    Monitor,
    Route(Route, i32, i32),
    SmartSwitch,
}
#[derive(Clone, Copy)]
enum Field {
    Name(bool, usize),
    Rule(usize),
    Excluded,
    Effect(usize, usize),
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Slider {
    Board(panels::soundboard::EditParam),
    Level(Route),
    Device(usize, usize),
    Gate(usize),
    Bass(usize),
    Treble(usize),
    Parameter(u32),
    Hardware(hardware::Control),
}
struct Drag {
    vertical: bool,
    target: Slider,
    left: f32,
    width: f32,
}
#[derive(Default)]
struct Wizard {
    layout: Option<Layout>,
    draft: Profile,
    review: bool,
    app: usize,
}
/// The cables from last session. They connect while the mixer is in use.
#[derive(Default)]
enum LastCables {
    #[default]
    Settled,
    Connecting,
    Connected(Result<()>),
}
struct Mixer {
    s: Studio,
    body: Entity<meters::Body>,
    layer: Entity<meters::Layer>,
    meters: std::rc::Rc<meters::Meters>,
    page: Page,
    panel: Option<Panel>,
    menu: Option<Menu>,
    field: Option<(Field, Entity<text::TextInput>)>,
    focus: FocusHandle,
    dialog_focus: FocusHandle,
    dialog_open: bool,
    drag: Option<Drag>,
    busy: String,
    error: String,
    info: String,
    dirty: Option<Instant>,
    saving: bool,
    writer: storage::Writer,
    revision: u64,
    next_ping: Option<Instant>,
    share: bool,
    agent: agent::Agent,
    requests: async_channel::Sender<Value>,
    usb: String,
    installing: bool,
    /// Cables finished installing. The workspace learns of it once it is idle.
    installed: bool,
    last_cables: LastCables,
    restart: bool,
    count: usize,
    auto_scan: bool,
    watch: Option<Watch>,
    lookout: mixer::Lookout,
    output_retries: mixer::Retries,
    editing: Option<(usize, usize)>,
    /// The user was told once that closing now discards plugin window changes.
    close_warned: bool,
    fx_selection: Vec<usize>,
    fx_clipboard: Vec<Fx>,
    settings_page: panels::SettingsPage,
    updates: updates::Updater,
    blocked_only: bool,
    obs: obs::ObsUi,
    peers: peers::PeerUi,
    deck: stream_deck::Options,
    minimize_once: bool,
    /// The user has clicked in the window since it opened.
    used: bool,
    hardware: hardware::DevicePanel,
    backups: backups::Backups,
    backup_due: Option<Instant>,
    check: sound_check::Check,
    log: diagnostics::Log,
    scan_due: Instant,
    scan_error: String,
    preview: Option<Preview>,
    include_mixer: bool,
    trust_effects: bool,
    how: BoardAction,
    link: bool,
    params: Vec<Value>,
    overrides: hypewave::plugins::Overrides,
    tutorial: guides::Tutorial,
    broadcast: broadcast::Setup,
    wizard: Wizard,
    flow_trace: Option<mixer::Trace>,
    flow_issues: bool,
    compact_mix: Option<usize>,
    compact_horizontal: bool,
    board_ui: panels::soundboard::BoardUi,
    selected: usize,
}
impl Mixer {
    fn new(window: &mut Window, cx: &mut Context<Self>, testing: bool) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let (tx, rx) = async_channel::bounded(8);
        let mixer = cx.entity();
        let mut view = Self {
            s: Studio::default(),
            body: cx.new(|cx| meters::Body::new(&mixer, cx)),
            layer: cx.new(|_| meters::Layer::new(&mixer)),
            meters: Default::default(),
            page: Page::Mixer,
            panel: None,
            menu: None,
            field: None,
            focus,
            dialog_focus: cx.focus_handle(),
            dialog_open: false,
            drag: None,
            busy: String::new(),
            error: String::new(),
            info: String::new(),
            dirty: None,
            saving: false,
            writer: storage::Writer::default(),
            revision: 0,
            next_ping: None,
            share: true,
            agent: agent::Agent::default(),
            requests: tx,
            usb: String::new(),
            installing: false,
            installed: false,
            last_cables: Default::default(),
            restart: false,
            count: 1,
            auto_scan: false,
            watch: None,
            lookout: Default::default(),
            output_retries: Default::default(),
            editing: None,
            close_warned: false,
            fx_selection: vec![],
            fx_clipboard: vec![],
            settings_page: Default::default(),
            updates: Default::default(),
            blocked_only: false,
            obs: Default::default(),
            peers: Default::default(),
            deck: Default::default(),
            minimize_once: false,
            used: false,
            hardware: Default::default(),
            backups: Default::default(),
            backup_due: None,
            check: Default::default(),
            log: Default::default(),
            scan_due: Instant::now() + Duration::from_secs(5),
            scan_error: String::new(),
            preview: None,
            include_mixer: true,
            trust_effects: false,
            how: BoardAction::Keep,
            link: false,
            params: vec![],
            overrides: Default::default(),
            tutorial: guides::Tutorial::default(),
            broadcast: Default::default(),
            wizard: Wizard::default(),
            flow_trace: None,
            flow_issues: false,
            compact_mix: None,
            compact_horizontal: false,
            board_ui: Default::default(),
            selected: 0,
        };
        #[cfg(feature = "visual-test")]
        if testing {
            view.s = visual::sample();
            return view;
        }
        let _ = testing;
        cx.on_release(|view, _| {
            view.keep_board_volume();
            if view.dirty.is_some() || view.saving {
                view.persist_now()
            }
            view.s.shutdown();
            view.updates.close(view.s.dir.as_deref());
        })
        .detach();
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |v, cx| v.may_close(cx)).unwrap_or(true)
        });
        view.work(
            "Opening audio…",
            cx,
            |s| {
                // Watch first, so no change is missed while loading.
                let watch = Watch::start();
                *s = Studio::load(storage::data_dir()?);
                let previous = s.dir.as_deref().and_then(updates::previous);
                Ok((hypewave::wave::installed().is_some(), previous, watch))
            },
            |v, (wave, previous, watch), cx| {
                v.watch = watch;
                v.updates.start(&v.s.w.updates, previous);
                if v.s.w.agent {
                    v.enable_agent(true)
                }
                if wave && !v.s.w.wave_answered {
                    v.panel = Some(Panel::Offer)
                } else if !v.s.w.setup_done {
                    v.panel = Some(Panel::Wizard)
                }
                if v.s.w.cables > 0 {
                    v.restore_cables(cx)
                } else {
                    v.started()
                }
            },
        );
        cx.spawn(async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                if this.update(cx, |v, cx| v.request(msg, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let window = window.window_handle();
        cx.spawn(async move |this, cx| {
            let mut delay = 40;
            let mut shown = true;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let (active, visible) = window
                    .update(cx, |_, w, _| {
                        (
                            w.is_window_active() || w.is_window_hovered(),
                            w.is_visible(),
                        )
                    })
                    .unwrap_or((false, true));
                let Ok(activity) = this.update(cx, |v, cx| {
                    let activity = v.tick(cx);
                    // Status kept changing while nothing was presented.
                    if visible && !shown {
                        cx.notify()
                    }
                    activity
                }) else {
                    break;
                };
                shown = visible;
                // A minimized or hidden window presents no frames. Keep saves,
                // backups and scans going at a slow pace, short enough that
                // meters move again as soon as the window returns. Hotkeys
                // arrive on their own channel and do not wait for this loop.
                delay = if !visible {
                    250
                } else if !active {
                    140
                } else if activity {
                    33
                } else {
                    65
                }
            }
        })
        .detach();
        view
    }
    /// Everything from last session is back, or has said why it isn't.
    /// Minimize if wanted, unless the user is needed or already at work here.
    fn started(&mut self) {
        self.minimize_once = self.s.w.start_minimized
            && !self.used
            && self.panel.is_none()
            && self.s.warning.is_empty()
            && self.s.status.fault.is_none();
    }
    fn restore_cables(&mut self, cx: &mut Context<Self>) {
        self.last_cables = LastCables::Connecting;
        let s = self.s.clone();
        let connect = background(cx, move || s.restore_cables());
        cx.spawn(async move |this, cx| {
            let result = connect.await;
            let _ = this.update(cx, |v, _| v.last_cables = LastCables::Connected(result));
        })
        .detach()
    }
    fn enable_agent(&mut self, on: bool) {
        match self.agent.enable(on, self.requests.clone()) {
            Ok(()) => {
                self.s.w.agent = on;
                self.changed()
            }
            Err(e) => {
                self.s.w.agent = false;
                self.error = e
            }
        }
    }
    fn request(&mut self, msg: Value, cx: &mut Context<Self>) {
        let id = msg["id"].as_str().unwrap_or_default().to_string();
        let expires = msg["expires"].as_u64().unwrap_or(0);
        if !self.s.w.agent || expires <= agent::now() {
            self.agent
                .reply(id, Err("Agent access disabled or request expired.".into()));
            return;
        }
        if msg["order"]["action"] == "snapshot" {
            self.agent.reply(id, Ok(self.s.snapshot(&self.busy)));
            return;
        }
        // Playing a pad only queues it on the running mixer. It changes no
        // settings, so it needs no copy of the mixer state and no save, and an
        // open dialog need not block a Stream Deck key.
        if msg["order"]["action"] == "pad" {
            let result = serde_json::from_value(msg["order"].clone())
                .map_err(storage::error)
                .and_then(|order| self.s.order(order, expires));
            self.agent.reply(id, result);
            return;
        }
        if !self.busy.is_empty()
            || self.editing.is_some()
            || self.panel.is_some()
            || self.drag.is_some()
            || self.check.recording()
        {
            self.agent.reply(
                id,
                Err("Close dialogs and wait for the current mixer edit to finish.".into()),
            );
            return;
        }
        let order = match serde_json::from_value(msg["order"].clone()) {
            Ok(order) => order,
            Err(e) => {
                self.agent.reply(id, Err(storage::error(e)));
                return;
            }
        };
        let reads_only = matches!(order, control::Order::PluginParameters { .. });
        self.work(
            "Applying changes…",
            cx,
            move |s| Ok(s.order(order, expires)),
            move |v, result, _| {
                // Reading a plugin's parameters changes nothing to save.
                if result.is_ok() && !reads_only {
                    v.changed()
                }
                v.agent.reply(id, result)
            },
        );
    }
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        self.check_usage(cx);
        self.update_tick(cx);
        let change = self.s.poll();
        self.log.poll(&self.s.status);
        let moving = self.show_change(change, cx);
        if self
            .dirty
            .is_some_and(|time| time.elapsed() >= Duration::from_millis(220))
            && !self.saving
        {
            self.dirty = None;
            if let Some(dir) = self.s.dir.clone() {
                let data = self.s.w.clone();
                self.saving = true;
                let writer = self.writer.clone();
                self.revision += 1;
                let n = self.revision;
                let save = background(cx, move || writer.save(n, &data, &dir));
                cx.spawn(async move |this, cx| {
                    let result = save.await;
                    let _ = this.update(cx, |v, cx| {
                        v.saving = false;
                        if let Err(e) = result {
                            v.error = format!("Unable to save settings. {e}");
                            v.s.w.usage = Some(false);
                            v.s.w.usage_id = None;
                            // Keep the edit pending: retry shortly, and again on exit.
                            v.dirty
                                .get_or_insert(Instant::now() + Duration::from_secs(5));
                            cx.notify()
                        }
                    });
                })
                .detach()
            }
        }
        self.cables_tick(cx);
        self.devices_tick(cx);
        if self.s.p().auto.enabled
            && self.busy.is_empty()
            && !self.auto_scan
            && Instant::now() >= self.scan_due
        {
            self.auto_scan = true;
            let scan = background(cx, hypewave::apps::list);
            cx.spawn(async move |this, cx| {
                let result = scan.await;
                let _ = this.update(cx, |v, cx| {
                    v.auto_scan = false;
                    v.scan_due = Instant::now() + Duration::from_secs(5);
                    if !v.s.p().auto.enabled || !v.busy.is_empty() {
                        return;
                    }
                    let changed = match result {
                        Ok(apps) => {
                            let cleared = !v.scan_error.is_empty();
                            v.scan_error.clear();
                            let found = v.s.inventory.apps != apps;
                            if found {
                                v.s.inventory.apps = apps;
                                v.s.sync()
                            }
                            cleared || found
                        }
                        Err(e) => {
                            let changed = v.scan_error != e;
                            v.scan_error = e;
                            changed
                        }
                    };
                    if changed {
                        cx.notify()
                    }
                });
            })
            .detach()
        }
        self.board_tick(cx);
        if self.page == Page::Broadcast && self.broadcast.scroll_changed() {
            cx.notify();
        }
        self.obs_tick(cx);
        self.check_tick(cx);
        self.backup_tick(cx);
        let peers_changed = self.peers.tick();
        if peers_changed {
            cx.notify()
        }
        moving || peers_changed || self.drag.is_some()
    }
    /// A plugin returns its settings when its window closes. Ask once before
    /// discarding them. A second request always closes, even if a plugin hangs.
    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.editing.is_none() || std::mem::replace(&mut self.close_warned, true) {
            return true;
        }
        self.error =
            "Close the plugin window first to keep its changes, or close HYPEWave again to discard them."
                .into();
        cx.notify();
        false
    }
    /// Take in cables that were installed or connected in the background,
    /// between the user's edits.
    fn cables_tick(&mut self, cx: &mut Context<Self>) {
        if !self.accepts_devices() || self.drag.is_some() {
            return;
        }
        if std::mem::take(&mut self.installed) {
            self.s.w.finish_cables = true;
            self.s.w.cable_dismissed = false;
            self.changed();
            return self.refresh(cx);
        }
        match std::mem::take(&mut self.last_cables) {
            LastCables::Connected(result) => self.work(
                "Opening virtual cables…",
                cx,
                |s| {
                    s.open_cables(result);
                    Ok(())
                },
                |v, _, _| {
                    v.count_cables();
                    v.refresh_stream_choices();
                    v.started()
                },
            ),
            waiting => self.last_cables = waiting,
        }
    }
    fn connecting_cables(&self) -> bool {
        !matches!(self.last_cables, LastCables::Settled)
    }
    /// Offer the number of cables connected now, or a first one.
    fn count_cables(&mut self) {
        self.count = self.s.cables.as_ref().map_or(1, |c| c.count.max(1))
    }
    fn persist_now(&mut self) {
        if let Some(dir) = &self.s.dir {
            self.revision += 1;
            if let Err(e) = self.writer.save(self.revision, &self.s.w, dir) {
                self.error = e
            }
        }
    }
    fn changed(&mut self) {
        self.dirty = Some(Instant::now());
        self.backup_due = self.dirty;
    }
    /// Whether a job can start now. Tells the user what to finish first.
    fn accepts_work(&mut self) -> bool {
        if self.check.recording() {
            self.error = "Stop Sound Check before changing the audio configuration.".into();
        } else if self.editing.is_some() {
            self.error = "Close the plugin window before changing the audio configuration.".into();
        } else {
            return self.busy.is_empty();
        }
        false
    }
    fn work<T: Send + 'static>(
        &mut self,
        label: &str,
        cx: &mut Context<Self>,
        job: impl FnOnce(&mut Studio) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if !self.accepts_work() {
            cx.notify();
            return;
        }
        self.busy = label.into();
        self.drag = None;
        self.error.clear();
        self.info.clear();
        let mut data = self.s.clone();
        let worker = background(cx, move || job(&mut data).map(|value| (data, value)));
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |v, cx| {
                v.busy.clear();
                match result {
                    Ok((data, value)) => {
                        v.s = data;
                        v.selected = v.selected.min(v.s.p().channels.len() - 1);
                        done(v, value, cx);
                        v.show_new_plugins();
                    }
                    Err(e) => {
                        v.error = e;
                        v.s.poll();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn edit(&mut self, p: Profile, mode: Edit, cx: &mut Context<Self>) {
        self.work(
            "Updating mixer…",
            cx,
            move |s| s.apply(p, mode),
            |v, _, _| v.changed(),
        );
    }
    fn change_levels(&mut self) {
        if let Err(e) = self.s.levels() {
            self.error = e
        }
        self.changed()
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.work(
            "Refreshing…",
            cx,
            |s| {
                s.warning.clear();
                s.refresh();
                s.check_cables();
                Ok(())
            },
            |v, _, _| {
                v.scan_error.clear();
                v.refresh_stream_choices();
            },
        );
    }
    fn navigate(&mut self, page: Page) {
        self.check = Default::default();
        self.page = page;
        self.menu = None;
        self.panel = None;
        self.field = None;
        self.info.clear()
    }
    fn open(&mut self, p: Panel) {
        self.check = Default::default();
        self.fx_selection.clear();
        self.menu = None;
        self.field = None;
        self.drag = None;
        self.panel = Some(p);
        self.info.clear();
        if p == Panel::Cables {
            self.count_cables()
        }
    }
    fn dismiss(&mut self) {
        if self.field.take().is_some() || self.menu.take().is_some() {
            return;
        }
        self.check = Default::default();
        self.panel = match self.panel.take() {
            Some(Panel::Offer) => {
                self.s.w.wave_answered = true;
                self.changed();
                (!self.s.w.setup_done).then_some(Panel::Wizard)
            }
            Some(Panel::Wizard) => {
                self.s.w.setup_done = true;
                self.changed();
                None
            }
            Some(Panel::Plugins(i) | Panel::Parameters(i, _)) => Some(Panel::Channel(i, true)),
            Some(Panel::Source(_)) if self.page == Page::Broadcast => None,
            Some(Panel::Source(i) | Panel::Remove(false, i)) => Some(Panel::Channel(i, false)),
            Some(Panel::Remove(true, i)) => Some(Panel::Mix(i)),
            Some(Panel::Reset | Panel::DeleteBackup(_) | Panel::Log | Panel::Licenses) => {
                Some(Panel::Settings)
            }
            Some(Panel::Preview) => {
                self.preview = None;
                Some(Panel::Files)
            }
            _ => None,
        }
    }
    fn toast(&mut self, err: Result<()>) {
        if let Err(e) = err {
            self.error = e
        }
    }
    fn pad(&mut self, id: Option<u32>) {
        self.toast(self.s.play(id))
    }
    /// Step to the next control. While a dialog is open, skip the page that
    /// is still drawn behind it.
    fn move_focus(&self, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        let mut first = None;
        loop {
            if back {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
            let now = w.focused(cx);
            if self.panel.is_none() || self.dialog_focus.contains_focused(w, cx) || now == first {
                return;
            }
            first = first.or(now);
        }
    }
    /// Move focus with a dialog as it opens and closes, so a key press can't
    /// reach the button that opened it.
    fn follow_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let open = self.panel.is_some();
        if open != self.dialog_open {
            self.dialog_open = open;
            if self.field.is_none() {
                let target = if open {
                    &self.dialog_focus
                } else {
                    &self.focus
                };
                w.focus(target, cx)
            }
        }
    }
    fn keyboard(&mut self, e: &gpui::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if !self.busy.is_empty() {
            return;
        }
        let k = e.keystroke.key.as_str();
        if self.board_key(e, w, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k == "escape" {
            if self.page == Page::Broadcast
                && self.panel.is_none()
                && self.field.is_none()
                && self.menu.is_none()
            {
                self.broadcast_back();
            } else {
                self.dismiss();
            }
            w.focus(&self.focus, cx)
        } else if self.field.is_some() {
            if k == "enter" {
                self.commit_text(cx);
                w.focus(&self.focus, cx)
            }
        } else if k == "tab" {
            self.move_focus(e.keystroke.modifiers.shift, w, cx)
        } else if let Some(Panel::Channel(i, true)) = self.panel {
            if !e.is_held {
                self.effect_key(i, e, w, cx);
            }
        }
        cx.notify();
    }
}
#[cfg(test)]
mod tests;
