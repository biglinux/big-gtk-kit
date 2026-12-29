// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! One tooltip look for every BigLinux program.
//!
//! Call [`install`] once, after GTK is initialized and before the first window
//! is realized. From then on a widget's own `tooltip-text` or `tooltip-markup`
//! (set in code, by a builder, in a relm4 `view!` or in a `.ui` file) shows as
//! the BigLinux card instead of GTK's tooltip window. Call sites do not change,
//! and the accessible name and description GTK derives from the tooltip stay.
//!
//! Each window and popover gets one card, made the first time something in it
//! is hovered, rather than a popover per widget. A hovered widget answers
//! GTK's `query-tooltip` with "none" from then on, so the two never show
//! together; `has-tooltip` stays the program's to turn off. A widget whose
//! tooltip changes across it (drawn items) uses [`set_area_tips`]; one that
//! still answers `query-tooltip` itself keeps GTK's tooltip window.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, glib, graphene};

use crate::immersion::is_faded;
use crate::timer::OnceTimer;
use crate::widget_tree::children;

const SHOW_DELAY: Duration = Duration::from_millis(150);
/// Reaching another widget this soon after a card hid shows its card at once.
const BROWSE_WINDOW: Duration = Duration::from_millis(300);
const MAX_WIDTH_CHARS: i32 = 80;
const CARD_CLASS: &str = "big-tooltip";

// qdata keys. `set_data`/`data`/`steal_data` are unsafe because the store is
// untyped; each key below is written and read with one type only, named here,
// and only by this module.
/// `Rc<Engine>` on a window or popover.
const ENGINE_KEY: &str = "big-gtk-kit-tooltip-engine";
/// `bool` on a widget whose GTK tooltip this module answers for.
const SILENCED_KEY: &str = "big-gtk-kit-tooltip-silenced";
/// `String` on a widget whose card shows an icon tile.
const ICON_KEY: &str = "big-gtk-kit-tooltip-icon";
/// `Rc<AreaTips>` on a widget whose tooltip changes across it.
const AREA_KEY: &str = "big-gtk-kit-tooltip-area";
// On the default display, not in statics: a program assembled from modules
// links one copy of this crate per module, and only the copy that installed
// the cards draws them. A static set by another module is never read, so the
// desktop's bar would ask for cards on its never-active surfaces and get none.
/// `bool` on the display: [`set_show_when_inactive`].
const SHOW_WHEN_INACTIVE_KEY: &str = "big-gtk-kit-tooltip-show-when-inactive";
/// `bool` on the display: [`set_follow_pointer`].
const FOLLOW_POINTER_KEY: &str = "big-gtk-kit-tooltip-follow-pointer";
/// `Rc<dyn Fn()>` on the display: [`hide_all`] for the copy that draws.
const HIDE_ALL_KEY: &str = "big-gtk-kit-tooltip-hide-all";
/// `Rc<dyn Fn()>` on the display: [`hide_until_motion`] for the copy that draws.
const HIDE_UNTIL_MOTION_KEY: &str = "big-gtk-kit-tooltip-hide-until-motion";

/// The tip at a point of a widget, in its own coordinates: the text and the
/// area of the widget it covers.
type AreaTips = dyn Fn(&gtk::Widget, f64, f64) -> Option<(String, gdk::Rectangle)>;
/// A widget's own tip at the pointer, when [`set_area_tips`] gave it one.
type Area = Option<(String, gdk::Rectangle)>;

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
    /// Every engine, for [`hide_all`] and [`hide_until_motion`].
    static ENGINES: RefCell<Vec<Weak<Engine>>> = const { RefCell::new(Vec::new()) };
}

/// Show every tooltip of this process as the BigLinux card.
///
/// Idempotent. Windows realized before the call are covered too.
pub fn install() {
    if INSTALLED.replace(true) {
        return;
    }
    if let Some(display) = gdk::Display::default() {
        let hide_all: Rc<dyn Fn()> = Rc::new(|| for_every_engine(Engine::dismiss));
        let hide_until_motion: Rc<dyn Fn()> = Rc::new(|| for_every_engine(Engine::fade));
        // SAFETY: both keys hold an `Rc<dyn Fn()>` (see their definitions).
        unsafe {
            display.set_data(HIDE_ALL_KEY, hide_all);
            display.set_data(HIDE_UNTIL_MOTION_KEY, hide_until_motion);
        }
        // Process-wide: the card is the same in every window.
        crate::css::install(
            include_str!("tooltip.css"),
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 100,
        );
    }
    // An engine for every window and popover as it is realized.
    crate::on_every_emission("realize", |widget: gtk::Widget, _| {
        if widget.is::<gtk::Native>() {
            attach(&widget);
        }
    });
    for window in gtk::Window::list_toplevels() {
        if window.is_realized() {
            attach(&window);
        }
    }
}

/// Put an icon tile beside `widget`'s tooltip text; `None` removes it.
pub fn set_icon(widget: &impl IsA<gtk::Widget>, icon_name: Option<&str>) {
    let widget = widget.as_ref();
    // SAFETY: ICON_KEY holds a `String` (see its definition).
    unsafe {
        match icon_name.filter(|name| !name.is_empty()) {
            Some(name) => widget.set_data(ICON_KEY, name.to_owned()),
            None => drop(widget.steal_data::<String>(ICON_KEY)),
        }
    }
}

/// Give `widget` tooltips that change across it, as a view that draws its
/// items does: `tips` answers for a point in the widget's coordinates with the
/// text and the area it covers, or `None` where nothing is said. It receives the
/// widget, so it need not hold it. Use it instead of answering GTK's
/// `query-tooltip`, whose window this module does not draw.
pub fn set_area_tips(
    widget: &impl IsA<gtk::Widget>,
    tips: impl Fn(&gtk::Widget, f64, f64) -> Option<(String, gdk::Rectangle)> + 'static,
) {
    let tips: Rc<AreaTips> = Rc::new(tips);
    // SAFETY: AREA_KEY holds an `Rc<AreaTips>` (see its definition).
    unsafe { widget.as_ref().set_data(AREA_KEY, tips) };
}

/// Show cards while the window is not focused, as a panel needs: it is never
/// the active window. Off by default, matching GTK. For the whole process,
/// every module included; call it once the display is open.
pub fn set_show_when_inactive(show: bool) {
    set_display_flag(SHOW_WHEN_INACTIVE_KEY, show);
}

/// Anchor cards at the pointer's column instead of the whole widget, and move
/// them along as it moves: a panel's wide buttons read better that way. Off by
/// default. For the whole process, as [`set_show_when_inactive`].
pub fn set_follow_pointer(follow: bool) {
    set_display_flag(FOLLOW_POINTER_KEY, follow);
}

/// Close every card now, as a press would: something no input event announced
/// (a popup, a window preview) is about to take its place.
pub fn hide_all() {
    ask_drawing_copy(HIDE_ALL_KEY);
}

/// Close the card of a control that fades under a resting pointer. The pointer
/// shows it again as it moves over the control once that is back.
pub(crate) fn hide_until_motion() {
    ask_drawing_copy(HIDE_UNTIL_MOTION_KEY);
}

/// Run the closure that the copy that installed the cards left under `key`.
fn ask_drawing_copy(key: &str) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    // SAFETY: both keys passed here hold an `Rc<dyn Fn()>` (see their definitions).
    let ask =
        unsafe { display.data::<Rc<dyn Fn()>>(key) }.map(|ask| unsafe { ask.as_ref() }.clone());
    if let Some(ask) = ask {
        ask();
    }
}

fn for_every_engine(act: fn(&Engine)) {
    ENGINES.with_borrow(|engines| {
        for engine in engines.iter().filter_map(Weak::upgrade) {
            act(&engine);
        }
    });
}

fn set_display_flag(key: &str, value: bool) {
    if let Some(display) = gdk::Display::default() {
        // SAFETY: the flag keys hold a `bool` (see their definitions).
        unsafe { display.set_data(key, value) };
    }
}

fn display_flag(key: &str) -> bool {
    gdk::Display::default().is_some_and(|display| {
        // SAFETY: the flag keys hold a `bool` (see their definitions).
        unsafe { display.data::<bool>(key) }.is_some_and(|flag| unsafe { *flag.as_ref() })
    })
}

fn attach(native: &gtk::Widget) {
    // The card is a popover too; it has nothing of its own to show.
    if native.has_css_class(CARD_CLASS) || engine(native).is_some() {
        return;
    }
    let engine = Rc::new(Engine {
        native: native.downgrade(),
        card: RefCell::default(),
        owner: RefCell::default(),
        area: RefCell::default(),
        owner_handlers: RefCell::default(),
        timer: OnceTimer::new(),
        shown: Cell::new(false),
        hidden_at: Cell::new(None),
        pressed: Cell::new(false),
        faded: Cell::new(false),
        pointer: Cell::default(),
        controllers: RefCell::default(),
        handlers: RefCell::default(),
    });

    let motion = gtk::EventControllerMotion::new();
    motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(&engine);
    motion.connect_enter(move |_, x, y| hovered(&weak, x, y));
    let weak = Rc::downgrade(&engine);
    motion.connect_motion(move |_, x, y| hovered(&weak, x, y));
    let weak = Rc::downgrade(&engine);
    motion.connect_leave(move |_| {
        if let Some(engine) = weak.upgrade() {
            engine.hide();
        }
    });
    // A click, a key, a scroll or a touch closes the card, as GTK's does.
    let input = gtk::EventControllerLegacy::new();
    input.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(&engine);
    input.connect_event(move |_, event| {
        if let Some(engine) = weak.upgrade()
            && closes_card(event.event_type())
        {
            engine.dismiss();
        }
        glib::Propagation::Proceed
    });
    for controller in [motion.upcast(), input.upcast::<gtk::EventController>()] {
        native.add_controller(controller.clone());
        engine.controllers.borrow_mut().push(controller);
    }
    let mut handlers = vec![native.connect_unrealize(detach)];
    if let Some(window) = native.downcast_ref::<gtk::Window>() {
        let weak = Rc::downgrade(&engine);
        handlers.push(window.connect_is_active_notify(move |window| {
            if !window.is_active()
                && !display_flag(SHOW_WHEN_INACTIVE_KEY)
                && let Some(engine) = weak.upgrade()
            {
                engine.hide();
            }
        }));
    }
    engine.handlers.replace(handlers);
    ENGINES.with_borrow_mut(|engines| {
        engines.retain(|engine| engine.strong_count() > 0);
        engines.push(Rc::downgrade(&engine));
    });
    // SAFETY: ENGINE_KEY holds an `Rc<Engine>` (see its definition).
    unsafe { native.set_data(ENGINE_KEY, engine) };
}

/// Undo [`attach`]; the next realize attaches again.
fn detach(native: &gtk::Widget) {
    // SAFETY: ENGINE_KEY holds an `Rc<Engine>` (see its definition).
    let Some(engine) = (unsafe { native.steal_data::<Rc<Engine>>(ENGINE_KEY) }) else {
        return;
    };
    engine.hide();
    if let Some(card) = engine.card.take() {
        card.popover.unparent();
    }
    for controller in engine.controllers.take() {
        native.remove_controller(&controller);
    }
    for handler in engine.handlers.take() {
        native.disconnect(handler);
    }
}

fn engine(native: &gtk::Widget) -> Option<Rc<Engine>> {
    // SAFETY: ENGINE_KEY holds an `Rc<Engine>` (see its definition).
    unsafe {
        native
            .data::<Rc<Engine>>(ENGINE_KEY)
            .map(|engine| engine.as_ref().clone())
    }
}

/// Take no pointer on the surface of `card`. GTK gives a popover's surface the
/// area of its card at every layout, even one that cannot be a target, and
/// big-compositor draws the frame of a submenu round such a popup of a menu.
fn leave_the_pointer(card: &gtk::Popover) {
    if let Some(surface) = card.surface() {
        surface.connect_layout(|surface, _, _| {
            surface.set_input_region(Some(&gtk::cairo::Region::create()));
        });
    }
}

fn closes_card(event: gdk::EventType) -> bool {
    matches!(
        event,
        gdk::EventType::ButtonPress
            | gdk::EventType::KeyPress
            | gdk::EventType::Scroll
            | gdk::EventType::TouchBegin
    )
}

fn hovered(engine: &Weak<Engine>, x: f64, y: f64) {
    if let Some(engine) = engine.upgrade() {
        engine.hovered(x, y);
    }
}

struct Engine {
    native: glib::WeakRef<gtk::Widget>,
    card: RefCell<Option<Card>>,
    owner: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
    /// The owner's tip under the pointer, for a widget with [`set_area_tips`].
    area: RefCell<Area>,
    owner_handlers: RefCell<Vec<glib::SignalHandlerId>>,
    timer: OnceTimer,
    shown: Cell<bool>,
    hidden_at: Cell<Option<Instant>>,
    /// Pressed on the current owner: no card until the pointer moves to another.
    pressed: Cell<bool>,
    /// Closed because the current owner faded: motion over it asks for the card
    /// again, unless a press came first.
    faded: Cell<bool>,
    /// Last pointer position, in the native's coordinates.
    pointer: Cell<(f64, f64)>,
    controllers: RefCell<Vec<gtk::EventController>>,
    handlers: RefCell<Vec<glib::SignalHandlerId>>,
}

struct Card {
    popover: gtk::Popover,
    icon: gtk::Image,
    label: gtk::Label,
}

impl Engine {
    fn hovered(self: &Rc<Self>, x: f64, y: f64) {
        let Some(native) = self.native.upgrade() else {
            return;
        };
        let moved = self.pointer.replace((x, y)) != (x, y);
        let (owner, area) = tip_owner(&native, x, y).unzip();
        let area = area.flatten();
        if let Some(owner) = &owner
            && area.is_none()
        {
            // Before GTK's own hover timer can fire for it.
            silence(owner);
        }
        // GTK repeats the motion of a resting pointer. One that moved may bring
        // the bar back, which hears of it after this.
        let faded = owner.as_ref().is_some_and(is_faded);
        if faded && !moved {
            self.fade();
            return;
        }
        let returns = self.faded.replace(false) && !self.pressed.get();
        if !returns && owner == self.owner() && area == *self.area.borrow() {
            if display_flag(FOLLOW_POINTER_KEY)
                && self.shown.get()
                && let Some(owner) = &owner
                && let Some(area) = self.anchor(&native, owner)
                && let Some(card) = self.card.borrow().as_ref()
                // GTK presents the popup again on every call, moved or not.
                && card.popover.pointing_to().1 != area
            {
                card.popover.set_pointing_to(Some(&area));
            }
            return;
        }
        let browsing = self.shown.get()
            || self
                .hidden_at
                .get()
                .is_some_and(|at| at.elapsed() < BROWSE_WINDOW);
        if owner.is_some() {
            // A card on screen moves to the next owner: popping it down and up
            // again would make the compositor a new surface for each one.
            self.release();
        } else {
            self.hide();
        }
        self.pressed.set(false);
        let Some(owner) = owner else {
            return;
        };
        self.owner.replace(Some(owner.downgrade()));
        self.area.replace(area);
        if browsing && !faded {
            self.show(true);
            return;
        }
        let weak = Rc::downgrade(self);
        self.timer.arm(SHOW_DELAY, move || {
            if let Some(engine) = weak.upgrade() {
                engine.show(false);
            }
        });
    }

    fn owner(&self) -> Option<gtk::Widget> {
        self.owner
            .borrow()
            .as_ref()
            .and_then(glib::WeakRef::upgrade)
    }

    fn show(self: &Rc<Self>, instant: bool) {
        if self.owner().as_ref().is_some_and(is_faded) {
            self.fade();
        } else if !self.present(instant) {
            self.popdown();
        }
    }

    /// Fill and point the card for the owner; false when it shows nothing.
    fn present(self: &Rc<Self>, instant: bool) -> bool {
        let (Some(native), Some(owner)) = (self.native.upgrade(), self.owner()) else {
            return false;
        };
        if self.pressed.get()
            || !owner.is_mapped()
            || popover_open(&native, &owner)
            || !(display_flag(SHOW_WHEN_INACTIVE_KEY) || active(&native))
        {
            return false;
        }
        let Some(area) = self.anchor(&native, &owner) else {
            return false;
        };
        let card = self.card(&native);
        let tip = self.area.borrow().clone();
        if !fill(&card, &owner, tip.as_ref()) {
            return false;
        }
        card.popover.set_pointing_to(Some(&area));
        card.popover.remove_css_class("visible");
        if instant {
            card.popover.add_css_class("instant");
        } else {
            card.popover.remove_css_class("instant");
        }
        card.popover.popup();
        card.popover.add_css_class("visible");
        self.shown.set(true);
        if tip.is_some() {
            return true;
        }

        // The text may change while the card shows (a play button becoming
        // pause): follow it.
        let mut handlers = self.owner_handlers.borrow_mut();
        for property in ["tooltip-text", "tooltip-markup"] {
            let weak = Rc::downgrade(self);
            handlers.push(owner.connect_notify_local(Some(property), move |owner, _| {
                let Some(engine) = weak.upgrade() else {
                    return;
                };
                let emptied = engine
                    .card
                    .borrow()
                    .as_ref()
                    .is_some_and(|card| !fill(card, owner, None));
                if emptied {
                    engine.hide();
                }
            }));
        }
        true
    }

    /// Where the card points: the owner or its tip's area, or with
    /// [`set_follow_pointer`] the pointer's column over its full height, so the
    /// card still pops above the whole of it or flips below it.
    fn anchor(&self, native: &gtk::Widget, owner: &gtk::Widget) -> Option<gdk::Rectangle> {
        let (x, y, width, height) = match self.area.borrow().as_ref() {
            Some((_, area)) => {
                let origin = graphene::Point::new(area.x() as f32, area.y() as f32);
                let origin = owner.compute_point(native, &origin)?;
                (
                    origin.x() as i32,
                    origin.y() as i32,
                    area.width(),
                    area.height(),
                )
            }
            None => {
                let bounds = owner.compute_bounds(native)?;
                let (x, y) = (bounds.x() as i32, bounds.y() as i32);
                (x, y, bounds.width() as i32, bounds.height() as i32)
            }
        };
        if !display_flag(FOLLOW_POINTER_KEY) {
            return Some(gdk::Rectangle::new(x, y, width, height));
        }
        let column = (self.pointer.get().0 as i32).clamp(x, x + width.max(1) - 1);
        Some(gdk::Rectangle::new(column, y, 1, height))
    }

    #[expect(
        clippy::expect_used,
        reason = "the card is made above when there is none"
    )]
    fn card(&self, native: &gtk::Widget) -> std::cell::Ref<'_, Card> {
        if self.card.borrow().is_none() {
            let popover = gtk::Popover::builder()
                .has_arrow(false)
                .autohide(false)
                .can_target(false)
                .can_focus(false)
                // GTK moves it below when there is no room above.
                .position(gtk::PositionType::Top)
                .css_classes([CARD_CLASS])
                .build();

            // The owner's own name and description already carry the text.
            // A role, not the hidden state: GTK resets that on every show.
            let icon = gtk::Image::builder()
                .accessible_role(gtk::AccessibleRole::None)
                .pixel_size(34)
                .valign(gtk::Align::Center)
                .css_classes(["big-tooltip-icon"])
                .build();
            // Expanding: a wrapping label in a box is otherwise given its
            // minimum width and leaves the card half empty.
            let label = gtk::Label::builder()
                .accessible_role(gtk::AccessibleRole::None)
                .max_width_chars(MAX_WIDTH_CHARS)
                .hexpand(true)
                .build();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.append(&icon);
            row.append(&label);
            popover.set_child(Some(&row));
            popover.connect_realize(leave_the_pointer);
            popover.set_parent(native);
            self.card.replace(Some(Card {
                popover,
                icon,
                label,
            }));
        }
        std::cell::Ref::map(self.card.borrow(), |card| {
            card.as_ref().expect("made above")
        })
    }

    /// Close the card for good on its owner: a press acted on it.
    fn dismiss(&self) {
        self.timer.cancel();
        self.pressed.set(true);
        self.popdown();
        // The next owner waits its delay, as after any action.
        self.hidden_at.set(None);
    }

    /// Close the card of an owner that faded, which shows it again once it is
    /// back, unless a press closed it.
    fn fade(&self) {
        if !self.pressed.get() {
            self.timer.cancel();
            self.popdown();
            self.faded.set(true);
        }
    }

    fn hide(&self) {
        self.release();
        self.popdown();
    }

    /// Let go of the owner, leaving the card as it is.
    fn release(&self) {
        self.timer.cancel();
        self.area.take();
        if let Some(owner) = self.owner.take().and_then(|owner| owner.upgrade()) {
            for handler in self.owner_handlers.take() {
                owner.disconnect(handler);
            }
        } else {
            self.owner_handlers.take();
        }
    }

    fn popdown(&self) {
        if self.shown.replace(false) {
            if let Some(card) = self.card.borrow().as_ref() {
                card.popover.popdown();
            }
            self.hidden_at.set(Some(Instant::now()));
        }
    }
}

/// The widget under `(x, y)` whose tooltip shows there: the nearest with a
/// tooltip text or a tip there, as GTK picks it (insensitive widgets explain
/// themselves too).
fn tip_owner(native: &gtk::Widget, x: f64, y: f64) -> Option<(gtk::Widget, Area)> {
    // GTK 4.24 enters a popover that maps under its grab at (-1, -1), where
    // `pick` finds its first button.
    if !native.contains(x, y) {
        return None;
    }
    let point = graphene::Point::new(x as f32, y as f32);
    let mut widget = native.pick(x, y, gtk::PickFlags::INSENSITIVE);
    while let Some(candidate) = widget {
        if &candidate == native {
            return None;
        }
        if let Some(tips) = area_tips(&candidate)
            && let Some(at) = native.compute_point(&candidate, &point)
            && let Some(tip) = tips(&candidate, f64::from(at.x()), f64::from(at.y()))
        {
            return Some((candidate, Some(tip)));
        }
        if has_tip(&candidate) {
            return Some((candidate, None));
        }
        widget = candidate.parent();
    }
    None
}

pub(crate) fn area_tips(widget: &gtk::Widget) -> Option<Rc<AreaTips>> {
    // SAFETY: AREA_KEY holds an `Rc<AreaTips>` (see its definition).
    unsafe {
        widget
            .data::<Rc<AreaTips>>(AREA_KEY)
            .map(|tips| tips.as_ref().clone())
    }
}

fn has_tip(widget: &gtk::Widget) -> bool {
    // A widget its program turned `has-tooltip` off on keeps it off.
    widget.has_tooltip()
        && widget
            .tooltip_markup()
            .or_else(|| widget.tooltip_text())
            .is_some_and(|text| !text.is_empty())
}

/// Answer GTK's tooltip query for `widget` with "no tooltip", once per
/// widget: the card shows instead. Stopping the emission skips GTK's default
/// handler, which would answer with the text.
fn silence(widget: &gtk::Widget) {
    // SAFETY: SILENCED_KEY holds a `bool` (see its definition).
    if unsafe { widget.data::<bool>(SILENCED_KEY).is_some() } {
        return;
    }
    // SAFETY: as above.
    unsafe { widget.set_data(SILENCED_KEY, true) };
    widget.connect_query_tooltip(|widget, _, _, _, _| {
        if has_tip(widget) {
            widget.stop_signal_emission_by_name("query-tooltip");
        }
        false
    });
}

/// Put `owner`'s tooltip, or its tip under the pointer, into the card; false
/// when it has none any more.
fn fill(card: &Card, owner: &gtk::Widget, area: Option<&(String, gdk::Rectangle)>) -> bool {
    // Cards with structure (an icon, bold or small lines) read from the left
    // and keep their lines; a plain sentence is centered and wraps. Plain lines
    // of their own (a list of choices) wrap too, but read from the left.
    let (left, wrap, icon) = match area {
        Some((text, _)) => {
            card.label.set_text(text);
            (text.contains('\n'), true, None)
        }
        None => {
            let markup = owner.tooltip_markup();
            let Some(text) = markup
                .clone()
                .or_else(|| owner.tooltip_text())
                .filter(|text| !text.is_empty())
            else {
                return false;
            };
            if markup.is_some() {
                card.label.set_markup(&text);
            } else {
                card.label.set_text(&text);
            }
            // SAFETY: ICON_KEY holds a `String` (see its definition).
            let icon = unsafe {
                owner
                    .data::<String>(ICON_KEY)
                    .map(|icon| icon.as_ref().clone())
            };
            let structured = icon.is_some() || markup.as_deref().is_some_and(is_structured);
            (structured || text.contains('\n'), !structured, icon)
        }
    };
    card.icon.set_visible(icon.is_some());
    card.icon.set_icon_name(icon.as_deref());
    card.label.set_wrap(wrap);
    card.label.set_xalign(if left { 0.0 } else { 0.5 });
    card.label.set_justify(if left {
        gtk::Justification::Left
    } else {
        gtk::Justification::Center
    });
    true
}

/// GTK keeps an escaped copy of plain text as the markup too; only real markup
/// has a tag.
fn is_structured(markup: &str) -> bool {
    markup.contains('<')
}

fn active(native: &gtk::Widget) -> bool {
    native
        .root()
        .and_downcast::<gtk::Window>()
        .is_none_or(|window| window.is_active())
}

/// Whether a card for `owner` would cover an open popover.
///
/// A popover parented to `owner`, menu or panel, opens beside it where the
/// card would. Elsewhere only menus count, popovers that close on a click
/// outside them, and not one that holds `owner`: the card explains its rows.
/// Another control's panel and the card itself stay open and
/// leave cards shown, though a menu inside a panel counts. Each popover
/// is a native of its own, so the walk starts at the window that holds
/// `native`: an owner in a panel sees a menu of the window and the other way
/// round. A popover off screen shows none of its children.
fn popover_open(native: &gtk::Widget, owner: &gtk::Widget) -> bool {
    if children(owner).any(|widget| widget.is::<gtk::Popover>() && widget.is_mapped()) {
        return true;
    }
    let Some(root) = native.root() else {
        return false;
    };
    let mut pending: Vec<gtk::Widget> = children(&root).collect();
    while let Some(widget) = pending.pop() {
        if let Some(popover) = widget.downcast_ref::<gtk::Popover>() {
            if !popover.is_mapped() {
                continue;
            }
            if popover.is_autohide() && !owner.is_ancestor(popover) {
                return true;
            }
        }
        pending.extend(children(&widget));
    }
    false
}

/// Give `widget` one name: the tooltip a person reads and the label a screen
/// reader announces, as [`accessible::name`](crate::accessible::name) sets it.
pub fn name_control(widget: &impl IsA<gtk::Widget>, label: &str) {
    let widget = widget.upcast_ref::<gtk::Widget>();
    widget.set_tooltip_text(Some(label));
    crate::accessible::name(widget, label);
}

/// Build an icon-only button with tooltip and accessible label set together.
///
/// The image child carries no `image-button` class, which
/// `ButtonBuilder::icon_name` adds unless `css_classes` replaces it; pass it in
/// `classes` for that narrower padding.
#[must_use]
pub fn icon_button(icon_name: &str, label: &str, classes: &[&str]) -> gtk::Button {
    let button = gtk::Button::builder()
        .child(&gtk::Image::from_icon_name(icon_name))
        .css_classes(classes)
        .build();
    name_control(&button, label);
    button
}

/// Build an icon-only menu button with tooltip and accessible label set together.
#[must_use]
pub fn icon_menu_button(icon_name: &str, label: &str, classes: &[&str]) -> gtk::MenuButton {
    let button = gtk::MenuButton::builder()
        .icon_name(icon_name)
        .css_classes(classes)
        .build();
    name_control(&button, label);
    button
}

/// Build an icon-only toggle button with tooltip and accessible label set
/// together, `active` as it starts. Its classes follow [`icon_button`]'s.
#[must_use]
pub fn icon_toggle_button(
    icon_name: &str,
    label: &str,
    active: bool,
    classes: &[&str],
) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::builder()
        .child(&gtk::Image::from_icon_name(icon_name))
        .css_classes(classes)
        .active(active)
        .build();
    name_control(&button, label);
    button
}

/// Build a menu button with app-owned child content and a shared tooltip and
/// accessible label policy.
#[must_use]
pub fn custom_menu_button(
    child: &impl IsA<gtk::Widget>,
    label: &str,
    classes: &[&str],
) -> gtk::MenuButton {
    let button = gtk::MenuButton::builder()
        .child(child)
        .css_classes(classes)
        .build();
    name_control(&button, label);
    button
}

/// Build a button with an icon, text label, tooltip, and accessible label.
#[must_use]
pub fn labeled_icon_button(
    icon_name: &str,
    label: &str,
    tooltip: &str,
    classes: &[&str],
) -> gtk::Button {
    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    inner.append(&gtk::Image::from_icon_name(icon_name));
    inner.append(&gtk::Label::new(Some(label)));

    let button = gtk::Button::builder()
        .child(&inner)
        .css_classes(classes)
        .build();
    button.set_tooltip_text(Some(tooltip));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{pump, watch};

    /// A module links its own copy of this crate and reaches the copy that
    /// draws only through the display: what it writes there, under the keys,
    /// is what the cards obey, and its `hide_all` closes them.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn other_copy_reaches_cards() {
        gtk::init().expect("a display");
        install();
        let display = gdk::Display::default().expect("a display");
        // SAFETY: the flag keys hold a `bool`, as the other copy writes them.
        unsafe { display.set_data(SHOW_WHEN_INACTIVE_KEY, true) };
        assert!(display_flag(SHOW_WHEN_INACTIVE_KEY));
        set_follow_pointer(true);
        assert!(display_flag(FOLLOW_POINTER_KEY));

        let owner = gtk::Button::with_label("Save");
        owner.set_tooltip_text(Some("Save the document"));
        let window = gtk::Window::builder().child(&owner).build();
        window.present();
        pump();
        let engine = engine(window.upcast_ref()).expect("attached at realize");
        engine
            .owner
            .replace(Some(owner.upcast_ref::<gtk::Widget>().downgrade()));
        engine.show(true);
        pump();
        assert!(engine.shown.get(), "an inactive window shows its card");
        hide_all();
        pump();
        assert!(!engine.shown.get(), "hide_all closed it");
        engine.show(true);
        assert!(!engine.shown.get(), "for good on this owner");
        set_follow_pointer(false);
        window.destroy();
        pump();
    }

    /// A bar that faded under a resting pointer gives its card back when the
    /// pointer moves; a press does not.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn faded_control_shows_card_again() {
        gtk::init().expect("a display");
        install();
        set_show_when_inactive(true);
        let owner = gtk::Button::with_label("Next");
        owner.set_tooltip_text(Some("Next picture"));
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.append(&owner);
        let window = gtk::Window::builder().child(&bar).build();
        window.present();
        pump();
        let engine = engine(window.upcast_ref()).expect("attached at realize");
        let bounds = owner.compute_bounds(&window).expect("in the window");
        let (x, y) = (
            f64::from(bounds.center().x()),
            f64::from(bounds.center().y()),
        );
        engine.hovered(x, y);
        engine.show(true);
        assert!(engine.shown.get());

        let waited = || big_testkit::harness::pump_until(|| !engine.timer.is_pending());
        let shown_after_fading = |then_pressed: bool| {
            bar.add_css_class(crate::immersion::BIG_MEDIA_CHROME_IDLE_CSS_CLASS);
            hide_until_motion();
            if then_pressed {
                hide_all();
            }
            engine.hovered(x + 1.0, y);
            assert!(waited() && !engine.shown.get(), "a tremble shows no card");
            // The motion that brings the bar back reaches the card before it.
            engine.hovered(x, y);
            bar.remove_css_class(crate::immersion::BIG_MEDIA_CHROME_IDLE_CSS_CLASS);
            waited() && engine.shown.get()
        };
        assert!(shown_after_fading(false), "the bar is back");
        assert!(!shown_after_fading(true), "a press on the faded control");
        engine.hovered(-1.0, -1.0);
        engine.hovered(x, y);
        assert!(waited() && engine.shown.get(), "the pointer came back");
        hide_all();
        assert!(!shown_after_fading(false), "a press closes it for good");
        window.destroy();
        pump();
    }

    /// A closed window lets go of its card and of the widget it was showing.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn closed_windows_release_their_card_and_owner() {
        gtk::init().expect("a display");
        install();
        set_show_when_inactive(true);
        let (windows, cards, owners) = (
            Rc::new(Cell::new(0)),
            Rc::new(Cell::new(0)),
            Rc::new(Cell::new(0)),
        );
        const CYCLES: u32 = 25;
        for _ in 0..CYCLES {
            let owner = gtk::Button::with_label("Save");
            owner.set_tooltip_text(Some("Save the document"));
            let window = gtk::Window::builder().child(&owner).build();
            window.present();
            pump();
            let engine = engine(window.upcast_ref()).expect("attached at realize");
            engine
                .owner
                .replace(Some(owner.upcast_ref::<gtk::Widget>().downgrade()));
            engine.show(false);
            pump();
            let card = engine
                .card
                .borrow()
                .as_ref()
                .map(|card| card.popover.clone());
            let card = card.expect("shown");
            assert!(card.is_visible());
            watch(&window, &windows);
            watch(&card, &cards);
            watch(&owner, &owners);
            drop((engine, card, owner));
            window.destroy();
            drop(window);
            pump();
        }
        assert_eq!(
            (windows.get(), cards.get(), owners.get()),
            (CYCLES, CYCLES, CYCLES)
        );
    }

    /// No card over a context menu, whether it is a second popover on a menu
    /// button (a tray icon) or parented to another widget (a shared menu); a
    /// panel that stays open leaves cards shown.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn open_context_menu_hides_card() {
        gtk::init().expect("a display");
        install();
        set_show_when_inactive(true);
        let tray = gtk::MenuButton::new();
        tray.set_tooltip_text(Some("Network"));
        let applet = gtk::Button::with_label("Volume");
        applet.set_tooltip_text(Some("Volume: 50 %"));
        let host = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        row.append(&tray);
        row.append(&applet);
        row.append(&host);
        let window = gtk::Window::builder().child(&row).build();
        window.present();
        pump();
        let engine = engine(window.upcast_ref()).expect("attached at realize");

        for (owner, parent) in [
            (
                tray.upcast_ref::<gtk::Widget>(),
                tray.upcast_ref::<gtk::Widget>(),
            ),
            (applet.upcast_ref(), host.upcast_ref()),
        ] {
            let menu = gtk::PopoverMenu::from_model(Some(&gtk::gio::Menu::new()));
            menu.set_parent(parent);
            menu.popup();
            pump();
            engine.owner.replace(Some(owner.downgrade()));
            engine.show(true);
            pump();
            assert!(!engine.shown.get(), "no card over the menu of {owner:?}");
            menu.popdown();
            menu.unparent();
            pump();
        }

        let mixer = gtk::Button::with_label("Mixer");
        mixer.set_tooltip_text(Some("Mixer"));
        let panel = gtk::Popover::builder()
            .autohide(false)
            .child(&mixer)
            .build();
        panel.set_parent(&host);
        panel.popup();
        pump();
        engine
            .owner
            .replace(Some(applet.upcast_ref::<gtk::Widget>().downgrade()));
        engine.show(true);
        pump();
        assert!(
            engine.shown.get(),
            "another control's panel leaves cards shown"
        );
        engine.popdown();
        pump();
        // A panel of the owner itself opens where its card would.
        let own = gtk::Popover::builder().autohide(false).build();
        own.set_parent(&applet);
        own.popup();
        pump();
        engine.show(true);
        pump();
        assert!(!engine.shown.get(), "no card over the owner's own panel");
        own.popdown();
        own.unparent();
        pump();

        // The panel is a native of its own: a menu inside it covers the
        // window's cards, and a menu of the window covers the panel's.
        let panel_engine = super::engine(panel.upcast_ref()).expect("attached at realize");
        for (engine, owner, parent) in [
            (
                &engine,
                applet.upcast_ref::<gtk::Widget>(),
                mixer.upcast_ref::<gtk::Widget>(),
            ),
            (&panel_engine, mixer.upcast_ref(), host.upcast_ref()),
        ] {
            let menu = gtk::PopoverMenu::from_model(Some(&gtk::gio::Menu::new()));
            menu.set_parent(parent);
            menu.popup();
            pump();
            engine.owner.replace(Some(owner.downgrade()));
            engine.show(true);
            pump();
            assert!(
                !engine.shown.get(),
                "no card for {owner:?} over the menu of {parent:?}"
            );
            menu.popdown();
            menu.unparent();
            pump();
        }
        panel.popdown();
        panel.unparent();
        set_show_when_inactive(false);
        window.destroy();
        pump();
    }

    /// A row of an open menu, or of a submenu beside it, explains itself: the
    /// menu that holds it is not one the card would cover.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn menu_row_shows_card() {
        gtk::init().expect("a display");
        install();
        set_show_when_inactive(true);
        let host = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let window = gtk::Window::builder().child(&host).build();
        window.present();
        pump();

        let door = gtk::Button::with_label("Tab Color");
        let off = gtk::Button::with_label("Move Right");
        off.set_tooltip_text(Some("This is the last tab"));
        off.set_sensitive(false);
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
        rows.append(&door);
        rows.append(&off);
        let menu = gtk::Popover::builder().child(&rows).build();
        menu.set_parent(&host);
        menu.popup();
        pump();
        let shows = |native: &gtk::Widget, owner: &gtk::Button| {
            let engine = engine(native).expect("attached at realize");
            engine
                .owner
                .replace(Some(owner.upcast_ref::<gtk::Widget>().downgrade()));
            engine.show(true);
            pump();
            let shown = engine.shown.get();
            engine.popdown();
            pump();
            shown
        };
        assert!(
            shows(menu.upcast_ref(), &off),
            "a card for a row of its menu"
        );

        let red = gtk::Button::with_label("Red");
        red.set_tooltip_text(Some("Red"));
        let submenu = gtk::Popover::builder().child(&red).build();
        submenu.set_parent(&door);
        submenu.popup();
        pump();
        assert!(
            shows(submenu.upcast_ref(), &red),
            "a card for a row of a submenu"
        );
        assert!(
            !shows(menu.upcast_ref(), &off),
            "no card under a submenu of another row"
        );
        submenu.popdown();
        submenu.unparent();
        menu.popdown();
        menu.unparent();
        set_show_when_inactive(false);
        window.destroy();
        pump();
    }

    /// GTK 4.24 enters a popover that maps under its grab at (-1, -1), before
    /// its first allocation, where `pick` finds its first button: no card is
    /// armed for it, and one is for the row under the pointer afterwards.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn popover_entered_outside_arms_no_card() {
        gtk::init().expect("a display");
        install();
        let host = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let window = gtk::Window::builder().child(&host).build();
        window.present();
        pump();
        let row = gtk::Button::with_label("Open");
        row.set_tooltip_text(Some("A row of the menu"));
        let menu = gtk::Popover::builder().child(&row).build();
        menu.set_parent(&host);
        let entered = Rc::new(RefCell::new(None));
        let seen = Rc::clone(&entered);
        menu.connect_map(move |menu| {
            let engine = engine(menu.upcast_ref()).expect("attached at realize");
            engine.hovered(-1.0, -1.0);
            seen.replace(Some(engine.owner()));
        });
        menu.popup();
        pump();
        assert_eq!(entered.take(), Some(None), "no owner outside the popover");

        let engine = engine(menu.upcast_ref()).expect("attached at realize");
        let center = graphene::Point::new(row.width() as f32 / 2.0, row.height() as f32 / 2.0);
        let inside = row
            .compute_point(&menu, &center)
            .expect("the row in its popover");
        engine.hovered(f64::from(inside.x()), f64::from(inside.y()));
        assert_eq!(
            engine.owner().as_ref(),
            Some(row.upcast_ref()),
            "the row inside it"
        );
        engine.popdown();
        menu.popdown();
        menu.unparent();
        window.destroy();
        pump();
    }

    /// GTK relates a labeled button to its label, which a screen reader reads
    /// over the label property.
    #[test]
    fn named_labeled_button_reads_its_name() {
        big_testkit::harness::require_gtk_test(|| {
            let toggle = gtk::ToggleButton::with_label("Read");
            name_control(&toggle, "Owner can read");
            let window = gtk::Window::builder().child(&toggle).build();
            window.present();
            big_testkit::harness::pump();
            assert!(!gtk::test_accessible_has_relation(
                &toggle,
                gtk::AccessibleRelation::LabelledBy
            ));
            assert!(big_testkit::harness::has_named_descendant(
                &toggle,
                gtk::AccessibleRole::ToggleButton,
                "Owner can read"
            ));
            window.destroy();
        });
    }

    #[test]
    fn only_real_markup_is_structured() {
        assert!(is_structured("<b>Volume</b>\n<small>50 %</small>"));
        assert!(!is_structured("Fish &amp; chips"));
        assert!(!is_structured("1 &lt; 2"));
    }

    /// An image child sized as `ButtonBuilder::icon_name` sizes it: the same
    /// classes, the same measure, with and without `image-button`.
    #[test]
    fn icon_button_matches_icon_name_builder() {
        big_testkit::harness::require_gtk_test(|| {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            let mut pairs = Vec::new();
            for classes in [&["flat"][..], &["flat", "circular"], &[]] {
                // `css_classes` replaces the `image-button` class that `icon_name` added.
                let replaced = gtk::Button::builder()
                    .icon_name("list-add-symbolic")
                    .css_classes(classes)
                    .build();
                pairs.push((replaced, icon_button("list-add-symbolic", "Add", classes)));
                let kept = gtk::Button::builder()
                    .icon_name("list-add-symbolic")
                    .build();
                for class in classes {
                    kept.add_css_class(class);
                }
                let mut with_image_class = vec!["image-button"];
                with_image_class.extend_from_slice(classes);
                pairs.push((
                    kept,
                    icon_button("list-add-symbolic", "Add", &with_image_class),
                ));
            }
            for (built, owned) in &pairs {
                row.append(built);
                row.append(owned);
            }
            let window = gtk::Window::builder().child(&row).build();
            window.present();
            big_testkit::harness::pump();
            for (built, owned) in &pairs {
                assert_eq!(built.css_classes(), owned.css_classes());
                for orientation in [gtk::Orientation::Horizontal, gtk::Orientation::Vertical] {
                    assert_eq!(
                        built.measure(orientation, -1),
                        owned.measure(orientation, -1),
                        "{:?}",
                        built.css_classes()
                    );
                }
            }
            window.destroy();
        });
    }
}
