// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::{Column, ColumnShows, Geometry, ItemContent, ItemPresenter};

/// Names its items and rates each one its own length.
#[derive(Default)]
struct Named {
    seen: RefCell<Vec<String>>,
    /// Takes the buttons away.
    restored: Cell<bool>,
}

impl ItemPresenter for Named {
    fn content(&self, _position: u32, item: &glib::Object, out: &mut ItemContent) {
        let name = item
            .downcast_ref::<gtk::StringObject>()
            .expect("the presenter gets the item a tree row holds")
            .string()
            .to_string();
        self.seen.borrow_mut().push(name.clone());
        out.ratings = vec![u8::try_from(name.len()).unwrap_or(5).min(5)];
        out.hides_button = name == "b" || self.restored.get();
        out.cells = vec![if name == "a" && !self.restored.get() {
            "Restore".into()
        } else {
            String::new()
        }];
        out.title = name;
    }
}

fn pump() {
    let context = glib::MainContext::default();
    for _ in 0..20 {
        while context.iteration(false) {}
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// "a" holds "a1" and "a2"; "b" holds nothing.
fn tree() -> gtk::TreeListModel {
    let root = gtk::StringList::new(&["a", "b"]);
    gtk::TreeListModel::new(root, false, false, |item| {
        let name = item.downcast_ref::<gtk::StringObject>()?.string();
        (name == "a").then(|| gtk::StringList::new(&["a1", "a2"]).upcast())
    })
}

fn row(view: &ItemView, position: u32) -> gtk::TreeListRow {
    view.model()
        .and_then(|model| model.item(position))
        .and_downcast()
        .expect("a tree row")
}

/// A tree opens and closes from its expander and from the keyboard, the
/// presenter only ever sees the items the rows hold, and a press on a
/// star rates the item with that star.
#[gtk::test]
#[ignore = "needs a display"]
fn tree_toggles_and_star_rates() {
    let presenter = Rc::new(Named::default());
    let mut geometry = Geometry::rows(16);
    geometry.columns = vec![
        Column {
            id: 0,
            title: "Name".into(),
            shows: ColumnShows::Primary,
            width: 200,
            expand: true,
            xalign: 0.0,
            sort: None,
        },
        Column {
            id: 9,
            title: "Rating".into(),
            shows: ColumnShows::Stars(0),
            width: 100,
            expand: false,
            xalign: 0.0,
            sort: None,
        },
        Column {
            id: 8,
            title: String::new(),
            shows: ColumnShows::Button("go-next-symbolic"),
            width: 30,
            expand: false,
            xalign: 0.5,
            sort: None,
        },
    ];
    let view = ItemView::new(presenter.clone(), geometry.clone());
    let model = tree();
    view.set_model(Some(&gtk::SingleSelection::new(Some(model.clone()))));
    let window = gtk::Window::builder()
        .default_width(400)
        .default_height(300)
        .child(&view)
        .build();
    window.present();
    pump();
    assert_eq!(model.n_items(), 2);

    // The expander of "a", pressed where it is drawn.
    let cell = view.item_rect(0).expect("a is shown");
    let outer = crate::draw::primary_span(&geometry, (cell.width(), cell.height()), false);
    let spot = crate::draw::expander_box(&geometry, outer, 0, false);
    let (x, y) = (
        f64::from(cell.x() + spot.x() + 2.0),
        f64::from(cell.y() + spot.y() + 2.0),
    );
    assert_eq!(row_control_at(&view, 0, x, y), Some(Part::Expander));
    let click: gtk::GestureClick = controller(&view);
    let tap = |position: u32, (x, y): (f64, f64)| {
        primary_pressed(&view, &click, 1, Some(Under::Item(position)), x, y);
        // A picture that arrives meanwhile leaves the row only the press holds.
        view.refresh_all();
        primary_released(&view, &click, 1, x, y);
    };
    tap(0, (x, y));
    pump();
    assert_eq!(model.n_items(), 4);
    // "b" has no children: no expander to press.
    let cell_b = view.item_rect(3).expect("b is shown");
    assert!(row_control_at(&view, 3, x, f64::from(cell_b.y() + spot.y() + 2.0)).is_none());

    // The keyboard: from "a1", closing goes to its parent, then closes it.
    view.imp().set_cursor(Some(1));
    assert!(tree_key(&view, false));
    assert_eq!(view.cursor(), Some(0));
    assert!(tree_key(&view, false));
    pump();
    assert!(!row(&view, 0).is_expanded());
    assert_eq!(model.n_items(), 2);
    assert!(tree_key(&view, true));
    assert!(row(&view, 0).is_expanded());
    assert!(!tree_key(&view, true), "an open row opens no further");
    pump();

    // The third star of "a2".
    let cell = view.item_rect(2).expect("a2 is shown");
    let spans = crate::draw::column_spans(&geometry, cell.width(), false);
    let first = crate::draw::cell_icons(
        &geometry,
        &geometry.columns[1],
        spans[1],
        cell.height(),
        5,
        false,
    );
    let x = f64::from(cell.x() + first.x() + 2.0 * crate::draw::CELL_ICON + 2.0);
    let y = f64::from(cell.y() + first.y() + 2.0);
    assert!(matches!(
        row_control_at(&view, 2, x, y),
        Some(Part::Cell {
            column: 9,
            value: 3
        })
    ));

    let cells = Rc::new(RefCell::new(Vec::new()));
    view.connect_cell_pressed({
        let cells = Rc::clone(&cells);
        move |_, position, column, value| cells.borrow_mut().push((position, column, value))
    });
    tap(2, (x, y));
    assert_eq!(cells.take(), [(2, 9, 3)]);

    // The button of "a2" answers; "b" has none.
    let button_at = |position: u32| {
        let cell = view.item_rect(position).expect("shown");
        let spans = crate::draw::column_spans(&geometry, cell.width(), false);
        let spot = crate::draw::cell_icons(
            &geometry,
            &geometry.columns[2],
            spans[2],
            cell.height(),
            1,
            false,
        );
        (
            f64::from(cell.x() + spot.x() + 2.0),
            f64::from(cell.y() + spot.y() + 2.0),
        )
    };
    let button = |position: u32| {
        let (x, y) = button_at(position);
        row_control_at(&view, position, x, y)
    };
    tap(2, button_at(2));
    assert_eq!(cells.take(), [(2, 8, 0)]);
    pump();
    let (x, y) = button_at(2);
    primary_pressed(&view, &click, 1, Some(Under::Item(2)), x, y);
    presenter.restored.set(true);
    view.refresh_all();
    primary_released(&view, &click, 1, x, y);
    assert!(cells.take().is_empty(), "the button left while it was held");
    presenter.restored.set(false);
    view.refresh_all();
    pump();
    assert!(matches!(
        button(2),
        Some(Part::Cell {
            column: 8,
            value: 0
        })
    ));
    assert!(button(3).is_none(), "b hides its button");

    // What acts is on the item too where only the drawing is.
    view.set_geometry(Geometry {
        hit_drawn_only: true,
        ..geometry.clone()
    });
    pump();
    assert_eq!(view.position_at(x, y), Some(2), "a star");
    let cell = view.item_rect(0).expect("a is shown");
    let (left, top) = (f64::from(cell.x()), f64::from(cell.y()));
    assert_eq!(
        view.position_at(
            left + f64::from(spot.x()) + 2.0,
            top + f64::from(spot.y()) + 2.0
        ),
        Some(0),
        "an expander"
    );
    let center = |position: u32| {
        let cell = view.item_rect(position).expect("shown");
        let (from, width) = crate::draw::column_spans(&geometry, cell.width(), false)[2];
        view.position_at(
            f64::from(cell.x() + from + width / 2.0),
            f64::from(cell.y() + cell.height() / 2.0),
        )
    };
    assert_eq!((center(2), center(3)), (Some(2), None), "a button");

    let seen = presenter.seen.borrow();
    assert!(seen.iter().any(|name| name == "a1"), "{seen:?}");
    drop(seen);
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn rtl_down_passes_closed_row() {
    let view = ItemView::new(Rc::new(Named::default()), Geometry::rows(16));
    view.set_direction(gtk::TextDirection::Rtl);
    view.set_model(Some(&gtk::SingleSelection::new(Some(tree()))));
    let window = gtk::Window::builder()
        .default_width(400)
        .default_height(300)
        .child(&view)
        .build();
    window.present();
    pump();
    view.imp().set_cursor(Some(0));

    let keys: gtk::EventControllerKey = controller(&view);
    let taken = keys.emit_by_name::<bool>(
        "key-pressed",
        &[&gdk::Key::Down, &0_u32, &gdk::ModifierType::empty()],
    );
    pump();
    assert!(taken);
    assert_eq!(view.cursor(), Some(1), "Down moves to b");
    assert!(!row(&view, 0).is_expanded(), "a stays closed");
    window.destroy();
}

/// Drags and drops over rows; every row can be picked up and dropped on.
struct Draggable;

impl ItemPresenter for Draggable {
    fn content(&self, _position: u32, item: &glib::Object, out: &mut ItemContent) {
        out.title = item
            .downcast_ref::<gtk::StringObject>()
            .map(|name| name.string().to_string())
            .unwrap_or_default();
    }

    fn drag_content(&self, positions: &[u32]) -> Option<gdk::ContentProvider> {
        Some(gdk::ContentProvider::for_value(
            &format!("{positions:?}").to_value(),
        ))
    }

    fn accepts_drop(&self, _target: Option<u32>) -> bool {
        true
    }
}

fn shown_view() -> (ItemView, gtk::MultiSelection, gtk::Window) {
    shown_view_of(Rc::new(Draggable))
}

fn shown_view_of(presenter: Rc<dyn ItemPresenter>) -> (ItemView, gtk::MultiSelection, gtk::Window) {
    let view = ItemView::new(presenter, Geometry::rows(16));
    let selection = gtk::MultiSelection::new(Some(gtk::StringList::new(&["a", "b", "c"])));
    view.set_model(Some(&selection));
    let window = gtk::Window::builder()
        .default_width(400)
        .default_height(300)
        .child(&view)
        .build();
    window.present();
    pump();
    (view, selection, window)
}

fn controller<T: IsA<gtk::EventController> + IsA<glib::Object>>(view: &ItemView) -> T {
    view.observe_controllers()
        .into_iter()
        .filter_map(Result::ok)
        .find_map(|controller| controller.downcast::<T>().ok())
        .expect("the view has the controller")
}

/// The middle of the row at `position`.
fn middle(view: &ItemView, position: u32) -> (f64, f64) {
    let rect = view.item_rect(position).expect("the row is shown");
    (
        f64::from(rect.x() + rect.width() / 2.0),
        f64::from(rect.y() + rect.height() / 2.0),
    )
}

/// Before the dragged value loads, enter and motion over a row answer the move.
#[gtk::test]
#[ignore = "needs a display"]
fn enter_and_motion_move_before_load() {
    let (view, _selection, window) = shown_view();
    view.set_drop_types(
        &[String::static_type()],
        gdk::DragAction::COPY | gdk::DragAction::MOVE,
    );
    let target: gtk::DropTarget = controller(&view);
    let (x, y) = middle(&view, 0);
    let entered: gdk::DragAction = target.emit_by_name("enter", &[&x, &y]);
    let moved: gdk::DragAction = target.emit_by_name("motion", &[&x, &y]);
    assert_eq!(
        (entered, moved),
        (gdk::DragAction::MOVE, gdk::DragAction::MOVE)
    );
    window.destroy();
}

/// The drag source the view installs is the one the setter reaches: a
/// gallery that offers a copy alone never lets a file manager move a picture.
#[gtk::test]
#[ignore = "needs a display"]
fn drag_offers_set_actions() {
    let (view, _selection, window) = shown_view();
    let source: gtk::DragSource = controller(&view);
    assert_eq!(
        source.actions(),
        gdk::DragAction::COPY | gdk::DragAction::MOVE
    );
    view.set_drag_actions(gdk::DragAction::COPY);
    assert_eq!(source.actions(), gdk::DragAction::COPY);
    window.destroy();
}

/// The count takes no room of its own.
#[gtk::test]
#[ignore = "needs a display"]
fn dragged_items_show_a_picture() {
    let (view, _selection, window) = shown_view();
    let item = view.item_rect(1).expect("laid out");
    let (one, shown) = view.imp().drag_picture(1, 1).expect("drawn");
    let (many, _) = view.imp().drag_picture(1, 63).expect("drawn");
    assert_eq!(one.intrinsic_width(), many.intrinsic_width());
    assert_eq!(one.intrinsic_width(), shown.width().ceil() as i32);
    assert!(shown.width() > 0.0 && shown.width() <= item.width());
    let drawn = |picture: &gdk::Paintable| {
        let snapshot = gtk::Snapshot::new();
        picture.snapshot(&snapshot, 64.0, 64.0);
        snapshot.to_node().expect("something is drawn").serialize()
    };
    assert_ne!(drawn(&one), drawn(&many), "the count is drawn");
    window.destroy();
}

/// Pictures with a mark on their bottom end corner.
struct Marked;

impl ItemPresenter for Marked {
    fn content(&self, _position: u32, _item: &glib::Object, out: &mut ItemContent) {
        out.frame = crate::IconFrame::Cover;
        out.title = "b".into();
        out.badges = vec![crate::Badge {
            corner: crate::Corner::BottomEnd,
            fill: gdk::RGBA::RED,
            glyph: crate::Glyph::Text("M".into()),
        }];
    }
}

/// Oracle: the margins, paddings and gaps [`Geometry::rows`] and
/// [`Geometry::grid`] name.
#[gtk::test]
#[ignore = "needs a display"]
fn drag_picture_is_the_card() {
    use gtk::TextDirection::{Ltr, Rtl};
    for (geometry, direction) in [(Geometry::rows(16), Ltr), (Geometry::grid(100, 48), Rtl)] {
        let grid = direction == Rtl;
        let view = ItemView::new(Rc::new(Marked), geometry);
        view.set_direction(direction);
        let items = gtk::StringList::new(&["a", "b"]);
        view.set_model(Some(&gtk::MultiSelection::new(Some(items))));
        let window = gtk::Window::builder()
            .default_width(400)
            .default_height(300)
            .child(&view)
            .build();
        window.present();
        pump();

        let item = view.item_rect(1).expect("laid out");
        let (picture, shown) = view.imp().drag_picture(1, 2).expect("drawn");
        let (name, line) = view.create_pango_layout(Some("b")).pixel_size();
        let card = if grid {
            let height = 6.0 + 48.0 + 4.0 + line as f32 + 6.0;
            graphene::Rect::new(item.x() + 3.0, item.y() + 6.0, item.width() - 6.0, height)
        } else {
            let width = 4.0 + 16.0 + 8.0 + name as f32 + 4.0;
            graphene::Rect::new(item.x() + 2.0, item.y(), width, item.height())
        };
        assert_eq!(shown, card);

        let snapshot = gtk::Snapshot::new();
        picture.snapshot(&snapshot, shown.width().into(), shown.height().into());
        let node = snapshot.to_node().expect("something is drawn");
        let count = if grid { 0.0 } else { shown.width() - 20.0 };
        let drawn = String::from_utf8_lossy(&node.serialize()).into_owned();
        assert!(
            drawn.contains(&format!("outline: {count} 0 20 20 / 10;")),
            "no count in the top end corner: {drawn}"
        );
        window.destroy();
    }
}

/// An item that draws nothing is not dragged under an earlier item's picture.
#[gtk::test]
#[ignore = "needs a display"]
fn blank_item_clears_drag_picture() {
    struct Blank;
    impl ItemPresenter for Blank {
        fn content(&self, _position: u32, _item: &glib::Object, _out: &mut ItemContent) {}

        fn drag_content(&self, positions: &[u32]) -> Option<gdk::ContentProvider> {
            Draggable.drag_content(positions)
        }
    }

    let (view, _selection, window) = shown_view_of(Rc::new(Blank));
    let source: gtk::DragSource = controller(&view);
    let picture = gdk::Paintable::new_empty(8, 8);
    source.set_icon(Some(&picture), 0, 0);
    let earlier = picture.downgrade();
    drop(picture);
    assert!(earlier.upgrade().is_some());
    let (x, y) = middle(&view, 1);
    let content = source.emit_by_name::<Option<gdk::ContentProvider>>("prepare", &[&x, &y]);
    assert!(content.is_some(), "the item can be dragged");
    assert!(earlier.upgrade().is_none(), "an earlier picture is kept");
    window.destroy();
}

/// Oracle: GTK's list widgets activate on a second press only when single
/// click activation is off (`gtklistfactorywidget.c`).
#[gtk::test]
#[ignore = "needs a display"]
fn single_click_double_activates_once() {
    let (view, _selection, window) = shown_view();
    let activations = Rc::new(RefCell::new(Vec::new()));
    view.connect_closure(
        "activate",
        false,
        glib::closure_local!(
            #[strong]
            activations,
            move |_: ItemView, position: u32| activations.borrow_mut().push(position)
        ),
    );
    let click: gtk::GestureClick = controller(&view);
    let (x, y) = middle(&view, 1);
    for single in [true, false] {
        view.set_single_click_activate(single);
        activations.borrow_mut().clear();
        for n_press in [1, 2] {
            primary_pressed(&view, &click, n_press, view.under(x, y), x, y);
            primary_released(&view, &click, n_press, x, y);
        }
        assert_eq!(*activations.borrow(), [1], "single click: {single}");
    }
    window.destroy();
}

/// Copies what comes from elsewhere, and takes drops on item 1 alone.
struct Across;

impl ItemPresenter for Across {
    fn content(&self, _position: u32, _item: &glib::Object, _out: &mut ItemContent) {}

    fn accepts_drop(&self, target: Option<u32>) -> bool {
        target == Some(1)
    }

    fn drop_action(&self, _target: Option<u32>, value: &glib::Value) -> gdk::DragAction {
        if value.get::<&str>() == Ok("elsewhere") {
            gdk::DragAction::COPY
        } else {
            gdk::DragAction::MOVE
        }
    }
}

#[test]
fn hover_answers_presenter_action() {
    let elsewhere = "elsewhere".to_value();
    assert_eq!(
        answer(&Across, Some(1), Some(&elsewhere)),
        gdk::DragAction::COPY
    );
    assert_eq!(answer(&Across, Some(1), None), gdk::DragAction::MOVE);
    assert_eq!(
        answer(&Across, None, Some(&elsewhere)),
        gdk::DragAction::empty()
    );
}

/// The pointer on a cover is not on its item: covering the hovered item
/// ends its hover, and moving over the cover starts none.
#[gtk::test]
#[ignore = "needs a display"]
fn cover_ends_hover() {
    let (view, _selection, window) = shown_view();
    let told = Rc::new(RefCell::new(Vec::new()));
    view.connect_hover({
        let told = Rc::clone(&told);
        move |_, hovered| {
            told.borrow_mut()
                .push(hovered.map(|(position, _)| position))
        }
    });
    let motion: gtk::EventControllerMotion = controller(&view);
    let (x, y) = middle(&view, 1);
    motion.emit_by_name::<()>("motion", &[&x, &y]);
    view.cover(1, &gtk::Button::with_label("Undo"));
    motion.emit_by_name::<()>("motion", &[&(x + 1.0), &y]);
    assert_eq!(*told.borrow(), [Some(1), None]);
    window.destroy();
}

/// What happens on the cover or the footer belongs to the widget there: no
/// item is under it.
#[gtk::test]
#[ignore = "needs a display"]
fn laid_widgets_hide_items_from_input() {
    let (view, _selection, window) = shown_view();
    let (x, y) = middle(&view, 1);
    assert!(!view.on_laid_widget(x, y));
    let footer = gtk::Button::with_label("More");
    view.set_footer(Some(footer.upcast_ref()));
    view.cover(1, &gtk::Button::with_label("Undo"));
    pump();
    assert!(view.on_laid_widget(x, y));
    assert_eq!(view.position_at(x, y), None);
    let below = footer.compute_bounds(&view).expect("the footer is laid");
    assert!(view.on_laid_widget(f64::from(below.x()) + 2.0, f64::from(below.y()) + 2.0));
    let (x, y) = middle(&view, 0);
    assert!(!view.on_laid_widget(x, y));
    let large = gtk::Button::with_label("Undo");
    large.set_size_request(2000, 2000);
    view.cover(0, &large);
    pump();
    let (x, y) = middle(&view, 1);
    assert_eq!(view.position_at(x, y), None, "under a cover past its item");
    window.destroy();
}

/// Rows that replace the ones the keyboard was on put the cursor on the first
/// of them, wherever a later sort takes it, until the person moves it; then it
/// follows its item.
#[gtk::test]
#[ignore = "needs a display"]
fn new_rows_take_the_keyboard() {
    let (view, selection, window) = shown_view();
    view.grab_focus();
    pump();
    assert_eq!(view.cursor(), Some(0), "the focus placed the cursor");
    let list = gtk::gio::ListStore::new::<gtk::StringObject>();
    selection.set_model(Some(&list));
    let rows: Vec<gtk::StringObject> = ["z", "x", "y"].map(gtk::StringObject::new).to_vec();
    list.extend_from_slice(&rows);
    assert_eq!(view.cursor(), Some(0));
    assert_eq!(selection.selection().size(), 0, "nothing is selected");
    let sort = |down: bool| {
        list.sort(|a, b| {
            let name = |item: &glib::Object| {
                item.downcast_ref::<gtk::StringObject>()
                    .expect("a string")
                    .string()
            };
            let order = name(a).cmp(&name(b));
            if down { order.reverse() } else { order }
        });
    };
    sort(false);
    assert_eq!(view.cursor(), Some(0), "still the first row");
    move_cursor(&view, Step::Down, false, false);
    assert!(selection.is_selected(0), "the first arrow takes it");
    sort(true);
    assert_eq!(
        view.cursor(),
        Some(2),
        "a cursor somebody moved follows its item"
    );
    window.destroy();
}

/// The item that takes the place of the removed one takes its cursor too.
#[gtk::test]
#[ignore = "needs a display"]
fn removed_item_leaves_cursor_in_place() {
    let (view, selection, window) = shown_view();
    let list = selection
        .model()
        .and_downcast::<gtk::StringList>()
        .expect("strings");
    list.splice(0, list.n_items(), &["a", "b", "c", "d"]);
    view.grab_focus();
    view.imp().set_cursor(Some(2));
    list.remove(2);
    assert_eq!(view.cursor(), Some(2));
    list.remove(2);
    assert_eq!(view.cursor(), Some(1), "the last one left");

    list.splice(0, list.n_items(), &["a", "b", "c", "d"]);
    selection.select_item(0, true);
    move_cursor(&view, Step::Down, true, false);
    move_cursor(&view, Step::Down, true, false);
    list.remove(2);
    assert_eq!(view.cursor(), Some(2), "walked away from the selection");
    window.destroy();
}

/// Keys start from what the program selected in the rows that replaced the
/// ones with the keyboard, and from the first where it selected none.
#[gtk::test]
#[ignore = "needs a display"]
fn keys_follow_the_selection_of_new_rows() {
    let (view, selection, window) = shown_view();
    let list = selection
        .model()
        .and_downcast::<gtk::StringList>()
        .expect("strings");
    let activated = Rc::new(std::cell::Cell::new(None));
    let heard = Rc::clone(&activated);
    view.connect_activate(move |_, position| heard.set(Some(position)));
    view.grab_focus();
    list.splice(0, list.n_items(), &["a", "b", "c", "d", "e"]);
    selection.select_item(2, true);
    pump();
    assert_eq!(view.cursor(), Some(2), "the ring is where Enter acts");
    key(&view, gdk::Key::Return);
    assert_eq!(activated.take(), Some(2));
    move_cursor(&view, Step::Down, false, false);
    assert_eq!(view.cursor(), Some(3));

    list.splice(0, list.n_items(), &["m", "n"]);
    list.splice(0, 0, &["a", "b"]);
    pump();
    move_cursor(&view, Step::Down, false, false);
    assert_eq!(view.cursor(), Some(0), "rows still arriving");

    list.splice(0, list.n_items(), &["m", "n"]);
    selection.select_item(0, true);
    list.splice(0, 0, &["a", "b"]);
    assert_eq!(view.cursor(), Some(2), "moved with the selected row");
    window.destroy();
}

/// Space gives back what it took, on the item the focus came to.
#[gtk::test]
#[ignore = "needs a display"]
fn space_stays_on_its_item() {
    let (view, selection, window) = shown_view();
    view.set_toggle_selection(true);
    selection.select_all();
    place_unvisited_cursor(&view, 0);
    key(&view, gdk::Key::space);
    assert!(!selection.is_selected(0));
    key(&view, gdk::Key::space);
    assert!(selection.is_selected(0) && selection.is_selected(1));
    window.destroy();
}

/// The menu key asks for the selection's menu when nobody moved the cursor.
#[gtk::test]
#[ignore = "needs a display"]
fn menu_key_keeps_a_selection() {
    let (view, selection, window) = shown_view();
    let asked = Rc::new(RefCell::new(Vec::new()));
    let heard = Rc::clone(&asked);
    view.connect_context_menu(move |_, position, _, _| heard.borrow_mut().push(position));
    selection.select_item(1, true);
    emit_menu_at_cursor(&view);
    place_unvisited_cursor(&view, 0);
    selection.select_item(2, true);
    emit_menu_at_cursor(&view);
    view.imp().set_cursor(Some(0));
    emit_menu_at_cursor(&view);
    assert_eq!(*asked.borrow(), [1, 2, 0]);
    window.destroy();
}

/// A position asked for as the rows arrive is kept until they are laid out.
#[gtk::test]
#[ignore = "needs a display"]
fn offset_waits_for_the_rows() {
    let (view, selection, window) = shown_view();
    window.set_child(gtk::Widget::NONE);
    let scroller = gtk::ScrolledWindow::builder().child(&view).build();
    window.set_child(Some(&scroller));
    pump();
    let names: Vec<String> = (0..300).map(|row| row.to_string()).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let list = selection
        .model()
        .and_downcast::<gtk::StringList>()
        .expect("strings");
    list.splice(0, 3, &names);
    view.scroll_to(0, gtk::ListScrollFlags::NONE);
    view.scroll_to_offset(1000.0);
    pump();
    let adjustment = scroller.vadjustment();
    assert_eq!(adjustment.value(), 1000.0);

    let middle = f64::from(view.height()) / 2.0;
    let shown = view.position_at(1.0, middle).expect("an item there");
    view.scroll_to_offset(1000.0);
    view.scroll_to(shown, gtk::ListScrollFlags::NONE);
    pump();
    assert_eq!(adjustment.value(), 1000.0, "the item is on that page");
    view.scroll_to_offset(1000.0);
    view.scroll_to(0, gtk::ListScrollFlags::NONE);
    pump();
    assert_eq!(adjustment.value(), 0.0, "asked for after the position");
    window.destroy();
}

/// Where an arrow selects nothing the first one already moves: the ring is on
/// the first item since the focus came.
#[gtk::test]
#[ignore = "needs a display"]
fn unselecting_arrow_moves_at_once() {
    let (view, _selection, window) = shown_view();
    let place = |view: &ItemView| {
        view.imp().set_cursor(Some(0));
        view.imp().cursor_unvisited.set(true);
    };
    place(&view);
    move_cursor(&view, Step::Down, false, false);
    assert_eq!(view.cursor(), Some(0), "the arrow selects the first item");
    view.model().expect("a model").unselect_all();
    place(&view);
    move_cursor(&view, Step::Down, true, false);
    assert_eq!(view.cursor(), Some(1), "with Ctrl");
    view.set_model(Some(&gtk::NoSelection::new(Some(gtk::StringList::new(&[
        "a", "b",
    ])))));
    pump();
    place(&view);
    move_cursor(&view, Step::Down, false, false);
    assert_eq!(view.cursor(), Some(1), "without a selection");
    window.destroy();
}

/// A cover whose item left the model hides, and the item that took its
/// position is drawn and hovered as any other.
#[gtk::test]
#[ignore = "needs a display"]
fn removed_item_frees_its_place() {
    let (view, selection, window) = shown_view();
    let notice = gtk::Button::with_label("Undo");
    view.cover(1, &notice);
    pump();
    assert!(notice.is_mapped());
    let list = selection.model().and_downcast::<gtk::StringList>().unwrap();
    list.remove(1);
    pump();
    assert!(!notice.is_mapped());
    assert_eq!(view.covered(), None);
    let motion: gtk::EventControllerMotion = controller(&view);
    let (x, y) = middle(&view, 1);
    motion.emit_by_name::<()>("motion", &[&x, &y]);
    assert_eq!(view.imp().under.get(), Some(Under::Item(1)));
    window.destroy();
}

/// Without preload the dragged value waits for the drop, whichever of the two
/// calls comes first.
#[gtk::test]
#[ignore = "needs a display"]
fn preload_is_asked_for() {
    let (view, _selection, window) = shown_view();
    view.set_drop_types(&[String::static_type()], gdk::DragAction::MOVE);
    let target: gtk::DropTarget = controller(&view);
    assert!(!target.is_preload());
    view.set_drop_preload(true);
    assert!(target.is_preload());
    window.destroy();

    let (view, _selection, window) = shown_view();
    view.set_drop_preload(true);
    view.set_drop_types(&[String::static_type()], gdk::DragAction::MOVE);
    assert!(controller::<gtk::DropTarget>(&view).is_preload());
    window.destroy();
}

/// Takes drops on items alone, and counts what reaches it.
#[derive(Default)]
struct OnItems {
    received: std::cell::Cell<u32>,
}

impl ItemPresenter for OnItems {
    fn content(&self, _position: u32, _item: &glib::Object, _out: &mut ItemContent) {}

    fn accepts_drop(&self, target: Option<u32>) -> bool {
        target.is_some()
    }

    fn receive_drop(
        &self,
        _target: Option<u32>,
        _value: &glib::Value,
        _action: gdk::DragAction,
    ) -> bool {
        self.received.set(self.received.get() + 1);
        true
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn background_refuses_drop() {
    let presenter = Rc::new(OnItems::default());
    let (view, _selection, window) = shown_view_of(presenter.clone());
    view.set_drop_types(&[String::static_type()], gdk::DragAction::MOVE);
    let target: gtk::DropTarget = controller(&view);
    // The signal carries the value boxed in a GValue.
    let value = glib::BoxedValue("x".to_value());
    let (x, y) = middle(&view, 0);
    let on_item: bool = target.emit_by_name("drop", &[&value, &x, &y]);
    let below: bool = target.emit_by_name("drop", &[&value, &x, &250.0f64]);
    assert_eq!((on_item, below, presenter.received.get()), (true, false, 1));
    window.destroy();
}

/// Counts the view's activations.
fn activations(view: &ItemView) -> Rc<std::cell::Cell<u32>> {
    let count = Rc::new(std::cell::Cell::new(0));
    view.connect_activate({
        let count = Rc::clone(&count);
        move |_, _| count.set(count.get() + 1)
    });
    count
}

/// The positions selected among the first three.
fn selected(selection: &gtk::MultiSelection) -> Vec<u32> {
    (0..3)
        .filter(|position| selection.is_selected(*position))
        .collect()
}

/// A plain click on the item at `position`, `n_press` deep.
fn tap(view: &ItemView, position: u32, n_press: i32) {
    let click: gtk::GestureClick = controller(view);
    let (x, y) = middle(view, position);
    primary_pressed(view, &click, n_press, Some(Under::Item(position)), x, y);
    primary_released(view, &click, n_press, x, y);
}

/// Press `key` with no modifier; whether the view took it.
fn key(view: &ItemView, key: gdk::Key) -> bool {
    let keys: gtk::EventControllerKey = controller(view);
    keys.emit_by_name::<bool>("key-pressed", &[&key, &0_u32, &gdk::ModifierType::empty()])
}

/// A band dragged from empty space below the rows up to the middle of "b".
fn band_over_b_and_c(view: &ItemView) {
    let band = Band::start(view, 10.0, 250.0, false).expect("a band from empty space");
    band.pointer.set((10.0, middle(view, 1).1));
    band.update(view);
}

#[gtk::test]
#[ignore = "needs a display"]
fn plain_click_selects_alone() {
    let (view, selection, window) = shown_view();
    tap(&view, 0, 1);
    tap(&view, 1, 1);
    assert_eq!(selected(&selection), [1]);
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn toggle_click_keeps_the_rest() {
    let (view, selection, window) = shown_view();
    view.set_toggle_selection(true);
    tap(&view, 0, 1);
    tap(&view, 1, 1);
    assert_eq!(selected(&selection), [0, 1]);
    tap(&view, 1, 1);
    assert_eq!(selected(&selection), [0]);
    window.destroy();
}

/// Two quick clicks are two toggles.
#[gtk::test]
#[ignore = "needs a display"]
fn toggle_double_click_opens_nothing() {
    let (view, selection, window) = shown_view();
    let opened = activations(&view);
    view.set_toggle_selection(true);
    tap(&view, 2, 1);
    tap(&view, 2, 2);
    assert_eq!((selected(&selection), opened.get()), (vec![], 0));
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn toggle_space_toggles_cursor_item() {
    let (view, selection, window) = shown_view();
    view.set_toggle_selection(true);
    selection.select_item(0, true);
    view.imp().set_cursor(Some(1));
    assert!(key(&view, gdk::Key::space));
    assert_eq!(selected(&selection), [0, 1]);
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn toggle_arrows_only_move() {
    let (view, selection, window) = shown_view();
    view.set_toggle_selection(true);
    selection.select_item(0, true);
    view.imp().set_cursor(Some(1));
    assert!(key(&view, gdk::Key::Down));
    assert_eq!((view.cursor(), selected(&selection)), (Some(2), vec![0]));
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn toggle_empty_press_keeps_selection() {
    let (view, selection, window) = shown_view();
    view.set_toggle_selection(true);
    selection.select_item(0, true);
    let click: gtk::GestureClick = controller(&view);
    primary_pressed(&view, &click, 1, None, 10.0, 250.0);
    assert_eq!(selected(&selection), [0]);
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn toggle_enter_still_opens() {
    let (view, _selection, window) = shown_view();
    let opened = activations(&view);
    view.set_toggle_selection(true);
    view.imp().set_cursor(Some(1));
    assert!(key(&view, gdk::Key::Return));
    assert_eq!(opened.get(), 1);
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn plain_band_starts_afresh() {
    let (view, selection, window) = shown_view();
    selection.select_item(0, true);
    band_over_b_and_c(&view);
    assert_eq!(selected(&selection), [1, 2]);
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn toggle_band_adds() {
    let (view, selection, window) = shown_view();
    view.set_toggle_selection(true);
    selection.select_item(0, true);
    band_over_b_and_c(&view);
    assert_eq!(selected(&selection), [0, 1, 2]);
    window.destroy();
}

/// A band that grows over "b" and "c" and shrinks back to "c" leaves "b"
/// as it was: the band starts from a copy of the selection, not the live set
/// its own changes rewrite.
#[gtk::test]
#[ignore = "needs a display"]
fn toggle_band_shrinks_back() {
    let (view, selection, window) = shown_view();
    view.set_toggle_selection(true);
    selection.select_item(0, true);
    let band = Band::start(&view, 10.0, 250.0, false).expect("a band from empty space");
    band.pointer.set((10.0, middle(&view, 1).1));
    band.update(&view);
    band.pointer.set((10.0, middle(&view, 2).1));
    band.update(&view);
    assert_eq!(selected(&selection), [0, 2]);
    window.destroy();
}

const STAR: u32 = 1;
const ACTIONS: u32 = 2;

/// Photographs with a star at the top end, on for "b", and an actions
/// button at the top start.
struct Gallery;

impl ItemPresenter for Gallery {
    fn content(&self, _position: u32, item: &glib::Object, out: &mut ItemContent) {
        let name = item
            .downcast_ref::<gtk::StringObject>()
            .map(|name| name.string().to_string())
            .unwrap_or_default();
        out.frame = crate::IconFrame::Fill;
        out.controls = vec![
            crate::ItemControl {
                id: STAR,
                corner: crate::Corner::TopEnd,
                icon: "non-starred-symbolic".into(),
                label: "Favorite".into(),
                on: Some(name == "b"),
                always: false,
            },
            crate::ItemControl {
                id: ACTIONS,
                corner: crate::Corner::TopStart,
                icon: "view-more-symbolic".into(),
                label: "Actions".into(),
                on: None,
                always: true,
            },
        ];
        out.title = name;
    }
}

fn gallery() -> (ItemView, gtk::MultiSelection, gtk::Window) {
    let geometry = Geometry {
        title_lines: 0,
        picture_height: Some(90),
        radius: 14.0,
        ..Geometry::grid(130, 120)
    };
    let view = ItemView::new(Rc::new(Gallery), geometry);
    let selection = gtk::MultiSelection::new(Some(gtk::StringList::new(&["a", "b", "c"])));
    view.set_model(Some(&selection));
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&view)
        .build();
    let window = gtk::Window::builder()
        .default_width(500)
        .default_height(300)
        .child(&scroller)
        .build();
    window.present();
    pump();
    (view, selection, window)
}

/// The middle of the control `id` of the item at `position`.
fn control_middle(view: &ItemView, position: u32, id: u32) -> (f64, f64) {
    let spot = view
        .find_control(position, |control, spot| (control.id == id).then_some(spot))
        .expect("the item has the control");
    (
        f64::from(spot.x() + spot.width() / 2.0),
        f64::from(spot.y() + spot.height() / 2.0),
    )
}

/// A press on a shown control reports its item and id, and selects or opens
/// nothing.
#[gtk::test]
#[ignore = "needs a display"]
fn control_press_reports_item() {
    let (view, selection, window) = gallery();
    view.set_single_click_activate(true);
    let pressed = Rc::new(RefCell::new(Vec::new()));
    view.connect_control_pressed({
        let pressed = Rc::clone(&pressed);
        move |_, position, id| pressed.borrow_mut().push((position, id))
    });
    let activations = Rc::new(std::cell::Cell::new(0));
    view.connect_activate({
        let activations = Rc::clone(&activations);
        move |_, _| activations.set(activations.get() + 1)
    });
    let click: gtk::GestureClick = controller(&view);
    let tap = |position: u32, (x, y): (f64, f64)| {
        primary_pressed(&view, &click, 1, Some(Under::Item(position)), x, y);
        primary_released(&view, &click, 1, x, y);
    };

    view.set_hover(Some(Under::Item(0)));
    tap(0, control_middle(&view, 0, STAR));
    tap(2, control_middle(&view, 2, ACTIONS));
    assert_eq!(*pressed.borrow(), [(0, STAR), (2, ACTIONS)]);
    assert_eq!(selection.selection().size(), 0, "nothing selected");
    assert_eq!(activations.get(), 0, "nothing opened");

    // Off the hovered item a star that is off is not drawn: its spot is the
    // picture's. The star that is on shows, and answers.
    tap(2, control_middle(&view, 2, STAR));
    assert!(selection.is_selected(2));
    assert_eq!(activations.get(), 1);
    tap(1, control_middle(&view, 1, STAR));
    assert_eq!(pressed.borrow().last(), Some(&(1, STAR)));
    window.destroy();
}

/// A control acts when the press is released on it, a hand's tremor aside: a
/// press that slides off it is taken back.
#[gtk::test]
#[ignore = "needs a display"]
fn control_acts_on_release() {
    let (view, selection, window) = gallery();
    let pressed = Rc::new(RefCell::new(Vec::new()));
    view.connect_control_pressed({
        let pressed = Rc::clone(&pressed);
        move |_, position, id| pressed.borrow_mut().push((position, id))
    });
    let click: gtk::GestureClick = controller(&view);
    let (x, y) = control_middle(&view, 1, ACTIONS);
    let press = || primary_pressed(&view, &click, 1, Some(Under::Item(1)), x, y);

    press();
    assert!(pressed.borrow().is_empty(), "nothing before the release");
    assert_eq!(view.imp().state_of(1).pressed, Some(ACTIONS));
    assert_eq!(view.imp().state_of(0).pressed, None);
    let (away_x, away_y) = middle(&view, 1);
    primary_released(&view, &click, 1, away_x, away_y);
    assert!(pressed.borrow().is_empty(), "released off the control");
    assert_eq!(view.imp().state_of(1).pressed, None);
    assert_eq!(selection.selection().size(), 0, "nothing selected");

    press();
    primary_released(&view, &click, 1, x + 1.0, y);
    assert_eq!(*pressed.borrow(), [(1, ACTIONS)]);
    window.destroy();
}

/// A tremor that takes the pointer off the item keeps the press of a control
/// shown only under the pointer, which stays drawn until the release.
#[gtk::test]
#[ignore = "needs a display"]
fn hovered_control_outlives_tremor() {
    let (view, _selection, window) = gallery();
    let pressed = Rc::new(RefCell::new(Vec::new()));
    view.connect_control_pressed({
        let pressed = Rc::clone(&pressed);
        move |_, position, id| pressed.borrow_mut().push((position, id))
    });
    let click: gtk::GestureClick = controller(&view);
    let (x, y) = control_middle(&view, 0, STAR);
    let off = x + 23.0;
    assert_ne!(view.position_at(off, y), Some(0), "off the item");
    view.set_hover(Some(Under::Item(0)));
    primary_pressed(&view, &click, 1, Some(Under::Item(0)), x + 15.0, y);
    view.set_hover(view.under(off, y));
    let star = |view: &ItemView| item_control_at(view, 0, x, y).map(|(id, _)| id);
    assert_eq!(star(&view), Some(STAR), "drawn while it is held");
    primary_released(&view, &click, 1, off, y);
    assert_eq!(*pressed.borrow(), [(0, STAR)]);
    assert_eq!(star(&view), None, "gone with the pointer");
    window.destroy();
}

/// The controls reported by a press on the one of "b" whose release comes
/// after `change`.
fn controls_after(
    change: impl FnOnce(&ItemView, &gtk::StringList, &gtk::GestureClick),
) -> Vec<(u32, u32)> {
    let (view, selection, window) = gallery();
    let pressed = Rc::new(RefCell::new(Vec::new()));
    view.connect_control_pressed({
        let pressed = Rc::clone(&pressed);
        move |_, position, id| pressed.borrow_mut().push((position, id))
    });
    let list = selection.model().and_downcast().expect("the names");
    let click: gtk::GestureClick = controller(&view);
    let (x, y) = control_middle(&view, 1, ACTIONS);
    primary_pressed(&view, &click, 1, Some(Under::Item(1)), x, y);
    change(&view, &list, &click);
    primary_released(&view, &click, 1, x, y);
    let marked = (0..list.n_items()).any(|item| view.imp().state_of(item).pressed.is_some());
    assert!(!marked, "drawn pressed after the release");
    window.destroy();
    pressed.take()
}

/// A held control acts for the item it was pressed on, never for one that took
/// its place, and not once the press ended without a release.
#[gtk::test]
#[ignore = "needs a display"]
fn held_control_keeps_its_item() {
    assert_eq!(
        controls_after(|view, _, _| view.refresh_all()),
        [(1, ACTIONS)]
    );
    assert_eq!(controls_after(|_, list, _| list.splice(0, 0, &["new"])), []);
    assert_eq!(
        controls_after(|_, list, _| list.splice(1, 1, &["other"])),
        []
    );
    let replace = |view: &ItemView, _: &gtk::StringList, _: &gtk::GestureClick| {
        let names = gtk::StringList::new(&["x", "y", "z"]);
        view.set_model(Some(&gtk::MultiSelection::new(Some(names))));
    };
    assert_eq!(controls_after(replace), []);
    let end = |view: &ItemView, _: &gtk::StringList, click: &gtk::GestureClick| {
        click.emit_by_name::<()>("end", &[&None::<gdk::EventSequence>]);
        assert_eq!(view.imp().state_of(1).pressed, None);
    };
    assert_eq!(controls_after(end), []);
}

/// A finger brings no pointer, so the tick beside a control that is on shows only
/// once the control is held, and leaves it the press.
#[gtk::test]
#[ignore = "needs a display"]
fn held_control_outranks_the_tick() {
    let (view, selection, window) = gallery();
    view.set_geometry(Geometry {
        tick: crate::TickMode::Selection,
        ..view.geometry()
    });
    view.set_tick_placement(crate::Corner::TopEnd, 29);
    pump();
    let pressed = Rc::new(RefCell::new(Vec::new()));
    view.connect_control_pressed({
        let pressed = Rc::clone(&pressed);
        move |_, position, id| pressed.borrow_mut().push((position, id))
    });
    let rect = view.item_rect(1).expect("b is shown");
    let points: Vec<_> = (0..(rect.height() * 4.0) as i32)
        .flat_map(|y| (0..(rect.width() * 4.0) as i32).map(move |x| (x, y)))
        .map(|(x, y)| {
            (
                f64::from(rect.x()) + f64::from(x) / 4.0,
                f64::from(rect.y()) + f64::from(y) / 4.0,
            )
        })
        .filter(|(x, y)| part_at(&view, 1, *x, *y) == Some(Part::Control(STAR)))
        .collect();
    view.set_hover(Some(Under::Item(1)));
    let (x, y) = points
        .into_iter()
        .find(|(x, y)| part_at(&view, 1, *x, *y) == Some(Part::Tick))
        .expect("the tick reaches over the control's target");
    view.set_hover(None);
    let click: gtk::GestureClick = controller(&view);
    primary_pressed(&view, &click, 1, Some(Under::Item(1)), x, y);
    primary_released(&view, &click, 1, x, y);
    assert_eq!(pressed.take(), [(1, STAR)]);
    assert_eq!(selection.selection().size(), 0, "the tick took nothing");
    window.destroy();
}

/// A tick takes its item into the selection when it is released, and not when
/// the press slid off it.
#[gtk::test]
#[ignore = "needs a display"]
fn tick_selects_on_release() {
    let (view, selection, window) = gallery();
    view.set_geometry(Geometry {
        tick: crate::TickMode::Selection,
        title_lines: 1,
        ..view.geometry()
    });
    view.set_tick_placement(crate::Corner::BottomStart, 26);
    pump();
    let rect = view.item_rect(1).expect("b is shown");
    let shown = |x: i32, y: i32| on_tick(&view, 1, f64::from(x), f64::from(y));
    view.set_hover(Some(Under::Item(1)));
    let (left, top) = (rect.x() as i32, rect.y() as i32);
    let (x, y) = (top..top + rect.height() as i32)
        .flat_map(|y| (left..left + rect.width() as i32).map(move |x| (x, y)))
        .find(|(x, y)| shown(x - 5, y - 5) && shown(x + 5, y + 5))
        .map(|(x, y)| (f64::from(x), f64::from(y)))
        .expect("the tick is on the item");
    let click: gtk::GestureClick = controller(&view);
    let press = || primary_pressed(&view, &click, 1, Some(Under::Item(1)), x, y);

    press();
    assert_eq!(
        selection.selection().size(),
        0,
        "nothing before the release"
    );
    let (away_x, away_y) = middle(&view, 1);
    primary_released(&view, &click, 1, away_x, away_y);
    assert_eq!(selection.selection().size(), 0, "released off the tick");
    press();
    view.set_hover(None);
    primary_released(&view, &click, 1, x, y);
    assert_eq!(selected(&selection), [1], "a tremor off the item keeps it");

    view.set_hover(Some(Under::Item(1)));
    press();
    view.begin_editing(1, &gtk::Entry::new());
    primary_released(&view, &click, 1, x, y);
    assert_eq!(selected(&selection), [1], "a renamed item shows no tick");
    window.destroy();
}

/// A press on an item right after one its control took is no double click.
#[gtk::test]
#[ignore = "needs a display"]
fn control_click_starts_no_double() {
    let (view, _selection, window) = gallery();
    let activations = Rc::new(std::cell::Cell::new(0));
    view.connect_activate({
        let activations = Rc::clone(&activations);
        move |_, _| activations.set(activations.get() + 1)
    });
    let click: gtk::GestureClick = controller(&view);
    let tap = |n_press: i32, (x, y): (f64, f64)| {
        primary_pressed(&view, &click, n_press, Some(Under::Item(1)), x, y);
        primary_released(&view, &click, n_press, x, y);
    };
    tap(1, control_middle(&view, 1, ACTIONS));
    tap(2, middle(&view, 1));
    assert_eq!(activations.get(), 0);
    tap(1, middle(&view, 1));
    tap(2, middle(&view, 1));
    assert_eq!(activations.get(), 1);
    window.destroy();
}

/// A control answers two pixels past its disc, over 32 pixels in all.
#[gtk::test]
#[ignore = "needs a display"]
fn control_answers_past_its_disc() {
    let (view, _selection, window) = gallery();
    let (x, y) = control_middle(&view, 1, ACTIONS);
    let at = |away: f64| item_control_at(&view, 1, x + away, y).map(|(id, _)| id);
    assert_eq!((at(-15.5), at(15.5)), (Some(ACTIONS), Some(ACTIONS)));
    assert_eq!((at(-16.5), at(16.5)), (None, None));
    window.destroy();
}

/// On a picture 69 pixels wide the two discs stand a pixel apart, and each
/// answers at its own edge, where the other's target reaches.
#[gtk::test]
#[ignore = "needs a display"]
fn disc_answers_before_a_neighbor() {
    let (view, _selection, window) = gallery();
    view.set_geometry(Geometry {
        cell_width: 75,
        icon_size: 60,
        ..view.geometry()
    });
    view.set_size_request(7 * 75, -1);
    pump();
    let disc = |id: u32| {
        view.find_control(1, |control, spot| (control.id == id).then_some(spot))
            .expect("the item has the control")
    };
    let (actions, star) = (disc(ACTIONS), disc(STAR));
    let actions_end = actions.x() + actions.width();
    assert_eq!((star.x() - actions_end, star.y()), (1.0, actions.y()));
    let y = f64::from(star.y() + star.height() / 2.0);
    let at = |x: f32| item_control_at(&view, 1, f64::from(x), y).map(|(id, _)| id);
    assert_eq!(at(actions_end - 0.5), Some(ACTIONS));
    assert_eq!(at(star.x() + 0.5), Some(STAR));

    let pressed = Rc::new(Cell::new(None));
    view.connect_control_pressed({
        let pressed = Rc::clone(&pressed);
        move |_, _, id| pressed.set(Some(id))
    });
    let click: gtk::GestureClick = controller(&view);
    let (x, slid) = (star.x() + star.width() / 2.0, actions_end - 0.5);
    primary_pressed(&view, &click, 1, Some(Under::Item(1)), f64::from(x), y);
    primary_released(&view, &click, 1, f64::from(slid), y);
    assert_eq!(pressed.get(), None, "released on the other disc");
    window.destroy();
}

/// The proxy assistive technology finds where the item at `position` is.
fn proxy_of(view: &ItemView, position: u32) -> gtk::Accessible {
    let cell = view.item_rect(position).expect("the item is shown");
    let drawn = (
        cell.x().round() as i32,
        cell.y().round() as i32,
        cell.width().round() as i32,
        cell.height().round() as i32,
    );
    std::iter::successors(view.first_accessible_child(), |proxy| {
        proxy.next_accessible_sibling()
    })
    .find(|proxy| proxy.bounds() == Some(drawn))
    .expect("a proxy where the item is")
}

/// The controls inside an item's proxy, in order.
fn controls_of(item: &gtk::Accessible) -> Vec<crate::a11y::ControlProxy> {
    std::iter::successors(item.first_accessible_child(), |control| {
        control.next_accessible_sibling()
    })
    .map(|control| control.downcast().expect("a control"))
    .collect()
}

/// Assistive technology finds each control as a named button inside its item.
#[gtk::test]
#[ignore = "needs a display"]
fn controls_are_named_buttons() {
    let (view, _selection, window) = gallery();
    let pressed = Rc::new(RefCell::new(Vec::new()));
    view.connect_control_pressed({
        let pressed = Rc::clone(&pressed);
        move |_, position, id| pressed.borrow_mut().push((position, id))
    });
    let cell = view.item_rect(1).expect("b is shown");
    let controls = controls_of(&proxy_of(&view, 1));
    let described: Vec<(gtk::AccessibleRole, String, Option<bool>)> = controls
        .iter()
        .map(|control| {
            (
                control.accessible_role(),
                control.imp().label.borrow().clone(),
                control.imp().on.get(),
            )
        })
        .collect();
    assert_eq!(
        described,
        [
            (
                gtk::AccessibleRole::ToggleButton,
                "Favorite".into(),
                Some(true)
            ),
            (gtk::AccessibleRole::Button, "Actions".into(), None),
        ]
    );
    let star = view
        .find_control(1, |control, spot| (control.id == STAR).then_some(spot))
        .expect("b has a star");
    assert_eq!(
        controls[0].bounds(),
        Some((
            (star.x() - cell.x()).round() as i32,
            (star.y() - cell.y()).round() as i32,
            28,
            28
        ))
    );
    controls[1]
        .activate_action("control.press", None)
        .expect("the control has the action");
    assert_eq!(*pressed.borrow(), [(1, ACTIONS)]);
    window.destroy();
}

/// A press in a view that toggles on a click acts on release on the item it
/// landed on, even when an item arrived before it meanwhile.
#[gtk::test]
#[ignore = "needs a display"]
fn toggle_press_follows_its_item() {
    let (view, selection, window) = shown_view();
    view.set_toggle_selection(true);
    let click: gtk::GestureClick = controller(&view);
    let (x, y) = middle(&view, 1);
    primary_pressed(&view, &click, 1, Some(Under::Item(1)), x, y);
    let list = selection
        .model()
        .and_downcast::<gtk::StringList>()
        .expect("strings");
    list.splice(0, 0, &["new"]);
    primary_released(&view, &click, 1, x, y);
    let chosen: Vec<u32> = (0..4)
        .filter(|position| selection.is_selected(*position))
        .collect();
    assert_eq!(chosen, [2], "b, which moved to 2");
    window.destroy();
}

/// Press the middle of "b" in a single-click view of "a", "b", "c" (after
/// selecting it, with `selected_first`), let `change` act on the view and
/// its list, and release over the item at `release_at`; the items opened.
fn opened_after(
    selected_first: bool,
    change: impl FnOnce(&ItemView, &gtk::gio::ListStore),
    release_at: u32,
) -> Vec<u32> {
    opened_by(selected_first, change, |view| {
        (middle(view, 1), middle(view, release_at))
    })
}

/// [`opened_after`] with the press and the release where `points` says, the
/// release asked for after the change.
fn opened_by(
    selected_first: bool,
    change: impl FnOnce(&ItemView, &gtk::gio::ListStore),
    points: impl Fn(&ItemView) -> ((f64, f64), (f64, f64)),
) -> Vec<u32> {
    let list = gtk::gio::ListStore::new::<gtk::StringObject>();
    for name in ["a", "b", "c"] {
        list.append(&gtk::StringObject::new(name));
    }
    let selection = gtk::MultiSelection::new(Some(list.clone()));
    let view = ItemView::new(Rc::new(Draggable), Geometry::rows(16));
    view.set_model(Some(&selection));
    let window = gtk::Window::builder()
        .default_width(400)
        .default_height(300)
        .child(&view)
        .build();
    window.present();
    pump();
    view.set_single_click_activate(true);
    if selected_first {
        selection.select_item(1, true);
    }
    let opened = Rc::new(RefCell::new(Vec::new()));
    view.connect_activate({
        let opened = Rc::clone(&opened);
        move |_, position| opened.borrow_mut().push(position)
    });
    let click: gtk::GestureClick = controller(&view);
    let ((x, y), _) = points(&view);
    primary_pressed(&view, &click, 1, Some(Under::Item(1)), x, y);
    change(&view, &list);
    let (_, (x, y)) = points(&view);
    primary_released(&view, &click, 1, x, y);
    window.destroy();
    opened.take()
}

/// A press that slipped a few pixels onto the next item opens the one it
/// pressed and selected.
#[gtk::test]
#[ignore = "needs a display"]
fn slipped_press_opens_pressed_item() {
    let border = |view: &ItemView| {
        let next = view.item_rect(2).expect("the next item");
        let (x, top) = (f64::from(next.x()) + 40.0, f64::from(next.y()));
        ((x, top - 2.0), (x, top + 2.0))
    };
    assert_eq!(opened_by(false, |_, _| {}, border), [1]);
}

/// A notice laid over the item between the press and the release keeps it shut.
#[gtk::test]
#[ignore = "needs a display"]
fn covered_press_opens_nothing() {
    let cover = |view: &ItemView, _: &gtk::gio::ListStore| {
        view.cover(1, &gtk::Button::with_label("Undo"));
    };
    assert_eq!(opened_after(false, cover, 1), []);
}

/// A press dragged onto another item is given up, as on a button.
#[gtk::test]
#[ignore = "needs a display"]
fn dragged_press_opens_nothing() {
    assert_eq!(opened_after(false, |_, _| {}, 2), []);
}

/// After an insertion, a release over the pressed item opens it.
#[gtk::test]
#[ignore = "needs a display"]
fn moved_item_opens_where_it_went() {
    let insert = |_: &ItemView, list: &gtk::gio::ListStore| {
        list.insert(0, &gtk::StringObject::new("new"));
    };
    assert_eq!(opened_after(false, insert, 2), [2]);
}

/// After an insertion, the item that came under the release is not opened,
/// whether the pressed item was selected first or not.
#[gtk::test]
#[ignore = "needs a display"]
fn press_then_insert_opens_nothing() {
    for selected_first in [false, true] {
        let insert = |_: &ItemView, list: &gtk::gio::ListStore| {
            list.insert(0, &gtk::StringObject::new("new"));
        };
        assert_eq!(
            opened_after(selected_first, insert, 1),
            [],
            "{selected_first}"
        );
    }
}

/// A model swapped between press and release neither opens nor selects its
/// item under the release.
#[gtk::test]
#[ignore = "needs a display"]
fn swapped_model_drops_the_click() {
    let fresh = gtk::MultiSelection::new(Some(gtk::StringList::new(&["x", "y", "z"])));
    let swap = |view: &ItemView, _: &gtk::gio::ListStore| view.set_model(Some(&fresh));
    assert_eq!(opened_after(true, swap, 1), []);
    assert_eq!(fresh.selection().size(), 0);
}

/// A model a selection handler swaps in while the release selects drops the
/// click too.
#[gtk::test]
#[ignore = "needs a display"]
fn model_swapped_by_selection_drops_click() {
    let fresh = gtk::MultiSelection::new(Some(gtk::StringList::new(&["x", "y", "z"])));
    let swap_on_select = |view: &ItemView, _: &gtk::gio::ListStore| {
        let old = view.model().expect("a model");
        // With "a" selected too, the release's select-only changes the selection.
        old.select_item(0, false);
        let weak = view.downgrade();
        let fresh = fresh.clone();
        old.connect_selection_changed(move |_, _, _| {
            if let Some(view) = weak.upgrade() {
                view.set_model(Some(&fresh));
            }
        });
    };
    assert_eq!(opened_after(true, swap_on_select, 1), []);
}

/// A model a selection handler swaps in that holds the very same objects
/// still drops the click: a new model forgets the item pressed.
#[gtk::test]
#[ignore = "needs a display"]
fn same_objects_swapped_by_selection_drop_click() {
    let swap_on_select = |view: &ItemView, list: &gtk::gio::ListStore| {
        let old = view.model().expect("a model");
        old.select_item(0, false);
        let weak = view.downgrade();
        let same = gtk::MultiSelection::new(Some(list.clone()));
        old.connect_selection_changed(move |_, _, _| {
            if let Some(view) = weak.upgrade() {
                view.set_model(Some(&same));
            }
        });
    };
    assert_eq!(opened_after(true, swap_on_select, 1), []);
}

/// An item removed between press and release is opened by neither.
#[gtk::test]
#[ignore = "needs a display"]
fn press_then_remove_opens_nothing() {
    assert_eq!(opened_after(false, |_, list| list.remove(1), 1), []);
}

/// A re-sort keeps the pressed object, and the release over it opens it.
#[gtk::test]
#[ignore = "needs a display"]
fn resorted_press_still_opens() {
    let resort = |_: &ItemView, list: &gtk::gio::ListStore| {
        let pressed = list.item(1).expect("b");
        list.remove(1);
        list.insert(0, &pressed);
    };
    assert_eq!(opened_after(false, resort, 0), [0]);
}

/// A reload that rebuilds the same names as new objects drops the click.
#[gtk::test]
#[ignore = "needs a display"]
fn rebuilt_model_drops_the_click() {
    let rebuild = |_: &ItemView, list: &gtk::gio::ListStore| {
        let again: Vec<gtk::StringObject> = ["a", "b", "c"]
            .into_iter()
            .map(gtk::StringObject::new)
            .collect();
        list.splice(0, 3, &again);
    };
    assert_eq!(opened_after(false, rebuild, 1), []);
}

/// Where only what an item draws counts for a press, a shown control on a
/// picture that does not fill its item is on what the item draws.
#[gtk::test]
#[ignore = "needs a display"]
fn shown_controls_count_as_drawn() {
    let (view, _selection, window) = gallery();
    view.set_geometry(Geometry {
        title_lines: 1,
        hit_drawn_only: true,
        ..Geometry::grid(130, 90)
    });
    pump();
    let actions = view
        .find_control(0, |control, spot| (control.id == ACTIONS).then_some(spot))
        .expect("the actions button");
    let (x, y) = (
        f64::from(actions.x() + 1.0),
        f64::from(actions.y() + actions.height() - 1.0),
    );
    assert_eq!(view.position_at(x, y), Some(0));
    window.destroy();
}

/// A press a control took opens nothing on release, even when the handler
/// took the control away.
#[gtk::test]
#[ignore = "needs a display"]
fn control_press_never_activates() {
    let (view, _selection, window) = gallery();
    view.set_single_click_activate(true);
    let opened = activations(&view);
    view.connect_control_pressed(|view, _, _| {
        // The pointer has gone, and the star that is off with it.
        view.set_hover(None);
        view.refresh_all();
    });
    let click: gtk::GestureClick = controller(&view);
    view.set_hover(Some(Under::Item(0)));
    let (x, y) = control_middle(&view, 0, STAR);
    primary_pressed(&view, &click, 1, Some(Under::Item(0)), x, y);
    primary_released(&view, &click, 1, x, y);
    assert_eq!(opened.get(), 0);
    window.destroy();
}

/// A click on an item opens it though a hand's tremor ends it on a control; a
/// press dragged onto the control opens nothing.
#[gtk::test]
#[ignore = "needs a display"]
fn tremor_onto_control_opens() {
    let (view, _selection, window) = gallery();
    view.set_single_click_activate(true);
    let opened = activations(&view);
    let click: gtk::GestureClick = controller(&view);
    let (x, y) = control_middle(&view, 1, ACTIONS);
    assert_eq!(part_at(&view, 1, x + 15.0, y), Some(Part::Control(ACTIONS)));
    let slide = |from: f64| {
        primary_pressed(&view, &click, 1, Some(Under::Item(1)), from, y);
        primary_released(&view, &click, 1, x + 15.0, y);
    };
    slide(x + 18.0);
    assert_eq!(opened.get(), 1);
    slide(x + 50.0);
    assert_eq!(opened.get(), 1);
    window.destroy();
}

/// Space selects in a view that toggles on a click, though its items carry
/// checks of their own.
#[gtk::test]
#[ignore = "needs a display"]
fn toggle_space_selects_over_check() {
    let (view, selection, window) = shown_view();
    view.set_geometry(Geometry {
        tick: crate::TickMode::Check,
        ..view.geometry()
    });
    view.set_toggle_selection(true);
    let checked = Rc::new(std::cell::Cell::new(0));
    view.connect_check_toggled({
        let checked = Rc::clone(&checked);
        move |_, _| checked.set(checked.get() + 1)
    });
    let keys: gtk::EventControllerKey = controller(&view);
    view.imp().set_cursor(Some(1));
    let taken = keys.emit_by_name::<bool>(
        "key-pressed",
        &[&gdk::Key::space, &0_u32, &gdk::ModifierType::empty()],
    );
    assert!(taken);
    assert_eq!((selected(&selection), checked.get()), (vec![1], 0));
    window.destroy();
}

/// A row whose photograph fills it, with no words, is the item across its
/// whole width where only what an item draws is the item: the far end, and
/// the star drawn there, take the press.
#[gtk::test]
#[ignore = "needs a display"]
fn filled_row_is_hit_across() {
    let geometry = Geometry {
        title_lines: 0,
        hit_drawn_only: true,
        ..Geometry::rows(48)
    };
    let view = ItemView::new(Rc::new(Gallery), geometry);
    view.set_model(Some(&gtk::MultiSelection::new(Some(gtk::StringList::new(
        &["a", "b", "c"],
    )))));
    let window = gtk::Window::builder()
        .default_width(400)
        .default_height(300)
        .child(&view)
        .build();
    window.present();
    pump();
    let rect = view.item_rect(0).expect("a is shown");
    let y = f64::from(rect.y() + rect.height() / 2.0);
    let far = f64::from(rect.x() + rect.width() - 10.0);
    assert_eq!(view.position_at(far, y), Some(0));
    view.set_hover(Some(Under::Item(0)));
    let (x, y) = control_middle(&view, 0, STAR);
    assert_eq!(view.position_at(x, y), Some(0), "the star is on the item");
    window.destroy();
}

/// A control in the corner a large tick takes is laid out clear of it, and
/// a press on the control is the control's, not the tick's.
#[gtk::test]
#[ignore = "needs a display"]
fn control_clears_the_tick() {
    let (view, selection, window) = gallery();
    view.set_geometry(Geometry {
        tick: crate::TickMode::Selection,
        ..view.geometry()
    });
    view.set_tick_placement(crate::Corner::TopEnd, 26);
    view.set_toggle_selection(true);
    pump();
    let pressed = Rc::new(RefCell::new(Vec::new()));
    view.connect_control_pressed({
        let pressed = Rc::clone(&pressed);
        move |_, position, id| pressed.borrow_mut().push((position, id))
    });
    let click: gtk::GestureClick = controller(&view);
    let (x, y) = control_middle(&view, 1, STAR);
    primary_pressed(&view, &click, 1, Some(Under::Item(1)), x, y);
    primary_released(&view, &click, 1, x, y);
    assert_eq!(*pressed.borrow(), [(1, STAR)]);
    assert_eq!(selection.selection().size(), 0, "the tick was not pressed");
    window.destroy();
}

/// While an item's name is edited its controls are not drawn, and a press
/// where one would be is not the control's.
#[gtk::test]
#[ignore = "needs a display"]
fn edited_item_hides_its_controls() {
    let (view, _selection, window) = gallery();
    view.set_geometry(Geometry {
        title_lines: 1,
        ..view.geometry()
    });
    pump();
    let pressed = Rc::new(RefCell::new(Vec::new()));
    view.connect_control_pressed({
        let pressed = Rc::clone(&pressed);
        move |_, position, id| pressed.borrow_mut().push((position, id))
    });
    let (x, y) = control_middle(&view, 0, ACTIONS);
    view.begin_editing(0, &gtk::Entry::new());
    pump();
    let click: gtk::GestureClick = controller(&view);
    primary_pressed(&view, &click, 1, Some(Under::Item(0)), x, y);
    primary_released(&view, &click, 1, x, y);
    assert!(pressed.borrow().is_empty());
    window.destroy();
}

/// Where no name is drawn there is none to edit in place.
#[gtk::test]
#[ignore = "needs a display"]
fn hidden_names_are_not_edited() {
    let (view, _selection, window) = gallery();
    let editor = gtk::Entry::new();
    view.begin_editing(0, &editor);
    assert!(editor.parent().is_none());
    window.destroy();
}

/// A word button answers a press on the items that carry its words, and
/// nowhere on the ones that do not.
#[gtk::test]
#[ignore = "needs a display"]
fn cell_button_needs_its_words() {
    let mut geometry = Geometry::rows(16);
    // Rows that answer only where they draw, as a file list's do.
    geometry.hit_drawn_only = true;
    geometry.columns = vec![
        Column {
            id: 0,
            title: "Name".into(),
            shows: ColumnShows::Primary,
            width: 200,
            expand: true,
            xalign: 0.0,
            sort: None,
        },
        Column {
            id: 7,
            title: String::new(),
            shows: ColumnShows::CellButton(0),
            width: 120,
            expand: false,
            xalign: 1.0,
            sort: None,
        },
    ];
    let presenter = Rc::new(Named::default());
    let view = ItemView::new(presenter.clone(), geometry.clone());
    let model = gtk::StringList::new(&["a", "b"]);
    view.set_model(Some(&gtk::SingleSelection::new(Some(model))));
    let window = gtk::Window::builder()
        .default_width(400)
        .default_height(300)
        .child(&view)
        .build();
    window.present();
    pump();
    let spot = |position: u32| {
        let cell = view.item_rect(position).expect("shown");
        let (x, width) = crate::draw::column_spans(&geometry, cell.width(), false)[1];
        // The button stands at its column's end.
        (
            f64::from(cell.x() + x + width) - 12.0,
            f64::from(cell.y() + cell.height() / 2.0),
        )
    };
    let press = |position: u32| {
        let (x, y) = spot(position);
        let start = x + 12.0 - f64::from(geometry.columns[1].width);
        assert_eq!(view.position_at(start + 12.0, y), None, "beside the button");
        let control = row_control_at(&view, position, x, y);
        assert_eq!(
            view.position_at(x, y),
            control.is_some().then_some(position),
            "only the button is the row there"
        );
        control
    };
    assert!(matches!(
        press(0),
        Some(Part::Cell {
            column: 7,
            value: 0
        })
    ));
    assert!(
        press(1).is_none(),
        "an item without the words has no button"
    );

    // A refresh while the button is held leaves its row undrawn, whether the
    // pointer rests or slides within the button before the release.
    let cells = Rc::new(RefCell::new(Vec::new()));
    view.connect_cell_pressed({
        let cells = Rc::clone(&cells);
        move |_, position, column, value| cells.borrow_mut().push((position, column, value))
    });
    let click: gtk::GestureClick = controller(&view);
    let (x, y) = spot(0);
    primary_pressed(&view, &click, 1, view.under(x, y), x, y);
    view.refresh_all();
    primary_released(&view, &click, 1, x, y);
    assert_eq!(cells.take(), [(0, 7, 0)]);
    pump();
    let slid = x - f64::from(view.settings().gtk_dnd_drag_threshold()) - 2.0;
    primary_pressed(&view, &click, 1, view.under(x, y), x, y);
    view.refresh_all();
    primary_released(&view, &click, 1, slid, y);
    assert_eq!(cells.take(), [(0, 7, 0)]);
    pump();
    primary_pressed(&view, &click, 1, view.under(x, y), x, y);
    presenter.restored.set(true);
    view.refresh_all();
    primary_released(&view, &click, 1, x, y);
    assert!(cells.take().is_empty(), "the button left while it was held");
    window.destroy();
}

/// A finger held on an item asks for its menu, takes the keyboard to it and
/// leaves nothing for the finger's lift to do.
#[gtk::test]
#[ignore = "needs a display"]
fn held_finger_asks_for_the_menu() {
    let view = ItemView::new(Rc::new(Named::default()), Geometry::rows(16));
    let names = gtk::StringList::new(&["a", "b"]);
    view.set_model(Some(&gtk::MultiSelection::new(Some(names))));
    let window = gtk::Window::builder()
        .default_width(400)
        .default_height(300)
        .child(&view)
        .build();
    window.present();
    pump();
    let asked = Rc::new(RefCell::new(Vec::new()));
    let heard = Rc::clone(&asked);
    view.connect_context_menu(move |_, position, _, _| heard.borrow_mut().push(position));
    let hold = view
        .observe_controllers()
        .into_iter()
        .filter_map(Result::ok)
        .find_map(|controller| controller.downcast::<gtk::GestureLongPress>().ok())
        .expect("the view hears a held finger");
    let cell = view.item_rect(1).expect("b is shown");
    let (x, y) = (f64::from(cell.x() + 5.0), f64::from(cell.y() + 5.0));

    view.imp().pending.set(Some(Pending::SelectOnly(1)));
    hold.emit_by_name::<()>("pressed", &[&x, &y]);
    hold.emit_by_name::<()>("pressed", &[&x, &299.0_f64]);

    assert_eq!(*asked.borrow(), [1, gtk::INVALID_LIST_POSITION]);
    assert!(view.imp().pending.take().is_none());
    assert_eq!(view.cursor(), Some(1));
    assert_eq!(view.imp().anchor.get(), Some(1));
    window.destroy();
}

/// A proxy that stood for a row that opens says nothing of opening once it
/// stands for one that cannot.
#[gtk::test]
#[ignore = "needs a display"]
fn reused_proxy_forgets_it_could_open() {
    let view = ItemView::new(Rc::new(Named::default()), Geometry::rows(16));
    let model = gtk::SingleSelection::new(Some(tree()));
    view.set_model(Some(&model));
    let window = gtk::Window::builder().child(&view).build();
    window.present();
    pump();
    let expandable = || {
        big_gtk_kit::widget_tree::children(view.upcast_ref::<gtk::Widget>())
            .filter(|child| gtk::test_accessible_has_state(child, gtk::AccessibleState::Expanded))
            .count()
    };
    assert_eq!(expandable(), 1, "only a holds others");

    let flat = gtk::TreeListModel::new(gtk::StringList::new(&["c", "d"]), false, false, |_| None);
    model.set_model(Some(&flat));
    pump();
    assert_eq!(expandable(), 0);
    window.destroy();
}

/// Three selectable rows with columns that answer only where they draw, as a
/// file list's do, 12 pixels from each side of the view.
fn file_rows() -> (ItemView, gtk::MultiSelection, gtk::Window) {
    let column = |id, shows, expand| Column {
        id,
        title: String::new(),
        shows,
        width: 120,
        expand,
        xalign: 0.0,
        sort: None,
    };
    let geometry = Geometry {
        hit_drawn_only: true,
        margin: (2, 12),
        columns: vec![
            column(0, ColumnShows::Primary, true),
            column(1, ColumnShows::Cell(1), false),
        ],
        ..Geometry::rows(16)
    };
    let view = ItemView::new(Rc::new(Named::default()), geometry);
    let selection = gtk::MultiSelection::new(Some(gtk::StringList::new(&["a", "b", "c"])));
    view.set_model(Some(&selection));
    let window = gtk::Window::builder()
        .default_width(400)
        .default_height(300)
        .child(&view)
        .build();
    window.present();
    pump();
    (view, selection, window)
}

/// A point on the row at `position` that is on nothing it draws.
fn empty_part(view: &ItemView, position: u32) -> (f64, f64) {
    let row = view.item_rect(position).expect("a row on screen");
    let x = f64::from(row.x() + row.width() - 40.0);
    let y = f64::from(row.y() + row.height() / 2.0);
    assert_eq!(view.position_at(x, y), None, "nothing is drawn there");
    (x, y)
}

/// A point on the picture of the row at `position`.
fn drawn_part(view: &ItemView, position: u32) -> (f64, f64) {
    let row = view.item_rect(position).expect("a row on screen");
    let x = f64::from(row.x() + row.height() / 2.0);
    let y = f64::from(row.y() + row.height() / 2.0);
    assert_eq!(view.position_at(x, y), Some(position), "on what it draws");
    (x, y)
}

fn press_and_release(view: &ItemView, (x, y): (f64, f64), n_press: i32) {
    let click: gtk::GestureClick = controller(view);
    primary_pressed(view, &click, n_press, view.under(x, y), x, y);
    primary_released(view, &click, n_press, x, y);
}

#[gtk::test]
#[ignore = "needs a display"]
fn empty_part_selects_then_clears() {
    let (view, selection, window) = file_rows();
    press_and_release(&view, empty_part(&view, 0), 1);
    assert_eq!(selected(&selection), [0]);
    press_and_release(&view, empty_part(&view, 1), 1);
    assert_eq!(selected(&selection), [1]);
    selection.select_item(2, false);
    press_and_release(&view, empty_part(&view, 1), 1);
    assert_eq!(selected(&selection), []);

    // Beside the rows is the background, whatever is selected.
    selection.select_item(0, true);
    press_and_release(&view, (5.0, empty_part(&view, 1).1), 1);
    assert_eq!(selected(&selection), []);
    window.destroy();
}

/// A press on the empty part of a row may turn into a scroll or a band: until
/// its release the keyboard goes on from where it was.
#[gtk::test]
#[ignore = "needs a display"]
fn empty_part_moves_cursor_on_release() {
    let (view, selection, window) = file_rows();
    selection.select_item(2, true);
    view.imp().set_cursor(Some(0));
    view.imp().anchor.set(Some(0));
    let places = |view: &ItemView| (view.cursor(), view.imp().anchor.get());
    let (x, y) = empty_part(&view, 2);
    let click: gtk::GestureClick = controller(&view);
    for (released_at, expected) in [
        ((x, y + 40.0), ((Some(0), Some(0)), vec![2])),
        ((x, y), ((Some(2), Some(2)), vec![])),
    ] {
        primary_pressed(&view, &click, 1, view.under(x, y), x, y);
        assert_eq!(places(&view), (Some(0), Some(0)), "moved by the press");
        primary_released(&view, &click, 1, released_at.0, released_at.1);
        assert_eq!((places(&view), selected(&selection)), expected);
    }
    window.destroy();
}

/// Ctrl or Shift held, a press on the empty part of a row that goes on as a
/// band has moved nothing; released as a click it toggles the row or selects up
/// to it.
#[gtk::test]
#[ignore = "needs a display"]
fn modified_empty_part_waits_for_release() {
    let (view, selection, window) = file_rows();
    let (x, y) = empty_part(&view, 2);
    let click: gtk::GestureClick = controller(&view);
    let state = |view: &ItemView| {
        (
            (view.cursor(), view.imp().anchor.get()),
            selected(&selection),
        )
    };
    let start = ((Some(0), Some(0)), vec![0]);
    for (ctrl, shift, released) in [
        (true, false, ((Some(2), Some(2)), vec![0, 2])),
        (false, true, ((Some(2), Some(0)), vec![0, 1, 2])),
    ] {
        for is_band in [true, false] {
            selection.select_item(0, true);
            go_on_from(&view, 0);
            primary_pressed(&view, &click, 1, view.under(x, y), x, y);
            press_empty_part(&view, 2, false, (ctrl, shift));
            assert_eq!(state(&view), start, "ctrl {ctrl}, shift {shift}: the press");
            if is_band {
                let band = Band::start(&view, x, y, ctrl).expect("a band");
                band.begin(&view);
            }
            primary_released(&view, &click, 1, x, y);
            let expected = if is_band { &start } else { &released };
            assert_eq!(&state(&view), expected, "band {is_band}, ctrl {ctrl}");
        }
    }
    window.destroy();
}

/// The double click that selects a row opens nothing in the model a selection
/// handler put in its place.
#[gtk::test]
#[ignore = "needs a display"]
fn swapped_model_opens_nothing() {
    for place in [drawn_part, empty_part] {
        let (view, selection, window) = file_rows();
        let opened = activations(&view);
        let fresh = gtk::MultiSelection::new(Some(gtk::StringList::new(&["x", "y", "z"])));
        let weak = view.downgrade();
        selection.connect_selection_changed(move |_, _, _| {
            if let Some(view) = weak.upgrade() {
                view.set_model(Some(&fresh));
            }
        });
        let pressed = place(&view, 1);
        for n_press in [1, 2] {
            press_and_release(&view, pressed, n_press);
        }
        assert_eq!(opened.get(), 0);
        window.destroy();
    }
}

/// A model that a selection handler puts in starts with nothing to select a range
/// from, and with no cursor but the one the focus places.
#[gtk::test]
#[ignore = "needs a display"]
fn swapped_model_starts_afresh() {
    let selects: [fn(&ItemView); 4] = [
        |view| press_and_release(view, drawn_part(view, 1), 1),
        |view| press_and_release(view, empty_part(view, 1), 1),
        |view| assert!(move_cursor(view, Step::Next, false, false)),
        |view| {
            view.scroll_to(
                1,
                gtk::ListScrollFlags::SELECT | gtk::ListScrollFlags::FOCUS,
            )
        },
    ];
    for select in selects {
        let (view, selection, window) = file_rows();
        let fresh = gtk::MultiSelection::new(Some(gtk::StringList::new(&["x", "y", "z"])));
        let weak = view.downgrade();
        selection.connect_selection_changed(move |_, _, _| {
            if let Some(view) = weak.upgrade() {
                view.set_model(Some(&fresh));
            }
        });
        select(&view);
        assert_eq!(view.imp().anchor.get(), None);
        assert!(view.cursor().is_none() || view.imp().cursor_unvisited.get());
        window.destroy();
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn toggle_mode_adds_empty_parts() {
    let (view, selection, window) = file_rows();
    view.set_toggle_selection(true);
    for (position, expected) in [(0, vec![0]), (2, vec![0, 2]), (0, vec![2])] {
        press_and_release(&view, empty_part(&view, position), 1);
        assert_eq!(selected(&selection), expected);
    }
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn empty_part_opens_on_double_click() {
    let (view, selection, window) = file_rows();
    let opened = activations(&view);
    for already_selected in [false, true] {
        selection.unselect_all();
        if already_selected {
            selection.select_item(1, true);
        }
        opened.set(0);
        for n_press in [1, 2] {
            press_and_release(&view, empty_part(&view, 1), n_press);
        }
        assert_eq!(
            (opened.get(), selected(&selection)),
            (1, vec![1]),
            "selected before: {already_selected}"
        );
    }
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn single_click_mode_only_selects() {
    let (view, selection, window) = file_rows();
    let opened = activations(&view);
    view.set_single_click_activate(true);
    press_and_release(&view, empty_part(&view, 1), 1);
    assert_eq!((opened.get(), selected(&selection)), (0, vec![1]));
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn band_from_selected_row_stays() {
    let (view, selection, window) = file_rows();
    selection.select_item(0, true);
    selection.select_item(1, false);
    let (x, y) = empty_part(&view, 1);
    let click: gtk::GestureClick = controller(&view);
    primary_pressed(&view, &click, 1, view.under(x, y), x, y);
    let band = Band::start(&view, x, y, false).expect("a band from the empty part");
    band.begin(&view);
    let end = empty_part(&view, 2);
    band.pointer.set(end);
    band.update(&view);
    primary_released(&view, &click, 1, end.0, end.1);
    assert_eq!(selected(&selection), [1, 2]);
    window.destroy();
}

/// Rows can fill the view, which leaves the background's menu only their empty
/// parts: a press held there must not select the row first.
#[gtk::test]
#[ignore = "needs a display"]
fn empty_part_menu_follows_selection() {
    let (view, selection, window) = file_rows();
    let asked = Rc::new(std::cell::Cell::new(None));
    view.connect_context_menu({
        let asked = Rc::clone(&asked);
        move |_, position, _, _| asked.set(Some(position))
    });
    selection.select_item(0, true);
    let click: gtk::GestureClick = controller(&view);
    let hold: gtk::GestureLongPress = controller(&view);
    for (position, expected) in [(0, 0), (1, gtk::INVALID_LIST_POSITION)] {
        let (x, y) = empty_part(&view, position);
        primary_pressed(&view, &click, 1, view.under(x, y), x, y);
        hold.emit_by_name::<()>("pressed", &[&x, &y]);
        assert_eq!(asked.take(), Some(expected));
    }
    assert_eq!(selected(&selection), [0]);
    window.destroy();
}
