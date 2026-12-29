// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT
//! A rolling history graph: the shape behind a number.
//!
//! A reading answers "how much now"; the question underneath is usually "is this
//! normal", and a minute of history drawn in a card's width answers it. One
//! widget for every graph of the suite, so the same reading looks the same in
//! every program that draws it.
//!
//! Drawn only while mapped, from samples the caller already has: the graph never
//! reads anything or keeps a timer of its own.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{cairo, gdk, glib};

/// What the vertical axis spans.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scale {
    /// `0..=max`, fixed: a percentage, where autoscaling would make a quiet
    /// processor look as busy as a loaded one.
    Fixed(f64),
    /// `0..=` a round number above the busiest sample, which moves only when the
    /// samples leave it far behind: a rate, whose ceiling nobody knows.
    Auto,
}

/// How one series is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// The person's accent, line over a fading fill: the series that matters.
    Accent,
    /// The text color, a thinner dashed line: the series beside it.
    Quiet,
    /// A share of time, 0–100, hatched up from the baseline in the text
    /// color whatever the graph's scale: the time spent waiting under what
    /// was done.
    Waiting,
}

/// One line of the readout at the marked moment, for the caller to put into
/// words.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reading {
    /// The heading: the moment is this many samples before the newest.
    Ago(usize),
    /// What the series at this index of the graph's inks read there; `None`
    /// where it read nothing.
    Value(usize, Option<f64>),
}

/// The caller's words for each line of the readout.
type Words = Rc<dyn Fn(Reading) -> String>;

struct State {
    series: Vec<(Ink, Vec<Option<f64>>)>,
    capacity: usize,
    scale: Scale,
    ceiling: f64,
    /// The accent series in the text color: a graph beside the one the
    /// person chose.
    neutral: bool,
    /// The legend's keys, drawn in the graph's colors.
    keys: Vec<glib::WeakRef<gtk::DrawingArea>>,
    readout: Option<Words>,
    /// The slot the readout shows, counted from the left edge in samples.
    marker: Option<usize>,
    /// The accessible label while no marker shows.
    description: String,
}

/// One graph and its samples.
#[derive(Clone)]
pub struct HistoryChart {
    area: gtk::DrawingArea,
    state: Rc<RefCell<State>>,
}

impl HistoryChart {
    /// A graph of `inks.len()` series keeping `capacity` samples each, drawn
    /// `height` pixels tall.
    #[must_use]
    pub fn new(inks: &[Ink], capacity: usize, scale: Scale, height: i32) -> Self {
        let state = Rc::new(RefCell::new(State {
            series: inks.iter().map(|ink| (*ink, Vec::new())).collect(),
            capacity: capacity.max(2),
            scale,
            ceiling: match scale {
                Scale::Fixed(max) => max,
                Scale::Auto => 1.0,
            },
            neutral: false,
            keys: Vec::new(),
            readout: None,
            marker: None,
            description: String::new(),
        }));
        let area = gtk::DrawingArea::builder()
            .content_height(height)
            .hexpand(true)
            .css_classes(["big-history-chart"])
            .build();
        // An image with a description the caller keeps current: the figures in
        // words, which is what the shape says.
        area.set_accessible_role(gtk::AccessibleRole::Img);
        {
            let state = Rc::downgrade(&state);
            area.set_draw_func(move |area, context, width, height| {
                if let Some(state) = state.upgrade() {
                    // The accent the person chose, never a color written here.
                    let accent = adw::StyleManager::default().accent_color_rgba();
                    let size = (f64::from(width), f64::from(height));
                    draw(context, size, &state.borrow(), area.color(), accent);
                }
            });
        }
        Self { area, state }
    }

    /// The widget that draws the graph.
    #[must_use]
    pub fn widget(&self) -> &gtk::DrawingArea {
        &self.area
    }

    /// Add one sample per series; `None` is a gap (a reading that failed), never
    /// a zero.
    pub fn push(&self, values: &[Option<f64>]) {
        {
            let mut state = self.state.borrow_mut();
            let capacity = state.capacity;
            for ((_, samples), value) in state.series.iter_mut().zip(values) {
                samples.push(*value);
                let overflow = samples.len().saturating_sub(capacity);
                samples.drain(..overflow);
            }
            rescale(&mut state);
        }
        self.reread();
        self.redraw();
    }

    /// Break every series: nothing was read for a while, and the lines stop
    /// rather than join the readings either side.
    pub fn push_gap(&self) {
        let series = self.state.borrow().series.len();
        self.push(&vec![None; series]);
    }

    /// Replace every series at once: a graph built after its readings began
    /// opens full rather than empty.
    pub fn replace(&self, series: &[Vec<f64>]) {
        self.fill(series);
    }

    /// Replace every series with `series`, gaps included: a graph of slots
    /// of time, some of which nothing was read in.
    pub fn set_samples(&self, series: &[Vec<Option<f64>>]) {
        self.fill(series);
    }

    /// Each series' latest samples from `series`, as many as the graph holds.
    fn fill<T: Copy + Into<Option<f64>>>(&self, series: &[Vec<T>]) {
        {
            let mut state = self.state.borrow_mut();
            let capacity = state.capacity;
            for ((_, samples), values) in state.series.iter_mut().zip(series) {
                let skip = values.len().saturating_sub(capacity);
                *samples = values[skip..].iter().map(|&value| value.into()).collect();
            }
            rescale(&mut state);
        }
        self.reread();
        self.redraw();
    }

    /// Each series' samples, oldest first, `None` for a gap: what a table
    /// of the graph lists.
    #[must_use]
    pub fn samples(&self) -> Vec<Vec<Option<f64>>> {
        self.state
            .borrow()
            .series
            .iter()
            .map(|(_, samples)| samples.clone())
            .collect()
    }

    /// The value the top edge stands for, for a label beside the graph.
    #[must_use]
    pub fn ceiling(&self) -> f64 {
        self.state.borrow().ceiling
    }

    /// Draw the accent series in the text color, for a graph beside the one
    /// that matters, or in the accent again.
    pub fn set_neutral(&self, neutral: bool) {
        let changed = std::mem::replace(&mut self.state.borrow_mut().neutral, neutral) != neutral;
        if changed {
            self.redraw();
            for key in self
                .state
                .borrow()
                .keys
                .iter()
                .filter_map(glib::WeakRef::upgrade)
            {
                key.queue_draw();
            }
        }
    }

    /// A key for a legend beside the words of the series drawn in `ink`,
    /// which turns to the text color with the graph.
    #[must_use]
    pub fn key(&self, ink: Ink) -> gtk::DrawingArea {
        let state = Rc::downgrade(&self.state);
        let area = key_area(ink, move || {
            state.upgrade().is_some_and(|state| state.borrow().neutral)
        });
        self.state.borrow_mut().keys.push(area.downgrade());
        area
    }

    /// What a screen reader says for the graph; the readout at the marker
    /// takes its place while one shows.
    pub fn set_description(&self, text: &str) {
        let marked = {
            let mut state = self.state.borrow_mut();
            text.clone_into(&mut state.description);
            state.marker.is_some()
        };
        if !marked {
            self.area
                .update_property(&[gtk::accessible::Property::Label(text)]);
        }
    }

    /// Read the graph out at a moment: resting the pointer on it draws a line
    /// there, a dot on each series, and the tooltip card with `words` for
    /// each [`Reading`], the [`Reading::Ago`] heading first. The card stands
    /// at the pointer's column in a program that turned
    /// `big_gtk_kit::tooltip::set_follow_pointer` on. The readout owns the
    /// graph's tooltip.
    ///
    /// The graph also takes keyboard focus: Left and Right move the marker a
    /// sample, Home and End to the oldest and newest, and Escape or focus
    /// moving on takes it away. The accessible label carries the readout
    /// while the marker shows, and each move by key is announced.
    pub fn set_readout(&self, words: impl Fn(Reading) -> String + 'static) {
        let first = self
            .state
            .borrow_mut()
            .readout
            .replace(Rc::new(words))
            .is_none();
        if first {
            let state = Rc::downgrade(&self.state);
            let motion = gtk::EventControllerMotion::new();
            let hover = {
                let state = state.clone();
                move |motion: &gtk::EventControllerMotion, x: f64, _: f64| {
                    if let Some((area, state)) = served(motion, &state) {
                        let slot = slot_at(&state.borrow(), x, f64::from(area.width()));
                        mark(&area, &state, slot);
                    }
                }
            };
            motion.connect_enter(hover.clone());
            motion.connect_motion(hover);
            let weak = state.clone();
            motion.connect_leave(move |motion| unmark(motion, &weak));
            self.area.add_controller(motion);

            let keys = gtk::EventControllerKey::new();
            let weak = state.clone();
            keys.connect_key_pressed(move |keys, key, _, modifiers| {
                served(keys, &weak)
                    .is_some_and(|(area, state)| press(&area, &state, key, modifiers))
                    .into()
            });
            self.area.add_controller(keys);
            // A marker left behind would be read out again on return.
            let focus = gtk::EventControllerFocus::new();
            focus.connect_leave(move |focus| unmark(focus, &state));
            self.area.add_controller(focus);
            self.area.set_focusable(true);
            crate::css::install(FOCUS_CSS, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION - 1);
        }
        say(&self.area, &self.state);
    }

    /// Keep the marker on the samples after they changed, and its words
    /// current: the pointer still rests where it was.
    fn reread(&self) {
        let was_marked = {
            let mut state = self.state.borrow_mut();
            let was_marked = state.marker.is_some();
            state.marker = state.marker.and_then(|slot| nearest(&state, slot));
            was_marked
        };
        // A marker the new samples dropped takes its words with it.
        if was_marked {
            say(&self.area, &self.state);
        }
    }

    fn redraw(&self) {
        if self.area.is_mapped() {
            self.area.queue_draw();
        }
    }
}

/// The theme's focus ring, which it draws only on its own controls; inside the
/// graph's edge, which a card's rounded corners would cut.
const FOCUS_CSS: &str = "
.big-history-chart:focus-visible {
    outline: 2px solid color-mix(in srgb, var(--accent-color) 50%, transparent);
    outline-offset: -2px;
}
@media (prefers-contrast: more) {
    .big-history-chart:focus-visible {
        outline-color: color-mix(in srgb, var(--accent-color) 80%, transparent);
    }
}
";

/// The graph `controller` serves and its state, while both live.
fn served(
    controller: &impl IsA<gtk::EventController>,
    state: &Weak<RefCell<State>>,
) -> Option<(gtk::DrawingArea, Rc<RefCell<State>>)> {
    Some((controller.widget().and_downcast()?, state.upgrade()?))
}

/// Take the marker off the graph `controller` serves.
fn unmark(controller: &impl IsA<gtk::EventController>, state: &Weak<RefCell<State>>) {
    if let Some((area, state)) = served(controller, state) {
        mark(&area, &state, None);
    }
}

/// Move the marker as `key` asks and announce where it landed; false for a
/// key the graph leaves to others.
fn press(
    area: &gtk::DrawingArea,
    state: &RefCell<State>,
    key: gdk::Key,
    modifiers: gdk::ModifierType,
) -> bool {
    let chords = gdk::ModifierType::SHIFT_MASK
        | gdk::ModifierType::CONTROL_MASK
        | gdk::ModifierType::ALT_MASK
        | gdk::ModifierType::SUPER_MASK;
    if modifiers.intersects(chords) {
        return false;
    }
    if key == gdk::Key::Escape {
        // Escape with nothing marked still reaches the window: it may close.
        let marked = state.borrow().marker.is_some();
        mark(area, state, None);
        return marked;
    }
    let Some(slot) = keyed(&state.borrow(), key) else {
        return false;
    };
    if let Some(words) = mark(area, state, Some(slot)) {
        crate::feedback::announce::announce(
            area,
            &words,
            gtk::AccessibleAnnouncementPriority::Medium,
        );
    }
    true
}

/// Where `key` moves the marker, from the newest sample when none shows;
/// `None` for another key or a graph without samples.
fn keyed(state: &State, key: gdk::Key) -> Option<usize> {
    let newest = state.capacity - 1;
    let slot = match key {
        gdk::Key::Home | gdk::Key::KP_Home => 0,
        gdk::Key::End | gdk::Key::KP_End => newest,
        gdk::Key::Left | gdk::Key::KP_Left => {
            state.marker.map_or(newest, |slot| slot.saturating_sub(1))
        }
        gdk::Key::Right | gdk::Key::KP_Right => state.marker.map_or(newest, |slot| slot + 1),
        _ => return None,
    };
    nearest(state, slot)
}

/// The sample slot nearest to `x` on a graph `width` wide, or `None` when
/// there is no sample.
fn slot_at(state: &State, x: f64, width: f64) -> Option<usize> {
    if width <= 0.0 {
        return None;
    }
    let step = width / (state.capacity - 1) as f64;
    // Saturating: left of the graph is slot 0, a NaN too.
    nearest(state, (x / step).round().max(0.0) as usize)
}

/// The slot with a sample nearest to `slot`: series are right-aligned, so
/// the slots left of the longest series hold nothing.
fn nearest(state: &State, slot: usize) -> Option<usize> {
    let longest = state
        .series
        .iter()
        .map(|(_, samples)| samples.len())
        .max()?;
    let newest = state.capacity - 1;
    let oldest = state.capacity.checked_sub(longest)?;
    (longest > 0).then(|| slot.clamp(oldest, newest))
}

/// A series' sample at `slot`.
fn value_at(samples: &[Option<f64>], capacity: usize, slot: usize) -> Option<f64> {
    let first = capacity.saturating_sub(samples.len());
    slot.checked_sub(first)
        .and_then(|index| samples.get(index).copied().flatten())
}

/// The readout at `slot`: its moment, then each series' value.
fn readings(state: &State, slot: usize) -> Vec<Reading> {
    let mut readings = vec![Reading::Ago(state.capacity - 1 - slot)];
    for (index, (_, samples)) in state.series.iter().enumerate() {
        readings.push(Reading::Value(
            index,
            value_at(samples, state.capacity, slot),
        ));
    }
    readings
}

/// The tooltip card's markup for the readout's `lines`: the first one as
/// its heading.
fn card_markup(lines: &[String]) -> String {
    let mut markup = String::new();
    for (index, line) in lines.iter().enumerate() {
        let line = glib::markup_escape_text(line);
        if index == 0 {
            markup.push_str(&format!("<b>{line}</b>"));
        } else {
            markup.push('\n');
            markup.push_str(&line);
        }
    }
    markup
}

/// Put the marker at `slot`, or take it away, and show what it reads: the
/// readout's words when the marker moved to a sample.
fn mark(area: &gtk::DrawingArea, state: &RefCell<State>, slot: Option<usize>) -> Option<String> {
    if std::mem::replace(&mut state.borrow_mut().marker, slot) == slot {
        return None;
    }
    area.queue_draw();
    say(area, state)
}

/// Show the readout at the marker as `area`'s tooltip and accessible label,
/// or at rest no tooltip and the description; the readout's words, if any.
fn say(area: &gtk::DrawingArea, state: &RefCell<State>) -> Option<String> {
    let (words, readings, description) = {
        let state = state.borrow();
        let readings = state.marker.map(|slot| readings(&state, slot));
        (state.readout.clone(), readings, state.description.clone())
    };
    // Called with no borrow held: the caller's words may ask the graph.
    let lines: Option<Vec<String>> = words
        .zip(readings)
        .map(|(words, readings)| readings.into_iter().map(|reading| words(reading)).collect());
    area.set_tooltip_markup(lines.as_deref().map(card_markup).as_deref());
    let spoken = lines.map(|lines| lines.join("\n"));
    area.update_property(&[gtk::accessible::Property::Label(
        spoken.as_deref().unwrap_or(&description),
    )]);
    spoken
}

/// Keep an automatic ceiling round, and still: it grows at once when a sample
/// passes it and shrinks only when everything fits in a quarter of it, so the
/// graph does not jump with every reading.
fn rescale(state: &mut State) {
    let Scale::Auto = state.scale else { return };
    let busiest = state
        .series
        .iter()
        .filter(|(ink, _)| *ink != Ink::Waiting)
        .flat_map(|(_, samples)| samples.iter().flatten())
        .copied()
        .fold(0.0_f64, f64::max);
    if busiest > state.ceiling || busiest < state.ceiling / 4.0 {
        state.ceiling = round_ceiling(busiest);
    }
}

/// The smallest 1, 2 or 5 times a power of ten of a binary unit (B, KiB, MiB
/// ...) above `value` (at least 1): the rate labels print binary units, so
/// the ceiling reads as a whole number of the unit it is labeled in.
#[must_use]
pub fn round_ceiling(value: f64) -> f64 {
    if !value.is_finite() || value <= 1.0 {
        return 1.0;
    }
    let unit = 1024_f64.powf((value.log2() / 10.0).floor());
    [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1024.0]
        .into_iter()
        .map(|step| step * unit)
        .find(|candidate| *candidate >= value)
        .unwrap_or(1024.0 * unit)
}

/// Draw `state` at `size` in the text color `ink` and the person's `accent`.
fn draw(
    context: &cairo::Context,
    (width, height): (f64, f64),
    state: &State,
    ink: gdk::RGBA,
    accent: gdk::RGBA,
) {
    let accent = if state.neutral {
        neutral_ink(ink)
    } else {
        accent
    };
    // The baseline is always there, so an empty graph reads as "nothing yet"
    // rather than as a card that failed to load.
    set(context, ink, 0.16);
    context.set_line_width(1.0);
    context.move_to(0.0, height - 0.5);
    context.line_to(width, height - 0.5);
    let _ = context.stroke();
    // Faint rules at a quarter, half and three quarters, on pixel rows: where
    // a value sits on the scale, without a figure.
    set(context, ink, 0.08);
    for fraction in [0.25, 0.5, 0.75] {
        let y = (height * fraction).floor() + 0.5;
        context.move_to(0.0, y);
        context.line_to(width, y);
    }
    let _ = context.stroke();

    // Each series as the points of its unbroken stretches, the waiting first:
    // it goes under the lines it explains.
    let mut traced: Vec<(Ink, Vec<Vec<(f64, f64)>>)> = state
        .series
        .iter()
        .map(|(series_ink, samples)| {
            // Right-aligned: the newest sample is always at the right edge.
            let first = state.capacity.saturating_sub(samples.len());
            let stretches = runs(samples)
                .into_iter()
                .filter(|run| run.len() >= 2)
                .map(|run| {
                    run.iter()
                        .map(|(index, value)| {
                            spot(state, *series_ink, first + index, *value, (width, height))
                        })
                        .collect()
                })
                .collect();
            (*series_ink, stretches)
        })
        .collect();
    traced.sort_by_key(|(series_ink, _)| *series_ink != Ink::Waiting);
    let (waiting, lines) =
        traced.split_at(traced.partition_point(|(series_ink, _)| *series_ink == Ink::Waiting));
    for points in waiting.iter().flat_map(|(_, stretches)| stretches) {
        trace(context, points);
        hatch_under(context, points, (width, height), ink);
    }
    if !waiting.is_empty() {
        // A gap along every line cut out of the hatching, drawn in the same
        // text color, which would otherwise swallow a quiet line; all of them
        // first, so no gap crosses a line already drawn.
        for (series_ink, stretches) in lines {
            for points in stretches {
                let _ = context.save();
                context.set_operator(cairo::Operator::Clear);
                pen(context, *series_ink, ink, accent);
                context.set_line_width(context.line_width() + 2.0);
                context.set_dash(&[], 0.0);
                trace(context, points);
                let _ = context.stroke();
                let _ = context.restore();
            }
        }
    }
    for (series_ink, stretches) in lines {
        for points in stretches {
            trace(context, points);
            // The accent fills under its line.
            if *series_ink == Ink::Accent {
                let path = context.copy_path();
                if let (Ok(path), Some(&(first_x, _)), Some(&(last_x, _))) =
                    (path, points.first(), points.last())
                {
                    context.line_to(last_x, height);
                    context.line_to(first_x, height);
                    context.close_path();
                    let fade = cairo::LinearGradient::new(0.0, 0.0, 0.0, height);
                    fade.add_color_stop_rgba(
                        0.0,
                        f64::from(accent.red()),
                        f64::from(accent.green()),
                        f64::from(accent.blue()),
                        0.28,
                    );
                    fade.add_color_stop_rgba(
                        1.0,
                        f64::from(accent.red()),
                        f64::from(accent.green()),
                        f64::from(accent.blue()),
                        0.02,
                    );
                    let _ = context.set_source(&fade);
                    let _ = context.fill();
                    context.append_path(&path);
                }
            }
            pen(context, *series_ink, ink, accent);
            let _ = context.stroke();
        }
    }
    context.set_dash(&[], 0.0);
    let Some(slot) = state.marker else {
        // The newest reading of the series that matters, marked where it ends.
        for (series_ink, samples) in &state.series {
            if *series_ink == Ink::Accent
                && let Some(Some(value)) = samples.last()
            {
                let end = spot(
                    state,
                    Ink::Accent,
                    state.capacity - 1,
                    *value,
                    (width, height),
                );
                ring(context, end, (width, height), accent);
            }
        }
        return;
    };
    // The marked moment: a line on its pixel column, a dot on each series.
    let x = spot(state, Ink::Accent, slot, 0.0, (width, height)).0;
    let x = (x.floor() + 0.5).clamp(0.5, (width - 0.5).max(0.5));
    set(context, ink, 0.4);
    context.set_line_width(1.0);
    context.move_to(x, 0.0);
    context.line_to(x, height);
    let _ = context.stroke();
    for (series_ink, samples) in &state.series {
        let Some(value) = value_at(samples, state.capacity, slot) else {
            continue;
        };
        let y = spot(state, *series_ink, slot, value, (width, height)).1;
        if *series_ink == Ink::Accent {
            ring(context, (x, y), (width, height), accent);
        } else {
            const DOT: f64 = 2.5;
            let y = y.clamp(DOT, (height - DOT).max(DOT));
            context.arc(x, y, DOT, 0.0, std::f64::consts::TAU);
            set(context, ink, 0.6);
            let _ = context.fill();
        }
    }
}

/// Where `value` of a series drawn in `series` sits at `slot`, counted from
/// the left edge in samples.
fn spot(
    state: &State,
    series: Ink,
    slot: usize,
    value: f64,
    (width, height): (f64, f64),
) -> (f64, f64) {
    let ceiling = if series == Ink::Waiting {
        100.0
    } else {
        state.ceiling
    };
    let step = width / (state.capacity - 1) as f64;
    (
        slot as f64 * step,
        height - (value / ceiling).clamp(0.0, 1.0) * (height - 2.0) - 1.0,
    )
}

/// A ring at `center` cut out of what is drawn under it, in `accent`, moved
/// inside the edges so it shows whole.
fn ring(
    context: &cairo::Context,
    center: (f64, f64),
    (width, height): (f64, f64),
    accent: gdk::RGBA,
) {
    const RADIUS: f64 = 3.5;
    const LINE: f64 = 1.5;
    let reach = RADIUS + LINE / 2.0;
    let x = center.0.clamp(reach, (width - reach).max(reach));
    let y = center.1.clamp(reach, (height - reach).max(reach));
    context.new_sub_path();
    context.arc(x, y, RADIUS, 0.0, std::f64::consts::TAU);
    // Cleared rather than painted: the card under the graph shows through, in
    // whatever color the theme gives it.
    let _ = context.save();
    context.set_operator(cairo::Operator::Clear);
    let _ = context.fill_preserve();
    let _ = context.restore();
    set(context, accent, 1.0);
    context.set_line_width(LINE);
    context.set_dash(&[], 0.0);
    let _ = context.stroke();
}

/// The unbroken stretches of a series, with each sample's position.
fn runs(samples: &[Option<f64>]) -> Vec<Vec<(usize, f64)>> {
    let mut runs = vec![Vec::new()];
    for (index, sample) in samples.iter().enumerate() {
        match sample {
            Some(value) => runs.last_mut().map_or((), |run| run.push((index, *value))),
            None => runs.push(Vec::new()),
        }
    }
    runs
}

/// A smooth line through `points`: quadratic curves between the midpoints,
/// which never rise above the highest sample the way a spline can.
fn trace(context: &cairo::Context, points: &[(f64, f64)]) {
    let Some(&(x, y)) = points.first() else {
        return;
    };
    context.move_to(x, y);
    for pair in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (cx, cy) = context.current_point().unwrap_or((x0, y0));
        // Quadratic as cubic: control points two thirds of the way to (x0, y0).
        context.curve_to(
            cx + 2.0 / 3.0 * (x0 - cx),
            cy + 2.0 / 3.0 * (y0 - cy),
            mx + 2.0 / 3.0 * (x0 - mx),
            my + 2.0 / 3.0 * (y0 - my),
            mx,
            my,
        );
    }
    if let Some(&(x, y)) = points.last() {
        context.line_to(x, y);
    }
}

/// Hatch the area between the traced line through `points` and the
/// baseline, then stroke the line thin: the hatching's slant tells it from
/// the fills of the other series without color.
fn hatch_under(
    context: &cairo::Context,
    points: &[(f64, f64)],
    (width, height): (f64, f64),
    ink: gdk::RGBA,
) {
    let (Ok(line), Some(&(first_x, _)), Some(&(last_x, _))) =
        (context.copy_path(), points.first(), points.last())
    else {
        context.new_path();
        return;
    };
    context.line_to(last_x, height);
    context.line_to(first_x, height);
    context.close_path();
    let _ = context.save();
    context.clip();
    hatch(context, (width, height), ink);
    let _ = context.restore();
    context.append_path(&line);
    pen(context, Ink::Waiting, ink, ink);
    let _ = context.stroke();
}

/// The strength of the waiting's hatching and edge, of the text color's.
const WAITING_INK: f64 = 0.8;

/// Lines slanting up to the right, 4 pixels apart, over the whole area.
fn hatch(context: &cairo::Context, (width, height): (f64, f64), ink: gdk::RGBA) {
    const HATCH: f64 = 4.0;
    // A slanted line covers no pixel whole: at this strength it still keeps
    // 3:1 on a light card.
    set(context, ink, WAITING_INK);
    context.set_line_width(1.0);
    context.set_dash(&[], 0.0);
    let mut x = -height;
    while x < width {
        context.move_to(x, height);
        context.line_to(x + height, 0.0);
        x += HATCH;
    }
    let _ = context.stroke();
}

/// The line `series` is drawn with, in `ink` (the text color) or `accent`.
fn pen(context: &cairo::Context, series: Ink, ink: gdk::RGBA, accent: gdk::RGBA) {
    match series {
        Ink::Waiting => {
            set(context, ink, WAITING_INK);
            context.set_line_width(1.0);
            context.set_dash(&[], 0.0);
        }
        Ink::Accent => {
            set(context, accent, 1.0);
            context.set_line_width(1.5);
            context.set_dash(&[], 0.0);
        }
        Ink::Quiet => {
            set(context, ink, 0.6);
            context.set_line_width(1.25);
            context.set_dash(&[3.0, 2.0], 0.0);
        }
    }
}

/// A short stretch of `ink`'s line, or a hatched patch for the waiting, for
/// a legend beside the words of its series.
#[must_use]
pub fn key(ink: Ink) -> gtk::DrawingArea {
    key_area(ink, || false)
}

/// [`key`], in the text color while `neutral` says so.
fn key_area(ink: Ink, neutral: impl Fn() -> bool + 'static) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(16)
        .content_height(8)
        .valign(gtk::Align::Center)
        .build();
    area.set_accessible_role(gtk::AccessibleRole::Presentation);
    area.set_draw_func(move |area, context, width, height| {
        if ink == Ink::Waiting {
            hatch(context, (f64::from(width), f64::from(height)), area.color());
            return;
        }
        // On a pixel row's center, so the thin line covers one row whole
        // rather than two at half strength.
        let middle = (f64::from(height) / 2.0).floor() + 0.5;
        context.move_to(0.0, middle);
        context.line_to(f64::from(width), middle);
        let text = area.color();
        let accent = if neutral() {
            neutral_ink(text)
        } else {
            adw::StyleManager::default().accent_color_rgba()
        };
        pen(context, ink, text, accent);
        let _ = context.stroke();
    });
    area
}

/// The accent series' color in a neutral graph: over half the text's
/// strength, so the line keeps 3:1 on the window.
fn neutral_ink(ink: gdk::RGBA) -> gdk::RGBA {
    gdk::RGBA::new(ink.red(), ink.green(), ink.blue(), ink.alpha() * 0.55)
}

fn set(context: &cairo::Context, color: gdk::RGBA, alpha: f64) {
    context.set_source_rgba(
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        f64::from(color.alpha()) * alpha,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: f64 = 1024.0 * 1024.0;

    #[test]
    fn ceilings_are_round_in_binary_units() {
        assert_eq!(round_ceiling(0.0), 1.0);
        assert_eq!(round_ceiling(3.0), 5.0);
        assert_eq!(round_ceiling(120.0), 200.0);
        assert_eq!(round_ceiling(f64::NAN), 1.0);
        assert_eq!(round_ceiling(1_000_000.0), MIB);
        assert_eq!(round_ceiling(2_000_000.0), 2.0 * MIB);
        assert_eq!(round_ceiling(5_000_000.0), 5.0 * MIB);
        assert_eq!(round_ceiling(5.0 * MIB + 1.0), 10.0 * MIB);
        assert_eq!(round_ceiling(30_000.0), 50.0 * 1024.0);
    }

    #[test]
    fn failed_reading_is_a_gap() {
        let runs = runs(&[Some(1.0), Some(2.0), None, Some(3.0)]);
        assert_eq!(runs, vec![vec![(0, 1.0), (1, 2.0)], vec![(3, 3.0)]]);
    }

    /// More readings than the graph holds keep the latest, gaps included; a
    /// series given nothing stays as it was.
    #[test]
    fn filled_graph_keeps_latest_samples() {
        big_testkit::harness::require_gtk_test(|| {
            let chart = HistoryChart::new(&[Ink::Accent, Ink::Accent], 3, Scale::Auto, 20);
            chart.replace(&[vec![1.0, 2.0, 3.0, 4.0]]);
            assert_eq!(
                chart.samples(),
                [vec![Some(2.0), Some(3.0), Some(4.0)], Vec::new()]
            );
            chart.set_samples(&[vec![None, Some(5.0)], vec![Some(6.0)]]);
            assert_eq!(chart.samples(), [vec![None, Some(5.0)], vec![Some(6.0)]]);
        });
    }

    #[test]
    fn neutral_graph_leaves_the_accent() {
        let state = State {
            series: vec![(Ink::Accent, vec![Some(50.0); 4])],
            capacity: 4,
            scale: Scale::Fixed(100.0),
            ceiling: 100.0,
            neutral: true,
            keys: Vec::new(),
            readout: None,
            marker: None,
            description: String::new(),
        };
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 40, 20).unwrap();
        {
            let context = cairo::Context::new(&surface).unwrap();
            let black = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
            let red = gdk::RGBA::new(1.0, 0.0, 0.0, 1.0);
            draw(&context, (40.0, 20.0), &state, black, red);
        }
        let pixels = surface.data().unwrap();
        // ARGB32 in memory order on little-endian: blue, green, red, alpha.
        let red = pixels
            .chunks(4)
            .filter(|pixel| pixel[3] > 0 && pixel[2] > pixel[1].saturating_add(16))
            .count();
        assert_eq!(red, 0, "no accent drawn");
        assert!(pixels.chunks(4).any(|pixel| pixel[3] > 0), "a line drawn");
    }

    /// A rate graph's waiting is drawn on its own 0–100 scale: a quarter of
    /// the time waiting hatches the bottom quarter, whatever the rates.
    #[test]
    fn waiting_keeps_its_own_scale() {
        let mut state = State {
            series: vec![
                (Ink::Accent, vec![Some(8.0); 4]),
                (Ink::Waiting, vec![Some(25.0); 4]),
            ],
            capacity: 4,
            scale: Scale::Auto,
            ceiling: 1.0,
            neutral: false,
            keys: Vec::new(),
            readout: None,
            marker: None,
            description: String::new(),
        };
        rescale(&mut state);
        assert_eq!(state.ceiling, 10.0, "the waiting leaves the ceiling");
        state.series[0].1 = vec![None; 4];
        let (width, height) = (40, 40);
        let mut surface =
            cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).unwrap();
        {
            let context = cairo::Context::new(&surface).unwrap();
            let black = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
            draw(&context, (40.0, 40.0), &state, black, black);
        }
        let stride = usize::try_from(surface.stride()).unwrap();
        let pixels = surface.data().unwrap();
        let inked = |row: usize| (0..40).any(|column| pixels[row * stride + column * 4 + 3] > 0);
        // 25 % of the 38 px drawn above the baseline's pixel: rows 29 and below.
        assert!(inked(32), "the bottom quarter hatched");
        // Row 20 carries the faint rule at half height.
        assert!(!inked(21), "nothing just under half height");
    }

    /// A quiet line below the waiting level runs through a gap in the
    /// hatching: between its dashes the band it runs in is clear.
    #[test]
    fn quiet_line_cuts_the_hatching() {
        let state = State {
            series: vec![
                (Ink::Quiet, vec![Some(17.0); 11]),
                (Ink::Waiting, vec![Some(50.0); 11]),
            ],
            capacity: 11,
            scale: Scale::Fixed(100.0),
            ceiling: 100.0,
            neutral: false,
            keys: Vec::new(),
            readout: None,
            marker: None,
            description: String::new(),
        };
        let (width, height) = (200, 100);
        let mut surface =
            cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).unwrap();
        {
            let context = cairo::Context::new(&surface).unwrap();
            let black = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
            draw(&context, (200.0, 100.0), &state, black, black);
        }
        let stride = usize::try_from(surface.stride()).unwrap();
        let pixels = surface.data().unwrap();
        // The line runs at 100 - 17 % of 98 - 1 = 82.3 and its gap 1.6 px
        // either side, over rows 81 and 82 whole; its dashes (3 on, 2 off from
        // the left edge) leave columns 3, 4, 8, 9, ... between them.
        let alpha = |row: usize, column: usize| pixels[row * stride + column * 4 + 3];
        let gaps = (0..200).filter(|column| column % 5 >= 3);
        let inked: Vec<(usize, usize)> = gaps
            .flat_map(|column| (81..=82).map(move |row| (row, column)))
            .filter(|&(row, column)| alpha(row, column) > 0)
            .collect();
        assert!(inked.is_empty(), "hatching along the line at {inked:?}");
        assert!(
            (0..200).any(|column| alpha(70, column) > 0),
            "the hatching drawn"
        );
    }

    /// At rest: faint rules on the rows at a quarter, half and three
    /// quarters of a 40 px graph, and the newest accent sample ringed, its
    /// middle cleared down to the card.
    #[test]
    fn rest_shows_grid_and_latest_mark() {
        let state = State {
            series: vec![(Ink::Accent, vec![Some(25.0); 4])],
            capacity: 4,
            scale: Scale::Fixed(100.0),
            ceiling: 100.0,
            neutral: false,
            keys: Vec::new(),
            readout: None,
            marker: None,
            description: String::new(),
        };
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 80, 40).unwrap();
        {
            let context = cairo::Context::new(&surface).unwrap();
            let black = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
            let red = gdk::RGBA::new(1.0, 0.0, 0.0, 1.0);
            draw(&context, (80.0, 40.0), &state, black, red);
        }
        let stride = usize::try_from(surface.stride()).unwrap();
        let pixels = surface.data().unwrap();
        let pixel = |row: usize, column: usize| &pixels[row * stride + column * 4..][..4];
        // 8 % of opaque black is alpha 20; the line at 25 % and its fill stay
        // below rows 10 and 20.
        for row in [10, 20] {
            assert_eq!(pixel(row, 5)[3], 20, "rule at row {row}");
            assert_eq!(pixel(row - 2, 5)[3], 0, "clear above rule at row {row}");
        }
        // The line at 25 % runs at 40 - 0.25 * 38 - 1 = 29.5; the ring's
        // center moves in to 80 - 4.25 = 75.75 and its 3.5 px radius reaches
        // column 72 and row 26.
        assert_eq!(pixel(29, 75)[3], 0, "ring's middle cleared");
        let red = |row: usize, column: usize| {
            let [blue, green, red, alpha] = pixel(row, column).try_into().unwrap();
            alpha > 128 && red > 128 && green < 64 && blue < 64
        };
        assert!(red(29, 72), "ring's left edge in the accent");
        assert!(red(26, 75), "ring's top edge in the accent");
    }

    fn graph(series: Vec<(Ink, Vec<Option<f64>>)>, capacity: usize) -> State {
        State {
            series,
            capacity,
            scale: Scale::Fixed(100.0),
            ceiling: 100.0,
            neutral: false,
            keys: Vec::new(),
            readout: None,
            marker: None,
            description: String::new(),
        }
    }

    /// Five slots 25 px apart on a 100 px graph, the three newest holding
    /// samples: the pointer picks the nearest slot that has one.
    #[test]
    fn pointer_picks_nearest_sample() {
        let state = graph(vec![(Ink::Accent, vec![Some(1.0); 3])], 5);
        let cases = [
            (-10.0, 2),
            (0.0, 2),
            (62.4, 2),
            (62.6, 3),
            (80.0, 3),
            (100.0, 4),
            (150.0, 4),
            (f64::NAN, 2),
        ];
        for (x, slot) in cases {
            assert_eq!(slot_at(&state, x, 100.0), Some(slot), "at x = {x}");
        }
        assert_eq!(slot_at(&state, 50.0, 0.0), None, "no width");
        let empty = graph(vec![(Ink::Accent, Vec::new())], 5);
        assert_eq!(slot_at(&empty, 50.0, 100.0), None, "no sample");
    }

    /// The moment first, counted back from the newest sample, then every
    /// series in order, a gap and a series not begun yet as `None`.
    #[test]
    fn readout_names_each_series() {
        let state = graph(
            vec![
                (Ink::Accent, vec![Some(1.0), Some(2.0), None]),
                (Ink::Quiet, vec![Some(5.0)]),
            ],
            4,
        );
        assert_eq!(
            readings(&state, 3),
            [
                Reading::Ago(0),
                Reading::Value(0, None),
                Reading::Value(1, Some(5.0))
            ]
        );
        assert_eq!(
            readings(&state, 2),
            [
                Reading::Ago(1),
                Reading::Value(0, Some(2.0)),
                Reading::Value(1, None)
            ]
        );
        let lines = ["há 2 s".to_owned(), "Recebendo <1 KB/s & mais".to_owned()];
        assert_eq!(
            card_markup(&lines),
            "<b>há 2 s</b>\nRecebendo &lt;1 KB/s &amp; mais"
        );
    }

    /// The marked moment draws a line in 40 % of the text color down its
    /// pixel column, and rings the accent sample there instead of the newest.
    #[test]
    fn marker_draws_line_and_ring() {
        let mut state = graph(vec![(Ink::Accent, vec![Some(25.0); 5])], 5);
        state.marker = Some(2);
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 80, 40).unwrap();
        {
            let context = cairo::Context::new(&surface).unwrap();
            let black = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
            let red = gdk::RGBA::new(1.0, 0.0, 0.0, 1.0);
            draw(&context, (80.0, 40.0), &state, black, red);
        }
        let stride = usize::try_from(surface.stride()).unwrap();
        let pixels = surface.data().unwrap();
        let pixel = |row: usize, column: usize| &pixels[row * stride + column * 4..][..4];
        // Slot 2 of 5 on 80 px sits at 40: column 40, alpha 0.4 * 255.
        assert_eq!(pixel(2, 40)[3], 102, "line on column 40");
        assert_eq!(pixel(2, 39)[3], 0, "nothing beside it");
        // The sample at 25 % sits on row 29.5, ringed from column 37.
        assert_eq!(pixel(29, 40)[3], 0, "ring's middle cleared");
        assert!(pixel(29, 37)[2] > 128, "ring's edge in the accent");
        assert_eq!(pixel(29, 75)[3], pixel(29, 60)[3], "no ring at the newest");
    }

    /// Resting the pointer paints the marker's column and gives the graph
    /// the readout as its tooltip; leaving takes both away.
    #[test]
    fn pointer_rest_marks_graph() {
        big_testkit::harness::require_gtk_test(|| {
            use big_testkit::harness::{painted_pixel_at, pump_frame};
            let chart = HistoryChart::new(&[Ink::Accent], 5, Scale::Fixed(100.0), 40);
            chart.replace(&[vec![10.0; 5]]);
            chart.set_readout(|reading| format!("{reading:?}"));
            let window = gtk::Window::builder()
                .default_width(200)
                .child(chart.widget())
                .build();
            window.present();
            let area = chart.widget();
            assert!(pump_frame(area), "the graph drawn");
            let motion = area
                .observe_controllers()
                .iter::<glib::Object>()
                .filter_map(Result::ok)
                .find_map(|controller| controller.downcast::<gtk::EventControllerMotion>().ok())
                .expect("a motion controller");
            // Halfway along five slots is slot 2, on the middle pixel column.
            let column = area.width() / 2;
            assert_eq!(painted_pixel_at(area, column, 2)[3], 0, "nothing at rest");
            motion.emit_by_name::<()>("motion", &[&(f64::from(area.width()) / 2.0), &10.0]);
            assert!(pump_frame(area), "the marker drawn");
            assert!(
                painted_pixel_at(area, column, 2)[3] > 0,
                "the marker's line"
            );
            assert_eq!(
                area.tooltip_markup().as_deref(),
                Some("<b>Ago(2)</b>\nValue(0, Some(10.0))")
            );
            motion.emit_by_name::<()>("leave", &[]);
            assert!(pump_frame(area), "the rest drawn");
            assert_eq!(painted_pixel_at(area, column, 2)[3], 0, "the line gone");
            assert_eq!(area.tooltip_markup(), None, "no tooltip at rest");
            window.destroy();
        });
    }

    /// The keys walk the marker over the samples there are, and Escape or
    /// leaving focus takes it away; the accessible label follows. Chords and
    /// Escape at rest are left to the window.
    #[test]
    fn keys_move_marker() {
        big_testkit::harness::require_gtk_test(|| {
            use big_testkit::harness::{has_named_descendant, press_key};
            use gdk::{Key, ModifierType};
            let chart = HistoryChart::new(&[Ink::Accent], 5, Scale::Fixed(100.0), 40);
            chart.replace(&[vec![10.0, 20.0, 30.0]]);
            chart.set_description("Load");
            assert!(!chart.widget().is_focusable(), "no readout, no focus");
            chart.set_readout(|reading| match reading {
                Reading::Ago(samples) => format!("{samples} ago"),
                Reading::Value(_, value) => format!("{value:?}"),
            });
            assert!(chart.widget().is_focusable(), "a readout takes focus");
            let area = chart.widget();
            let marker = || chart.state.borrow().marker;
            let press = |key| press_key(area, None, key, ModifierType::empty());
            let named = |label| has_named_descendant(area, gtk::AccessibleRole::Img, label);
            for (key, slot) in [
                (Key::Left, 4),
                (Key::Left, 3),
                (Key::Home, 2),
                (Key::Left, 2),
                (Key::End, 4),
                (Key::Right, 4),
                (Key::Left, 3),
            ] {
                assert!(press(key), "{key:?} taken");
                assert_eq!(marker(), Some(slot), "after {key:?}");
            }
            assert!(named("1 ago\nSome(20.0)"), "the label reads the marker");
            chart.set_description("Load now");
            assert!(named("1 ago\nSome(20.0)"), "the marker keeps the label");
            assert!(
                !press_key(area, None, Key::Left, ModifierType::CONTROL_MASK),
                "a chord left alone"
            );
            assert_eq!(marker(), Some(3));
            assert!(press(Key::Escape), "Escape takes the marker");
            assert_eq!(marker(), None);
            assert!(named("Load now"), "the description back");
            assert!(!press(Key::Escape), "Escape at rest left to the window");
            assert!(press(Key::End));
            let focus = area
                .observe_controllers()
                .iter::<glib::Object>()
                .filter_map(Result::ok)
                .find_map(|controller| controller.downcast::<gtk::EventControllerFocus>().ok())
                .expect("a focus controller");
            focus.emit_by_name::<()>("leave", &[]);
            assert_eq!(marker(), None, "leaving focus takes the marker");
            assert!(press(Key::End));
            chart.replace(&[vec![]]);
            assert_eq!(marker(), None, "no samples, no marker");
            assert!(named("Load now"), "the readout goes with its samples");
        });
    }

    #[test]
    fn automatic_ceiling_stays_steady() {
        let mut state = State {
            series: vec![(Ink::Accent, vec![Some(900.0)])],
            capacity: 4,
            scale: Scale::Auto,
            ceiling: 1.0,
            neutral: false,
            keys: Vec::new(),
            readout: None,
            marker: None,
            description: String::new(),
        };
        rescale(&mut state);
        assert_eq!(state.ceiling, 1024.0);
        state.series[0].1 = vec![Some(400.0)];
        rescale(&mut state);
        assert_eq!(state.ceiling, 1024.0, "still within a quarter");
        state.series[0].1 = vec![Some(100.0)];
        rescale(&mut state);
        assert_eq!(state.ceiling, 100.0);
    }
}
