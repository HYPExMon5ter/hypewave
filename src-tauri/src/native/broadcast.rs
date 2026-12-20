//! Guided streaming and recording. A plan is a draft until an explicit review.
//! All hosts can be used manually, including when OBS control is disconnected.
use super::*;
mod catalog;
mod devices;
mod instructions;
mod routing;
#[cfg(test)]
mod tests;
mod view;
use catalog::{Goal, Host, Method, Role};
use devices::Pair;
pub(crate) use devices::{known_input, native_cable};
pub use routing::Saved;
use routing::{Plan, Proposal};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use tests::isolated_stream_fixture;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Stage {
    #[default]
    App,
    Task,
    Audio,
    Review,
    Guide,
    Test,
    Done,
}
impl Stage {
    fn index(self) -> usize {
        match self {
            Self::App => 0,
            Self::Task => 1,
            Self::Audio | Self::Review => 2,
            Self::Guide => 3,
            Self::Test | Self::Done => 4,
        }
    }
}

#[derive(Clone)]
enum Picker {
    Mix(usize),
    Channels(usize),
    Music,
    Cable(usize),
    Output(usize),
    Input(usize, Device),
}

#[derive(Default)]
pub struct Setup {
    stage: Stage,
    scroll: gpui::ScrollHandle,
    last_scroll: (gpui::Pixels, gpui::Pixels),
    plan: Plan,
    picker: Option<Picker>,
    review: Vec<String>,
    done: u32,
    copied: bool,
    test: usize,
    applied: bool,
    obs_tools: bool,
}

impl Setup {
    fn change(&mut self, stage: Stage) {
        self.reset_scroll();
        self.picker = None;
        self.stage = stage;
        self.copied = false;
    }

    fn reset_scroll(&mut self) {
        self.scroll = gpui::ScrollHandle::new();
        self.last_scroll = Default::default();
    }

    fn page_by(&self, delta: f32) {
        let height = f32::from(self.scroll.bounds().size.height);
        let from = f32::from(self.scroll.offset().y);
        let last = f32::from(self.scroll.max_offset().y);
        let next = (from - delta * (height - 36.).max(40.)).clamp(-last.max(0.), 0.);
        self.scroll.set_offset(gpui::point(px(0.), px(next)));
    }

    fn pick(&mut self, picker: Option<Picker>) {
        self.reset_scroll();
        self.picker = picker;
    }

    pub fn scroll_changed(&mut self) -> bool {
        let scroll = (self.scroll.offset().y, self.scroll.max_offset().y);
        if self.last_scroll == scroll {
            return false;
        }
        self.last_scroll = scroll;
        true
    }

    fn change_route(&mut self, plan: Plan) {
        self.plan = plan;
        self.done = 0;
        self.test = 0;
        self.applied = false;
        self.obs_tools = false;
        self.change(Stage::Audio);
    }
}

impl Mixer {
    fn channel_connected(&self, i: usize) -> bool {
        routing::channel_connected(&self.s, i)
    }
    pub fn open_broadcast(&mut self) {
        if self.panel == Some(Panel::Wizard) {
            self.s.w.setup_done = true;
            self.changed();
        }
        self.navigate(Page::Broadcast);
    }
    pub fn start_obs_setup(&mut self) {
        self.open_broadcast();
        if self.broadcast.plan.host != Host::Obs || self.broadcast.stage == Stage::App {
            self.choose_host(Host::Obs);
        }
    }

    pub fn preview_destination(&self, d: &Device) -> bool {
        available(&self.s.inventory, &d.id, true)
            && !devices::known_output(d)
            && !self
                .s
                .p()
                .mixes
                .iter()
                .any(|m| m.devices.iter().any(|o| o.id == d.id))
            && !self
                .broadcast
                .plan
                .choices
                .iter()
                .any(|c| c.pair.as_ref().is_some_and(|pair| pair.output.id == d.id))
    }

    pub fn reserved_for_stream(&self, d: &Device) -> bool {
        self.page == Page::Broadcast
            && self
                .broadcast
                .plan
                .choices
                .iter()
                .any(|c| c.pair.as_ref().is_some_and(|pair| pair.input.id == d.id))
    }

    fn stream_stage(&mut self, stage: Stage) {
        self.check = Default::default();
        self.broadcast.change(stage);
    }

    pub fn broadcast_back(&mut self) {
        if let Some(picker) = self.broadcast.picker.take() {
            self.broadcast.reset_scroll();
            self.broadcast.picker = match picker {
                Picker::Input(i, _) => Some(Picker::Output(i)),
                Picker::Output(i) => Some(Picker::Cable(i)),
                _ => None,
            };
            return;
        }
        self.stream_stage(match self.broadcast.stage {
            Stage::App => {
                self.navigate(Page::Mixer);
                return;
            }
            Stage::Task => Stage::App,
            Stage::Audio => Stage::Task,
            Stage::Review | Stage::Guide => Stage::Audio,
            Stage::Test => Stage::Guide,
            Stage::Done => Stage::Test,
        });
    }

    fn choose_host(&mut self, host: Host) {
        self.broadcast = Setup::default();
        self.broadcast.plan.host = host;
        self.stream_stage(Stage::Task);
    }

    fn choose_goal(&mut self, goal: Goal) {
        let host = self.broadcast.plan.host;
        if !host.supports(goal) {
            return;
        }
        let plan = Plan::recommended(host, goal, self.s.p(), &self.s.inventory);
        self.broadcast.change_route(plan)
    }

    fn choose_method(&mut self, method: Method) {
        let plan = &self.broadcast.plan;
        if plan.method == method {
            return;
        }
        if let Some(next) = plan.with_method(method, self.s.p(), &self.s.inventory) {
            self.broadcast.change_route(next);
        }
    }

    fn resume_stream(&mut self) {
        let Some(saved) = self.s.w.broadcast.as_ref() else {
            return;
        };
        if let Some(plan) = saved.restore(self.s.p(), &self.s.inventory) {
            self.broadcast.change_route(plan);
            if self
                .broadcast
                .plan
                .build(self.s.p(), &self.s.inventory)
                .is_ok_and(|p| p.changes.is_empty())
            {
                self.stream_stage(Stage::Guide);
            }
        } else {
            self.choose_host(saved.host);
            self.info = "Your mixer changed. Pick a goal to check the connections again.".into();
        }
    }

    pub fn refresh_stream_choices(&mut self) {
        if self.page != Page::Broadcast {
            return;
        }
        let p = self.s.p();
        let inv = &self.s.inventory;
        if self.broadcast.stage == Stage::Audio {
            for c in &mut self.broadcast.plan.choices {
                if c.pair.as_ref().is_some_and(|pair| {
                    !available(inv, &pair.output.id, true) || !available(inv, &pair.input.id, false)
                }) {
                    c.pair = None;
                }
            }
            self.broadcast.plan.suggest(p, inv);
        }
    }

    fn pick_mix(&mut self, slot: usize, index: Option<usize>) {
        let p = self.s.p();
        if index.is_some_and(|i| i >= p.mixes.len()) {
            return;
        }
        self.broadcast.plan.set_mix(slot, p, index);
        self.broadcast.plan.suggest(p, &self.s.inventory);
        self.broadcast.pick(None);
        self.broadcast.done = 0;
    }

    fn pick_pair(&mut self, slot: usize, pair: Pair) {
        if let Err(msg) = self
            .broadcast
            .plan
            .can_use(slot, &pair, self.s.p(), &self.s.inventory)
        {
            self.error = msg;
            return;
        }
        self.broadcast.plan.choices[slot].pair = Some(pair);
        self.broadcast.pick(None);
        self.broadcast.done = 0;
    }

    fn review_stream(&mut self, cx: &mut Cx) {
        match self.broadcast.plan.build(self.s.p(), &self.s.inventory) {
            Ok(proposal) if proposal.changes.is_empty() => {
                self.finish_stream(proposal.saved, false)
            }
            Ok(proposal) => {
                self.broadcast.review = proposal.changes;
                self.stream_stage(Stage::Review);
            }
            Err(message) => self.error = message,
        }
        cx.notify()
    }

    fn apply_stream(&mut self, cx: &mut Cx) {
        if self.broadcast.stage != Stage::Review {
            return;
        }
        let proposal = self.broadcast.plan.build(self.s.p(), &self.s.inventory);
        let Proposal {
            profile,
            saved,
            change,
            ..
        } = match proposal {
            Ok(p) if p.changes == self.broadcast.review => p,
            _ => {
                self.error = "The mixer changed. Review the connections again.".into();
                self.stream_stage(Stage::Audio);
                return;
            }
        };
        self.work(
            "Connecting your mixes…",
            cx,
            move |s| {
                let previous = s.p().clone();
                s.apply(profile, change)?;
                s.last = Some(previous);
                Ok(saved)
            },
            |v, saved, _| v.finish_stream(saved, true),
        )
    }

    fn finish_stream(&mut self, saved: Saved, applied: bool) {
        let Some(plan) = saved.restore(self.s.p(), &self.s.inventory) else {
            self.error = "Review the mixer again. A selected device or mix changed.".into();
            self.stream_stage(Stage::Audio);
            return;
        };
        self.broadcast.change_route(plan);
        self.broadcast.applied = applied;
        self.s.w.broadcast = Some(saved);
        self.s.w.setup_done = true;
        self.changed();
        self.stream_stage(Stage::Guide);
    }

    fn stream_copy(&mut self, cx: &mut Cx) {
        if !self.s.simulated {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                self.broadcast.plan.checklist(self.s.p()),
            ));
        }
        self.broadcast.copied = true;
    }
}
#[cfg(feature = "visual-test")]
impl Mixer {
    pub fn preview_broadcast(&mut self, name: &str) {
        self.broadcast = Setup::default();
        self.obs = Default::default();
        self.s = visual::sample();
        if name == "stream-apps" || name == "narrow-stream-apps" {
            return;
        }
        if name != "stream-empty" {
            for n in 1..=2 {
                self.s.inventory.inputs.push(device(
                    &format!("wasapi:input{n}"),
                    &format!("Microphone (HYPEWave Cable {n})"),
                ));
                self.s.inventory.outputs.push(device(
                    &format!("output{n}"),
                    &format!("Speakers (HYPEWave Cable {n})"),
                ));
            }
        }
        let (host, goal) = match name {
            "stream-sl" => (Host::Streamlabs, Goal::Different),
            "stream-meld" => (Host::Meld, Goal::Replay),
            "stream-xsplit" => (Host::Xsplit, Goal::Edit),
            "stream-vmix" => (Host::Vmix, Goal::Different),
            "stream-prism" => (Host::Prism, Goal::Both),
            "stream-other" => (Host::Other, Goal::Record),
            _ => (Host::Obs, Goal::Replay),
        };
        self.choose_host(host);
        if name == "stream-tasks" {
            return;
        }
        self.choose_goal(goal);
        match name {
            "stream-audio" | "stream-empty" | "narrow-stream-audio" => return,
            "stream-music" => {
                self.broadcast.picker = Some(Picker::Music);
                return;
            }
            "stream-choices" => {
                self.broadcast.picker = Some(Picker::Channels(1));
                return;
            }
            "stream-cables" => {
                self.broadcast.picker = Some(Picker::Cable(0));
                return;
            }
            _ => {}
        }
        let Proposal {
            profile,
            saved,
            changes,
            ..
        } = self
            .broadcast
            .plan
            .build(self.s.p(), &self.s.inventory)
            .unwrap();
        if name == "stream-review" {
            self.broadcast.review = changes;
            self.stream_stage(Stage::Review);
        } else {
            self.s.w.profile = profile;
            self.finish_stream(saved, true);
            if matches!(
                name,
                "stream-obs-tools"
                    | "stream-obs-add"
                    | "stream-obs-match"
                    | "narrow-stream-obs-add"
            ) {
                self.broadcast.obs_tools = true;
                let targets = self.broadcast.plan.obs_targets(self.s.p());
                if name != "stream-obs-tools" {
                    self.preview_obs_inputs(targets, name.ends_with("-add"))
                }
            }
            if name == "stream-test" || name == "narrow-stream-test" {
                self.stream_stage(Stage::Test);
            }
            if name == "stream-done" {
                self.stream_stage(Stage::Done);
            }
        }
    }
}
#[cfg(feature = "visual-test")]
impl Setup {
    pub fn screen(&self) -> &'static str {
        if self.picker.is_some() {
            return "pick";
        }
        match self.stage {
            Stage::App => "apps",
            Stage::Task => self.plan.host.name(),
            Stage::Audio => self.plan.method.label(),
            Stage::Review => "review",
            Stage::Guide => "connect",
            Stage::Test => "test",
            Stage::Done => "done",
        }
    }
    pub fn checked(&self) -> u32 {
        self.done.count_ones()
    }
    pub fn showing_obs(&self) -> bool {
        self.obs_tools
    }
    pub fn selected_test(&self) -> usize {
        self.test
    }
    pub fn edits(&self) -> usize {
        self.plan.choices.iter().map(|c| c.edits.len()).sum()
    }
    pub fn extra_music(&self) -> usize {
        self.plan.extra_music.len()
    }
    pub fn moved_down(&self) -> bool {
        self.scroll.offset().y < px(-1.)
    }
}
