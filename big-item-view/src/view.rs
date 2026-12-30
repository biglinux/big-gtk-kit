// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! The widget.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, pango};

use crate::draw;
use crate::{
    Composition, Corner, Geometry, IconFrame, ItemContent, ItemControl, ItemPresenter, TickMode,
};

/// Room around a section heading's words: above, and below them.
const HEADING_AIR: f32 = 16.0;
/// The sizes a tick's disc may take, in pixels: a smaller one would sit on
/// the item's edge, a larger one cover much of its picture.
const TICK_SIZES: std::ops::RangeInclusive<i32> = draw::SMALLEST_TICK as i32..=64;
const HEADING_BELOW: f32 = 4.0;

/// A press deferred to its release: what it does depends on whether the pointer
/// moved (a drag keeps the selection it started from).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pending {
    SelectOnly(u32),
    Toggle(u32),
    /// Shift on the empty part of a row; whether the rest is unselected.
    Range(u32, bool),
    /// The empty part of a selected row.
    Clear(u32),
    /// The second press of a double click on the empty part of a row.
    Open(u32),
    /// The press is this part's, and so is the release, whatever changed
    /// between them.
    Part(Part),
}

/// A part of an item that takes a press for itself; the press then neither
/// selects nor opens the item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    /// A tree row's expander.
    Expander,
    Cell {
        column: u32,
        value: u32,
    },
    Tick,
    /// An [`crate::ItemControl`], by its id.
    Control(u32),
}

/// An item's place and words, for what is asked of it besides drawing it.
struct LaidOut {
    /// Where its primary column starts, in the view's coordinates, and that
    /// column's size.
    origin: (f32, f32),
    primary: (f32, f32),
    title: pango::Layout,
    subtitle: Option<pango::Layout>,
    frame: IconFrame,
}

impl LaidOut {
    /// Item controls need no area of their own: they lie on the part of the
    /// picture inside the background (`draw::control_boxes`), which the card
    /// covers.
    fn card(&self, geometry: &Geometry, rtl: bool) -> graphene::Rect {
        let subtitle = self.subtitle.as_ref();
        draw::card(
            geometry,
            self.primary,
            rtl,
            self.frame,
            &self.title,
            subtitle,
        )
        .offset_r(self.origin.0, self.origin.1)
    }
}

/// What lies under a point of the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Under {
    Item(u32),
    /// In a list with columns and [`Geometry::hit_drawn_only`], the part of a row
    /// where its item draws nothing. The side margins belong to no row.
    EmptyPart(u32),
}

impl Under {
    /// The item itself, or the one whose row has its empty part there.
    pub(crate) fn position(self) -> u32 {
        match self {
            Self::Item(position) | Self::EmptyPart(position) => position,
        }
    }

    pub(crate) fn item(self) -> Option<u32> {
        match self {
            Self::Item(position) => Some(position),
            Self::EmptyPart(_) => None,
        }
    }

    /// The same place after `removed` items at `position` were replaced by
    /// `added`; `None` once its item is gone.
    pub(crate) fn remap(self, position: u32, removed: u32, added: u32) -> Option<Self> {
        let at = crate::layout::remap(self.position(), position, removed, added)?;
        Some(match self {
            Self::Item(_) => Self::Item(at),
            Self::EmptyPart(_) => Self::EmptyPart(at),
        })
    }
}

impl Pending {
    /// The same press after `removed` items at `position` were replaced by
    /// `added`; `None` once its item is gone.
    pub(crate) fn remap(self, position: u32, removed: u32, added: u32) -> Option<Self> {
        let at = |old| crate::layout::remap(old, position, removed, added);
        match self {
            Self::SelectOnly(old) => at(old).map(Self::SelectOnly),
            Self::Toggle(old) => at(old).map(Self::Toggle),
            Self::Open(old) => at(old).map(Self::Open),
            Self::Range(old, unselect_rest) => {
                at(old).map(|position| Self::Range(position, unselect_rest))
            }
            Self::Clear(old) => at(old).map(Self::Clear),
            Self::Part(_) => Some(self),
        }
    }
}

mod drawing;
mod imp;
mod measure;

glib::wrapper! {
    /// A drawn, virtualized view of many items. See the crate documentation.
    pub struct ItemView(ObjectSubclass<imp::ItemView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl ItemView {
    /// A view whose items `presenter` describes, laid out by `geometry`.
    #[must_use]
    pub fn new(presenter: Rc<dyn ItemPresenter>, geometry: Geometry) -> Self {
        let view: Self = glib::Object::new();
        view.imp().presenter.replace(Some(presenter));
        view.set_geometry(geometry);
        view
    }

    /// Draw colored icons through `loader`; without one, GTK's icon theme
    /// draws every icon.
    pub fn set_icon_loader(&self, loader: crate::IconLoader) {
        self.imp().icon_loader.set(Some(loader));
        self.imp().icons.borrow_mut().clear();
        self.queue_draw();
    }

    /// Show `model`, or nothing.
    pub fn set_model(&self, model: Option<&impl IsA<gtk::SelectionModel>>) {
        self.imp()
            .set_model(model.map(|model| model.as_ref().clone()));
    }

    /// The model shown.
    #[must_use]
    pub fn model(&self) -> Option<gtk::SelectionModel> {
        self.imp().model()
    }

    /// Lay the items out by `geometry`.
    pub fn set_geometry(&self, geometry: Geometry) {
        self.imp().set_geometry(geometry);
    }

    /// Where each column of a list with columns sits across a line, as (x,
    /// width) in the view's scrolled coordinates.
    #[must_use]
    pub fn column_spans(&self) -> Vec<(f32, f32)> {
        let imp = self.imp();
        let width = imp
            .metrics
            .borrow()
            .clone()
            .cell_size()
            .0
            .max(imp.cell_size().0);
        crate::draw::column_spans(
            &imp.geometry.borrow(),
            width,
            self.direction() == gtk::TextDirection::Rtl,
        )
    }

    /// Run `f` when the geometry changes, or the width a line is laid out at.
    pub fn connect_geometry_changed<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "geometry-changed",
            false,
            glib::closure_local!(move |view: &Self| f(view)),
        )
    }

    /// The geometry items are laid out by.
    #[must_use]
    pub fn geometry(&self) -> Geometry {
        self.imp().geometry.borrow().clone()
    }

    /// Activate on a single click instead of a double one: the release opens
    /// the item under the pointer. When the model changes between the press
    /// and the release, it opens that item only if it is the one pressed, so
    /// a re-sort keeps the click and a reload of new items drops it.
    pub fn set_single_click_activate(&self, single: bool) {
        self.imp().single_click.set(single);
    }

    /// Make a plain click, Space and the arrows act as they do with Ctrl held,
    /// for a gallery's selection mode: a click or Space adds the item to the
    /// selection or takes it out and keeps the rest, the arrows move without
    /// selecting, and a band from empty space adds what it meets. A click does
    /// not activate, Enter does, and every item shows its
    /// [`TickMode::Selection`] tick. With [`TickMode::Check`] Space is the
    /// selection's, so an item's own check answers to a click on it alone.
    pub fn set_toggle_selection(&self, toggle: bool) {
        if self.imp().toggle_selection.replace(toggle) != toggle {
            self.queue_draw();
        }
    }

    /// Shade every other row, which a long list of rows with columns needs for
    /// the eye to follow a line across.
    pub fn set_stripes(&self, stripes: bool) {
        self.imp().stripes.set(stripes);
        self.queue_draw();
    }

    /// Put each item's tick in `corner` of its background, its disc `size`
    /// pixels across, from 8 to 64 (a size outside is held to that range);
    /// a 16 pixel disc at the top start unless set. A selection tick is drawn
    /// smaller over a small picture, whose middle it leaves free. Its colors
    /// are the `tick-*` probes'.
    pub fn set_tick_placement(&self, corner: Corner, size: i32) {
        let imp = self.imp();
        let tick = draw::TickPlace {
            corner,
            size: size.clamp(*TICK_SIZES.start(), *TICK_SIZES.end()) as f32,
        };
        if imp.tick.replace(tick) != tick {
            imp.geometry_rev.set(imp.geometry_rev.get().wrapping_add(1));
            self.queue_draw();
        }
    }

    /// The tick's corner and its disc's size, as [`Self::set_tick_placement`]
    /// set them.
    #[must_use]
    pub fn tick_placement(&self) -> (Corner, i32) {
        let tick = self.imp().tick.get();
        (tick.corner, tick.size as i32)
    }

    /// Select by dragging a rectangle over the items from empty space.
    pub fn set_enable_rubberband(&self, enable: bool) {
        self.imp().rubberband.set(enable);
    }

    /// The actions a drag of the items offers its target, from the next drag
    /// on; a copy or a move unless set. A gallery of a folder the program
    /// owns offers a copy alone, so a file manager never takes a picture out
    /// of it.
    pub fn set_drag_actions(&self, actions: gdk::DragAction) {
        self.imp().drag_source.set_actions(actions);
    }

    /// Accept drops of `types`; the presenter decides where they may land.
    pub fn set_drop_types(&self, types: &[glib::Type], actions: gdk::DragAction) {
        crate::input::install_drop(self, types, actions);
    }

    /// Read the dragged value while the drag hovers, so that
    /// [`crate::ItemPresenter::drop_action`] can
    /// answer for it. Each hover then transfers a drag from another program,
    /// and a sandboxed one exports its files through the portal even when
    /// nothing is dropped: turn it on for small types such as a file list,
    /// and only for a presenter that answers. Off by default; off, the pointer
    /// shows a move until the drop.
    pub fn set_drop_preload(&self, preload: bool) {
        self.imp().drop_preload.set(preload);
        if !preload {
            // GTK's clearing of a value read on hover reaches only a preload.
            self.imp().drop_value.replace(None);
        }
        if let Some(target) = self.imp().drop_controller.get() {
            target.set_preload(preload);
        }
    }

    /// Ask [`crate::ItemPresenter::drop_action`]
    /// again for the drag over the view, when its answer changed while the
    /// pointer rests.
    pub fn update_drop_action(&self) {
        crate::input::update_drop_action(self);
    }

    /// Bring the item at `position` on screen, and focus or select it as `flags` say.
    pub fn scroll_to(&self, position: u32, flags: gtk::ListScrollFlags) {
        let imp = self.imp();
        if position >= imp.n_items() {
            return;
        }
        let selects = flags.contains(gtk::ListScrollFlags::SELECT);
        if selects {
            imp.anchor.set(Some(position));
        }
        if flags.contains(gtk::ListScrollFlags::FOCUS) {
            imp.set_cursor(Some(position));
            imp.keyboard_cursor.set(true);
            self.grab_focus();
        }
        crate::input::bring_into_view(self, position);
        // Last: a handler of the selection may put another model in.
        if selects && let Some(model) = imp.model() {
            model.select_item(position, true);
        }
    }

    /// Scroll to `offset` pixels from the start, once the items the model
    /// holds are laid out: for a consumer that puts a listing back where it was
    /// left, before the view knows how long the listing is. In a page that
    /// scrolls the whole view along, the page keeps its own position.
    pub fn scroll_to_offset(&self, offset: f64) {
        self.imp().reveal_after_layout.set(None);
        self.imp().offset_after_layout.set(Some(offset));
        self.queue_allocate();
    }

    /// Forget the keyboard cursor and scroll back to the first item: for a
    /// consumer that shows a different listing in the same view (another
    /// category), where following the old cursor's item would land mid-list.
    pub fn start_over(&self) {
        let imp = self.imp();
        imp.set_cursor(None);
        imp.anchor.set(None);
        imp.reveal_after_layout.set(None);
        imp.offset_after_layout.set(None);
        if let Some(adjustment) = imp.adjustment_along() {
            adjustment.set_value(adjustment.lower());
        }
    }

    /// Move the keyboard cursor one item or line the way `direction` points,
    /// as the arrow key would. `false` at the edge, for a consumer that walks
    /// the keyboard out of the view itself.
    pub fn step_cursor(&self, direction: gtk::DirectionType) -> bool {
        crate::input::step_cursor(self, direction)
    }

    /// The item the keyboard cursor is on.
    #[must_use]
    pub fn cursor(&self) -> Option<u32> {
        self.imp().cursor.get()
    }

    /// How many items one line holds: Up and Down move by this many.
    #[must_use]
    pub fn items_per_line(&self) -> u32 {
        self.imp().metrics.borrow().clone().items_per_line()
    }

    /// Where the item at `position` is drawn, in the view's coordinates.
    #[must_use]
    pub fn item_rect(&self, position: u32) -> Option<graphene::Rect> {
        let imp = self.imp();
        let rect = imp.with_runs(|runs| runs.rect(position))?;
        let scroll = imp.scroll();
        Some(graphene::Rect::new(
            rect.x - scroll.0,
            rect.y - scroll.1,
            rect.width,
            rect.height,
        ))
    }

    /// The item under `(x, y)` in the view's coordinates, if any: none where
    /// its cover ([`Self::cover`]) stands instead.
    #[must_use]
    pub fn position_at(&self, x: f64, y: f64) -> Option<u32> {
        match self.under(x, y)? {
            Under::Item(position) => Some(position),
            Under::EmptyPart(_) => None,
        }
    }

    /// What lies under `(x, y)` in the view's coordinates; `None` for the
    /// background and for a widget laid over the items.
    pub(crate) fn under(&self, x: f64, y: f64) -> Option<Under> {
        let imp = self.imp();
        let scroll = imp.scroll();
        let position =
            imp.with_runs(|runs| runs.position_at(x as f32 + scroll.0, y as f32 + scroll.1))?;
        // The cover is laid with the next allocation, and may be larger than
        // its item.
        if self.covered() == Some(position) || self.on_laid_widget(x, y) {
            return None;
        }
        if !self.hits_drawn_only() {
            return Some(Under::Item(position));
        }
        let point = graphene::Point::new(x as f32, y as f32);
        let drawn = self
            .drawn_areas(position)?
            .iter()
            .any(|area| area.contains_point(&point));
        // An expander and the cells that act are drawn outside the card.
        if drawn || crate::input::row_control_at(self, position, x, y).is_some() {
            return Some(Under::Item(position));
        }
        let geometry = imp.geometry.borrow();
        if geometry.columns.is_empty() {
            return None;
        }
        let row = self.item_rect(position)?;
        let margin = geometry.margin.1 as f32;
        (row.x() + margin..row.x() + row.width() - margin)
            .contains(&(x as f32))
            .then_some(Under::EmptyPart(position))
    }

    /// Where the item at `position`, `size` big, draws its picture and name:
    /// the primary span, past a tree row's expander.
    pub(crate) fn primary_of(
        &self,
        position: u32,
        geometry: &Geometry,
        size: (f32, f32),
    ) -> (f32, (f32, f32)) {
        let rtl = self.direction() == gtk::TextDirection::Rtl;
        let outer = draw::primary_span(geometry, size, rtl);
        match self
            .imp()
            .model()
            .and_then(|model| model.item(position))
            .and_then(|item| tree_of(&item))
        {
            Some((depth, _)) => draw::tree_span(outer, depth, rtl),
            None => outer,
        }
    }

    /// Whether only what an item draws is the item, and the rest of its cell
    /// the view's background (`Geometry::hit_drawn_only`).
    pub(crate) fn hits_drawn_only(&self) -> bool {
        self.imp().geometry.borrow().hit_drawn_only
    }

    /// What the item at `position` draws, in the view's coordinates: the card
    /// under its picture and words, and its tick.
    pub(crate) fn drawn_areas(&self, position: u32) -> Option<Vec<graphene::Rect>> {
        let imp = self.imp();
        let geometry = imp.geometry.borrow();
        let item = self.laid_out(position, &geometry)?;
        let rtl = self.direction() == gtk::TextDirection::Rtl;
        let mut areas = vec![item.card(&geometry, rtl)];
        if geometry.tick != TickMode::None {
            let tick = draw::tick_box(&geometry, imp.tick.get(), item.primary, rtl);
            areas.push(tick.offset_r(item.origin.0, item.origin.1));
        }
        Some(areas)
    }

    /// The part of its cell the item at `position` draws its picture and words
    /// on, in the view's coordinates: in a row, from the picture to the end of
    /// the longest line.
    #[must_use]
    pub fn drawn_rect(&self, position: u32) -> Option<graphene::Rect> {
        let geometry = self.imp().geometry.borrow();
        let rtl = self.direction() == gtk::TextDirection::Rtl;
        Some(self.laid_out(position, &geometry)?.card(&geometry, rtl))
    }

    /// Whether the name of the item at `position` is too long for its lines and
    /// is drawn cut.
    #[must_use]
    pub fn name_is_cut(&self, position: u32) -> bool {
        self.laid_out(position, &self.imp().geometry.borrow())
            .is_some_and(|item| item.title.is_ellipsized())
    }

    /// The item at `position` as last drawn, or as it would be now: a new shape
    /// drops the layouts until the next frame, and an item not drawn yet has
    /// none.
    fn laid_out(&self, position: u32, geometry: &Geometry) -> Option<LaidOut> {
        let imp = self.imp();
        let cell = self.item_rect(position)?;
        // In a row the card is in its primary column.
        let (offset, primary) = self.primary_of(position, geometry, (cell.width(), cell.height()));
        let item = imp.model()?.item(position)?;
        let key = item.as_ptr() as usize;
        let drawn = imp.cache.borrow().entries.get(&key).and_then(|entry| {
            let title = entry.title.clone()?;
            Some((title, entry.subtitle.clone(), entry.content.frame))
        });
        let (title, subtitle, frame) = drawn.unwrap_or_else(|| {
            let kept = imp
                .cache
                .borrow()
                .entries
                .get(&key)
                .map(|entry| entry.content.clone());
            let content = kept.unwrap_or_else(|| {
                let mut content = ItemContent::default();
                if let Some(presenter) = imp.presenter.borrow().clone() {
                    presenter.content(position, &presented(&item), &mut content);
                }
                content
            });
            let rtl = self.direction() == gtk::TextDirection::Rtl;
            let width = draw::text_box(geometry, primary, rtl).width();
            let (title, subtitle) =
                draw::word_layouts(&imp.font_contexts(), geometry, &content, width);
            (title, subtitle, content.frame)
        });
        Some(LaidOut {
            origin: (cell.x() + offset, cell.y()),
            primary,
            title,
            subtitle,
            frame,
        })
    }

    /// The first answer `pick` gives for a control of the item at `position`
    /// and where it is drawn, in the view's coordinates. The controls are the
    /// item's as last drawn, else as the presenter says now, since assistive
    /// technology asks about items off screen.
    pub(crate) fn find_control<R>(
        &self,
        position: u32,
        mut pick: impl FnMut(&ItemControl, graphene::Rect) -> Option<R>,
    ) -> Option<R> {
        let imp = self.imp();
        let item = imp.model()?.item(position)?;
        let cell = self.item_rect(position)?;
        let geometry = imp.geometry.borrow();
        let rtl = self.direction() == gtk::TextDirection::Rtl;
        let (offset, primary) = self.primary_of(position, &geometry, (cell.width(), cell.height()));
        let tick = draw::tick_area(&geometry, imp.tick.get(), primary, rtl);
        let mut search = |content: &ItemContent| {
            let area = draw::controls_area(&geometry, content.frame, primary, rtl);
            content
                .controls
                .iter()
                .zip(draw::control_boxes(
                    area,
                    draw::background(&geometry, primary),
                    &content.controls,
                    tick,
                    rtl,
                ))
                .find_map(|(control, spot)| {
                    pick(control, spot?.offset_r(cell.x() + offset, cell.y()))
                })
        };
        if let Some(found) = imp.drawn(&item, &mut search) {
            return found;
        }
        let presenter = imp.presenter.borrow().clone()?;
        let mut content = ItemContent::default();
        presenter.content(position, &presented(&item), &mut content);
        search(&content)
    }

    /// Where the name of the item at `position` is drawn, in the view's
    /// coordinates: the box its words are laid out in, as tall as the lines
    /// a name may take. `None` where the geometry draws no name.
    #[must_use]
    pub fn name_rect(&self, position: u32) -> Option<graphene::Rect> {
        let imp = self.imp();
        let cell = self.item_rect(position)?;
        let geometry = imp.geometry.borrow();
        if geometry.title_lines == 0 {
            return None;
        }
        let rtl = self.direction() == gtk::TextDirection::Rtl;
        let (offset, size) = self.primary_of(position, &geometry, (cell.width(), cell.height()));
        let words = draw::text_box(&geometry, size, rtl);
        let height = match geometry.composition {
            Composition::Stacked => imp.line_heights.get().0 * f32::from(geometry.title_lines),
            Composition::Inline | Composition::Card => words.height(),
        };
        Some(graphene::Rect::new(
            cell.x() + offset + words.x(),
            cell.y() + words.y(),
            words.width(),
            height,
        ))
    }

    /// Lay `editor` over the name of the item at `position`, in place of the
    /// name, until [`Self::end_editing`]. It follows the item through
    /// scrolling, and through a change to the model that moves it. Nothing
    /// is laid where the geometry draws no name (`title_lines` zero), as
    /// [`Self::name_rect`] says.
    pub fn begin_editing(&self, position: u32, editor: &impl IsA<gtk::Widget>) {
        self.end_editing();
        if self.imp().geometry.borrow().title_lines == 0 {
            return;
        }
        let Some(item) = self.imp().model().and_then(|model| model.item(position)) else {
            return;
        };
        editor.set_parent(self);
        self.imp().editing.replace(Some((
            Cell::new(Some(position)),
            item,
            editor.clone().upcast(),
        )));
        self.refresh(position..position + 1);
        self.queue_allocate();
    }

    /// Lay `footer` after the last item, scrolling with the items: under the
    /// rows, or past the last column of a flow that runs sideways. `None`
    /// takes it away. A widget has one parent, so a footer moving between
    /// views is taken from the first one before it is given to the next.
    pub fn set_footer(&self, footer: Option<&gtk::Widget>) {
        let imp = self.imp();
        if imp.footer.borrow().as_ref() == footer {
            return;
        }
        if let Some(old) = imp.footer.take() {
            old.unparent();
        }
        if let Some(footer) = footer {
            footer.set_parent(self);
            imp.footer.replace(Some(footer.clone()));
        }
        self.queue_resize();
    }

    /// Leave `pixels` of empty room after the last row (and the footer) of
    /// a flow that scrolls down, so the last rows can be scrolled out from
    /// under something floating over the view's foot. A sideways flow has
    /// no last row at its foot and takes none.
    pub fn set_end_room(&self, pixels: u32) {
        let room = pixels as f32;
        if self.imp().end_room.replace(room) != room {
            self.queue_resize();
        }
    }

    /// Take the editor away and draw the name again.
    pub fn end_editing(&self) {
        if let Some((position, _, editor)) = self.imp().editing.take() {
            editor.unparent();
            if let Some(position) = position.get() {
                self.refresh(position..position + 1);
            }
        }
    }

    /// Lay `widget` over the whole of the item at `position`, which is not
    /// drawn under it, until [`Self::uncover`]: a notice standing where the
    /// item was. It follows the item through scrolling and through a change
    /// to the model that moves it.
    pub fn cover(&self, position: u32, widget: &impl IsA<gtk::Widget>) {
        self.uncover();
        let Some(item) = self.imp().model().and_then(|model| model.item(position)) else {
            return;
        };
        widget.set_parent(self);
        self.imp().cover.replace(Some((
            Cell::new(Some(position)),
            item,
            widget.clone().upcast(),
        )));
        if self.imp().under.get().map(Under::position) == Some(position) {
            self.set_hover(None);
        }
        self.refresh(position..position + 1);
        self.queue_allocate();
    }

    /// The pointer is on `under` now. An item and the empty part of its row are
    /// tinted alike; `hover` is emitted for the item alone.
    pub(crate) fn set_hover(&self, under: Option<Under>) {
        let before = self.imp().under.replace(under);
        if before.map(Under::position) != under.map(Under::position) {
            self.queue_draw();
        }
        let position = under.and_then(Under::item);
        if before.and_then(Under::item) == position {
            return;
        }
        let (position, rect) = match position.and_then(|p| Some((p, self.item_rect(p)?))) {
            Some((p, rect)) => (p, rect),
            None => (gtk::INVALID_LIST_POSITION, graphene::Rect::zero()),
        };
        self.emit_by_name::<()>(
            "hover",
            &[
                &position,
                &f64::from(rect.x()),
                &f64::from(rect.y()),
                &f64::from(rect.width()),
                &f64::from(rect.height()),
            ],
        );
    }

    /// Take the cover away and draw its item again.
    pub fn uncover(&self) {
        if let Some((position, _, widget)) = self.imp().cover.take() {
            widget.unparent();
            if let Some(position) = position.get() {
                self.refresh(position..position + 1);
            }
        }
    }

    /// The position the item in `slot` is at now, found again when the model
    /// moved it and `None` while the model lacks it, with the widget laid over it.
    fn follow(&self, slot: &RefCell<Option<imp::Laid>>) -> Option<(Option<u32>, gtk::Widget)> {
        let (cached, item, widget) = slot
            .borrow()
            .as_ref()
            .map(|(at, item, widget)| (at.get(), item.clone(), widget.clone()))?;
        let model = self.imp().model();
        let position = match &model {
            Some(model) if cached.and_then(|at| model.item(at)).as_ref() == Some(&item) => cached,
            Some(model) => (0..model.n_items()).find(|at| model.item(*at).as_ref() == Some(&item)),
            None => None,
        };
        if position != cached
            && let Some((at, _, _)) = slot.borrow().as_ref()
        {
            at.set(position);
            if let Some(position) = position {
                self.refresh(position..position + 1);
            }
        }
        Some((position, widget))
    }

    /// Put the cover over its item, or out of sight while the item is.
    pub(crate) fn place_cover(&self) {
        let Some((position, widget)) = self.follow(&self.imp().cover) else {
            return;
        };
        let Some(rect) = position.and_then(|position| self.item_rect(position)) else {
            widget.set_child_visible(false);
            return;
        };
        widget.set_child_visible(true);
        let width =
            (rect.width().round() as i32).max(widget.measure(gtk::Orientation::Horizontal, -1).0);
        let height =
            (rect.height().round() as i32).max(widget.measure(gtk::Orientation::Vertical, width).0);
        widget.size_allocate(
            &gtk::Allocation::new(
                rect.x().round() as i32,
                rect.y().round() as i32,
                width,
                height,
            ),
            -1,
        );
    }

    /// Whether `(x, y)` is on the cover or the footer, whose own widgets take
    /// what happens there.
    pub(crate) fn on_laid_widget(&self, x: f64, y: f64) -> bool {
        let imp = self.imp();
        let cover = imp
            .cover
            .borrow()
            .as_ref()
            .map(|(_, _, cover)| cover.clone());
        let footer = imp.footer.borrow().clone();
        let point = graphene::Point::new(x as f32, y as f32);
        cover.into_iter().chain(footer).any(|widget| {
            widget.is_child_visible()
                && widget
                    .compute_bounds(self)
                    .is_some_and(|bounds| bounds.contains_point(&point))
        })
    }

    /// The position the cover stands on, which is drawn empty.
    pub(crate) fn covered(&self) -> Option<u32> {
        self.imp()
            .cover
            .borrow()
            .as_ref()
            .and_then(|(at, _, _)| at.get())
    }

    /// Put the editor over its item's name, or out of sight while the item is.
    fn place_editor(&self) {
        let Some((position, editor)) = self.follow(&self.imp().editing) else {
            return;
        };
        let Some(rect) = position.and_then(|position| self.name_rect(position)) else {
            editor.set_child_visible(false);
            return;
        };
        editor.set_child_visible(true);
        let inline = self.imp().geometry.borrow().composition == Composition::Inline;
        // A little wider than the words, so the text inside the editor's own
        // padding starts where the name did.
        let (grow, width) = (6.0_f32, rect.width() + 12.0);
        let (_, natural, _, _) = editor.measure(gtk::Orientation::Vertical, width as i32);
        let line = self.imp().line_heights.get().0;
        let y = if inline {
            rect.y() + (rect.height() - natural as f32) / 2.0
        } else {
            // Centered on the first line, and growing downwards from there: an
            // editor that wraps a long name must not climb over the icon.
            rect.y() + ((line - natural as f32) / 2.0).max(-4.0)
        };
        editor.size_allocate(
            &gtk::Allocation::new(
                (rect.x() - grow).round() as i32,
                y.round() as i32,
                width.round() as i32,
                natural,
            ),
            -1,
        );
    }

    /// The items on screen.
    #[must_use]
    pub fn visible_range(&self) -> Range<u32> {
        let imp = self.imp();
        imp.sections
            .borrow()
            .over(&imp.metrics.borrow().clone())
            .visible_range(imp.scroll())
    }

    /// Give each run of items a heading ([`ItemPresenter::section_title`]),
    /// when the model has sections. In a grid every run starts a line of its
    /// own; a column flow has no headings.
    pub fn set_sections(&self, sectioned: bool) {
        let imp = self.imp();
        if imp.sectioned.replace(sectioned) != sectioned {
            imp.find_sections();
        }
    }

    /// Ask the presenter again about `positions`, e.g. after a thumbnail arrived
    /// or a name changed.
    pub fn refresh(&self, positions: Range<u32>) {
        self.imp().refresh(positions);
    }

    /// Ask the presenter again about every item.
    pub fn refresh_all(&self) {
        self.imp().refresh_all();
    }

    /// Run `f` with the position of an item activated: double click (or single
    /// with [`Self::set_single_click_activate`]), Enter, spring-loaded drop.
    pub fn connect_activate<F: Fn(&Self, u32) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "activate",
            false,
            glib::closure_local!(move |view: &Self, position: u32| f(view, position)),
        )
    }

    /// Run `f` when a context menu is asked for at `(x, y)`, on an item or on
    /// empty space (`gtk::INVALID_LIST_POSITION`). With
    /// [`Geometry::hit_drawn_only`], the empty part of a row is empty space until the
    /// row is selected. A pointer or a finger asking for it has moved the cursor to
    /// the item, and a Shift range goes on from it.
    pub fn connect_context_menu<F: Fn(&Self, u32, f64, f64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_closure(
            "context-menu",
            false,
            glib::closure_local!(move |view: &Self, position: u32, x: f64, y: f64| f(
                view, position, x, y
            )),
        )
    }

    /// Run `f` when an item is middle-clicked.
    pub fn connect_middle_click<F: Fn(&Self, u32) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "middle-click",
            false,
            glib::closure_local!(move |view: &Self, position: u32| f(view, position)),
        )
    }

    /// Run `f` when the pointer enters an item (its rectangle in view
    /// coordinates) or leaves them all (`None`).
    pub fn connect_hover<F: Fn(&Self, Option<(u32, graphene::Rect)>) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_closure(
            "hover",
            false,
            glib::closure_local!(move |view: &Self,
                                       position: u32,
                                       x: f64,
                                       y: f64,
                                       w: f64,
                                       h: f64| {
                let hovered = (position != gtk::INVALID_LIST_POSITION).then(|| {
                    (
                        position,
                        graphene::Rect::new(x as f32, y as f32, w as f32, h as f32),
                    )
                });
                f(view, hovered);
            }),
        )
    }

    /// Run `f` with the new first position and count when the items on screen change.
    pub fn connect_visible_range_changed<F: Fn(&Self, Range<u32>) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_closure(
            "visible-range-changed",
            false,
            glib::closure_local!(move |view: &Self, first: u32, count: u32| f(
                view,
                first..first + count
            )),
        )
    }

    /// Run `f` on a click on a [`crate::ColumnShows::Stars`],
    /// [`crate::ColumnShows::Button`] or [`crate::ColumnShows::CellButton`]
    /// cell: the item's position, the column's id, and the star clicked (1 to
    /// 5; 0 for a button).
    pub fn connect_cell_pressed<F: Fn(&Self, u32, u32, u32) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_closure(
            "cell-pressed",
            false,
            glib::closure_local!(move |view: &Self, position: u32, column: u32, value: u32| {
                f(view, position, column, value);
            }),
        )
    }

    /// Run `f` on a click on an [`ItemControl`], by pointer or by assistive
    /// technology: the item's position and the control's id.
    pub fn connect_control_pressed<F: Fn(&Self, u32, u32) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_closure(
            "control-pressed",
            false,
            glib::closure_local!(move |view: &Self, position: u32, id: u32| f(view, position, id)),
        )
    }

    /// Run `f` when an item's own check is clicked ([`crate::TickMode::Check`]).
    pub fn connect_check_toggled<F: Fn(&Self, u32) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_closure(
            "check-toggled",
            false,
            glib::closure_local!(move |view: &Self, position: u32| f(view, position)),
        )
    }
}

/// A tree row's depth, and whether it is expanded when it can be.
pub(crate) fn tree_of(item: &glib::Object) -> Option<(u16, Option<bool>)> {
    let row = item.downcast_ref::<gtk::TreeListRow>()?;
    let depth = u16::try_from(row.depth()).unwrap_or(u16::MAX);
    Some((depth, row.is_expandable().then(|| row.is_expanded())))
}

/// What the presenter is asked about: the item a tree row holds, else the
/// model's item itself.
pub(crate) fn presented(item: &glib::Object) -> glib::Object {
    item.downcast_ref::<gtk::TreeListRow>()
        .and_then(gtk::TreeListRow::item)
        .unwrap_or_else(|| item.clone())
}
