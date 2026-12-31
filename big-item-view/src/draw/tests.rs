// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

use super::*;
use crate::{Badge, Column, ColumnShows, Corner, Glyph, IconFrame, ItemControl};

fn stars() -> (Geometry, Column) {
    let geometry = Geometry::rows(16);
    let column = Column {
        id: 7,
        title: String::new(),
        shows: ColumnShows::Stars(0),
        width: 100,
        expand: false,
        xalign: 0.0,
        sort: None,
    };
    (geometry, column)
}

/// A child row is pushed in one step per level past its expander, in
/// either reading direction, and its expander sits at its own level.
#[test]
fn tree_rows_indent_by_depth() {
    let geometry = Geometry::rows(16);
    let outer = (0.0, (300.0, 30.0));
    assert_eq!(
        tree_span(outer, 0, false),
        (TREE_STEP, (300.0 - TREE_STEP, 30.0))
    );
    assert_eq!(
        tree_span(outer, 2, false),
        (3.0 * TREE_STEP, (300.0 - 3.0 * TREE_STEP, 30.0))
    );
    assert_eq!(
        tree_span(outer, 2, true),
        (0.0, (300.0 - 3.0 * TREE_STEP, 30.0))
    );
    let margin = geometry.margin.1 as f32;
    let left = expander_box(&geometry, outer, 1, false);
    assert_eq!((left.x(), left.y()), (margin + TREE_STEP, 7.0));
    let right = expander_box(&geometry, outer, 1, true);
    assert_eq!(right.x(), 300.0 - margin - 2.0 * TREE_STEP);
}

/// Each star answers for its own box; the first star is at the start of
/// the reading direction, and nothing answers beside the five.
#[test]
fn a_press_finds_the_star_under_it() {
    let (geometry, column) = stars();
    let span = (40.0, 100.0);
    let first = cell_icons(&geometry, &column, span, 30.0, 5, false).x();
    let first_rtl = cell_icons(&geometry, &column, span, 30.0, 5, true).x();
    for star in 0..5_u8 {
        let step = CELL_ICON * f32::from(star) + 1.0;
        assert_eq!(
            star_at(&geometry, &column, span, 30.0, first + step, false),
            Some(star + 1)
        );
        assert_eq!(
            star_at(&geometry, &column, span, 30.0, first_rtl + step, true),
            Some(5 - star)
        );
    }
    assert_eq!(
        star_at(&geometry, &column, span, 30.0, first - 1.0, false),
        None
    );
    assert_eq!(
        star_at(
            &geometry,
            &column,
            span,
            30.0,
            first + 5.0 * CELL_ICON + 1.0,
            false
        ),
        None
    );
}

/// The disc is round, centered on the picture and inside the item's
/// background, so a round tile's tint never spills into its neighbor.
#[test]
fn picture_disc_circles_the_picture() {
    let geometry = Geometry {
        picture_disc: true,
        ..Geometry::grid(120, 48)
    };
    let size = (120.0, 110.0);
    let icon = icon_box(&geometry, size, false);
    let disc = picture_disc(&geometry, size, false).expect("room for the disc");
    assert_eq!(disc.width(), disc.height());
    assert_eq!(disc.width(), 48.0 + 2.0 * geometry.padding as f32);
    assert_eq!(disc.center().x(), icon.center().x());
    assert_eq!(disc.center().y(), icon.center().y());
    let bg = background(&geometry, size);
    assert!(disc.x() >= bg.x() && disc.y() >= bg.y());
    assert!(disc.x() + disc.width() <= bg.x() + bg.width());
    assert!(disc.y() + disc.height() <= bg.y() + bg.height());
}

/// Without room for a disc around the whole picture (a narrow cell, a flat
/// picture) the item keeps its background's mark.
#[test]
fn no_disc_without_room_around_picture() {
    let narrow = Geometry {
        picture_disc: true,
        ..Geometry::grid(48, 48)
    };
    assert!(picture_disc(&narrow, (48.0, 110.0), false).is_none());
    let flat = Geometry {
        picture_disc: true,
        picture_height: Some(24),
        ..Geometry::grid(120, 48)
    };
    assert!(picture_disc(&flat, (120.0, 110.0), false).is_none());
}

/// A name wrapped inside a word shows no hyphen it does not have: each line
/// but the last, which the ellipsis may shorten, draws one glyph per character.
#[gtk::test]
#[ignore = "needs a display"]
fn wrapped_title_adds_no_hyphen() {
    let context = gtk::Label::new(None).pango_context();
    let geometry = Geometry {
        title_lines: 2,
        ..Geometry::grid(120, 48)
    };
    let name = "Sway_Wallpaper_Blue_1136x640.png";
    let layout = title_layout(&context, &geometry, name, 90.0);
    assert!(layout.line_count() > 1, "the name wraps");
    let lines = layout.lines_readonly();
    for line in &lines[..lines.len() - 1] {
        let start = usize::try_from(line.start_index()).unwrap();
        let end = start + usize::try_from(line.length()).unwrap();
        let glyphs: i32 = line
            .runs()
            .iter()
            .map(|run| run.glyph_string().num_glyphs())
            .sum();
        assert_eq!(
            usize::try_from(glyphs).unwrap(),
            name[start..end].chars().count()
        );
    }
}

/// Every node under `node`, `node` first, in drawing order.
fn flattened(node: &gsk::RenderNode) -> Vec<gsk::RenderNode> {
    let mut nodes = vec![node.clone()];
    for child in node.children() {
        nodes.extend(flattened(&child));
    }
    nodes
}

/// The node of `content` drawn in a cell 160 wide of `geometry`, on a black
/// palette.
fn node_of(
    geometry: &Geometry,
    content: &ItemContent,
    picture: Picture<'_>,
    state: State,
    tick: TickPlace,
) -> gsk::RenderNode {
    node_at_scale(geometry, content, picture, state, tick, 1)
}

/// [`node_of`] on a display `scale` device pixels to the logical one.
fn node_at_scale(
    geometry: &Geometry,
    content: &ItemContent,
    picture: Picture<'_>,
    state: State,
    tick: TickPlace,
    scale: i32,
) -> gsk::RenderNode {
    let display = gdk::Display::default().expect("a display");
    let context = gtk::Label::new(None).pango_context();
    let size = (160.0, cell_height(geometry, 17.0, 15.0));
    let words = text_box(geometry, size, false).width();
    let title = title_layout(&context, geometry, &content.title, words);
    let palette = Palette::default();
    item_node(&Item {
        size,
        primary: (0.0, size),
        outer: (0.0, size),
        cells: &[],
        geometry,
        content,
        title: &title,
        subtitle: None,
        picture,
        palette: &palette,
        state,
        tick,
        rtl: false,
        display: &display,
        scale,
    })
    .expect("a node")
}

fn has_text(node: &gsk::RenderNode) -> bool {
    flattened(node)
        .iter()
        .any(|node| node.node_type() == gsk::RenderNodeType::TextNode)
}

/// A geometry with no name lines keeps no room under the picture, and one
/// line keeps the gap and the line. Oracle: `Geometry::grid`'s margin of 6
/// and padding of 6 above and below a 48 picture, and its gap of 4.
#[test]
fn no_name_lines_keep_no_room() {
    let pictures = Geometry {
        title_lines: 0,
        ..Geometry::grid(120, 48)
    };
    assert_eq!(cell_height(&pictures, 17.0, 15.0), 72.0);
    let named = Geometry {
        title_lines: 1,
        ..pictures.clone()
    };
    assert_eq!(cell_height(&named, 17.0, 15.0), 72.0 + 4.0 + 17.0);
    let captioned = Geometry {
        subtitle: true,
        ..pictures
    };
    assert_eq!(cell_height(&captioned, 17.0, 15.0), 72.0 + 4.0 + 15.0);
}

/// With no name lines the name is not drawn; with one it is.
#[gtk::test]
#[ignore = "needs a display"]
fn no_name_lines_draw_no_name() {
    let content = ItemContent {
        title: "IMG_0001.jpg".into(),
        ..ItemContent::default()
    };
    let unnamed = Geometry {
        title_lines: 0,
        ..Geometry::grid(120, 48)
    };
    let node = node_of(
        &unnamed,
        &content,
        Picture::Placeholder,
        State::default(),
        TICK,
    );
    assert!(!has_text(&node), "no name drawn");
    let named = Geometry {
        title_lines: 1,
        ..unnamed
    };
    let node = node_of(
        &named,
        &content,
        Picture::Placeholder,
        State::default(),
        TICK,
    );
    assert!(has_text(&node), "the name drawn");
}

/// A picture filling its item covers its whole background when no line is
/// kept for words, and stops a gap above the words, or before them in a row
/// (mirrored in right-to-left), when there are some.
#[test]
fn fill_reaches_the_words() {
    let bare = Geometry {
        title_lines: 0,
        ..Geometry::grid(120, 48)
    };
    let size = (150.0, cell_height(&bare, 17.0, 15.0));
    assert_eq!(fill_box(&bare, size, false), background(&bare, size));
    let named = Geometry {
        title_lines: 1,
        ..bare
    };
    let size = (150.0, cell_height(&named, 17.0, 15.0));
    let fill = fill_box(&named, size, false);
    let bg = background(&named, size);
    let icon = icon_box(&named, size, false);
    assert_eq!(
        (fill.x(), fill.y(), fill.width()),
        (bg.x(), bg.y(), bg.width())
    );
    assert_eq!(fill.y() + fill.height(), icon.y() + icon.height());
    let row = Geometry::rows(16);
    let size = (300.0, cell_height(&row, 17.0, 15.0));
    let (fill, bg) = (fill_box(&row, size, false), background(&row, size));
    let pad = row.padding as f32;
    assert_eq!((fill.x(), fill.width()), (bg.x(), pad + 16.0));
    let rtl = fill_box(&row, size, true);
    assert_eq!(rtl.x() + rtl.width(), bg.x() + bg.width());
}

fn texture(width: usize, height: usize) -> gdk::Texture {
    let pixels = gtk::glib::Bytes::from_owned(vec![200_u8; width * height * 4]);
    gdk::MemoryTexture::new(
        i32::try_from(width).expect("a width"),
        i32::try_from(height).expect("a height"),
        gdk::MemoryFormat::R8g8b8a8,
        &pixels,
        width * 4,
    )
    .upcast()
}

/// The rounded clip whose subtree draws a texture.
fn texture_clip(nodes: &[gsk::RenderNode]) -> Option<gsk::RoundedRect> {
    nodes.iter().find_map(|node| {
        let clip = node.downcast_ref::<gsk::RoundedClipNode>()?;
        flattened(node)
            .iter()
            .any(|inner| {
                matches!(
                    inner.node_type(),
                    gsk::RenderNodeType::TextureNode | gsk::RenderNodeType::TextureScaleNode
                )
            })
            .then(|| clip.clip())
    })
}

/// The nodes of a selected photograph under the keyboard's cursor, filling
/// a grid item with a 14 pixel radius and a badge, and the item's background.
fn filled_nodes(state: State) -> (Vec<gsk::RenderNode>, graphene::Rect) {
    let geometry = Geometry {
        title_lines: 0,
        radius: 14.0,
        ..Geometry::grid(120, 48)
    };
    let size = (160.0, cell_height(&geometry, 17.0, 15.0));
    let content = ItemContent {
        frame: IconFrame::Fill,
        badges: vec![Badge {
            corner: Corner::BottomEnd,
            fill: gdk::RGBA::WHITE,
            glyph: Glyph::Text("V".into()),
        }],
        ..ItemContent::default()
    };
    let picture = texture(4, 3);
    let node = node_of(&geometry, &content, Picture::Texture(&picture), state, TICK);
    (flattened(&node), background(&geometry, size))
}

/// A filling picture is cut to the item's background and the geometry's
/// radius, and its badge sits inside it.
#[gtk::test]
#[ignore = "needs a display"]
fn fill_is_cut_to_the_item() {
    let (nodes, bg) = filled_nodes(State::default());
    let clip = texture_clip(&nodes).expect("the picture is clipped");
    assert_eq!(*clip.bounds(), bg);
    assert_eq!(clip.corner()[0].width(), 14.0);
    let badge = nodes
        .iter()
        .filter_map(|node| node.downcast_ref::<gsk::RoundedClipNode>())
        .map(|node| node.clip())
        .find(|clip| clip.corner()[0].width() == clip.bounds().width() / 2.0)
        .expect("the badge's disc");
    assert!(
        bg.contains_rect(badge.bounds()),
        "{:?} inside {bg:?}",
        badge.bounds()
    );
}

/// A filling picture shows the selection as a frame over it and the keyboard as a frame
/// with a line inside, wider on a selected one.
#[gtk::test]
#[ignore = "needs a display"]
fn fill_rings_over_the_picture() {
    let keyboard = State {
        cursor: true,
        focus_visible: true,
        view_focused: true,
        ..State::default()
    };
    let selected = State {
        selected: true,
        ..State::default()
    };
    let both = State {
        selected: true,
        ..keyboard
    };
    for (state, line) in [(selected, None), (keyboard, Some(3.0)), (both, Some(5.0))] {
        let (nodes, bg) = filled_nodes(state);
        let textured = nodes
            .iter()
            .position(|node| node.node_type() == gsk::RenderNodeType::TextureScaleNode)
            .expect("the picture is drawn");
        let rings: Vec<graphene::Rect> = nodes
            .iter()
            .skip(textured)
            .filter(|node| node.node_type() == gsk::RenderNodeType::BorderNode)
            .map(gsk::RenderNode::bounds)
            .collect();
        let expected: Vec<_> = line
            .map(|inset| bg.inset_r(inset, inset))
            .into_iter()
            .chain([bg])
            .collect();
        // The badge's own border follows.
        assert!(
            rings.starts_with(&expected),
            "with the line at {line:?}: {rings:?}"
        );
    }
}

/// Unless placed, the tick keeps its hotspot 3 pixels in from the top start
/// corner and 18 wide; placed top end at 26, its disc stays a quarter of its
/// size in from that corner, which is the top start one in right-to-left.
#[test]
fn tick_sits_in_its_corner() {
    let geometry = Geometry::grid(120, 48);
    let size = (150.0, 110.0);
    let bg = background(&geometry, size);
    let spot = tick_box(&geometry, TICK, size, false);
    assert_eq!(
        (spot.x(), spot.y(), spot.width()),
        (bg.x() + 3.0, bg.y() + 3.0, 18.0)
    );
    let rtl = tick_box(&geometry, TICK, size, true);
    assert_eq!(rtl.x() + rtl.width(), bg.x() + bg.width() - 3.0);
    let large = TickPlace {
        corner: Corner::TopEnd,
        size: 26.0,
    };
    let spot = tick_box(&geometry, large, size, false);
    // The disc is the hotspot less a pixel on every side.
    assert_eq!(spot.width(), 28.0);
    assert_eq!(spot.x() + spot.width() - 1.0, bg.x() + bg.width() - 6.5);
    assert_eq!(spot.y() + 1.0, bg.y() + 6.5);
    let rtl = tick_box(&geometry, large, size, true);
    assert_eq!(rtl.x() + 1.0, bg.x() + 6.5);
}

/// Over a small picture the selection tick's hotspot ends short of the
/// picture's middle, from either corner and in either direction; a check, which
/// is what its item is pressed for, keeps its size.
#[test]
fn small_picture_keeps_its_middle() {
    for icon in [16, 22, 24, 32] {
        let rows = |tick| Geometry {
            tick,
            padding: 6,
            ..Geometry::rows(icon)
        };
        let geometry = rows(TickMode::Selection);
        let size = (300.0, icon as f32 + 16.0);
        for rtl in [false, true] {
            let middle = icon_box(&geometry, size, rtl).center();
            let spot = tick_box(&geometry, TICK, size, rtl);
            assert!(!spot.contains_point(&middle), "{icon}, {rtl}: {spot:?}");
            assert!(spot.width() >= SMALLEST_TICK + 2.0);
        }
        let check = tick_box(&rows(TickMode::Check), TICK, size, false);
        assert_eq!(check.width(), 18.0, "{icon}");
    }
}

/// A placed tick draws its disc where its hotspot is, at its size.
#[gtk::test]
#[ignore = "needs a display"]
fn placed_tick_draws_there() {
    let geometry = Geometry {
        tick: TickMode::Check,
        ..Geometry::grid(120, 48)
    };
    let content = ItemContent {
        checked: Some(true),
        ..ItemContent::default()
    };
    let large = TickPlace {
        corner: Corner::TopEnd,
        size: 26.0,
    };
    let node = node_of(&geometry, &content, Picture::None, State::default(), large);
    let size = (160.0, cell_height(&geometry, 17.0, 15.0));
    let disc = tick_box(&geometry, large, size, false).inset_r(1.0, 1.0);
    let drawn = flattened(&node)
        .iter()
        .filter_map(|node| node.downcast_ref::<gsk::RoundedClipNode>())
        .map(|node| *node.clip().bounds())
        .collect::<Vec<_>>();
    assert!(drawn.contains(&disc), "{disc:?} among {drawn:?}");
}

/// A selection tick shows on an item the pointer is not on only while a
/// click toggles the selection.
#[gtk::test]
#[ignore = "needs a display"]
fn toggling_shows_every_tick() {
    let geometry = Geometry {
        tick: TickMode::Selection,
        ..Geometry::grid(120, 48)
    };
    let content = ItemContent::default();
    let size = (160.0, cell_height(&geometry, 17.0, 15.0));
    let disc = tick_box(&geometry, TICK, size, false).inset_r(1.0, 1.0);
    let has_disc = |state: State| {
        flattened(&node_of(
            &geometry,
            &content,
            Picture::Placeholder,
            state,
            TICK,
        ))
        .iter()
        .filter_map(|node| node.downcast_ref::<gsk::RoundedClipNode>())
        .any(|node| *node.clip().bounds() == disc)
    };
    assert!(!has_disc(State::default()));
    assert!(has_disc(State {
        toggling: true,
        ..State::default()
    }));
}

fn control(id: u32, corner: Corner, always: bool, on: Option<bool>) -> ItemControl {
    ItemControl {
        id,
        corner,
        icon: "starred-symbolic".into(),
        label: format!("control {id}"),
        on,
        always,
    }
}

/// A control sits 6 in from its corner of the picture, 28 across; a second
/// in the same corner steps 32 towards the middle; right-to-left swaps the
/// start and the end.
#[test]
fn controls_line_up_in_their_corner() {
    let picture = graphene::Rect::new(10.0, 20.0, 200.0, 150.0);
    let controls = [
        control(1, Corner::TopEnd, false, Some(false)),
        control(2, Corner::TopStart, true, None),
        control(3, Corner::TopEnd, true, None),
    ];
    let boxes: Vec<graphene::Rect> = control_boxes(picture, picture, &controls, None, false)
        .map(|spot| spot.expect("room in a wide picture"))
        .collect();
    assert_eq!(boxes[0], graphene::Rect::new(176.0, 26.0, 28.0, 28.0));
    assert_eq!(boxes[1], graphene::Rect::new(16.0, 26.0, 28.0, 28.0));
    assert_eq!(boxes[2], graphene::Rect::new(144.0, 26.0, 28.0, 28.0));
    let rtl: Vec<graphene::Rect> = control_boxes(picture, picture, &controls, None, true)
        .map(|spot| spot.expect("room in a wide picture"))
        .collect();
    assert_eq!(rtl[0], graphene::Rect::new(16.0, 26.0, 28.0, 28.0));
    assert_eq!(rtl[1], graphene::Rect::new(176.0, 26.0, 28.0, 28.0));
    assert_eq!(rtl[2], graphene::Rect::new(48.0, 26.0, 28.0, 28.0));
}

/// Oracle: a 66 pixel tick hotspot at 15 in a 100 wide picture leaves no room
/// beside it on the rows at 6, 38 and 70, so a TopEnd control takes the row
/// at 102 under it, at its corner's 66.
#[test]
fn displaced_control_stays_on_picture() {
    let picture = graphene::Rect::new(0.0, 0.0, 100.0, 150.0);
    let tick = graphene::Rect::new(15.0, 15.0, 66.0, 66.0);
    let controls = [control(1, Corner::TopEnd, true, None)];
    let spot = control_boxes(picture, picture, &controls, Some(tick), false)
        .next()
        .flatten()
        .expect("a box");
    assert_eq!(spot, graphene::Rect::new(66.0, 102.0, 28.0, 28.0));
}

/// A control pushed past the tick into another's corner sends that one to
/// the row below. Oracle: the tick over 36 to 70 leaves slot 6 alone free.
#[test]
fn controls_never_cover_each_other() {
    let picture = graphene::Rect::new(0.0, 0.0, 72.0, 100.0);
    let tick = Some(graphene::Rect::new(36.0, 4.0, 34.0, 36.0));
    let controls = [
        control(1, Corner::TopEnd, true, None),
        control(2, Corner::TopStart, true, None),
    ];
    let boxes = placed(picture, &controls, tick);
    assert_eq!(
        boxes,
        [
            Some(graphene::Rect::new(6.0, 6.0, 28.0, 28.0)),
            Some(graphene::Rect::new(6.0, 38.0, 28.0, 28.0)),
        ]
    );
    assert_clear(picture, tick, &boxes);
}

/// Where `controls` go on `picture` beside `tick`; `None` for one with no
/// room.
fn placed(
    picture: graphene::Rect,
    controls: &[ItemControl],
    tick: Option<graphene::Rect>,
) -> Vec<Option<graphene::Rect>> {
    control_boxes(picture, picture, controls, tick, false).collect()
}

/// Every placed control lies inside `picture`'s inset on both axes, clear of `tick`
/// and of every other.
fn assert_clear(
    picture: graphene::Rect,
    tick: Option<graphene::Rect>,
    boxes: &[Option<graphene::Rect>],
) {
    let shown: Vec<graphene::Rect> = boxes.iter().flatten().copied().collect();
    for (index, spot) in shown.iter().enumerate() {
        let room = picture.inset_r(6.0, 6.0);
        assert!(room.contains_rect(spot), "{spot:?} outside {room:?}");
        assert!(
            tick.is_none_or(|tick| spot.intersection(&tick).is_none()),
            "{spot:?} on the tick"
        );
        for other in &shown[index + 1..] {
            assert!(spot.intersection(other).is_none(), "{spot:?} on {other:?}");
        }
    }
}

/// Two controls in a corner a large tick takes both find room past it.
#[test]
fn two_controls_beside_a_large_tick() {
    let picture = graphene::Rect::new(0.0, 0.0, 100.0, 150.0);
    let tick = Some(graphene::Rect::new(15.0, 15.0, 66.0, 66.0));
    let controls = [
        control(1, Corner::TopEnd, true, None),
        control(2, Corner::TopEnd, true, None),
    ];
    let boxes = placed(picture, &controls, tick);
    assert!(boxes.iter().all(Option::is_some), "{boxes:?}");
    assert_clear(picture, tick, &boxes);
}

/// In a picture too narrow for a line of two, the second control takes the
/// next row of its corner.
#[test]
fn narrow_picture_wraps_its_controls() {
    let picture = graphene::Rect::new(0.0, 0.0, 50.0, 150.0);
    let controls = [
        control(1, Corner::TopStart, true, None),
        control(2, Corner::TopEnd, true, None),
    ];
    let boxes = placed(picture, &controls, None);
    assert!(boxes.iter().all(Option::is_some), "{boxes:?}");
    assert_clear(picture, None, &boxes);
}

/// Controls in the bottom corners stay in them, whatever corner the tick
/// takes.
#[test]
fn bottom_controls_stay_at_the_bottom() {
    let picture = graphene::Rect::new(0.0, 0.0, 60.0, 150.0);
    let tick = Some(graphene::Rect::new(3.0, 3.0, 18.0, 18.0));
    let controls = [
        control(1, Corner::BottomStart, true, None),
        control(2, Corner::BottomEnd, true, None),
    ];
    let boxes = placed(picture, &controls, tick);
    assert!(boxes.iter().all(Option::is_some), "{boxes:?}");
    assert_clear(picture, tick, &boxes);
}

/// A control with no room left in its picture is not shown, rather than
/// drawn below it.
#[test]
fn crowded_control_is_left_out() {
    let picture = graphene::Rect::new(0.0, 0.0, 100.0, 75.0);
    let tick = Some(graphene::Rect::new(15.0, 15.0, 66.0, 66.0));
    let boxes = placed(picture, &[control(1, Corner::TopEnd, true, None)], tick);
    assert_eq!(boxes, [None]);
}

/// A control not always shown is drawn only on the hovered item, the
/// keyboard's item, or while it is on.
#[gtk::test]
#[ignore = "needs a display"]
fn controls_show_on_hover_focus_or_on() {
    let geometry = Geometry {
        title_lines: 0,
        ..Geometry::grid(120, 48)
    };
    let size = (160.0, cell_height(&geometry, 17.0, 15.0));
    let picture = fill_box(&geometry, size, false);
    let drawn = |controls: Vec<ItemControl>, state: State| {
        let content = ItemContent {
            frame: IconFrame::Fill,
            controls: controls.clone(),
            ..ItemContent::default()
        };
        let clips: Vec<graphene::Rect> = flattened(&node_of(
            &geometry,
            &content,
            Picture::Placeholder,
            state,
            TICK,
        ))
        .iter()
        .filter_map(|node| node.downcast_ref::<gsk::RoundedClipNode>())
        .map(|node| *node.clip().bounds())
        .collect();
        control_boxes(picture, background(&geometry, size), &controls, None, false)
            .map(|spot| spot.is_some_and(|spot| clips.contains(&spot)))
            .collect::<Vec<bool>>()
    };
    let star = control(1, Corner::TopEnd, false, Some(false));
    let actions = control(2, Corner::TopStart, true, None);
    let both = vec![star.clone(), actions];
    assert_eq!(drawn(both.clone(), State::default()), [false, true]);
    let hovered = State {
        hovered: true,
        ..State::default()
    };
    assert_eq!(drawn(both.clone(), hovered), [true, true]);
    let keyboard = State {
        cursor: true,
        focus_visible: true,
        ..State::default()
    };
    assert_eq!(drawn(both, keyboard), [true, true]);
    let starred = ItemControl {
        on: Some(true),
        ..star
    };
    assert_eq!(drawn(vec![starred], State::default()), [true]);
}

/// A filling picture covers its whole item at any display scale: a
/// thumbnail of fewer device pixels than its tile is grown, never
/// letterboxed, where a cover would keep it small.
#[gtk::test]
#[ignore = "needs a display"]
fn fill_covers_at_double_scale() {
    let geometry = Geometry {
        title_lines: 0,
        picture_height: Some(150),
        ..Geometry::grid(160, 150)
    };
    let size = (160.0, cell_height(&geometry, 17.0, 15.0));
    let bg = background(&geometry, size);
    let content = ItemContent {
        frame: IconFrame::Fill,
        ..ItemContent::default()
    };
    let picture = texture(160, 120);
    let node = node_at_scale(
        &geometry,
        &content,
        Picture::Texture(&picture),
        State::default(),
        TICK,
        2,
    );
    let drawn = flattened(&node)
        .into_iter()
        .find(|node| node.node_type() == gsk::RenderNodeType::TextureScaleNode)
        .expect("the picture is drawn")
        .bounds();
    assert!(drawn.contains_rect(&bg), "{drawn:?} covers {bg:?}");
}

/// Past eight, an item's controls are not shown, so none ever covers another.
#[test]
fn ninth_control_is_left_out() {
    let picture = graphene::Rect::new(0.0, 0.0, 400.0, 400.0);
    let controls: Vec<ItemControl> = (0..9)
        .map(|id| control(id, Corner::TopStart, true, None))
        .collect();
    let boxes = placed(picture, &controls, None);
    assert!(boxes[..8].iter().all(Option::is_some), "{boxes:?}");
    assert_eq!(boxes[8], None);
    assert_clear(picture, None, &boxes);
}

/// Controls keep the six pixel inset on every side: a 34 pixel picture
/// shows none, and a 66 by 40 one has room for one in its top row alone.
#[test]
fn controls_keep_the_inset() {
    let small = graphene::Rect::new(0.0, 0.0, 34.0, 34.0);
    let one = [control(1, Corner::TopStart, true, None)];
    assert_eq!(placed(small, &one, None), [None]);
    let flat = graphene::Rect::new(0.0, 0.0, 66.0, 40.0);
    let two = [
        control(1, Corner::TopStart, true, None),
        control(2, Corner::TopStart, true, None),
    ];
    let boxes = placed(flat, &two, None);
    assert_eq!(
        boxes,
        [Some(graphene::Rect::new(6.0, 6.0, 28.0, 28.0)), None]
    );
}

/// An overlay on a filling picture is cut to the picture's rounded corners.
#[gtk::test]
#[ignore = "needs a display"]
fn fill_overlay_keeps_the_corners() {
    let geometry = Geometry {
        title_lines: 0,
        radius: 14.0,
        ..Geometry::grid(120, 48)
    };
    let size = (160.0, cell_height(&geometry, 17.0, 15.0));
    let bg = background(&geometry, size);
    let content = ItemContent {
        frame: IconFrame::Fill,
        overlay: Some(texture(154, 60)),
        ..ItemContent::default()
    };
    let nodes = flattened(&node_of(
        &geometry,
        &content,
        Picture::None,
        State::default(),
        TICK,
    ));
    let clip = texture_clip(&nodes).expect("the overlay is clipped");
    assert_eq!((*clip.bounds(), clip.corner()[0].width()), (bg, 14.0));
}

/// A control fits a picture of any fractional size and origin that has room
/// for it: its far edge meeting the inset's is not taken for crossing it.
#[test]
fn fractional_pictures_keep_their_controls() {
    let controls = [
        control(1, Corner::TopEnd, true, None),
        control(2, Corner::BottomEnd, true, None),
    ];
    for step in 0..800_u16 {
        let width = 72.0 + f32::from(step) * 0.13;
        let height = 40.0 + f32::from(step % 97) * 0.29;
        let picture = graphene::Rect::new(f32::from(step % 13) * 0.7 + 0.1, 3.3, width, height);
        let boxes = placed(picture, &controls, None);
        assert!(boxes.iter().all(Option::is_some), "{picture:?}: {boxes:?}");
    }
}

/// Oracle: a 200 wide picture centered on a 50 wide background spans -75 to
/// 125; the background's part, 0 to 50, less the 6 inset each side, leaves 38
/// across: one 28 wide control a row, at 50 - 6 - 28 = 16 from the end and 6
/// from the start, rows 32 apart from 10 + 6 down, each clear of the ones
/// before.
#[test]
fn controls_stay_on_their_background() {
    let picture = graphene::Rect::new(-75.0, 10.0, 200.0, 200.0);
    let background = graphene::Rect::new(0.0, 0.0, 50.0, 300.0);
    let controls = [
        control(1, Corner::TopEnd, true, None),
        control(2, Corner::TopEnd, true, None),
        control(3, Corner::TopStart, true, None),
    ];
    let boxes: Vec<Option<graphene::Rect>> =
        control_boxes(picture, background, &controls, None, false).collect();
    assert_eq!(boxes[0], Some(graphene::Rect::new(16.0, 16.0, 28.0, 28.0)));
    assert_eq!(boxes[1], Some(graphene::Rect::new(16.0, 48.0, 28.0, 28.0)));
    assert_eq!(boxes[2], Some(graphene::Rect::new(6.0, 80.0, 28.0, 28.0)));
}

/// A card's head holds its caption and its controls, from the end inward in either
/// reading direction; its body, under the head, holds the item and reaches the
/// card's padding; the cell is as tall as both.
#[test]
fn card_head_over_body() {
    let geometry = Geometry::cards(crate::Flow::ColumnMajor, 246, 140, 5);
    let (title_line, caption_line) = (20.0, 16.0);
    let size = (246.0, cell_height(&geometry, title_line, caption_line));
    let (margin, pad, gap) = (8.0, 8.0, 6.0);
    assert_eq!(
        size.1,
        (2.0 * margin + 2.0 * pad + CONTROL_SIDE + gap + 140.0).ceil()
    );

    let head = head_box(&geometry, size, false);
    let body = body_box(&geometry, size, false);
    let bg = background(&geometry, size);
    assert_eq!(head.y() + head.height() + gap, body.y());
    assert_eq!(body.y() + body.height(), bg.y() + bg.height() - pad);
    assert_eq!(text_box(&geometry, size, false), body);
    assert_eq!(picture_box(&geometry, IconFrame::Fill, size, false), body);

    let controls: Vec<ItemControl> = (0..3)
        .map(|id| ItemControl::new(id, Corner::TopEnd, "edit-symbolic", "Edit"))
        .collect();
    for rtl in [false, true] {
        let area = controls_area(&geometry, IconFrame::Plain, size, rtl);
        let head = head_box(&geometry, size, rtl);
        let spots: Vec<graphene::Rect> = control_boxes(area, bg, &controls, None, rtl)
            .map(|spot| spot.expect("a head has room for three"))
            .collect();
        assert!(
            spots.iter().all(|spot| spot.y() == head.y()),
            "on the head line"
        );
        let from_end = if rtl {
            spots[0].x() < spots[1].x() && spots[1].x() < spots[2].x()
        } else {
            spots[0].x() > spots[1].x() && spots[1].x() > spots[2].x()
        };
        assert!(from_end, "laid from the end inward, rtl {rtl}");
    }
    assert_eq!(
        caption_width(&geometry, head.width(), 3),
        head.width() - 3.0 * (CONTROL_SIDE + CONTROL_GAP)
    );
    let step = CONTROL_SIDE + CONTROL_GAP;
    let pin = ItemControl::new(9, Corner::TopStart, "view-pin-symbolic", "Pin");
    let mixed = [pin, controls[0].clone(), controls[1].clone()];
    assert_eq!(caption_start(&mixed, false), step);
    assert_eq!(caption_start(&mixed, true), 2.0 * step);
}

/// A row is tall enough for the word button it draws.
#[test]
fn word_button_fits_its_row() {
    let mut row = Geometry::rows(16);
    let plain = cell_height(&row, 17.0, 15.0);
    row.columns = vec![crate::Column {
        id: 0,
        title: String::new(),
        shows: ColumnShows::CellButton(0),
        width: 120,
        expand: false,
        xalign: 0.0,
        sort: None,
    }];
    let margin = 2.0 * row.margin.0 as f32;
    let tall = cell_height(&row, 17.0, 15.0);
    assert_eq!(tall, plain.max(17.0 + 12.0 + margin));
    assert!(tall > plain);
}

/// A card's words wrap inside a fixed width: lines take more height, never width.
#[test]
fn card_words_take_height() {
    let geometry = Geometry::cards(crate::Flow::ColumnMajor, 246, 40, 5);
    let size = cell_height(&geometry, 20.0, 16.0);
    let (margin, pad, gap) = (8.0, 8.0, 6.0);
    assert_eq!(
        size,
        (2.0 * margin + 2.0 * pad + CONTROL_SIDE + gap + 5.0 * 20.0).ceil()
    );
}
