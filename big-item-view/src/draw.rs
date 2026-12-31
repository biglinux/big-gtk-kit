// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! One item, drawn into a render node of its own.
//!
//! The node is kept and appended again, unchanged, on every frame the item looks
//! the same: GSK's diff of the new frame against the last then sees the same node
//! and damages nothing there. Only an item whose content, state or theme changed
//! is drawn again.

use gtk::prelude::*;
use gtk::{gdk, graphene, gsk, pango};

use crate::palette::{Palette, Role};
use crate::{
    Badge, ColumnShows, Composition, Corner, Geometry, Glyph, IconFrame, ItemContent, ItemControl,
    TickMode,
};

/// What decides how an item looks, beyond its content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct State {
    pub(crate) hovered: bool,
    pub(crate) selected: bool,
    pub(crate) cursor: bool,
    pub(crate) focus_visible: bool,
    pub(crate) view_focused: bool,
    pub(crate) drop_target: bool,
    /// One of the shaded rows of a striped list.
    pub(crate) striped: bool,
    /// An editor is laid over the name, which is therefore not drawn.
    pub(crate) editing: bool,
    /// A click toggles the item in the selection (`ItemView::set_toggle_selection`).
    pub(crate) toggling: bool,
    /// In a tree: the row's depth, and whether it is expanded when it can be.
    pub(crate) tree: Option<(u16, Option<bool>)>,
    /// The id of the item control being pressed.
    pub(crate) pressed: Option<u32>,
}

/// The picture, resolved for drawing.
pub(crate) enum Picture<'a> {
    None,
    Texture(&'a gdk::Texture),
    Paintable(&'a gtk::IconPaintable),
    Placeholder,
}

/// Everything drawing one item needs.
pub(crate) struct Item<'a> {
    pub(crate) size: (f32, f32),
    /// Where the picture and the name go: across the whole item, or in the
    /// primary column of a row ([`primary_span`]), past a tree row's expander.
    pub(crate) primary: (f32, (f32, f32)),
    /// The primary span before a tree row's indent: where its expander goes.
    pub(crate) outer: (f32, (f32, f32)),
    /// The other columns' words, one per column (`None` for the primary one).
    pub(crate) cells: &'a [Option<pango::Layout>],
    pub(crate) geometry: &'a Geometry,
    pub(crate) content: &'a ItemContent,
    pub(crate) title: &'a pango::Layout,
    pub(crate) subtitle: Option<&'a pango::Layout>,
    pub(crate) picture: Picture<'a>,
    pub(crate) palette: &'a Palette,
    pub(crate) state: State,
    pub(crate) tick: TickPlace,
    pub(crate) rtl: bool,
    pub(crate) display: &'a gdk::Display,
    pub(crate) scale: i32,
}

/// The item's background, inside its margins.
pub(crate) fn background(geometry: &Geometry, size: (f32, f32)) -> graphene::Rect {
    let (my, mx) = (geometry.margin.0 as f32, geometry.margin.1 as f32);
    graphene::Rect::new(
        mx,
        my,
        (size.0 - 2.0 * mx).max(0.0),
        (size.1 - 2.0 * my).max(0.0),
    )
}

/// What an item's tint and rings cover when only what it draws is the item
/// ([`Geometry::hit_drawn_only`]): its picture and its words, the way Dolphin
/// and Nautilus mark a selected file, and not the empty rest of its cell. In
/// the icon grid a card as wide as the cell and as tall as the lines the name
/// takes; in a row, from the picture to the end of the longest line, and
/// all a filling picture covers.
///
/// The same rectangle is what a press has to land in (`ItemView::drawn_rect`).
pub(crate) fn card(
    geometry: &Geometry,
    size: (f32, f32),
    rtl: bool,
    frame: IconFrame,
    title: &pango::Layout,
    subtitle: Option<&pango::Layout>,
) -> graphene::Rect {
    let bg = background(geometry, size);
    let pad = geometry.padding as f32;
    // Worked out left to right and mirrored once at the end.
    let words = text_box(geometry, size, false);
    let card = match geometry.composition {
        Composition::Stacked => {
            // A caption sits right under the name (`draw_words`).
            let name = if geometry.title_lines > 0 {
                title.pixel_extents().1.height() as f32
            } else {
                0.0
            };
            let text = name + subtitle.map_or(0.0, |line| line.pixel_extents().1.height() as f32);
            let bottom = (words.y() + text + pad).min(bg.y() + bg.height());
            graphene::Rect::new(bg.x(), bg.y(), bg.width(), (bottom - bg.y()).max(0.0))
        }
        Composition::Inline => {
            let widest = |layout: &pango::Layout| {
                layout
                    .lines_readonly()
                    .iter()
                    .map(|line| line.pixel_extents().1.width())
                    .max()
                    .unwrap_or(0) as f32
            };
            let name = if geometry.title_lines > 0 {
                widest(title)
            } else {
                0.0
            };
            let text = name.max(subtitle.map_or(0.0, widest)).min(words.width());
            let end = words.x() + text + pad;
            let rect = graphene::Rect::new(
                bg.x(),
                bg.y(),
                (end - bg.x()).clamp(0.0, bg.width()),
                bg.height(),
            );
            mirror(rect, size.0, rtl)
        }
        Composition::Card => bg,
    };
    if frame == IconFrame::Fill {
        card.union(&fill_box(geometry, size, rtl))
    } else {
        card
    }
}

/// Where the picture goes.
pub(crate) fn icon_box(geometry: &Geometry, size: (f32, f32), rtl: bool) -> graphene::Rect {
    let bg = background(geometry, size);
    let (w, h) = geometry.picture();
    let pad = geometry.padding as f32;
    let (x, y) = match geometry.composition {
        Composition::Stacked => (bg.x() + (bg.width() - w) / 2.0, bg.y() + pad),
        Composition::Inline => (bg.x() + pad, bg.y() + (bg.height() - h) / 2.0),
        Composition::Card => return body_box(geometry, size, rtl),
    };
    mirror(graphene::Rect::new(x, y, w, h), size.0, rtl)
}

/// Where an [`IconFrame::Fill`] picture goes: the item's background, short of
/// the gap before its words when the geometry keeps any.
pub(crate) fn fill_box(geometry: &Geometry, size: (f32, f32), rtl: bool) -> graphene::Rect {
    let bg = background(geometry, size);
    if geometry.composition == Composition::Card {
        return body_box(geometry, size, rtl);
    }
    if !geometry.draws_words() {
        return bg;
    }
    // Worked out left to right and mirrored once at the end.
    let words = text_box(geometry, size, false);
    let gap = geometry.gap as f32;
    let rect = match geometry.composition {
        Composition::Stacked => graphene::Rect::new(
            bg.x(),
            bg.y(),
            bg.width(),
            (words.y() - gap - bg.y()).max(0.0),
        ),
        Composition::Inline => graphene::Rect::new(
            bg.x(),
            bg.y(),
            (words.x() - gap - bg.x()).max(0.0),
            bg.height(),
        ),
        Composition::Card => bg,
    };
    mirror(rect, size.0, rtl)
}

/// Where a picture framed by `frame` goes.
pub(crate) fn picture_box(
    geometry: &Geometry,
    frame: IconFrame,
    size: (f32, f32),
    rtl: bool,
) -> graphene::Rect {
    if frame == IconFrame::Fill {
        fill_box(geometry, size, rtl)
    } else {
        icon_box(geometry, size, rtl)
    }
}

/// The corner radius a picture framed by `frame` is cut to.
fn picture_radius(geometry: &Geometry, frame: IconFrame) -> f32 {
    if frame == IconFrame::Fill {
        geometry.radius
    } else {
        8.0
    }
}

/// The disc an item's tint and rings take with [`Geometry::picture_disc`]:
/// centered on the picture, `padding` clear of it on every side, and inside the
/// item's background. `None` when no such disc goes around the whole picture (a
/// cell too narrow, a picture that is not square): an opaque picture would cover
/// a smaller one, so the item keeps its background's mark.
pub(crate) fn picture_disc(
    geometry: &Geometry,
    size: (f32, f32),
    rtl: bool,
) -> Option<graphene::Rect> {
    let icon = icon_box(geometry, size, rtl);
    let bg = background(geometry, size);
    let (x, y) = (icon.center().x(), icon.center().y());
    let r = (icon.width().max(icon.height()) / 2.0 + geometry.padding as f32)
        .min(x - bg.x())
        .min(bg.x() + bg.width() - x)
        .min(y - bg.y())
        .min(bg.y() + bg.height() - y);
    (r > icon.width().max(icon.height()) / 2.0)
        .then(|| graphene::Rect::new(x - r, y - r, 2.0 * r, 2.0 * r))
}

/// Where the words go: their box's origin and width.
pub(crate) fn text_box(geometry: &Geometry, size: (f32, f32), rtl: bool) -> graphene::Rect {
    let bg = background(geometry, size);
    let pad = geometry.padding as f32;
    let (w, h) = geometry.picture();
    let rect = match geometry.composition {
        Composition::Stacked => graphene::Rect::new(
            bg.x() + pad,
            bg.y() + pad + h + geometry.gap as f32,
            (bg.width() - 2.0 * pad).max(1.0),
            (bg.height() - 2.0 * pad - h - geometry.gap as f32).max(1.0),
        ),
        Composition::Inline => {
            let x = bg.x() + pad + w + geometry.gap as f32;
            graphene::Rect::new(
                x,
                bg.y() + pad,
                (bg.x() + bg.width() - pad - x).max(1.0),
                (bg.height() - 2.0 * pad).max(1.0),
            )
        }
        Composition::Card => return body_box(geometry, size, rtl),
    };
    mirror(rect, size.0, rtl)
}

/// A card's head line ([`Composition::Card`]): as tall as a control, across the
/// background inside its padding.
pub(crate) fn head_box(geometry: &Geometry, size: (f32, f32), rtl: bool) -> graphene::Rect {
    let bg = background(geometry, size);
    let pad = geometry.padding as f32;
    let rect = graphene::Rect::new(
        bg.x() + pad,
        bg.y() + pad,
        (bg.width() - 2.0 * pad).max(1.0),
        CONTROL_SIDE,
    );
    mirror(rect, size.0, rtl)
}

/// A card's body, under its head: where its picture or its name goes.
pub(crate) fn body_box(geometry: &Geometry, size: (f32, f32), rtl: bool) -> graphene::Rect {
    let bg = background(geometry, size);
    let pad = geometry.padding as f32;
    let top = bg.y() + pad + CONTROL_SIDE + geometry.gap as f32;
    let rect = graphene::Rect::new(
        bg.x() + pad,
        top,
        (bg.width() - 2.0 * pad).max(1.0),
        (bg.y() + bg.height() - pad - top).max(1.0),
    );
    mirror(rect, size.0, rtl)
}

/// Where an item's controls are laid out: on its picture, or along a card's head,
/// with the head's edges where a picture's inset would be.
pub(crate) fn controls_area(
    geometry: &Geometry,
    frame: IconFrame,
    size: (f32, f32),
    rtl: bool,
) -> graphene::Rect {
    if geometry.composition == Composition::Card {
        head_box(geometry, size, rtl).inset_r(-CONTROL_INSET, -CONTROL_INSET)
    } else {
        picture_box(geometry, frame, size, rtl)
    }
}

/// How wide an item's caption may run: a card's stops short of the controls
/// sharing its head line.
pub(crate) fn caption_width(geometry: &Geometry, words: f32, controls: usize) -> f32 {
    if geometry.composition == Composition::Card {
        let shown = controls.min(SHOWN_CONTROLS) as f32;
        (words - shown * (CONTROL_SIDE + CONTROL_GAP)).max(1.0)
    } else {
        words
    }
}

/// How far from its head line's left edge a card's caption starts: past the
/// controls laid from that side.
pub(crate) fn caption_start(controls: &[ItemControl], rtl: bool) -> f32 {
    let at_left = controls
        .iter()
        .take(SHOWN_CONTROLS)
        .filter(|control| matches!(control.corner, Corner::TopStart | Corner::BottomStart) != rtl)
        .count();
    at_left as f32 * (CONTROL_SIDE + CONTROL_GAP)
}

/// Which corner of the item its tick takes, and its disc's size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TickPlace {
    pub(crate) corner: Corner,
    pub(crate) size: f32,
}

/// The smallest disc a tick is drawn as.
pub(crate) const SMALLEST_TICK: f32 = 8.0;

/// Where a tick goes unless the consumer says otherwise.
pub(crate) const TICK: TickPlace = TickPlace {
    corner: Corner::TopStart,
    size: 16.0,
};

/// A square `side` wide in `corner` of `area`, `inset` in from both its
/// edges; a trailing one at the end, halfway down.
fn corner_spot(
    area: &graphene::Rect,
    corner: Corner,
    side: f32,
    inset: f32,
    rtl: bool,
) -> graphene::Rect {
    let left = area.x() + inset;
    let right = area.x() + area.width() - inset - side;
    let (start, end) = if rtl { (right, left) } else { (left, right) };
    let top = area.y() + inset;
    let bottom = area.y() + area.height() - inset - side;
    let (x, y) = match corner {
        Corner::TopStart => (start, top),
        Corner::TopEnd => (end, top),
        Corner::BottomStart => (start, bottom),
        Corner::BottomEnd => (end, bottom),
        Corner::Trailing => (end, area.y() + (area.height() - side) / 2.0),
    };
    graphene::Rect::new(x, y, side, side)
}

/// How wide the tick's disc is on this item. A selection tick over a small
/// picture shrinks until its hotspot ends short of the picture's middle, where
/// a press takes or opens the item.
fn tick_side(geometry: &Geometry, tick: TickPlace, size: (f32, f32)) -> f32 {
    if geometry.tick != TickMode::Selection {
        return tick.size;
    }
    let bg = background(geometry, size);
    let middle = icon_box(geometry, size, false).center();
    let across = match tick.corner {
        Corner::TopStart | Corner::BottomStart => middle.x() - bg.x(),
        Corner::TopEnd | Corner::BottomEnd | Corner::Trailing => bg.x() + bg.width() - middle.x(),
    };
    let down = match tick.corner {
        Corner::TopStart | Corner::TopEnd => middle.y() - bg.y(),
        Corner::BottomStart | Corner::BottomEnd => bg.y() + bg.height() - middle.y(),
        Corner::Trailing => 0.0,
    };
    // The hotspot ends 1.25 discs and a pixel in from the corner (`tick_box`).
    let most = ((across.max(down) - 2.0) / 1.25).floor();
    tick.size.min(most.max(SMALLEST_TICK))
}

/// The tick's hotspot: a pixel around its disc, which sits a quarter of its
/// size in from the item's corner.
pub(crate) fn tick_box(
    geometry: &Geometry,
    tick: TickPlace,
    size: (f32, f32),
    rtl: bool,
) -> graphene::Rect {
    let bg = background(geometry, size);
    let side = tick_side(geometry, tick, size);
    corner_spot(&bg, tick.corner, side + 2.0, side / 4.0 - 1.0, rtl)
}

/// The tick's hotspot, where items carry a tick.
pub(crate) fn tick_area(
    geometry: &Geometry,
    tick: TickPlace,
    size: (f32, f32),
    rtl: bool,
) -> Option<graphene::Rect> {
    (geometry.tick != TickMode::None).then(|| tick_box(geometry, tick, size, rtl))
}

fn mirror(rect: graphene::Rect, width: f32, rtl: bool) -> graphene::Rect {
    if rtl {
        graphene::Rect::new(
            width - rect.x() - rect.width(),
            rect.y(),
            rect.width(),
            rect.height(),
        )
    } else {
        rect
    }
}

fn rounded(rect: &graphene::Rect, radius: f32) -> gsk::RoundedRect {
    let radius = radius
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0)
        .max(0.0);
    gsk::RoundedRect::from_rect(*rect, radius)
}

fn ring(
    snapshot: &gtk::Snapshot,
    rect: &graphene::Rect,
    radius: f32,
    width: f32,
    color: gdk::RGBA,
) {
    snapshot.append_border(
        &rounded(rect, radius),
        &[width, width, width, width],
        &[color, color, color, color],
    );
}

/// One level of a tree: how far a child row is pushed in, and the side of the
/// expander's box.
pub(crate) const TREE_STEP: f32 = 16.0;

/// A tree row's primary span, pushed in past its depth and its expander.
pub(crate) fn tree_span(primary: (f32, (f32, f32)), depth: u16, rtl: bool) -> (f32, (f32, f32)) {
    let inset = TREE_STEP * f32::from(depth.saturating_add(1));
    let (x, (width, height)) = primary;
    let x = if rtl { x } else { x + inset };
    (x, ((width - inset).max(0.0), height))
}

/// Where a tree row's expander is, in the item's coordinates; `primary` is
/// the span before [`tree_span`].
pub(crate) fn expander_box(
    geometry: &Geometry,
    primary: (f32, (f32, f32)),
    depth: u16,
    rtl: bool,
) -> graphene::Rect {
    let (x, (width, height)) = primary;
    let level = geometry.margin.1 as f32 + TREE_STEP * f32::from(depth);
    let x = if rtl {
        x + width - level - TREE_STEP
    } else {
        x + level
    };
    graphene::Rect::new(x, (height - TREE_STEP) / 2.0, TREE_STEP, TREE_STEP)
}

/// The side of a star in a [`ColumnShows::Stars`] column, and of a
/// [`ColumnShows::Button`]'s icon.
pub(crate) const CELL_ICON: f32 = 14.0;

/// Where a column's icons go: `count` of them, side by side, placed in the
/// column `(x, width)` by its `xalign`; the first icon's box.
pub(crate) fn cell_icons(
    geometry: &Geometry,
    column: &crate::Column,
    (x, width): (f32, f32),
    height: f32,
    count: usize,
    rtl: bool,
) -> graphene::Rect {
    let pad = geometry.padding as f32;
    let row = CELL_ICON * count as f32;
    let slack = (width - 2.0 * pad - row).max(0.0);
    let align = if rtl {
        1.0 - column.xalign
    } else {
        column.xalign
    };
    graphene::Rect::new(
        x + pad + slack * align,
        (height - CELL_ICON) / 2.0,
        CELL_ICON,
        CELL_ICON,
    )
}

/// Which star, 1 to 5, is at `x` (in the item's coordinates) of a
/// [`ColumnShows::Stars`] column `(x, width)`; `None` between or beside them.
pub(crate) fn star_at(
    geometry: &Geometry,
    column: &crate::Column,
    span: (f32, f32),
    height: f32,
    x: f32,
    rtl: bool,
) -> Option<u8> {
    let first = cell_icons(geometry, column, span, height, 5, rtl);
    let slot = ((x - first.x()) / CELL_ICON).floor();
    if !(0.0..5.0).contains(&slot) {
        return None;
    }
    let slot = slot as u8;
    Some(if rtl { 5 - slot } else { slot + 1 })
}

/// The side of an item control's disc.
const CONTROL_SIDE: f32 = 28.0;
/// The side of the icon on it.
const CONTROL_ICON: f32 = 16.0;
/// How far in from the picture's corner the first control of a corner sits.
const CONTROL_INSET: f32 = 6.0;
/// The room between two controls in one corner.
const CONTROL_GAP: f32 = 4.0;

/// The most controls an item shows; they are laid out with no allocation.
const SHOWN_CONTROLS: usize = 8;

/// How many controls fit one after another along `span` pixels; a 64th of a
/// pixel of rounding drops none.
fn controls_along(span: f32) -> usize {
    let past_first = span + 1.0 / 64.0 - CONTROL_SIDE;
    if !past_first.is_finite() || past_first < 0.0 {
        0
    } else {
        (past_first / (CONTROL_SIDE + CONTROL_GAP)).floor() as usize + 1
    }
}

/// Where each of `controls` is drawn on `picture`, in their order: the first
/// spot from its corner, along rows away from that corner's edge, inside the
/// picture's inset and clear of `tick` and of earlier controls; `None` where none is.
/// Only the part of `picture` on the item's `background` takes controls: a
/// picture wider than that would put them where a press finds a neighbor, a
/// column or no item.
pub(crate) fn control_boxes(
    picture: graphene::Rect,
    background: graphene::Rect,
    controls: &[ItemControl],
    tick: Option<graphene::Rect>,
    rtl: bool,
) -> impl Iterator<Item = Option<graphene::Rect>> + '_ {
    let picture = picture
        .intersection(&background)
        .unwrap_or_else(graphene::Rect::zero);
    let mut placed = [graphene::Rect::zero(); SHOWN_CONTROLS];
    let mut count = 0;
    let step = CONTROL_SIDE + CONTROL_GAP;
    let room = picture.inset_r(CONTROL_INSET, CONTROL_INSET);
    controls.iter().map(move |control| {
        if count == SHOWN_CONTROLS {
            return None;
        }
        let at_start = matches!(control.corner, Corner::TopStart | Corner::BottomStart);
        let inward = if at_start != rtl { step } else { -step };
        let away = match control.corner {
            Corner::BottomStart | Corner::BottomEnd => -step,
            Corner::TopStart | Corner::TopEnd | Corner::Trailing => step,
        };
        // The corner's spot sits on the room's edges, but a trailing one
        // halfway down.
        let corner = corner_spot(&picture, control.corner, CONTROL_SIDE, CONTROL_INSET, rtl);
        let slots = controls_along(room.width());
        let rows = controls_along(match control.corner {
            Corner::Trailing => room.y() + room.height() - corner.y(),
            Corner::TopStart | Corner::TopEnd | Corner::BottomStart | Corner::BottomEnd => {
                room.height()
            }
        });
        let spot = (0..rows)
            .flat_map(|row| {
                (0..slots).map(move |slot| corner.offset_r(inward * slot as f32, away * row as f32))
            })
            .find(|spot| {
                tick.is_none_or(|tick| spot.intersection(&tick).is_none())
                    && placed[..count]
                        .iter()
                        .all(|other| spot.intersection(other).is_none())
            });
        if let Some(spot) = spot {
            placed[count] = spot;
            count += 1;
        }
        spot
    })
}

/// What takes a press for the control drawn at `spot`: its disc's square and
/// half the room between two controls on every side.
pub(crate) fn control_target(spot: &graphene::Rect) -> graphene::Rect {
    spot.inset_r(-CONTROL_GAP / 2.0, -CONTROL_GAP / 2.0)
}

/// Whether an item in `state` shows the tick of [`TickMode::Selection`], which is also
/// whether a press there is the tick's.
pub(crate) fn selection_tick_shown(state: State) -> bool {
    !state.editing
        && (state.hovered
            || state.toggling
            || (state.selected && state.cursor && state.focus_visible))
}

/// Whether an item in `state` shows `control`, which is also whether a press
/// there is the control's. None while the item's name is edited.
pub(crate) fn control_shown(control: &ItemControl, state: State) -> bool {
    !state.editing
        && (control.always
            || control.on == Some(true)
            || state.hovered
            || (state.cursor && state.focus_visible))
}

/// How big a [`Corner::Trailing`] mark is; the name leaves room for it.
pub(crate) const TRAILING_BADGE: f32 = 16.0;

/// How wide the frame at a picture's edge is, for the selection and the keyboard.
const PICTURE_FRAME: f32 = 3.0;

/// How wide it is on a selected picture the keyboard is on, so selecting it shows.
const CHOSEN_FRAME: f32 = 5.0;

/// The keyboard's ring over a picture: a frame `frame` wide with a white line inside
/// it, and a shadow inside that. The line tells it from the selection's frame, and shows
/// on a dark picture as the frame and the shadow do on a light one.
fn picture_ring(
    snapshot: &gtk::Snapshot,
    picture: &graphene::Rect,
    radius: f32,
    frame: f32,
    color: gdk::RGBA,
) {
    let inside = |inset: f32| (picture.inset_r(inset, inset), radius - inset);
    let line = 2.0;
    let (shaded, shaded_radius) = inside(frame + line);
    snapshot.append_inset_shadow(
        &rounded(&shaded, shaded_radius),
        &gdk::RGBA::BLACK.with_alpha(0.45),
        0.0,
        0.0,
        0.0,
        6.0,
    );
    let (lined, lined_radius) = inside(frame);
    ring(snapshot, &lined, lined_radius, line, gdk::RGBA::WHITE);
    ring(snapshot, picture, radius, frame, color);
}

/// Draw `item` and return its node.
pub(crate) fn item_node(item: &Item<'_>) -> Option<gsk::RenderNode> {
    let snapshot = gtk::Snapshot::new();
    let geometry = item.geometry;
    let palette = item.palette;
    let state = item.state;
    // A row is tinted whole, also where only its picture and name are hit.
    let card_marks = geometry.hit_drawn_only && geometry.columns.is_empty();
    let bg = if card_marks {
        card(
            geometry,
            item.primary.1,
            item.rtl,
            item.content.frame,
            item.title,
            item.subtitle,
        )
        .offset_r(item.primary.0, 0.0)
    } else {
        background(geometry, item.size)
    };
    let disc = geometry
        .picture_disc
        .then(|| picture_disc(geometry, item.primary.1, item.rtl))
        .flatten()
        .map(|disc| disc.offset_r(item.primary.0, 0.0));
    let (mark, radius) = match disc {
        Some(disc) => (disc, disc.width() / 2.0),
        None => (bg, geometry.radius),
    };

    // The tint of the whole item: dropping onto it, selected, hovered. None
    // while its name is being edited: the editor is what the eye must find,
    // and a tinted, ringed card behind it only competes with it.
    let fill = if state.editing {
        None
    } else if state.drop_target {
        Some(palette.get(Role::DropFill))
    } else if state.selected {
        Some(palette.get(Role::SelectedFill))
    } else if state.cursor && state.focus_visible && palette.get(Role::CursorFill).alpha() > 0.0 {
        // Where the keyboard is, washed as well as ringed, for a consumer
        // whose items are never selected (a launcher).
        Some(palette.get(Role::CursorFill))
    } else if state.hovered {
        Some(palette.get(Role::HoverFill))
    } else {
        None
    };
    // A card stands on its own fill and edge, whatever its state tints over them.
    if geometry.composition == Composition::Card {
        snapshot.push_rounded_clip(&rounded(&bg, geometry.radius));
        snapshot.append_color(&palette.get(Role::CardFill), &bg);
        snapshot.pop();
        ring(
            &snapshot,
            &bg,
            geometry.radius,
            1.0,
            palette.get(Role::CardEdge),
        );
    }
    // A stripe shades the row, whatever shape the item's own mark takes.
    let stripe = (fill.is_none() && state.striped)
        .then(|| (palette.get(Role::StripeFill), bg, geometry.radius));
    if let Some((fill, shape, radius)) = fill.map(|fill| (fill, mark, radius)).or(stripe) {
        snapshot.push_rounded_clip(&rounded(&shape, radius));
        snapshot.append_color(&fill, &shape);
        snapshot.pop();
    }
    // A card around what the item draws is its own mark, as in Dolphin, and a
    // cover's own frame already marks it: a second ring there is noise.
    let photograph = matches!(item.content.frame, IconFrame::Cover | IconFrame::Fill);
    // A picture filling the item would cover a ring drawn under it; a card's picture
    // fills only its body, and the ring goes around the card.
    let ring_over_picture =
        item.content.frame == IconFrame::Fill && geometry.composition != Composition::Card;
    let ring_role = if state.editing {
        None
    } else if state.drop_target {
        Some(Role::DropRing)
    } else if state.cursor && state.focus_visible {
        Some(Role::FocusRing)
    } else if state.selected && state.view_focused && !photograph && !card_marks {
        Some(Role::SelectedFocusRing)
    } else {
        None
    };
    if let Some(role) = ring_role
        && !ring_over_picture
    {
        ring(&snapshot, &mark, radius, 2.0, palette.get(role));
    }

    if let Some((depth, Some(expanded))) = state.tree {
        let spot = expander_box(geometry, item.outer, depth, item.rtl);
        let name = match (expanded, item.rtl) {
            (true, _) => "pan-down-symbolic",
            (false, false) => "pan-end-symbolic",
            (false, true) => "pan-start-symbolic",
        };
        symbolic_at(&snapshot, item, name, &spot, palette.get(Role::TextDim));
    }

    // The picture, the name and their marks, in the primary column of a row.
    snapshot.save();
    snapshot.translate(&graphene::Point::new(item.primary.0, 0.0));
    let icon = picture_box(geometry, item.content.frame, item.primary.1, item.rtl);
    if item.content.dimmed {
        snapshot.push_opacity(0.55);
        snapshot.push_color_matrix(&grayscale(), &graphene::Vec4::zero());
    }
    // A card's body holds its picture or its name, never a themed icon over words.
    if geometry.composition != Composition::Card || matches!(item.picture, Picture::Texture(_)) {
        draw_picture(&snapshot, item, &icon);
    }
    if let Some(overlay) = &item.content.overlay {
        let scale = item.scale.max(1) as f32;
        let natural = (
            overlay.width() as f32 / scale,
            overlay.height() as f32 / scale,
        );
        let fill = item.content.frame == IconFrame::Fill;
        if fill {
            snapshot.push_rounded_clip(&rounded(&icon, geometry.radius));
        }
        append_texture(&snapshot, overlay, &fitted(natural, &icon), scale);
        if fill {
            snapshot.pop();
        }
    }
    // A cover is a photograph, and a tint over it hides the thing being
    // chosen: the chosen one is framed as well, focused or not.
    if photograph && state.selected && !(ring_over_picture && ring_role.is_some()) {
        ring(
            &snapshot,
            &icon,
            picture_radius(geometry, item.content.frame),
            PICTURE_FRAME,
            palette.get(Role::SelectedFocusRing),
        );
    }
    if item.content.dimmed {
        snapshot.pop();
        snapshot.pop();
    }
    if let Some(role) = ring_role
        && ring_over_picture
    {
        let frame = if state.selected {
            CHOSEN_FRAME
        } else {
            PICTURE_FRAME
        };
        picture_ring(&snapshot, &icon, geometry.radius, frame, palette.get(role));
    }
    for badge in &item.content.badges {
        draw_badge(&snapshot, item, &icon, badge);
    }
    let controls = &item.content.controls;
    if !controls.is_empty() {
        let tick = tick_area(geometry, item.tick, item.primary.1, item.rtl);
        let area = controls_area(geometry, item.content.frame, item.primary.1, item.rtl);
        for (control, spot) in controls.iter().zip(control_boxes(
            area,
            background(geometry, item.primary.1),
            controls,
            tick,
            item.rtl,
        )) {
            if let Some(spot) = spot
                && control_shown(control, state)
            {
                draw_control(&snapshot, item, &spot, control);
            }
        }
    }

    if !state.editing {
        draw_words(&snapshot, item);
    }

    match geometry.tick {
        TickMode::Selection if selection_tick_shown(state) => {
            draw_tick(&snapshot, item, state.selected);
        }
        TickMode::Check => draw_tick(&snapshot, item, item.content.checked.unwrap_or(false)),
        _ => {}
    }
    snapshot.restore();
    draw_cells(&snapshot, item);
    snapshot.to_node()
}

/// Where each column sits across a row `row_width` wide, as (x, width) in the
/// columns' order; mirrored in right-to-left. The first column that expands
/// takes what the others leave.
pub(crate) fn column_spans(geometry: &Geometry, row_width: f32, rtl: bool) -> Vec<(f32, f32)> {
    let mx = geometry.margin.1 as f32;
    let total: f32 = geometry
        .columns
        .iter()
        .map(|column| column.width as f32)
        .sum();
    let extra = (row_width - 2.0 * mx - total).max(0.0);
    let grows = geometry.columns.iter().position(|column| column.expand);
    let mut x = mx;
    geometry
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let width = column.width as f32 + if grows == Some(index) { extra } else { 0.0 };
            let span = if rtl {
                (row_width - x - width, width)
            } else {
                (x, width)
            };
            x += width;
            span
        })
        .collect()
}

/// Where the picture and the name are drawn in an item `size` big: the x they
/// start at, and the size they are laid out in as though that were the item.
/// The whole item, unless the geometry has columns.
pub(crate) fn primary_span(geometry: &Geometry, size: (f32, f32), rtl: bool) -> (f32, (f32, f32)) {
    let mx = geometry.margin.1 as f32;
    geometry
        .columns
        .iter()
        .zip(column_spans(geometry, size.0, rtl))
        .find(|(column, _)| column.shows == ColumnShows::Primary)
        .map_or((0.0, size), |(_, (x, width))| {
            (x - mx, (width + 2.0 * mx, size.1))
        })
}

/// A column's words: one line, cut to the column.
pub(crate) fn cell_layout(
    context: &pango::Context,
    geometry: &Geometry,
    text: &str,
    width: f32,
) -> pango::Layout {
    let layout = pango::Layout::new(context);
    layout.set_text(text);
    layout.set_ellipsize(pango::EllipsizeMode::End);
    let inner = (width - 2.0 * geometry.padding as f32).max(1.0);
    layout.set_width((inner * pango::SCALE as f32) as i32);
    layout
}

/// The words `column`, `width` wide, draws from `content`; `None` for a column
/// that draws none of its own.
pub(crate) fn column_words(
    context: &pango::Context,
    geometry: &Geometry,
    column: &crate::Column,
    content: &ItemContent,
    width: f32,
) -> Option<pango::Layout> {
    let (index, room) = match column.shows {
        ColumnShows::Primary | ColumnShows::Stars(_) | ColumnShows::Button(_) => return None,
        ColumnShows::Cell(index) => (index, width),
        ColumnShows::CellButton(index) => (index, width - 2.0 * CELL_BUTTON_PAD.0),
    };
    let text = content.cells.get(index).map_or("", String::as_str);
    Some(cell_layout(context, geometry, text, room))
}

/// How far a cell button's words sit from its edge, across and down.
pub(crate) const CELL_BUTTON_PAD: (f32, f32) = (12.0, 6.0);

/// Where a [`ColumnShows::CellButton`] holding `layout` stands in its column's
/// span, in a row `height` tall; `None` without words.
pub(crate) fn cell_button_box(
    geometry: &Geometry,
    column: &crate::Column,
    (x, width): (f32, f32),
    height: f32,
    layout: &pango::Layout,
    rtl: bool,
) -> Option<graphene::Rect> {
    if layout.text().is_empty() {
        return None;
    }
    let (_, logical) = layout.pixel_extents();
    let pad = geometry.padding as f32;
    let (across, down) = CELL_BUTTON_PAD;
    let button = (
        (logical.width() as f32 + 2.0 * across).min((width - 2.0 * pad).max(0.0)),
        logical.height() as f32 + 2.0 * down,
    );
    let slack = (width - 2.0 * pad - button.0).max(0.0);
    let align = if rtl {
        1.0 - column.xalign
    } else {
        column.xalign
    };
    Some(graphene::Rect::new(
        x + pad + slack * align,
        (height - button.1) / 2.0,
        button.0,
        button.1,
    ))
}

/// A [`ColumnShows::CellButton`]: its words on the toolkit's button fill,
/// the text color at a tenth, placed in the column by its `xalign`.
fn draw_cell_button(
    snapshot: &gtk::Snapshot,
    item: &Item<'_>,
    column: &crate::Column,
    span: (f32, f32),
    layout: &pango::Layout,
    color: &gdk::RGBA,
) {
    let Some(rect) = cell_button_box(item.geometry, column, span, item.size.1, layout, item.rtl)
    else {
        return;
    };
    let (across, down) = CELL_BUTTON_PAD;
    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(rect, 6.0));
    snapshot.append_color(&color.with_alpha(color.alpha() * 0.1), &rect);
    snapshot.pop();
    snapshot.save();
    snapshot.push_clip(&rect);
    snapshot.translate(&graphene::Point::new(rect.x() + across, rect.y() + down));
    snapshot.append_layout(layout, color);
    snapshot.pop();
    snapshot.restore();
}

fn draw_cells(snapshot: &gtk::Snapshot, item: &Item<'_>) {
    let geometry = item.geometry;
    if geometry.columns.is_empty() {
        return;
    }
    let color = dimmed_if(item, item.palette.get(Role::Text));
    let pad = geometry.padding as f32;
    let spans = column_spans(geometry, item.size.0, item.rtl);
    for ((column, (x, width)), layout) in geometry.columns.iter().zip(spans).zip(item.cells) {
        match column.shows {
            ColumnShows::Stars(index) => {
                let rating = item.content.ratings.get(index).copied().unwrap_or(0);
                let first = cell_icons(geometry, column, (x, width), item.size.1, 5, item.rtl);
                for star in 0..5_u8 {
                    // The first star at the start of the reading direction.
                    let slot = if item.rtl { 4 - star } else { star };
                    let spot = first.offset_r(CELL_ICON * f32::from(slot), 0.0);
                    let (name, role) = if star < rating {
                        ("starred-symbolic", Role::Accent)
                    } else {
                        ("non-starred-symbolic", Role::TextDim)
                    };
                    symbolic_at(snapshot, item, name, &spot, item.palette.get(role));
                }
                continue;
            }
            ColumnShows::Button(name) => {
                let state = item.state;
                if !item.content.hides_button
                    && (state.hovered || (state.cursor && state.focus_visible))
                {
                    let spot = cell_icons(geometry, column, (x, width), item.size.1, 1, item.rtl);
                    symbolic_at(snapshot, item, name, &spot, item.palette.get(Role::TextDim));
                }
                continue;
            }
            ColumnShows::CellButton(_) => {
                if let Some(layout) = layout {
                    draw_cell_button(snapshot, item, column, (x, width), layout, &color);
                }
                continue;
            }
            ColumnShows::Primary | ColumnShows::Cell(_) => {}
        }
        let Some(layout) = layout else {
            continue;
        };
        let (_, logical) = layout.pixel_extents();
        let inner = (width - 2.0 * pad).max(0.0);
        let slack = (inner - logical.width() as f32).max(0.0);
        let align = if item.rtl {
            1.0 - column.xalign
        } else {
            column.xalign
        };
        snapshot.save();
        snapshot.push_clip(&graphene::Rect::new(x, 0.0, width, item.size.1));
        snapshot.translate(&graphene::Point::new(
            x + pad + slack * align,
            (item.size.1 - logical.height() as f32) / 2.0,
        ));
        snapshot.append_layout(layout, &color);
        snapshot.pop();
        snapshot.restore();
    }
}

fn grayscale() -> graphene::Matrix {
    // Rec. 709 luma into every channel, alpha untouched.
    let (r, g, b) = (0.2126, 0.7152, 0.0722);
    graphene::Matrix::from_float([
        r, r, r, 0.0, //
        g, g, g, 0.0, //
        b, b, b, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ])
}

/// `natural` fitted inside `bound`, centered.
fn fitted(natural: (f32, f32), bound: &graphene::Rect) -> graphene::Rect {
    let (w, h) = (natural.0.max(1.0), natural.1.max(1.0));
    let scale = (bound.width() / w).min(bound.height() / h).min(1.0);
    let (fw, fh) = (w * scale, h * scale);
    graphene::Rect::new(
        bound.x() + (bound.width() - fw) / 2.0,
        bound.y() + (bound.height() - fh) / 2.0,
        fw,
        fh,
    )
}

/// How far a cover may enlarge its picture's own pixels before it stops
/// filling the box.
const COVER_MAX_GROWTH: f32 = 2.0;

fn draw_picture(snapshot: &gtk::Snapshot, item: &Item<'_>, icon: &graphene::Rect) {
    let palette = item.palette;
    // A small mark keeps the middle half of the box, whether the icon came as
    // a paintable or was already rendered to a texture.
    let icon = &if item.content.frame == IconFrame::Small {
        let (w, h) = (icon.width() / 2.0, icon.height() / 2.0);
        graphene::Rect::new(icon.x() + w / 2.0, icon.y() + h / 2.0, w, h)
    } else {
        *icon
    };
    match item.picture {
        Picture::None => {}
        Picture::Placeholder => {
            let radius = picture_radius(item.geometry, item.content.frame);
            snapshot.push_rounded_clip(&rounded(icon, radius));
            snapshot.append_color(&palette.get(Role::PlaceholderFill), icon);
            snapshot.pop();
        }
        Picture::Paintable(paintable) if item.content.frame == IconFrame::Fill => {
            // Stretched to the box, a themed icon would lose its shape: it
            // stands, square, on the placeholder until the photograph comes.
            snapshot.push_rounded_clip(&rounded(icon, item.geometry.radius));
            snapshot.append_color(&palette.get(Role::PlaceholderFill), icon);
            snapshot.pop();
            let side = icon.width().min(icon.height()) / 2.0;
            let spot = fitted((side, side), icon);
            snapshot.save();
            snapshot.translate(&graphene::Point::new(spot.x(), spot.y()));
            let (w, h) = (f64::from(spot.width()), f64::from(spot.height()));
            paintable.snapshot_symbolic(
                snapshot.upcast_ref::<gdk::Snapshot>(),
                w,
                h,
                &[palette.get(Role::TextDim)],
            );
            snapshot.restore();
        }
        Picture::Paintable(paintable) => {
            snapshot.save();
            snapshot.translate(&graphene::Point::new(icon.x(), icon.y()));
            let (w, h) = (f64::from(icon.width()), f64::from(icon.height()));
            // Since GTK 4.20 every icon paintable takes colors; a colored
            // icon simply ignores them.
            let fg = palette.get(Role::Text);
            paintable.snapshot_symbolic(snapshot.upcast_ref::<gdk::Snapshot>(), w, h, &[fg]);
            snapshot.restore();
        }
        Picture::Texture(texture)
            if matches!(item.content.frame, IconFrame::Cover | IconFrame::Fill) =>
        {
            let scale = item.scale.max(1) as f32;
            let natural = (
                (texture.width() as f32).max(1.0),
                (texture.height() as f32).max(1.0),
            );
            // Grown until both sides cover the box, centered, and cut to it.
            // A small picture (an icon, a favicon) grown past twice its own
            // pixels is a blur: it keeps that size instead and sits in the
            // middle of the box, on the placeholder's fill.
            let grow = (icon.width() / natural.0).max(icon.height() / natural.1);
            // A filling picture is the tile itself, and never kept small.
            let small = item.content.frame == IconFrame::Cover && grow * scale > COVER_MAX_GROWTH;
            let grow = if small {
                (COVER_MAX_GROWTH / scale)
                    .min(icon.width() / natural.0)
                    .min(icon.height() / natural.1)
            } else {
                grow
            };
            let (w, h) = (natural.0 * grow, natural.1 * grow);
            let cover = graphene::Rect::new(
                icon.x() + (icon.width() - w) / 2.0,
                icon.y() + (icon.height() - h) / 2.0,
                w,
                h,
            );
            snapshot.push_rounded_clip(&rounded(
                icon,
                picture_radius(item.geometry, item.content.frame),
            ));
            if small {
                snapshot.append_color(&palette.get(Role::PlaceholderFill), icon);
            }
            append_texture(snapshot, texture, &cover, scale);
            snapshot.pop();
        }
        Picture::Texture(texture) => {
            // Device pixels to logical: a texture is made at size × scale.
            let scale = item.scale.max(1) as f32;
            let natural = (
                texture.width() as f32 / scale,
                texture.height() as f32 / scale,
            );
            let rect = fitted(natural, icon);
            if item.content.frame == IconFrame::Card {
                let card = rounded(&rect, 8.0);
                snapshot.append_outset_shadow(
                    &card,
                    &palette.get(Role::CardShadow),
                    0.0,
                    1.0,
                    0.0,
                    3.0,
                );
                snapshot.push_rounded_clip(&card);
                snapshot.append_color(&palette.get(Role::CardFill), &rect);
                append_texture(snapshot, texture, &rect, scale);
                snapshot.pop();
                ring(snapshot, &rect, 8.0, 1.0, palette.get(Role::CardEdge));
            } else {
                append_texture(snapshot, texture, &rect, scale);
            }
        }
    }
}

/// A texture at `rect`, filtered only when it is being shrunk or grown.
fn append_texture(
    snapshot: &gtk::Snapshot,
    texture: &gdk::Texture,
    rect: &graphene::Rect,
    scale: f32,
) {
    let exact = (texture.width() as f32 - rect.width() * scale).abs() < 0.5
        && (texture.height() as f32 - rect.height() * scale).abs() < 0.5;
    if exact {
        snapshot.append_texture(texture, rect);
    } else {
        snapshot.append_scaled_texture(texture, gsk::ScalingFilter::Trilinear, rect);
    }
}

/// `color`, faded for an item shown dimmed.
fn dimmed_if(item: &Item<'_>, mut color: gdk::RGBA) -> gdk::RGBA {
    if item.content.dimmed {
        color.set_alpha(color.alpha() * 0.7);
    }
    color
}

fn draw_words(snapshot: &gtk::Snapshot, item: &Item<'_>) {
    let geometry = item.geometry;
    let palette = item.palette;
    let words = text_box(geometry, item.primary.1, item.rtl);
    let names = geometry.title_lines > 0;
    let title_h = if names {
        item.title.pixel_extents().1.height() as f32
    } else {
        0.0
    };
    let title_color = if item.content.emphasized {
        palette.get(Role::Accent)
    } else {
        palette.get(Role::Text)
    };
    let subtitle_h = item
        .subtitle
        .map_or(0.0, |layout| layout.pixel_extents().1.height() as f32);
    let top = match geometry.composition {
        Composition::Stacked => words.y(),
        // A row centers its words; a line that is not there leaves no gap.
        Composition::Inline => words.y() + ((words.height() - title_h - subtitle_h) / 2.0).max(0.0),
        Composition::Card => return draw_card_words(snapshot, item, title_color),
    };
    if names {
        snapshot.save();
        snapshot.translate(&graphene::Point::new(words.x(), top));
        snapshot.append_layout(item.title, &dimmed_if(item, title_color));
        snapshot.restore();
    }
    if let Some(subtitle) = item.subtitle {
        // Right under the name, whatever lines it took: a grid row is as tall
        // as its longest name (`Metrics::fit_rows`), and a caption kept under
        // lines a short name does not have would fall outside it.
        snapshot.save();
        snapshot.translate(&graphene::Point::new(words.x(), top + title_h));
        snapshot.append_layout(subtitle, &dimmed_if(item, palette.get(Role::TextDim)));
        snapshot.restore();
    }
}

/// A card's caption on its head line, and its name in its body unless a picture
/// fills it.
fn draw_card_words(snapshot: &gtk::Snapshot, item: &Item<'_>, title_color: gdk::RGBA) {
    let geometry = item.geometry;
    if let Some(subtitle) = item.subtitle {
        let head = head_box(geometry, item.primary.1, item.rtl);
        let height = subtitle.pixel_extents().1.height() as f32;
        snapshot.save();
        snapshot.translate(&graphene::Point::new(
            head.x() + caption_start(&item.content.controls, item.rtl),
            head.y() + ((head.height() - height) / 2.0).max(0.0),
        ));
        let dim = item.palette.get(Role::TextDim);
        snapshot.append_layout(subtitle, &dimmed_if(item, dim));
        snapshot.restore();
    }
    if geometry.title_lines > 0 && !matches!(item.picture, Picture::Texture(_)) {
        let body = body_box(geometry, item.primary.1, item.rtl);
        snapshot.save();
        snapshot.translate(&graphene::Point::new(body.x(), body.y()));
        snapshot.append_layout(item.title, &dimmed_if(item, title_color));
        snapshot.restore();
    }
}

fn draw_badge(snapshot: &gtk::Snapshot, item: &Item<'_>, icon: &graphene::Rect, badge: &Badge) {
    // A row's picture is 16 to 24 pixels: a third of that is a dot whose
    // letter nobody reads. A row's mark keeps a size a letter survives at and
    // hangs further off the corner, into the row's margin, so the picture
    // under it still shows.
    // On a picture that fills the item there is no room beyond it: the mark
    // sits inside the corner.
    let (smallest, hang) = match (item.content.frame, item.geometry.composition) {
        (IconFrame::Fill, _) => (11.0, -0.3),
        (_, Composition::Inline) => (14.0, 0.4),
        (_, Composition::Stacked | Composition::Card) => (11.0, 0.25),
    };
    let d = if badge.corner == Corner::Trailing {
        TRAILING_BADGE
    } else {
        (icon.width() * 0.36).clamp(smallest, 22.0)
    };
    let inset = d * hang;
    let start = !item.rtl;
    let left = |at_start: bool| {
        if at_start == start {
            icon.x() - inset
        } else {
            icon.x() + icon.width() - d + inset
        }
    };
    let (x, y) = match badge.corner {
        Corner::TopStart => (left(true), icon.y() - inset),
        Corner::TopEnd => (left(false), icon.y() - inset),
        Corner::BottomStart => (left(true), icon.y() + icon.height() - d + inset),
        Corner::BottomEnd => (left(false), icon.y() + icon.height() - d + inset),
        Corner::Trailing => {
            let words = text_box(item.geometry, item.primary.1, item.rtl);
            let x = if item.rtl {
                words.x()
            } else {
                words.x() + words.width() - d
            };
            (x, words.y() + (words.height() - d) / 2.0)
        }
    };
    let disc = graphene::Rect::new(x, y, d, d);
    let round = rounded(&disc, d / 2.0);
    snapshot.push_rounded_clip(&round);
    snapshot.append_color(&badge.fill, &disc);
    snapshot.pop();
    ring(
        snapshot,
        &disc,
        d / 2.0,
        1.5,
        item.palette.get(Role::BadgeEdge),
    );
    match &badge.glyph {
        Glyph::Text(text) => {
            let layout = pango::Layout::new(&item.title.context());
            let mut font = item.title.context().font_description().unwrap_or_default();
            font.set_weight(pango::Weight::Bold);
            font.set_absolute_size(f64::from(d * 0.62) * f64::from(pango::SCALE));
            layout.set_font_description(Some(&font));
            layout.set_text(text);
            let (_, logical) = layout.pixel_extents();
            snapshot.save();
            snapshot.translate(&graphene::Point::new(
                disc.x() + (d - logical.width() as f32) / 2.0,
                disc.y() + (d - logical.height() as f32) / 2.0,
            ));
            snapshot.append_layout(&layout, &gdk::RGBA::WHITE);
            snapshot.restore();
        }
        Glyph::Icon(name) => {
            let side = (d * 0.7).round();
            symbolic_at(
                snapshot,
                item,
                name,
                &fitted((side, side), &disc),
                gdk::RGBA::WHITE,
            );
        }
    }
}

/// How tall the count of dragged items is.
const DRAG_COUNT: f32 = 20.0;

/// How many items are dragged, in the top end corner of a picture of the size
/// `shown`, where it fits.
pub(crate) fn drag_count(
    snapshot: &gtk::Snapshot,
    context: &pango::Context,
    palette: &Palette,
    shown: (f32, f32),
    count: usize,
    rtl: bool,
) {
    let layout = pango::Layout::new(context);
    let mut font = context.font_description().unwrap_or_default();
    font.set_weight(pango::Weight::Bold);
    font.set_absolute_size(f64::from(DRAG_COUNT * 0.6) * f64::from(pango::SCALE));
    layout.set_font_description(Some(&font));
    layout.set_text(&count.to_string());
    let (_, words) = layout.pixel_extents();
    let width = (words.width() as f32 + DRAG_COUNT * 0.6).max(DRAG_COUNT);
    if width > shown.0 || DRAG_COUNT > shown.1 {
        return;
    }
    let x = if rtl { 0.0 } else { shown.0 - width };
    let pill = graphene::Rect::new(x, 0.0, width, DRAG_COUNT);
    snapshot.push_rounded_clip(&rounded(&pill, DRAG_COUNT / 2.0));
    snapshot.append_color(&palette.get(Role::Accent), &pill);
    snapshot.pop();
    ring(
        snapshot,
        &pill,
        DRAG_COUNT / 2.0,
        1.5,
        palette.get(Role::BadgeEdge),
    );
    snapshot.save();
    snapshot.translate(&graphene::Point::new(
        pill.x() + (width - words.width() as f32) / 2.0,
        pill.y() + (DRAG_COUNT - words.height() as f32) / 2.0,
    ));
    snapshot.append_layout(&layout, &gdk::RGBA::WHITE);
    snapshot.restore();
}

/// How much of a control's own ink tints its disc while it is pressed.
const PRESS_FILL: f32 = 0.16;

fn draw_control(
    snapshot: &gtk::Snapshot,
    item: &Item<'_>,
    spot: &graphene::Rect,
    control: &ItemControl,
) {
    let on = control.on == Some(true);
    // A card's head is a toolbar: its buttons are flat, and a disc marks one that is on.
    let flat = item.geometry.composition == Composition::Card;
    let (bg, fg) = match (on, flat) {
        (true, _) => (Some(Role::ControlOnBg), Role::ControlOnFg),
        (false, true) => (None, Role::TextDim),
        (false, false) => (Some(Role::ControlBg), Role::ControlFg),
    };
    if let Some(bg) = bg {
        snapshot.push_rounded_clip(&rounded(spot, spot.width() / 2.0));
        snapshot.append_color(&item.palette.get(bg), spot);
        snapshot.pop();
    }
    let ink = item.palette.get(fg);
    if item.state.pressed == Some(control.id) {
        snapshot.push_rounded_clip(&rounded(spot, spot.width() / 2.0));
        snapshot.append_color(&ink.with_alpha(ink.alpha() * PRESS_FILL), spot);
        snapshot.pop();
    }
    let icon = fitted((CONTROL_ICON, CONTROL_ICON), spot);
    symbolic_at(snapshot, item, &control.icon, &icon, ink);
}

/// A symbolic icon filling `spot`, in `color`.
fn symbolic_at(
    snapshot: &gtk::Snapshot,
    item: &Item<'_>,
    name: &str,
    spot: &graphene::Rect,
    color: gdk::RGBA,
) {
    let paintable = crate::icons::symbolic(item.display, name, spot.width() as i32, item.scale);
    snapshot.save();
    snapshot.translate(&graphene::Point::new(spot.x(), spot.y()));
    paintable.snapshot_symbolic(
        snapshot.upcast_ref::<gdk::Snapshot>(),
        f64::from(spot.width()),
        f64::from(spot.height()),
        &[color],
    );
    snapshot.restore();
}

fn draw_tick(snapshot: &gtk::Snapshot, item: &Item<'_>, on: bool) {
    let palette = item.palette;
    let spot = tick_box(item.geometry, item.tick, item.primary.1, item.rtl);
    let d = spot.width() - 2.0;
    let disc = graphene::Rect::new(spot.x() + 1.0, spot.y() + 1.0, d, d);
    let edge = (d / 16.0).round().max(1.0);
    let round = rounded(&disc, d / 2.0);
    snapshot.push_rounded_clip(&round);
    snapshot.append_color(
        &palette.get(if on { Role::TickOnBg } else { Role::TickBg }),
        &disc,
    );
    snapshot.pop();
    let border = palette.get(if on {
        Role::TickOnBorder
    } else {
        Role::TickBorder
    });
    if border.alpha() > 0.0 {
        ring(snapshot, &disc, d / 2.0, edge, border);
    }
    let side = d * 0.75;
    let fg = if on {
        palette.get(Role::TickOnFg)
    } else {
        palette.get(Role::TickBorder)
    };
    let spot = fitted((side, side), &disc);
    symbolic_at(snapshot, item, "object-select-symbolic", &spot, fg);
}

/// A layout for the item's name in `width` pixels; an empty one where the
/// geometry draws no name, so no name is shaped that nobody sees.
pub(crate) fn title_layout(
    context: &pango::Context,
    geometry: &Geometry,
    text: &str,
    width: f32,
) -> pango::Layout {
    let layout = pango::Layout::new(context);
    layout.set_text(if geometry.title_lines == 0 { "" } else { text });
    layout.set_width((width.max(1.0) * pango::SCALE as f32) as i32);
    layout.set_ellipsize(geometry.title_ellipsize);
    if geometry.title_lines > 1 {
        layout.set_wrap(pango::WrapMode::WordChar);
        layout.set_height(-i32::from(geometry.title_lines));
        // A name broken inside a word gets no hyphen it does not have.
        let attributes = pango::AttrList::new();
        attributes.insert(pango::AttrInt::new_insert_hyphens(false));
        layout.set_attributes(Some(&attributes));
    }
    layout.set_alignment(match geometry.composition {
        Composition::Stacked => pango::Alignment::Center,
        Composition::Inline | Composition::Card => pango::Alignment::Left,
    });
    layout.set_auto_dir(true);
    layout
}

/// A layout for the line under the name.
pub(crate) fn subtitle_layout(
    context: &pango::Context,
    geometry: &Geometry,
    text: &str,
    width: f32,
) -> pango::Layout {
    let layout = pango::Layout::new(context);
    layout.set_text(text);
    layout.set_width((width.max(1.0) * pango::SCALE as f32) as i32);
    layout.set_ellipsize(geometry.subtitle_ellipsize);
    layout.set_alignment(match geometry.composition {
        Composition::Stacked => pango::Alignment::Center,
        Composition::Inline | Composition::Card => pango::Alignment::Left,
    });
    layout.set_auto_dir(true);
    layout
}

/// The name and the caption of an item that says `content`, laid out in the
/// `width` its shape gives its words, in the fonts of `contexts`: the name's,
/// then the caption's.
pub(crate) fn word_layouts(
    contexts: &(pango::Context, pango::Context),
    geometry: &Geometry,
    content: &ItemContent,
    width: f32,
) -> (pango::Layout, Option<pango::Layout>) {
    // A mark at the end of the name keeps its room.
    let is_marked = content
        .badges
        .iter()
        .any(|badge| badge.corner == Corner::Trailing);
    let mark = if is_marked {
        TRAILING_BADGE + geometry.gap as f32
    } else {
        0.0
    };
    let title = title_layout(&contexts.0, geometry, &content.title, width - mark);
    // Only where the shape keeps a line for it: a caption drawn in a cell with
    // no room for one lands on the next row.
    let caption = content.subtitle.as_deref().filter(|_| geometry.subtitle);
    let subtitle = caption.map(|text| {
        let width = caption_width(geometry, width, content.controls.len());
        subtitle_layout(&contexts.1, geometry, text, width)
    });
    (title, subtitle)
}

/// The height of one line of `context`'s font.
pub(crate) fn line_height(context: &pango::Context) -> f32 {
    let metrics = context.metrics(None, None);
    ((metrics.ascent() + metrics.descent()) as f32 / pango::SCALE as f32).ceil()
}

/// How tall a cell of `geometry` is with lines `title_line` and `caption_line` high.
pub(crate) fn cell_height(geometry: &Geometry, title_line: f32, caption_line: f32) -> f32 {
    let (my, pad) = (geometry.margin.0 as f32, geometry.padding as f32);
    let text = title_line * f32::from(geometry.title_lines)
        + if geometry.subtitle { caption_line } else { 0.0 };
    let body = match geometry.composition {
        Composition::Stacked if geometry.draws_words() => {
            geometry.picture().1 + geometry.gap as f32 + text
        }
        Composition::Stacked => geometry.picture().1,
        Composition::Inline => geometry.picture().1.max(text),
        Composition::Card => {
            CONTROL_SIDE
                + geometry.gap as f32
                + geometry
                    .picture()
                    .1
                    .max(title_line * f32::from(geometry.title_lines))
        }
    };
    // A word button may use the row's padding, never its margin.
    let button = if geometry
        .columns
        .iter()
        .any(|column| matches!(column.shows, ColumnShows::CellButton(_)))
    {
        title_line + 2.0 * CELL_BUTTON_PAD.1
    } else {
        0.0
    };
    (2.0 * my + (2.0 * pad + body).max(button)).ceil()
}

#[cfg(test)]
mod tests;
