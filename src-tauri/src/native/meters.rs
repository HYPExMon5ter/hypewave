//! Level meters, and the faders they move in. Levels change many times a second
//! while the rest of the window rarely does. So the window is kept as it was
//! last drawn, and only the meters are painted again on top of it.
use super::*;
use gpui::{canvas, fill, point, Bounds, Canvas, ContentMask, Pixels, StyleRefinement, WeakEntity};
use hypewave::dsp::Peaks;
use std::cell::{Cell, RefCell};

/// Where a level lies on its meter, from 0 to 1.
pub fn meter(amp: f32) -> f32 {
    ((60. + 20. * amp.max(0.00001).log10()) / 60.).clamp(0., 1.)
}

/// The level a meter shows.
#[derive(Clone, Copy, Debug)]
pub struct Meter {
    mix: bool,
    index: usize,
    gain: f32,
}
impl Meter {
    pub const SILENT: Self = Self {
        mix: false,
        index: 0,
        gain: 0.,
    };
    pub fn channel(index: usize) -> Self {
        Self {
            mix: false,
            index,
            gain: 1.,
        }
    }
    pub fn mix(index: usize) -> Self {
        Self {
            mix: true,
            index,
            gain: 1.,
        }
    }
    /// The level of a channel in a mix, after its send.
    pub fn send(index: usize, level: hypewave::dsp::Level) -> Self {
        Self {
            gain: if level.mute { 0. } else { level.gain },
            ..Self::channel(index)
        }
    }
    fn levels(self, peaks: &Peaks) -> [f32; 2] {
        let list = if self.mix {
            &peaks.mixes
        } else {
            &peaks.channels
        };
        let peak = list.get(self.index).copied().unwrap_or_default();
        peak.map(|amp| meter(amp * self.gain))
    }
}

/// What a meter looks like.
#[derive(Clone, Copy, Debug)]
pub enum Shape {
    /// A line along the edge of a mix.
    Line,
    /// Stereo bars on a fader, under its knob. Without levels, the fader is
    /// filled up to the knob instead.
    Fader {
        vertical: bool,
        position: f32,
        muted: bool,
    },
}
impl Shape {
    fn paint(self, area: Bounds<Pixels>, levels: Option<[f32; 2]>, w: &mut Window) {
        let (vertical, position, muted) = match self {
            Self::Line => {
                let mut filled = area;
                let [left, right] = levels.unwrap_or_default();
                filled.size.width *= left.max(right);
                w.paint_quad(fill(area, rgb(VOID)));
                return rounded(filled, MINT, w);
            }
            Self::Fader {
                vertical,
                position,
                muted,
            } => (vertical, position.clamp(0., 1.), muted),
        };
        const RAIL: f32 = 14.;
        let center = area.center();
        let length = if vertical {
            area.size.height
        } else {
            area.size.width
        };
        // `from` and `to` run along the rail, `side` and `thickness` across it.
        let part = |from: Pixels, to: Pixels, side: f32, thickness: f32| {
            let near = px(side - RAIL / 2.);
            let far = near + px(thickness);
            if vertical {
                Bounds::from_corners(
                    point(center.x + near, area.bottom() - to),
                    point(center.x + far, area.bottom() - from),
                )
            } else {
                Bounds::from_corners(
                    point(area.left() + from, center.y + near),
                    point(area.left() + to, center.y + far),
                )
            }
        };
        let (start, knob) = (px(0.), length * position);
        let rail = if muted { 0x654258 } else { 0x4b445c };
        rounded(part(start, length, 0., RAIL), rail, w);
        if let Some(levels) = levels {
            let color = if muted { 0x875264 } else { MINT };
            for (side, level) in [2., 8.].into_iter().zip(levels) {
                rounded(part(start, length * level, side, 4.), color, w);
            }
        } else {
            rounded(part(start, knob, 0., RAIL), 0x805cba, w);
        }
        // Full volume, or the middle.
        let mark = length * if levels.is_some() { 2. / 3. } else { 0.5 };
        let mark = part(mark, mark + px(1.), 2., RAIL - 4.);
        w.paint_quad(fill(mark, rgba(0xffffff55)));
        let (reach, side, thickness) = if vertical {
            (px(5.), -6., 26.)
        } else {
            (px(6.5), 0.5, 13.)
        };
        let color = if muted { 0x927591 } else { PURPLE };
        rounded(part(knob - reach, knob + reach, side, thickness), color, w);
    }
}
fn rounded(bounds: Bounds<Pixels>, color: u32, w: &mut Window) {
    let radius = bounds.size.width.min(bounds.size.height) / 2.;
    w.paint_quad(fill(bounds, rgb(color)).corner_radii(radius))
}

/// A meter where it was last laid out.
struct Strip {
    area: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    shape: Shape,
    meter: Meter,
}

/// The meters in the window as it was last drawn.
#[derive(Default)]
pub struct Meters {
    strips: RefCell<Vec<Strip>>,
    /// Nothing covers them, so the layer on top may paint them.
    uncovered: Cell<bool>,
}

/// Everything in the window but uncovered meters.
pub struct Body(WeakEntity<Mixer>);
impl Body {
    pub fn new(mixer: &Entity<Mixer>, cx: &mut Context<Self>) -> Self {
        cx.observe(mixer, |_, _, cx| cx.notify()).detach();
        Self(mixer.downgrade())
    }
}
impl Render for Body {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.0.update(cx, |v, cx| v.content(w, cx));
        div().size_full().children(content.ok())
    }
}

/// The meters that nothing covers, at their current levels.
pub struct Layer(WeakEntity<Mixer>);
impl Layer {
    pub fn new(mixer: &Entity<Mixer>) -> Self {
        Self(mixer.downgrade())
    }
}
impl Render for Layer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mixer = self.0.clone();
        let paint = move |_, (), w: &mut Window, cx: &mut gpui::App| {
            let Some(mixer) = mixer.upgrade() else {
                return;
            };
            let v = mixer.read(cx);
            for strip in v.meters.strips.borrow().iter() {
                let levels = strip.meter.levels(&v.s.status.peaks);
                w.with_content_mask(Some(strip.mask), |w| {
                    strip.shape.paint(strip.area, Some(levels), w)
                })
            }
        };
        canvas(|_, _, _| (), paint).absolute().size_full()
    }
}

impl Mixer {
    /// The body as last drawn, unless something in it changed, and the meters.
    pub(super) fn layers(&self, w: &Window) -> Div {
        let body = self.body.clone();
        // GPUI leaves a view it doesn't draw again out of the accessibility
        // tree, so a screen reader would lose it.
        let body = if w.is_a11y_active() {
            body.into_any_element()
        } else {
            body.cached(StyleRefinement::default().size_full())
                .into_any_element()
        };
        div().size_full().child(body).child(self.layer.clone())
    }
    /// The window is about to be drawn anew.
    pub(super) fn lay_out_meters(&self) {
        let covered = self.menu.is_some() || self.panel.is_some() || !self.busy.is_empty();
        self.meters.uncovered.set(!covered);
        self.meters.strips.borrow_mut().clear();
    }
    /// Show what moved or changed. Returns whether anything visible did.
    pub(super) fn show_change(&self, change: studio::Change, cx: &mut Cx) -> bool {
        let redraw = change.details
            || change.progress && self.page == Page::Board
            || change.levels && (!self.meters.uncovered.get() || self.page == Page::Broadcast);
        if redraw {
            cx.notify()
        } else if change.levels && !self.meters.strips.borrow().is_empty() {
            self.layer.update(cx, |_, cx| cx.notify())
        } else {
            return false;
        }
        true
    }
    /// An element for a fader or meter. `measure` receives its bounds.
    pub(super) fn meter(
        &self,
        shape: Shape,
        meter: Option<Meter>,
        measure: impl FnOnce(Bounds<Pixels>) + 'static,
    ) -> Canvas<()> {
        let now = meter.map(|m| m.levels(&self.s.status.peaks));
        let meters = self.meters.clone();
        canvas(
            |area, _, _| measure(area),
            move |area, (), w, _| match meter.filter(|_| meters.uncovered.get()) {
                Some(meter) => meters.strips.borrow_mut().push(Strip {
                    area,
                    mask: w.content_mask(),
                    shape,
                    meter,
                }),
                None => shape.paint(area, now, w),
            },
        )
        .absolute()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_meter_follows_its_own_bus_and_send() {
        let peaks = Peaks {
            channels: vec![[0.; 2], [1., 0.001]],
            mixes: vec![[0.1, 0.]],
        };
        assert_eq!(Meter::channel(1).levels(&peaks), [1., 0.]);
        assert_eq!(Meter::channel(9).levels(&peaks), [0.; 2]);
        assert_eq!(Meter::SILENT.levels(&peaks), [0.; 2]);
        let [left, right] = Meter::mix(0).levels(&peaks);
        assert!((left - 2. / 3.).abs() < 0.001 && right == 0.);
        let mut level = hypewave::dsp::Level {
            gain: 0.1,
            mute: false,
        };
        assert_eq!(Meter::send(1, level).levels(&peaks), [left, 0.]);
        level.mute = true;
        assert_eq!(Meter::send(1, level).levels(&peaks), [0.; 2]);
    }
}
