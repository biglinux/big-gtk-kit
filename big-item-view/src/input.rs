// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! The pointer and the keyboard.
//!
//! One set of controllers on the view, never one per item: what is under the
//! pointer is a division away ([`crate::layout::Metrics::position_at`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use big_gtk_kit::timer::OnceTimer;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene};

use crate::layout::{Rect, Step};
use crate::view::{ItemView, Part, Pending, Under};
use crate::{Flow, ItemPresenter, TickMode};

/// How close to an edge a rubber band has to be for the view to scroll under it.
const AUTOSCROLL_EDGE: f64 = 24.0;
/// The most it scrolls per frame.
const AUTOSCROLL_SPEED: f64 = 18.0;
/// How long a drag has to rest on a folder before it opens (spring-loading).
const SPRING_DWELL: Duration = Duration::from_millis(900);
/// How far the pointer may drift and still count as resting.
const SPRING_DRIFT: f64 = 8.0;

pub(crate) fn install(view: &ItemView) {
    install_click(view);
    install_long_press(view);
    install_band(view);
    install_motion(view);
    install_keys(view);
    install_drag_source(view);
    install_tooltip(view);
    install_focus(view);
}

/// The mouse wheel scrolls a column flow sideways.
///
/// A wheel only turns one way, and a list that scrolls only sideways would
/// otherwise ignore it: Dolphin's and Nautilus's compact lists turn it into the
/// direction they scroll. By the same step a scrolled window takes for a
/// notch; a touchpad's own pixels as they come.
///
/// On the scrolled window the view sits in, and before it: that window takes
/// every scroll in its capture phase, so a controller on the view itself never
/// hears the wheel. Called when the view is mapped; once per scrolled window.
pub(crate) fn install_wheel(view: &ItemView) {
    let Some(scroller) = view
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
    else {
        return;
    };
    let imp = view.imp();
    let on = imp
        .wheel
        .borrow()
        .as_ref()
        .and_then(EventControllerExt::widget);
    if on.as_ref() == Some(scroller.upcast_ref()) {
        return;
    }
    remove_wheel(view);
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = view.downgrade();
    scroll.connect_scroll(move |controller, _, delta_y| {
        let Some(view) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let imp = view.imp();
        if imp.geometry.borrow().flow != Flow::ColumnMajor || delta_y == 0.0 {
            return glib::Propagation::Proceed;
        }
        let Some(adjustment) = imp.adjustment_along() else {
            return glib::Propagation::Proceed;
        };
        let step = match controller.unit() {
            gdk::ScrollUnit::Wheel => adjustment.page_size().powf(2.0 / 3.0),
            _ => 1.0,
        };
        let top = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
        // Ctrl with the wheel is the consumer's (a zoom), not a scroll.
        if controller
            .current_event_state()
            .contains(gdk::ModifierType::CONTROL_MASK)
            || !view.is_mapped()
        {
            return glib::Propagation::Proceed;
        }
        adjustment.set_value((adjustment.value() + delta_y * step).clamp(adjustment.lower(), top));
        glib::Propagation::Stop
    });
    scroller.add_controller(scroll.clone());
    imp.wheel.replace(Some(scroll));
}

/// Take the wheel off its scrolled window when the view leaves the tree: the
/// window outlives the views it holds.
pub(crate) fn remove_wheel(view: &ItemView) {
    if let Some(scroll) = view.imp().wheel.take()
        && let Some(scroller) = scroll.widget()
    {
        scroller.remove_controller(&scroll);
    }
}

fn modifiers(controller: &impl IsA<gtk::EventController>) -> (bool, bool) {
    let state = controller.current_event_state();
    (
        state.contains(gdk::ModifierType::CONTROL_MASK),
        state.contains(gdk::ModifierType::SHIFT_MASK),
    )
}

/// Where the event `gesture` handles is on the surface; `in_view`, its place in
/// the view, for one that has none.
fn on_surface(gesture: &gtk::GestureClick, in_view: (f64, f64)) -> (f64, f64) {
    gesture
        .current_event()
        .and_then(|event| event.position())
        .unwrap_or(in_view)
}

fn select_range(view: &ItemView, from: u32, to: u32, unselect_rest: bool) {
    if let Some(model) = view.model() {
        let (start, end) = (from.min(to), from.max(to));
        model.select_range(start, end - start + 1, unselect_rest);
    }
}

fn toggle(view: &ItemView, position: u32) {
    if let Some(model) = view.model() {
        if model.is_selected(position) {
            model.unselect_item(position);
        } else {
            model.select_item(position, false);
        }
    }
}

/// Whether `(x, y)` in view coordinates is on the tick of the item at `position`.
fn on_tick(view: &ItemView, position: u32, x: f64, y: f64) -> bool {
    let imp = view.imp();
    let geometry = imp.geometry.borrow();
    let shown = match geometry.tick {
        TickMode::None => false,
        TickMode::Selection => crate::draw::selection_tick_shown(imp.state_of(position)),
        TickMode::Check => true,
    };
    let Some(rect) = view.item_rect(position) else {
        return false;
    };
    let rtl = view.direction() == gtk::TextDirection::Rtl;
    let (offset, primary) = view.primary_of(position, &geometry, (rect.width(), rect.height()));
    let tick = crate::draw::tick_box(&geometry, imp.tick.get(), primary, rtl);
    shown
        && tick.contains_point(&graphene::Point::new(
            x as f32 - rect.x() - offset,
            y as f32 - rect.y(),
        ))
}

/// The id of the item control shown at `(x, y)` in view coordinates on the
/// item at `position`, and where it is drawn. A small picture brings two discs
/// closer than their targets are wide, so the disc under the point answers
/// before a target that reaches over it.
fn item_control_at(
    view: &ItemView,
    position: u32,
    x: f64,
    y: f64,
) -> Option<(u32, graphene::Rect)> {
    let state = view.imp().state_of(position);
    let point = graphene::Point::new(x as f32, y as f32);
    let mut reached = None;
    let on_disc = view.find_control(position, |control, spot| {
        if !crate::draw::control_shown(control, state) {
            return None;
        }
        if reached.is_none() && crate::draw::control_target(&spot).contains_point(&point) {
            reached = Some((control.id, spot));
        }
        spot.contains_point(&point).then_some((control.id, spot))
    });
    on_disc.or(reached)
}

/// The expander or the acting cell at `(x, y)` in view coordinates in the row
/// at `position`.
pub(crate) fn row_control_at(view: &ItemView, position: u32, x: f64, y: f64) -> Option<Part> {
    let imp = view.imp();
    let rect = view.item_rect(position)?;
    let geometry = imp.geometry.borrow();
    let rtl = view.direction() == gtk::TextDirection::Rtl;
    let size = (rect.width(), rect.height());
    let point = graphene::Point::new(x as f32 - rect.x(), y as f32 - rect.y());
    let item = view.model()?.item(position)?;
    if let Some(row) = item.downcast_ref::<gtk::TreeListRow>()
        && row.is_expandable()
    {
        let outer = crate::draw::primary_span(&geometry, size, rtl);
        let depth = u16::try_from(row.depth()).unwrap_or(u16::MAX);
        if crate::draw::expander_box(&geometry, outer, depth, rtl).contains_point(&point) {
            return Some(Part::Expander);
        }
    }
    let spans = crate::draw::column_spans(&geometry, size.0, rtl);
    let (index, (column, span)) = geometry
        .columns
        .iter()
        .zip(spans)
        .enumerate()
        .find(|(_, (_, (left, width)))| (*left..left + width).contains(&point.x()))?;
    let value = match column.shows {
        crate::ColumnShows::Stars(_) => {
            crate::draw::star_at(&geometry, column, span, size.1, point.x(), rtl)?
        }
        crate::ColumnShows::Button(_)
            if imp.read_content(position, &item, |content| content.hides_button) == Some(true) =>
        {
            return None;
        }
        crate::ColumnShows::Button(_) => 0,
        crate::ColumnShows::CellButton(_) => {
            let words = imp.cell_words(position, &item, &geometry, index, span.1)?;
            crate::draw::cell_button_box(&geometry, column, span, size.1, &words, rtl)
                .filter(|button| button.contains_point(&point))?;
            0
        }
        crate::ColumnShows::Primary | crate::ColumnShows::Cell(_) => return None,
    };
    Some(Part::Cell {
        column: column.id,
        value: u32::from(value),
    })
}

/// The part of the item at `position` that takes a press at `(x, y)` in view
/// coordinates for itself.
fn part_at(view: &ItemView, position: u32, x: f64, y: f64) -> Option<Part> {
    row_control_at(view, position, x, y)
        .or_else(|| on_tick(view, position, x, y).then_some(Part::Tick))
        .or_else(|| item_control_at(view, position, x, y).map(|(id, _)| Part::Control(id)))
}

/// Whether the item at `position` still shows `part`, the one a press took, at
/// `(x, y)` in view coordinates. Asked of that part alone: while it is held, its item
/// also shows what only the pointer brings, which may reach over it.
fn shows_part(view: &ItemView, position: u32, part: Part, x: f64, y: f64) -> bool {
    match part {
        Part::Tick => on_tick(view, position, x, y),
        Part::Control(id) => {
            let state = view.imp().state_of(position);
            let point = graphene::Point::new(x as f32, y as f32);
            view.find_control(position, |control, spot| {
                (control.id == id
                    && crate::draw::control_shown(control, state)
                    && crate::draw::control_target(&spot).contains_point(&point))
                .then_some(())
            })
            .is_some()
        }
        Part::Expander | Part::Cell { .. } => row_control_at(view, position, x, y) == Some(part),
    }
}

fn install_click(view: &ItemView) {
    let click = gtk::GestureClick::builder().button(0).build();
    let weak = view.downgrade();
    click.connect_pressed(move |gesture, n_press, x, y| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        if view.on_laid_widget(x, y) {
            gesture.set_state(gtk::EventSequenceState::Denied);
            return;
        }
        view.imp().keyboard_cursor.set(false);
        match gesture.current_button() {
            gdk::BUTTON_PRIMARY => {
                primary_pressed(&view, gesture, n_press, view.under(x, y), x, y);
            }
            gdk::BUTTON_MIDDLE => {
                if let Some(position) = view.position_at(x, y) {
                    view.emit_by_name::<()>("middle-click", &[&position]);
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                }
            }
            gdk::BUTTON_SECONDARY => {
                view.grab_focus();
                ask_for_menu(&view, x, y);
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
            _ => {}
        }
    });
    let weak = view.downgrade();
    click.connect_released(move |gesture, n_press, x, y| {
        if let Some(view) = weak.upgrade()
            && gesture.current_button() == gdk::BUTTON_PRIMARY
        {
            primary_released(&view, gesture, n_press, x, y);
        }
    });
    let weak = view.downgrade();
    // After the release, and also where none comes: a second finger, a gesture of
    // the page around the view and a cancel end the press without one.
    click.connect_closure(
        "end",
        true,
        glib::closure_local!(move |_: gtk::GestureClick, _: Option<gdk::EventSequence>| {
            let Some(view) = weak.upgrade() else {
                return;
            };
            view.imp().press_item.take();
            if let Some(Pending::Part(_)) = view.imp().pending.get() {
                view.imp().pending.set(None);
                view.queue_draw();
            }
        }),
    );
    view.add_controller(click);
}

/// A finger held on the view asks for the menu a secondary click opens.
fn install_long_press(view: &ItemView) {
    let hold = gtk::GestureLongPress::builder().touch_only(true).build();
    let weak = view.downgrade();
    hold.connect_pressed(move |gesture, x, y| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        if view.on_laid_widget(x, y) {
            gesture.set_state(gtk::EventSequenceState::Denied);
            return;
        }
        // The finger still lifts: what the press left for that is not done.
        view.imp().pending.set(None);
        gesture.set_state(gtk::EventSequenceState::Claimed);
        ask_for_menu(&view, x, y);
    });
    view.add_controller(hold);
}

/// The arrows and a Shift range go on from the item at `position`.
fn go_on_from(view: &ItemView, position: u32) {
    view.imp().set_cursor(Some(position));
    view.imp().anchor.set(Some(position));
}

/// Ask for the menu of what lies at `(x, y)`. The empty part of a row asks for
/// the item's menu once the row is selected, and for the background's until
/// then: rows can fill the view.
fn ask_for_menu(view: &ItemView, x: f64, y: f64) {
    let position = view.under(x, y).and_then(|under| match under {
        Under::Item(position) => Some(position),
        Under::EmptyPart(position) => view.model()?.is_selected(position).then_some(position),
    });
    if let Some(position) = position {
        go_on_from(view, position);
    }
    let position = position.unwrap_or(gtk::INVALID_LIST_POSITION);
    view.emit_by_name::<()>("context-menu", &[&position, &x, &y]);
}

fn primary_pressed(
    view: &ItemView,
    gesture: &gtk::GestureClick,
    n_press: i32,
    under: Option<Under>,
    x: f64,
    y: f64,
) {
    let imp = view.imp();
    view.grab_focus();
    let (ctrl, shift) = modifiers(gesture);
    let toggling = imp.toggle_selection.get();
    let ctrl = ctrl || toggling;
    if n_press == 1 {
        imp.second_opens.set(true);
    }
    let opens = n_press == 2 && imp.second_opens.get() && !imp.single_click.get() && !toggling;
    let item = under.and_then(Under::item);
    imp.pending.set(None);
    let pressed = item.and_then(|position| view.model()?.item(position));
    imp.press_item.replace(pressed);
    imp.press_position.set(item);
    imp.press_point.set((x, y));
    imp.press_on_surface.set(on_surface(gesture, (x, y)));
    imp.press_disturbed.set(false);
    let position = match under {
        Some(Under::Item(position)) => position,
        Some(Under::EmptyPart(position)) => {
            press_empty_part(view, position, opens, (ctrl, shift));
            return;
        }
        None => {
            if !ctrl
                && !shift
                && let Some(model) = view.model()
            {
                model.unselect_all();
            }
            return;
        }
    };
    if let Some(part) = part_at(view, position, x, y) {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        imp.pending.set(Some(Pending::Part(part)));
        imp.second_opens.set(false);
        if matches!(part, Part::Control(_)) {
            view.queue_draw();
        }
        return;
    }
    imp.set_cursor(Some(position));
    select_on_press(view, position, ctrl, shift);
    if opens && imp.second_opens.get() {
        imp.pending.set(None);
        view.emit_by_name::<()>("activate", &[&position]);
    }
}

/// A press on the empty part of the row at `position` leaves everything for its
/// release: a rubber band, a scroll or a held finger may follow instead.
fn press_empty_part(view: &ItemView, position: u32, opens: bool, (ctrl, shift): (bool, bool)) {
    let selected = view
        .model()
        .is_some_and(|model| model.is_selected(position));
    view.imp().pending.set(Some(if opens {
        Pending::Open(position)
    } else if shift {
        Pending::Range(position, !ctrl)
    } else if ctrl {
        Pending::Toggle(position)
    } else if selected {
        Pending::Clear(position)
    } else {
        Pending::SelectOnly(position)
    }));
}

/// The release of the press that `part` of an item took, which acts while that
/// item still shows it where it was pressed. One that slid to `slid_to` acts only
/// over the same part, so sliding off it takes the press back.
fn release_part(view: &ItemView, part: Part, slid_to: Option<(f64, f64)>) {
    let imp = view.imp();
    let pressed = imp.press_item.borrow().clone();
    let (x, y) = slid_to.unwrap_or(imp.press_point.get());
    // A row just refreshed has no drawing to tell its empty part by.
    let under = view.under(x, y).map(Under::position);
    let released_on = under.filter(|position| {
        pressed.is_some()
            && view.model().and_then(|model| model.item(*position)) == pressed
            && if slid_to.is_some() {
                part_at(view, *position, x, y) == Some(part)
            } else {
                shows_part(view, *position, part, x, y)
            }
    });
    // Cleared only now: what shows under the pointer alone counts as shown while its
    // press is pending.
    imp.pending.set(None);
    imp.press_item.take();
    view.queue_draw();
    let Some(position) = released_on else {
        return;
    };
    match part {
        Part::Expander => {
            if let Some(row) = pressed.and_downcast::<gtk::TreeListRow>() {
                row.set_expanded(!row.is_expanded());
            }
            imp.set_cursor(Some(position));
        }
        Part::Cell { column, value } => {
            imp.set_cursor(Some(position));
            view.emit_by_name::<()>("cell-pressed", &[&position, &column, &value]);
        }
        Part::Tick => {
            go_on_from(view, position);
            if imp.geometry.borrow().tick == TickMode::Check {
                view.emit_by_name::<()>("check-toggled", &[&position]);
            } else {
                toggle(view, position);
            }
        }
        Part::Control(id) => {
            imp.set_cursor(Some(position));
            view.emit_by_name::<()>("control-pressed", &[&position, &id]);
        }
    }
}

/// The selection a press on `position` makes now, or leaves for the release.
fn select_on_press(view: &ItemView, position: u32, ctrl: bool, shift: bool) {
    let imp = view.imp();
    let selected = view
        .model()
        .is_some_and(|model| model.is_selected(position));
    if shift {
        select_range(view, imp.anchor.get().unwrap_or(position), position, !ctrl);
    } else if ctrl {
        imp.pending.set(Some(Pending::Toggle(position)));
        imp.anchor.set(Some(position));
    } else if selected {
        // Kept until the release: dragging a selection must carry all of it.
        imp.pending.set(Some(Pending::SelectOnly(position)));
        imp.anchor.set(Some(position));
    } else {
        imp.anchor.set(Some(position));
        if let Some(model) = view.model() {
            model.select_item(position, true);
        }
    }
}

fn primary_released(view: &ItemView, gesture: &gtk::GestureClick, n_press: i32, x: f64, y: f64) {
    let imp = view.imp();
    let (press_x, press_y) = imp.press_point.get();
    let is_drag = |from: (f64, f64), to: (f64, f64)| {
        view.drag_check_threshold(from.0 as i32, from.1 as i32, to.0 as i32, to.1 as i32)
    };
    if let Some(Pending::Part(part)) = imp.pending.get() {
        let slid = is_drag(imp.press_on_surface.get(), on_surface(gesture, (x, y)));
        release_part(view, part, slid.then_some((x, y)));
        return;
    }
    let dragged = is_drag((press_x, press_y), (x, y));
    // A press on the empty part of a row that went on as a drag was no click.
    let pending = imp
        .pending
        .take()
        .filter(|_| !dragged || imp.press_position.get().is_some());
    let mut disturbed = imp.press_disturbed.replace(false);
    match pending {
        Some(Pending::Toggle(position)) => {
            go_on_from(view, position);
            toggle(view, position);
        }
        Some(Pending::Range(position, unselect_rest)) => {
            let from = imp.anchor.get().unwrap_or(position);
            imp.set_cursor(Some(position));
            select_range(view, from, position, unselect_rest);
        }
        Some(Pending::SelectOnly(position)) => {
            go_on_from(view, position);
            if let Some(model) = view.model() {
                model.select_item(position, true);
            }
        }
        Some(Pending::Clear(position)) => {
            go_on_from(view, position);
            if let Some(model) = view.model() {
                model.unselect_all();
            }
        }
        Some(Pending::Open(position)) => {
            go_on_from(view, position);
            if let Some(model) = view.model()
                && !model.is_selected(position)
            {
                model.select_item(position, true);
            }
            if imp.second_opens.get() {
                view.emit_by_name::<()>("activate", &[&position]);
            }
        }
        Some(Pending::Part(_)) | None => {}
    }
    // After a change to the model, only the pressed item itself opens; the
    // selection above may have changed it too, through its handlers, and a
    // new model forgets the pressed item.
    disturbed |= imp.press_disturbed.replace(false);
    let pressed = imp.press_item.take();
    // A hand's tremor may slip off the item it pressed, which opens all the
    // same; a press dragged further opens it only when released over it.
    let opened = view
        .position_at(x, y)
        .filter(|position| {
            pressed.is_some() && view.model().and_then(|model| model.item(*position)) == pressed
        })
        .or_else(|| {
            // Unless something was laid over it since.
            let pressed = imp
                .press_position
                .get()
                .filter(|_| !disturbed && !dragged)?;
            (view.position_at(press_x, press_y) == Some(pressed)).then_some(pressed)
        });
    let (ctrl, shift) = modifiers(gesture);
    if imp.single_click.get()
        && !imp.toggle_selection.get()
        && n_press == 1
        && !ctrl
        && !shift
        && let Some(position) = opened
        && (!dragged || part_at(view, position, x, y).is_none())
    {
        view.emit_by_name::<()>("activate", &[&position]);
    }
}

/// A rubber band being dragged from empty space.
struct Band {
    start: (f32, f32),
    pointer: Cell<(f64, f64)>,
    /// Past the drag threshold: until then the press is a click, and a hand's
    /// tremor selects nothing.
    moved: Cell<bool>,
    initial: gtk::Bitset,
    toggle: bool,
    scroller: RefCell<Option<gtk::TickCallbackId>>,
}

impl Band {
    /// A band from `(x, y)` in view coordinates; `None` on an item, on the
    /// cover or the footer, or with bands off. With Ctrl it keeps the selection and toggles what it meets,
    /// in a view that toggles on a click it keeps the selection and adds, and
    /// otherwise it starts afresh.
    fn start(view: &ItemView, x: f64, y: f64, ctrl: bool) -> Option<Self> {
        let imp = view.imp();
        if !imp.rubberband.get() || view.on_laid_widget(x, y) || view.position_at(x, y).is_some() {
            return None;
        }
        let initial = match view.model() {
            // A multi-selection hands out its live set, which the band's
            // own changes would rewrite.
            Some(model) if ctrl || imp.toggle_selection.get() => model.selection().copy(),
            _ => gtk::Bitset::new_empty(),
        };
        let scroll = imp.scroll();
        Some(Self {
            start: (x as f32 + scroll.0, y as f32 + scroll.1),
            pointer: Cell::new((x, y)),
            moved: Cell::new(false),
            initial,
            toggle: ctrl,
            scroller: RefCell::new(None),
        })
    }

    /// The pointer passed the drag threshold: the press is no click, and what it
    /// left for its release is dropped.
    fn begin(&self, view: &ItemView) {
        self.moved.set(true);
        view.imp().pending.set(None);
    }

    /// Select what the band from its start to the pointer meets.
    fn update(&self, view: &ItemView) {
        let imp = view.imp();
        let (x, y) = self.pointer.get();
        let scroll = imp.scroll();
        let now = (x as f32 + scroll.0, y as f32 + scroll.1);
        let rect = Rect {
            x: self.start.0.min(now.0),
            y: self.start.1.min(now.1),
            width: (self.start.0 - now.0).abs(),
            height: (self.start.1 - now.1).abs(),
        };
        imp.band.set(Some(rect));
        // The cells the band crosses; where only what an item draws is the
        // item, the band has to reach that, not the room around it.
        let on_screen = graphene::Rect::new(
            rect.x - scroll.0,
            rect.y - scroll.1,
            rect.width,
            rect.height,
        );
        // A row of a list with columns is met anywhere, its empty part too.
        let drawn_only = view.hits_drawn_only() && view.imp().geometry.borrow().columns.is_empty();
        let met: Vec<u32> = imp
            .with_runs(|runs| runs.positions_in(&rect))
            .into_iter()
            .filter(|position| {
                !drawn_only
                    || view.drawn_areas(*position).is_some_and(|areas| {
                        areas
                            .iter()
                            .any(|area| area.intersection(&on_screen).is_some())
                    })
            })
            .collect();
        if let Some(model) = view.model() {
            let selected = self.initial.copy();
            for position in met {
                if self.toggle && selected.contains(position) {
                    selected.remove(position);
                } else {
                    selected.add(position);
                }
            }
            let mask = gtk::Bitset::new_range(0, model.n_items());
            model.set_selection(&selected, &mask);
        }
        view.queue_draw();
    }
}

/// Drag a rectangle from empty space to select what it meets.
fn install_band(view: &ItemView) {
    let state: Rc<RefCell<Option<Rc<Band>>>> = Rc::new(RefCell::new(None));
    let drag = gtk::GestureDrag::builder()
        .button(gdk::BUTTON_PRIMARY)
        .build();

    let weak = view.downgrade();
    let slot = Rc::clone(&state);
    drag.connect_drag_begin(move |gesture, x, y| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        let (ctrl, _) = modifiers(gesture);
        let Some(band) = Band::start(&view, x, y, ctrl) else {
            gesture.set_state(gtk::EventSequenceState::Denied);
            return;
        };
        slot.replace(Some(Rc::new(band)));
    });
    let weak = view.downgrade();
    let slot = Rc::clone(&state);
    drag.connect_drag_update(move |gesture, dx, dy| {
        let (Some(view), Some(band)) = (weak.upgrade(), slot.borrow().clone()) else {
            return;
        };
        let Some((x0, y0)) = gesture.start_point() else {
            return;
        };
        if !band.moved.get() {
            // GTK's own check: a finger's scroll, seen first by the scrolled
            // window, starts at the same distance and takes the drag.
            let (x, y) = (x0 + dx, y0 + dy);
            if !view.drag_check_threshold(x0 as i32, y0 as i32, x as i32, y as i32) {
                return;
            }
            band.begin(&view);
        }
        band.pointer.set((x0 + dx, y0 + dy));
        band.update(&view);
        // Past an edge, keep scrolling while the pointer stays there.
        if band.scroller.borrow().is_none() {
            let weak_band = Rc::downgrade(&band);
            let id = view.add_tick_callback(move |view, _| {
                let Some(band) = weak_band.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let Some(adjustment) = view.imp().adjustment_along() else {
                    return glib::ControlFlow::Continue;
                };
                let (x, y) = band.pointer.get();
                let (along, extent) = match view.imp().geometry.borrow().flow {
                    crate::Flow::RowMajor { .. } => (y, f64::from(view.height())),
                    crate::Flow::ColumnMajor => (x, f64::from(view.width())),
                };
                let speed = if along < AUTOSCROLL_EDGE {
                    -AUTOSCROLL_SPEED * (1.0 - along.max(0.0) / AUTOSCROLL_EDGE)
                } else if along > extent - AUTOSCROLL_EDGE {
                    AUTOSCROLL_SPEED * (1.0 - (extent - along).max(0.0) / AUTOSCROLL_EDGE)
                } else {
                    0.0
                };
                if speed != 0.0 {
                    adjustment.set_value(adjustment.value() + speed);
                    band.update(view);
                }
                glib::ControlFlow::Continue
            });
            band.scroller.replace(Some(id));
        }
    });
    let weak = view.downgrade();
    let slot = Rc::clone(&state);
    drag.connect_drag_end(move |_, _, _| {
        let Some(band) = slot.take() else {
            return;
        };
        if let Some(id) = band.scroller.take() {
            id.remove();
        }
        if let Some(view) = weak.upgrade() {
            view.imp().band.set(None);
            view.queue_draw();
        }
    });
    view.add_controller(drag);
}

fn install_motion(view: &ItemView) {
    let motion = gtk::EventControllerMotion::new();
    let weak = view.downgrade();
    let hovered = move |x: Option<(f64, f64)>| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        view.set_hover(x.and_then(|(x, y)| view.under(x, y)));
    };
    let hovered = Rc::new(hovered);
    let on_motion = Rc::clone(&hovered);
    motion.connect_motion(move |_, x, y| on_motion(Some((x, y))));
    let on_enter = Rc::clone(&hovered);
    motion.connect_enter(move |_, x, y| on_enter(Some((x, y))));
    motion.connect_leave(move |_| hovered(None));
    view.add_controller(motion);
}

/// Scroll just enough for the item at `position` to be wholly on screen.
pub(crate) fn bring_into_view(view: &ItemView, position: u32) {
    let imp = view.imp();
    // The next allocation moves the rectangle of a view laid out for another
    // number of items, and applies an offset asked for earlier: the scroll
    // would be lost with either.
    if imp.metrics.borrow().n_items() != imp.n_items() || imp.offset_after_layout.get().is_some() {
        imp.reveal_after_layout.set(Some(position));
        return;
    }
    let Some(rect) = imp.with_runs(|runs| runs.rect(position)) else {
        return;
    };
    let Some(adjustment) = imp.adjustment_along() else {
        bring_into_outer_view(view, &rect);
        return;
    };
    let (start, extent) = match imp.geometry.borrow().flow {
        crate::Flow::RowMajor { .. } => (rect.y, rect.height),
        crate::Flow::ColumnMajor => (rect.x, rect.width),
    };
    scroll_into_view(&adjustment, f64::from(start), f64::from(start + extent));
}

/// The same for a view that does not scroll itself (a band on a page): the
/// page's scroller is moved instead, as it would be for a focused widget.
fn bring_into_outer_view(view: &ItemView, rect: &Rect) {
    let Some(scroller) = view
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
    else {
        return;
    };
    // What the adjustment scrolls: the viewport's child, or a scrollable child.
    let Some(content) = scroller.child().map(|child| {
        child
            .downcast_ref::<gtk::Viewport>()
            .and_then(gtk::Viewport::child)
            .unwrap_or(child)
    }) else {
        return;
    };
    let scroll = view.imp().scroll();
    let Some(top) = view.compute_point(
        &content,
        &graphene::Point::new(rect.x - scroll.0, rect.y - scroll.1),
    ) else {
        return;
    };
    scroll_into_view(
        &scroller.vadjustment(),
        f64::from(top.y()),
        f64::from(top.y() + rect.height),
    );
}

/// Scroll `adjustment` the least that shows `start..end` on its page.
fn scroll_into_view(adjustment: &gtk::Adjustment, start: f64, end: f64) {
    let (value, page) = (adjustment.value(), adjustment.page_size());
    if start < value {
        adjustment.set_value(start);
    } else if end > value + page {
        adjustment.set_value(end - page);
    }
}

fn move_cursor(view: &ItemView, step: Step, ctrl: bool, shift: bool) -> bool {
    let imp = view.imp();
    let ctrl = ctrl || imp.toggle_selection.get();
    let n = imp.n_items();
    if n == 0 {
        return false;
    }
    // Starting on an item nobody chose (no cursor, or one only the focus
    // placed), the first arrow takes that item; from a chosen one it walks on,
    // and so it does where it selects nothing, the ring being on that item
    // already.
    let from = keyboard_item(view).unwrap_or(0);
    let selects = (shift || !ctrl)
        && !view
            .model()
            .is_some_and(|model| model.is::<gtk::NoSelection>());
    let lands_on_cursor = (imp.cursor.get().is_none() || (imp.cursor_unvisited.get() && selects))
        && !view.model().is_some_and(|model| model.is_selected(from))
        && matches!(step, Step::Previous | Step::Next | Step::Up | Step::Down);
    let target = if lands_on_cursor {
        from
    } else {
        let Some(target) = imp.with_runs(|runs| runs.step(from, step)) else {
            return false;
        };
        target
    };
    let anchor = imp.anchor.get().unwrap_or(from);
    imp.set_cursor(Some(target));
    imp.keyboard_cursor.set(true);
    bring_into_view(view, target);
    if shift {
        select_range(view, anchor, target, !ctrl);
    } else if !ctrl {
        imp.anchor.set(Some(target));
        if let Some(model) = view.model() {
            model.select_item(target, true);
        }
    }
    true
}

/// Move the cursor one step the way `direction` points, as a plain arrow key
/// does. `false` at the edge.
pub(crate) fn step_cursor(view: &ItemView, direction: gtk::DirectionType) -> bool {
    let rtl = view.direction() == gtk::TextDirection::Rtl;
    let step = match direction {
        gtk::DirectionType::Left if rtl => Step::Next,
        gtk::DirectionType::Left => Step::Previous,
        gtk::DirectionType::Right if rtl => Step::Previous,
        gtk::DirectionType::Right => Step::Next,
        gtk::DirectionType::Up => Step::Up,
        gtk::DirectionType::Down => Step::Down,
        gtk::DirectionType::TabForward => Step::Next,
        gtk::DirectionType::TabBackward => Step::Previous,
        _ => return false,
    };
    move_cursor(view, step, false, false)
}

/// The tree's answer to the key that opens (`opens`) or closes a row: open
/// a closed row, close an open one, or go from a child to its parent. `false`
/// when the cursor is not on a tree row or the key has nothing to do there.
pub(crate) fn tree_key(view: &ItemView, opens: bool) -> bool {
    let Some(row) = view
        .cursor()
        .and_then(|cursor| view.model()?.item(cursor))
        .and_then(|item| item.downcast::<gtk::TreeListRow>().ok())
    else {
        return false;
    };
    if opens {
        if row.is_expandable() && !row.is_expanded() {
            row.set_expanded(true);
            return true;
        }
        return false;
    }
    if row.is_expanded() {
        row.set_expanded(false);
        return true;
    }
    let Some(parent) = row.parent() else {
        return false;
    };
    let target = parent.position();
    let imp = view.imp();
    go_on_from(view, target);
    imp.keyboard_cursor.set(true);
    bring_into_view(view, target);
    if !imp.toggle_selection.get()
        && let Some(model) = view.model()
    {
        model.select_item(target, true);
    }
    true
}

fn install_keys(view: &ItemView) {
    let keys = gtk::EventControllerKey::new();
    let weak = view.downgrade();
    keys.connect_key_pressed(move |_, key, _, state| {
        let Some(view) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        let rtl = view.direction() == gtk::TextDirection::Rtl;
        let (back, forward) = if rtl {
            (Step::Next, Step::Previous)
        } else {
            (Step::Previous, Step::Next)
        };
        // In a tree, the key towards the reading direction's end opens the
        // row and the other closes it, or goes to its parent.
        let opens = match key {
            gdk::Key::Right | gdk::Key::KP_Right => Some(!rtl),
            gdk::Key::Left | gdk::Key::KP_Left => Some(rtl),
            _ => None,
        };
        if let Some(opens) = opens
            && !ctrl
            && !shift
            && tree_key(&view, opens)
        {
            return glib::Propagation::Stop;
        }
        let step = match key {
            gdk::Key::Left | gdk::Key::KP_Left => Some(back),
            gdk::Key::Right | gdk::Key::KP_Right => Some(forward),
            gdk::Key::Up | gdk::Key::KP_Up => Some(Step::Up),
            gdk::Key::Down | gdk::Key::KP_Down => Some(Step::Down),
            gdk::Key::Home | gdk::Key::KP_Home => Some(Step::First),
            gdk::Key::End | gdk::Key::KP_End => Some(Step::Last),
            gdk::Key::Page_Up | gdk::Key::KP_Page_Up => Some(Step::PageBack),
            gdk::Key::Page_Down | gdk::Key::KP_Page_Down => Some(Step::PageForward),
            _ => None,
        };
        if let Some(step) = step {
            if move_cursor(&view, step, ctrl, shift) {
                return glib::Propagation::Stop;
            }
            // At the edge: GTK's own question, so a consumer can take the
            // keyboard somewhere else (`keynav-failed`) and the default keeps it.
            let direction = match key {
                gdk::Key::Left | gdk::Key::KP_Left => gtk::DirectionType::Left,
                gdk::Key::Right | gdk::Key::KP_Right => gtk::DirectionType::Right,
                gdk::Key::Up | gdk::Key::KP_Up => gtk::DirectionType::Up,
                gdk::Key::Down | gdk::Key::KP_Down => gtk::DirectionType::Down,
                _ => return glib::Propagation::Stop,
            };
            return if view.keynav_failed(direction) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            };
        }
        let cursor = keyboard_item(&view);
        match key {
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                if let Some(position) = cursor {
                    view.emit_by_name::<()>("activate", &[&position]);
                    return glib::Propagation::Stop;
                }
            }
            _ if big_gtk_kit::menu::is_context_menu_key(key, state) => {
                emit_menu_at_cursor(&view);
                return glib::Propagation::Stop;
            }
            gdk::Key::space if ctrl || view.imp().toggle_selection.get() => {
                if let Some(position) = cursor {
                    view.imp().set_cursor(cursor);
                    toggle(&view, position);
                    return glib::Propagation::Stop;
                }
            }
            // Space ticks the item the keyboard is on, where items carry a tick
            // of their own; elsewhere it is left to the consumer.
            gdk::Key::space if view.imp().geometry.borrow().tick == TickMode::Check => {
                if let Some(position) = cursor {
                    view.emit_by_name::<()>("check-toggled", &[&position]);
                    return glib::Propagation::Stop;
                }
            }
            gdk::Key::a | gdk::Key::A if ctrl => {
                if let Some(model) = view.model() {
                    view.imp().set_cursor(cursor);
                    if shift {
                        model.unselect_all();
                    } else {
                        model.select_all();
                    }
                }
                return glib::Propagation::Stop;
            }
            _ => {}
        }
        glib::Propagation::Proceed
    });
    view.add_controller(keys);
}

/// The item keys act on: the cursor's, or before the view had the keyboard, the
/// first selected one.
fn keyboard_item(view: &ItemView) -> Option<u32> {
    view.cursor().or_else(|| first_selected(view))
}

fn emit_menu_at_cursor(view: &ItemView) {
    let (position, x, y) = match keyboard_item(view).and_then(|p| Some((p, view.item_rect(p)?))) {
        Some((position, rect)) => (
            position,
            f64::from(rect.x() + rect.width() / 2.0),
            f64::from(rect.y() + rect.height() / 2.0),
        ),
        None => (
            gtk::INVALID_LIST_POSITION,
            f64::from(view.width()) / 2.0,
            f64::from(view.height()) / 2.0,
        ),
    };
    view.emit_by_name::<()>("context-menu", &[&position, &x, &y]);
}

fn install_drag_source(view: &ItemView) {
    let source = view.imp().drag_source.clone();
    source.set_actions(gdk::DragAction::COPY | gdk::DragAction::MOVE);
    let weak = view.downgrade();
    source.connect_prepare(move |source, x, y| {
        let view = weak.upgrade()?;
        let position = view.position_at(x, y)?;
        let model = view.model()?;
        let positions: Vec<u32> = if model.is_selected(position) {
            let selection = model.selection();
            let mut all = Vec::new();
            if let Some((mut iter, first)) = gtk::BitsetIter::init_first(&selection) {
                all.push(first);
                for next in &mut iter {
                    all.push(next);
                }
            }
            all
        } else {
            vec![position]
        };
        let presenter = view.imp().presenter.borrow().clone()?;
        let content = presenter.drag_content(&positions)?;
        match view.imp().drag_picture(position, positions.len()) {
            Some((picture, shown)) => {
                // Held by the spot that was pressed.
                let hot = |at: f64, start: f32, length: f32| {
                    (at as f32 - start).clamp(0.0, length).round() as i32
                };
                source.set_icon(
                    Some(&picture),
                    hot(x, shown.x(), shown.width()),
                    hot(y, shown.y(), shown.height()),
                );
            }
            None => source.set_icon(None::<&gdk::Paintable>, 0, 0),
        }
        Some(content)
    });
    let weak = view.downgrade();
    source.connect_drag_begin(move |_, _| {
        if let Some(view) = weak.upgrade() {
            // A drag, not a click: the selection it carries stays as it is.
            view.imp().pending.set(None);
        }
    });
    // Drawn again at each drag, so not kept between them.
    source.connect_drag_end(|source, _, _| source.set_icon(None::<&gdk::Paintable>, 0, 0));
    view.add_controller(source);
}

/// Each item's tooltip as the shared card, pointing at the item.
fn install_tooltip(view: &ItemView) {
    big_gtk_kit::tooltip::set_area_tips(view, |view, x, y| {
        let view = view.downcast_ref::<ItemView>()?;
        let position = view.position_at(x, y)?;
        // A control without a label falls back to the item's tooltip.
        let control = item_control_at(view, position, x, y).and_then(|(id, spot)| {
            let label = view.find_control(position, |control, _| {
                (control.id == id).then(|| control.label.clone())
            })?;
            (!label.is_empty()).then_some((label, spot))
        });
        let (text, rect) = match control {
            Some(found) => found,
            None => {
                let presenter = view.imp().presenter.borrow().clone()?;
                let item = view.model()?.item(position)?;
                let text = presenter.tooltip(position, &crate::view::presented(&item))?;
                (text, view.item_rect(position)?)
            }
        };
        Some((
            text,
            gdk::Rectangle::new(
                rect.x() as i32,
                rect.y() as i32,
                rect.width() as i32,
                rect.height() as i32,
            ),
        ))
    });
}

fn install_focus(view: &ItemView) {
    let focus = gtk::EventControllerFocus::new();
    let weak = view.downgrade();
    focus.connect_enter(move |_| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        if view.imp().cursor.get().is_none() {
            place_unvisited_cursor(&view, 0);
        }
    });
    view.add_controller(focus);
}

/// Put the cursor where the keyboard starts: on the first selected item, else
/// on the one at `place`, or the last before it, which it never selects.
pub(crate) fn place_unvisited_cursor(view: &ItemView, place: u32) {
    let imp = view.imp();
    if let Some(last) = imp.n_items().checked_sub(1) {
        imp.set_cursor(Some(first_selected(view).unwrap_or(place.min(last))));
        imp.cursor_unvisited.set(true);
    }
}

pub(crate) fn first_selected(view: &ItemView) -> Option<u32> {
    let model = view.model()?;
    gtk::BitsetIter::init_first(&model.selection()).map(|(_, first)| first)
}

/// A spring-load timer, the item it waits on and where the pointer was.
#[derive(Default)]
struct Dwell {
    timer: OnceTimer,
    at: Cell<Option<(u32, (f64, f64))>>,
}

/// The one action enter and motion answer with (GTK refuses a set): the
/// presenter's [`ItemPresenter::drop_action`] once the dragged value has
/// loaded, a move until then, nothing where the view takes no drop. The
/// compositor applies Ctrl and Shift over it (GDK drag events carry no
/// modifier state), so the answer never echoes its pick; only the drop reads
/// the pick, through `drop.actions()`.
fn answer(
    presenter: &dyn ItemPresenter,
    under: Option<u32>,
    value: Option<&glib::Value>,
) -> gdk::DragAction {
    if under.is_none() && !presenter.accepts_drop(None) {
        return gdk::DragAction::empty();
    }
    value.map_or(gdk::DragAction::MOVE, |value| {
        presenter.drop_action(under, value)
    })
}

/// The action the drop in progress stands at, `None` outside one.
fn selected_action(target: &gtk::DropTarget) -> Option<gdk::DragAction> {
    target.current_drop().map(|drop| drop.actions())
}

/// The item under `(x, y)` that takes a drop, if any.
fn drop_item_at(view: &ItemView, presenter: &dyn ItemPresenter, x: f64, y: f64) -> Option<u32> {
    view.position_at(x, y)
        .filter(|p| presenter.accepts_drop(Some(*p)))
}

/// Ask the presenter again where the drag stands and tell the source, for an
/// answer that changed with no motion to carry it.
pub(crate) fn update_drop_action(view: &ItemView) {
    let imp = view.imp();
    let presenter = imp.presenter.borrow().clone();
    let (Some(presenter), Some(target), Some((x, y))) =
        (presenter, imp.drop_controller.get(), imp.drop_at.get())
    else {
        return;
    };
    let Some(drop) = target.current_drop() else {
        return;
    };
    let under = drop_item_at(view, presenter.as_ref(), x, y);
    let action = answer(presenter.as_ref(), under, imp.drop_value.borrow().as_ref());
    // An empty answer refuses the drop, as motion does.
    let actions = if action.is_empty() {
        gdk::DragAction::empty()
    } else {
        target.actions()
    };
    drop.status(actions, action);
}

/// Accept drops on the view; the presenter decides which items take them.
pub(crate) fn install_drop(view: &ItemView, types: &[glib::Type], actions: gdk::DragAction) {
    let target = gtk::DropTarget::new(glib::Type::INVALID, actions);
    if view.imp().drop_controller.set(target.clone()).is_err() {
        return;
    }
    target.set_types(types);
    target.set_preload(view.imp().drop_preload.get());
    let weak = view.downgrade();
    // Read on hover, the value is set as the drag enters and cleared as it
    // leaves. Without preload it loads only on release, when the pointer
    // shows no action any more.
    target.connect_value_notify(move |target| {
        if target.is_preload()
            && let Some(view) = weak.upgrade()
        {
            view.imp().drop_value.replace(target.value());
            update_drop_action(&view);
        }
    });
    let dwell = Rc::new(Dwell::default());
    let weak = view.downgrade();
    let spring = Rc::clone(&dwell);
    target.connect_motion(move |_, x, y| {
        let Some(view) = weak.upgrade() else {
            return gdk::DragAction::empty();
        };
        let presenter = view.imp().presenter.borrow().clone();
        let Some(presenter) = presenter else {
            return gdk::DragAction::empty();
        };
        view.imp().drop_at.set(Some((x, y)));
        let under = drop_item_at(&view, presenter.as_ref(), x, y);
        if view.imp().drop_target.replace(under) != under {
            view.queue_draw();
        }
        // Resting on a folder opens it; crossing folders does not.
        let waiting = spring.timer.is_pending().then(|| spring.at.get()).flatten();
        let restart = match (waiting, under) {
            (Some((at, from)), Some(p)) => at != p || (x - from.0).hypot(y - from.1) > SPRING_DRIFT,
            (None, Some(_)) => true,
            (_, None) => false,
        };
        if restart || under.is_none() {
            spring.timer.cancel();
        }
        if restart
            && let Some(position) = under
            && presenter.springs_open(position)
        {
            let view_weak = view.downgrade();
            spring.at.set(Some((position, (x, y))));
            spring.timer.arm(SPRING_DWELL, move || {
                if let Some(view) = view_weak.upgrade()
                    && view.imp().drop_target.get() == Some(position)
                {
                    view.emit_by_name::<()>("activate", &[&position]);
                }
            });
        }
        answer(
            presenter.as_ref(),
            under,
            view.imp().drop_value.borrow().as_ref(),
        )
    });
    let weak = view.downgrade();
    target.connect_enter(move |_, x, y| {
        let Some(view) = weak.upgrade() else {
            return gdk::DragAction::empty();
        };
        let presenter = view.imp().presenter.borrow().clone();
        let Some(presenter) = presenter else {
            return gdk::DragAction::empty();
        };
        view.imp().drop_at.set(Some((x, y)));
        let under = drop_item_at(&view, presenter.as_ref(), x, y);
        answer(
            presenter.as_ref(),
            under,
            view.imp().drop_value.borrow().as_ref(),
        )
    });
    let weak = view.downgrade();
    let spring = Rc::clone(&dwell);
    target.connect_leave(move |_| {
        spring.timer.cancel();
        if let Some(view) = weak.upgrade() {
            view.imp().drop_target.set(None);
            view.imp().drop_at.set(None);
            view.queue_draw();
        }
    });
    let weak = view.downgrade();
    let spring = dwell;
    target.connect_drop(move |target, value, x, y| {
        spring.timer.cancel();
        let Some(view) = weak.upgrade() else {
            return false;
        };
        view.imp().drop_target.set(None);
        view.imp().drop_at.set(None);
        view.queue_draw();
        let presenter = view.imp().presenter.borrow().clone();
        let Some(presenter) = presenter else {
            return false;
        };
        let under = drop_item_at(&view, presenter.as_ref(), x, y);
        // As motion does: a release can reach the view before the source
        // learns that motion refused it.
        let refused = answer(
            presenter.as_ref(),
            under,
            view.imp().drop_value.borrow().as_ref(),
        )
        .is_empty();
        if refused {
            return false;
        }
        presenter.receive_drop(
            under,
            value,
            selected_action(target).unwrap_or(gdk::DragAction::empty()),
        )
    });
    view.add_controller(target);
}

#[cfg(test)]
mod tests;
