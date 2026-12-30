// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! The widget in a real window: what it asks the presenter, and what it keeps.
#![expect(clippy::expect_used, reason = "a failed fixture fails the test")]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use big_item_view::{
    Badge, Column, ColumnHeader, ColumnShows, Corner, Geometry, Glyph, IconSource, ItemContent,
    ItemPresenter, ItemView,
};
use gtk::glib::translate::IntoGlib;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};

/// Counts how often the view asks about an item.
#[derive(Default)]
struct Counting {
    asked: Cell<u32>,
    /// How often a name was asked for.
    titled: Cell<u32>,
}

impl ItemPresenter for Counting {
    fn content(&self, position: u32, item: &glib::Object, out: &mut ItemContent) {
        self.asked.set(self.asked.get() + 1);
        out.title = self.title(position, item);
        out.icon = IconSource::Gicon(gio::ThemedIcon::new("folder").upcast());
    }

    /// Answered alone, as a presenter with costly content does: rows fitted
    /// to their names ask it of every item.
    fn title(&self, _position: u32, item: &glib::Object) -> String {
        self.titled.set(self.titled.get() + 1);
        item.downcast_ref::<gtk::StringObject>()
            .map(|name| name.string().to_string())
            .unwrap_or_default()
    }
}

fn strings(n: u32) -> gtk::StringList {
    let names: Vec<String> = (0..n).map(|i| format!("entry {i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    gtk::StringList::new(&refs)
}

/// A view of `n` items, 800×600, in a window, drawn at least once.
fn shown(n: u32) -> (gtk::Window, ItemView, Rc<Counting>, gtk::MultiSelection) {
    let presenter = Rc::new(Counting::default());
    let view = ItemView::new(presenter.clone(), Geometry::grid(100, 48));
    let model = gtk::MultiSelection::new(Some(strings(n)));
    view.set_model(Some(&model));
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&view)
        .build();
    let window = gtk::Window::builder()
        .default_width(800)
        .default_height(600)
        .child(&scroller)
        .build();
    window.present();
    assert!(
        pump_until(|| view.is_mapped() && view.height() > 0),
        "the view never showed"
    );
    assert!(
        pump_until(|| presenter.asked.get() > 0),
        "nothing was drawn"
    );
    pump();
    (window, view, presenter, model)
}

/// Names long enough to wrap in a 100-pixel cell, and short ones.
fn mixed_names(range: std::ops::Range<u32>) -> Vec<String> {
    range
        .map(|i| {
            if i % 3 == 0 {
                format!("a rather long name that wraps {i}")
            } else {
                format!("e{i}")
            }
        })
        .collect()
}

/// Items added in batches are measured once, and the rows fit their names
/// as when every item came at once.
#[gtk::test]
#[ignore = "needs a display"]
fn added_items_measured_once() {
    let natural_height = |view: &ItemView| view.measure(gtk::Orientation::Vertical, 800).1;
    let (_window, view, presenter, model) = shown(1);
    let list = model
        .model()
        .and_downcast::<gtk::StringList>()
        .expect("a string list");
    for batch in 0..4 {
        let names = mixed_names(batch * 500..(batch + 1) * 500);
        let before = presenter.titled.get();
        list.splice(
            list.n_items(),
            0,
            &names.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let _ = natural_height(&view);
        pump();
        let asked = presenter.titled.get() - before;
        assert!(asked < 1_000, "batch {batch} asked {asked} names");
    }
    let (_whole_window, whole, _, whole_model) = shown(1);
    let names = mixed_names(0..2_000);
    whole_model
        .model()
        .and_downcast::<gtk::StringList>()
        .expect("a string list")
        .splice(1, 0, &names.iter().map(String::as_str).collect::<Vec<_>>());
    pump();
    assert_eq!(natural_height(&view), natural_height(&whole));
}

/// Names its items, one of them otherwise once `renamed`.
#[derive(Default)]
struct Renaming {
    renamed: Cell<Option<u32>>,
}

impl ItemPresenter for Renaming {
    fn content(&self, position: u32, item: &glib::Object, out: &mut ItemContent) {
        out.title = self.title(position, item);
    }

    fn title(&self, position: u32, item: &glib::Object) -> String {
        if self.renamed.get() == Some(position) {
            return "a name given later, longer than any of the others".into();
        }
        item.downcast_ref::<gtk::StringObject>()
            .map(|name| name.string().to_string())
            .unwrap_or_default()
    }
}

/// After every change to the model or to a name, the items take the room they
/// take in a view made after it. The widths asked of the grid give its cells a
/// fraction of a pixel.
#[gtk::test]
#[ignore = "needs a display"]
fn changed_names_fit_as_fresh() {
    let rows = Geometry::grid(100, 48);
    let columns = Geometry {
        flow: big_item_view::Flow::ColumnMajor,
        ..Geometry::rows(16)
    };
    for (flow, geometry, orientation) in [
        ("grid", rows, gtk::Orientation::Vertical),
        ("columns", columns, gtk::Orientation::Horizontal),
    ] {
        let view_of = |presenter: &Rc<Renaming>, names: &gtk::StringList| {
            let view = ItemView::new(presenter.clone(), geometry.clone());
            view.set_model(Some(&gtk::NoSelection::new(Some(names.clone()))));
            let window = gtk::Window::builder()
                .default_width(800)
                .default_height(600)
                .child(&view)
                .build();
            window.present();
            assert!(pump_until(|| view.is_mapped()), "the view never showed");
            pump();
            (window, view)
        };
        let fitted = |view: &ItemView| [805, 611].map(|across| view.measure(orientation, across).1);
        let presenter = Rc::new(Renaming::default());
        let names = gtk::StringList::new(&[]);
        let splice = |at: u32, gone: u32, added: std::ops::Range<u32>| {
            let added = mixed_names(added);
            names.splice(
                at,
                gone,
                &added.iter().map(String::as_str).collect::<Vec<_>>(),
            );
        };
        splice(0, 0, 0..40);
        let (window, view) = view_of(&presenter, &names);
        let check = |change: &str| {
            let (fresh_window, fresh) = view_of(&presenter, &names);
            assert_eq!(fitted(&view), fitted(&fresh), "{flow}: {change}");
            fresh_window.destroy();
        };
        check("shown");
        splice(40, 0, 40..65);
        check("appended");
        splice(3, 0, 65..90);
        check("inserted");
        splice(2, 7, 0..0);
        check("removed");
        splice(10, 4, 90..95);
        check("replaced");
        presenter.renamed.set(Some(5));
        view.refresh(5..6);
        check("renamed");
        presenter.renamed.set(Some(1));
        view.refresh_all();
        check("all asked again");
        splice(0, names.n_items(), 95..120);
        check("reloaded");
        window.destroy();
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn only_visible_items_are_asked() {
    let (window, view, presenter, model) = shown(5000);
    let on_screen = view.visible_range().len() as u32;
    assert!(
        on_screen > 0 && on_screen < 200,
        "a screenful, not {on_screen}"
    );
    // Drawing plus the accessible window: a few screenfuls at most.
    assert!(
        presenter.asked.get() <= on_screen * 4,
        "{} asked for {on_screen} on screen",
        presenter.asked.get()
    );

    // A reload: every item replaced in one splice.
    presenter.asked.set(0);
    let list = model.model().and_downcast::<gtk::StringList>().unwrap();
    let names: Vec<String> = (0..5000).map(|i| format!("renamed {i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    list.splice(0, 5000, &refs);
    assert!(pump_until(|| presenter.asked.get() > 0));
    pump();
    assert!(
        presenter.asked.get() <= on_screen * 4,
        "a splice of 5000 asked about {} items",
        presenter.asked.get()
    );
    window.destroy();
}

/// The icons drawn are asked for again when the icon theme changes, and an answer that
/// comes after the view forgot its icons, being hidden, is not kept for the next frame.
#[gtk::test]
#[ignore = "needs a display"]
fn icons_follow_theme() {
    type Deliver = Box<dyn FnOnce(Result<gdk::Texture, gio::Icon>)>;
    thread_local! {
        static ASKED: RefCell<Vec<Deliver>> = const { RefCell::new(Vec::new()) };
    }
    let asked = |times| pump_until(|| ASKED.with_borrow(Vec::len) == times);
    let (window, view, ..) = shown(3);
    let settings = gtk::Settings::for_display(&view.display());
    settings.set_gtk_icon_theme_name(Some("one-theme"));
    pump();
    view.set_icon_loader(|_, _, _, _, deliver| ASKED.with_borrow_mut(|asked| asked.push(deliver)));
    view.set_visible(false);
    view.set_visible(true);
    assert!(asked(1), "asked for the icon of three items once");

    view.set_visible(false);
    let late = ASKED.with_borrow_mut(|asked| std::mem::replace(&mut asked[0], Box::new(|_| {})));
    late(Err(gio::ThemedIcon::new("folder").upcast()));
    view.set_visible(true);
    assert!(asked(2), "asked again once shown");

    settings.set_gtk_icon_theme_name(Some("other-theme"));
    assert!(asked(3), "asked of the new theme");
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn scroll_to_selects_and_focuses() {
    let (window, view, _, model) = shown(5000);
    view.scroll_to(
        4000,
        gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT,
    );
    pump();
    assert!(model.is_selected(4000));
    assert_eq!(model.selection().size(), 1, "only that item");
    assert_eq!(view.cursor(), Some(4000));
    assert!(
        pump_until(|| view.visible_range().contains(&4000)),
        "not brought on screen"
    );
    window.destroy();
}

/// An item asked for right after the model grew is brought on screen once
/// the view has laid the new items out (a filter cleared, a folder reloaded).
#[gtk::test]
#[ignore = "needs a display"]
fn scroll_to_after_growth() {
    let (window, view, _, model) = shown(10);
    let list = model.model().and_downcast::<gtk::StringList>().unwrap();
    let names: Vec<String> = (10..5000).map(|i| format!("entry {i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    list.splice(10, 0, &refs);
    view.scroll_to(4000, gtk::ListScrollFlags::empty());
    assert!(
        pump_until(|| view.visible_range().contains(&4000)),
        "not brought on screen"
    );
    window.destroy();
}

/// Focus places the cursor on the first item without selecting it, and the
/// first arrow selects that item rather than skipping it.
#[gtk::test]
#[ignore = "needs a display"]
fn first_arrow_selects_first_item() {
    let (window, view, _, model) = shown(100);
    view.grab_focus();
    pump();
    assert_eq!(view.cursor(), Some(0));
    assert!(model.selection().is_empty(), "focus alone selects nothing");
    assert!(view.step_cursor(gtk::DirectionType::Right));
    assert_eq!(view.cursor(), Some(0));
    assert!(model.is_selected(0));
    assert!(view.step_cursor(gtk::DirectionType::Right));
    assert_eq!(view.cursor(), Some(1));
    assert!(model.is_selected(1) && !model.is_selected(0));
    window.destroy();
}

/// An item the consumer selected with no cursor on the view (a file shown
/// in its folder, a listing replaced under the cursor) is where the first
/// arrow starts, and it walks on from it.
#[gtk::test]
#[ignore = "needs a display"]
fn first_arrow_leaves_selected_item() {
    let (window, view, _, model) = shown(100);
    view.start_over();
    model.select_item(5, true);
    assert!(view.step_cursor(gtk::DirectionType::Right));
    assert_eq!(view.cursor(), Some(6));
    assert!(model.is_selected(6) && !model.is_selected(5));

    // The focus coming back puts the cursor on the selected item.
    gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
    view.start_over();
    model.select_item(20, true);
    view.grab_focus();
    pump();
    assert_eq!(view.cursor(), Some(20));
    assert!(view.step_cursor(gtk::DirectionType::Right));
    assert_eq!(view.cursor(), Some(21));
    assert!(model.is_selected(21) && !model.is_selected(20));
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn cursor_follows_its_item() {
    let (window, view, _, model) = shown(100);
    view.scroll_to(50, gtk::ListScrollFlags::FOCUS);
    let list = model.model().and_downcast::<gtk::StringList>().unwrap();
    list.splice(0, 0, &["new a", "new b", "new c"]);
    pump();
    assert_eq!(view.cursor(), Some(53));
    list.remove(0);
    pump();
    assert_eq!(view.cursor(), Some(52));
    window.destroy();
}

/// The keys that ask for a context menu everywhere else (the Menu key and
/// Shift+F10, under Caps Lock too) ask for the item's here; with Ctrl or Alt
/// they stay shortcuts.
#[gtk::test]
#[ignore = "needs a display"]
fn menu_keys_ask_for_item_menu() {
    let (window, view, _, _) = shown(10);
    view.scroll_to(3, gtk::ListScrollFlags::FOCUS);
    let asked = Rc::new(Cell::new(None));
    let seen = Rc::clone(&asked);
    view.connect_context_menu(move |_, position, _, _| seen.set(Some(position)));
    let none = gdk::ModifierType::empty();
    let (shift, ctrl, alt, lock) = (
        gdk::ModifierType::SHIFT_MASK,
        gdk::ModifierType::CONTROL_MASK,
        gdk::ModifierType::ALT_MASK,
        gdk::ModifierType::LOCK_MASK,
    );
    for (key, state, opens) in [
        (gdk::Key::Menu, none, true),
        (gdk::Key::Menu, lock, true),
        (gdk::Key::Menu, ctrl, false),
        (gdk::Key::Menu, alt, false),
        (gdk::Key::F10, shift, true),
        (gdk::Key::F10, none, false),
        (gdk::Key::F10, shift | ctrl, false),
    ] {
        asked.set(None);
        let handled = press(view.upcast_ref(), key, state);
        assert_eq!(
            (handled, asked.get()),
            (opens, opens.then_some(3)),
            "{key:?} with {state:?}"
        );
    }
    window.destroy();
}

/// The item proxies assistive technology sees, in order.
fn proxies(view: &ItemView) -> Vec<gtk::Accessible> {
    let mut found = Vec::new();
    let mut next = view.first_accessible_child();
    while let Some(proxy) = next {
        if proxy.accessible_role() != gtk::AccessibleRole::GridCell {
            break;
        }
        next = proxy.next_accessible_sibling();
        found.push(proxy);
    }
    found
}

/// The proxy whose bounds are where `position` is drawn.
fn proxy_at(view: &ItemView, position: u32) -> Option<gtk::Accessible> {
    let rect = view.item_rect(position)?;
    let drawn = (
        rect.x().round() as i32,
        rect.y().round() as i32,
        rect.width().round() as i32,
        rect.height().round() as i32,
    );
    proxies(view)
        .into_iter()
        .find(|proxy| proxy.bounds() == Some(drawn))
}

/// A scroll too small to change which items are on screen still moves them,
/// and the bounds a screen reader is given move with them.
#[gtk::test]
#[ignore = "needs a display"]
fn bounds_follow_scroll() {
    let (window, view, _, _) = shown(1000);
    let before = proxy_at(&view, 10).expect("a proxy for an item on screen");
    let adjustment = view.vadjustment().expect("scrolled");
    adjustment.set_value(adjustment.value() + 7.0);
    pump();
    assert_eq!(
        proxy_at(&view, 10).as_ref(),
        Some(&before),
        "the proxy still says where its item is drawn"
    );
    window.destroy();
}

/// A file arriving before the focused item moves it along one place; its
/// proxy must be the same object afterwards, since that is what a screen
/// reader holds on to.
#[gtk::test]
#[ignore = "needs a display"]
fn items_keep_proxy_on_insert() {
    let (window, view, _, model) = shown(100);
    let before = proxy_at(&view, 10).expect("a proxy for an item on screen");
    let list = model.model().and_downcast::<gtk::StringList>().unwrap();
    list.splice(0, 0, &["new a"]);
    pump();
    assert_eq!(proxy_at(&view, 11).as_ref(), Some(&before));
    list.remove(0);
    pump();
    assert_eq!(proxy_at(&view, 10).as_ref(), Some(&before));
    window.destroy();
}

/// Assistive technology activates an item through its proxy's action, as
/// Enter does: GTK's AT-SPI bridge offers a widget's own actions.
#[gtk::test]
#[ignore = "needs a display"]
fn proxy_action_activates_its_item() {
    let (window, view, _, _) = shown(100);
    let activated = Rc::new(Cell::new(None));
    view.connect_activate({
        let activated = Rc::clone(&activated);
        move |_, position| activated.set(Some(position))
    });
    let proxy = proxy_at(&view, 10)
        .and_downcast::<gtk::Widget>()
        .expect("a widget proxy for an item on screen");
    proxy
        .activate_action("item.activate", None)
        .expect("the proxy has the action");
    assert_eq!(activated.get(), Some(10));
    window.destroy();
}

/// Tab into the view gives the cursor item the focus a screen reader sees:
/// GTK marks the view as focused only after the focus has moved in.
#[gtk::test]
#[ignore = "needs a display"]
fn tab_focuses_the_cursor_item() {
    let (window, view, _, _) = shown(100);
    let scroller = view.parent().expect("scrolled");
    let before = gtk::Button::with_label("before");
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    window.set_child(Some(&column));
    column.append(&before);
    column.append(&scroller);
    scroller.set_vexpand(true);
    // Tab follows the layout: the view has to be placed below the button.
    let below = || {
        view.compute_point(&before, &gtk::graphene::Point::zero())
            .is_some_and(|point| point.y() > 0.0)
    };
    assert!(
        pump_until(|| window.is_active() && below()),
        "the view was never laid out below the button"
    );
    before.grab_focus();
    assert!(window.child_focus(gtk::DirectionType::TabForward));
    pump();
    assert!(view.has_focus(), "Tab did not reach the view");
    let cursor = view.cursor().expect("Tab puts the cursor on an item");
    let focused: Vec<gtk::Accessible> = proxies(&view)
        .into_iter()
        .filter(|proxy| proxy.platform_state(gtk::AccessiblePlatformState::Focused))
        .collect();
    assert_eq!(focused.len(), 1, "one focused item, not {}", focused.len());
    assert_eq!(proxy_at(&view, cursor).as_ref(), focused.first());
    assert!(!view.platform_state(gtk::AccessiblePlatformState::Focused));
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn items_are_placed_where_they_are_hit() {
    let (window, view, _, _) = shown(100);
    let per_line = view.items_per_line();
    assert!(per_line >= 6, "800 px of 100 px cells: {per_line} per line");
    let rect = view.item_rect(per_line + 1).unwrap();
    let hit = view.position_at(
        f64::from(rect.x() + rect.width() / 2.0),
        f64::from(rect.y() + rect.height() / 2.0),
    );
    assert_eq!(hit, Some(per_line + 1));
    window.destroy();
}

/// With `hit_drawn_only`, the picture and the words are the item and the rest
/// of the cell is background, where a rubber band starts.
#[gtk::test]
#[ignore = "needs a display"]
fn hits_only_drawn_parts() {
    let (window, view, _, _) = shown(100);
    view.set_geometry(Geometry {
        hit_drawn_only: true,
        ..Geometry::grid(100, 48)
    });
    pump();
    let rect = view.item_rect(0).unwrap();
    let (x, y) = (f64::from(rect.x()), f64::from(rect.y()));
    let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
    // The picture, centered at the top, and beside a short name ("entry
    // 0"): the card is as wide as the cell.
    assert_eq!(view.position_at(x + w / 2.0, y + 30.0), Some(0));
    assert_eq!(view.position_at(x + w / 2.0 - 40.0, y + h - 10.0), Some(0));
    // The room around the card, where a rubber band starts: background.
    assert_eq!(view.position_at(x + 1.0, y + h / 2.0), None);
    assert_eq!(view.position_at(x + w - 1.0, y + h / 2.0), None);
    assert_eq!(view.position_at(x + w / 2.0, y + 1.0), None);
    assert_eq!(view.position_at(x + w / 2.0, y + h - 1.0), None);
    window.destroy();
}

/// In a list with columns and `hit_drawn_only`, the item is its picture and its
/// name: neither the rest of the row nor the margin beside it.
#[gtk::test]
#[ignore = "needs a display"]
fn row_hits_picture_and_name() {
    let (window, view, _, _) = shown(100);
    let column = |id, shows, expand| Column {
        id,
        title: String::new(),
        shows,
        width: 120,
        expand,
        xalign: 0.0,
        sort: None,
    };
    view.set_geometry(Geometry {
        columns: vec![
            column(0, ColumnShows::Primary, true),
            column(1, ColumnShows::Cell(0), false),
        ],
        margin: (2, 12),
        hit_drawn_only: true,
        ..Geometry::rows(22)
    });
    assert!(
        pump_until(|| view.item_rect(0).is_some_and(|rect| rect.width() > 400.0)),
        "the rows were never laid out"
    );
    let rect = view.item_rect(0).unwrap();
    let (x, y) = (f64::from(rect.x()), f64::from(rect.y()));
    let (w, h) = (f64::from(rect.width()), f64::from(rect.height()));
    // Margin 12, padding 4: the 22 px picture spans 16 to 38, and its name
    // ("entry 0") starts 8 past it.
    assert_eq!(view.position_at(x + 27.0, y + h / 2.0), Some(0));
    assert_eq!(view.position_at(x + 56.0, y + h / 2.0), Some(0));
    // The margin, the empty rest of the name's column and the other column.
    assert_eq!(view.position_at(x + 4.0, y + h / 2.0), None);
    assert_eq!(view.position_at(x + w / 2.0, y + h / 2.0), None);
    assert_eq!(view.position_at(x + w - 40.0, y + h / 2.0), None);
    window.destroy();
}

/// A row is drawn up to the end of its name, which is cut only where its
/// column has no room for it.
#[gtk::test]
#[ignore = "needs a display"]
fn drawn_rect_ends_with_name() {
    let (window, view, _, model) = shown(2);
    let long = "a name far too long for the column it is in";
    model
        .model()
        .and_downcast::<gtk::StringList>()
        .expect("the names")
        .splice(1, 1, &[long]);
    let primary = |width, expand| Geometry {
        columns: vec![Column {
            id: 0,
            title: String::new(),
            shows: ColumnShows::Primary,
            width,
            expand,
            xalign: 0.0,
            sort: None,
        }],
        ..Geometry::rows(22)
    };
    view.set_geometry(primary(120, true));
    assert!(
        pump_until(|| view.item_rect(0).is_some_and(|rect| rect.width() > 400.0)),
        "the rows were never laid out"
    );
    pump();
    let (short, whole) = (view.drawn_rect(0), view.drawn_rect(1));
    let (short, whole) = (short.expect("drawn"), whole.expect("drawn"));
    let row = view.item_rect(0).expect("the first row");
    assert!(
        short.width() < whole.width() && whole.width() < row.width(),
        "{short:?} and {whole:?} in {row:?}"
    );
    assert!(!view.name_is_cut(0) && !view.name_is_cut(1));
    view.set_geometry(primary(120, false));
    pump();
    assert!(!view.name_is_cut(0) && view.name_is_cut(1));
    window.destroy();
}

/// Names each item, with a caption wider than a short name and a mark at the
/// name's end.
struct Marked;

impl ItemPresenter for Marked {
    fn content(&self, _position: u32, item: &glib::Object, out: &mut ItemContent) {
        let name = item.downcast_ref::<gtk::StringObject>().expect("a name");
        out.title = name.string().into();
        out.subtitle = Some("a small caption".into());
        out.badges = vec![Badge {
            corner: Corner::Trailing,
            fill: gdk::RGBA::BLACK,
            glyph: Glyph::Text("!".into()),
        }];
    }
}

/// What an item draws, and whether its name is cut, is known before it is
/// drawn.
#[gtk::test]
#[ignore = "needs a display"]
fn undrawn_item_measured_as_drawn() {
    let names: Vec<String> = (1..12).map(|letters| "n".repeat(letters)).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let geometry = Geometry {
        subtitle: true,
        columns: vec![Column {
            id: 0,
            title: String::new(),
            shows: ColumnShows::Primary,
            width: 120,
            expand: false,
            xalign: 0.0,
            sort: None,
        }],
        ..Geometry::rows(22)
    };
    let view = ItemView::new(Rc::new(Marked), geometry);
    view.set_model(Some(&gtk::NoSelection::new(Some(gtk::StringList::new(
        &names,
    )))));
    let window = gtk::Window::builder()
        .default_width(400)
        .default_height(600)
        .child(&view)
        .build();
    window.present();
    assert!(
        pump_until(|| view.is_mapped() && view.height() > 0),
        "the view never showed"
    );
    pump();
    let said = || -> Vec<_> {
        (0..11)
            .map(|row| (view.drawn_rect(row), view.name_is_cut(row)))
            .collect()
    };
    let drawn = said();
    assert!(!drawn[0].1 && drawn[10].1, "{drawn:?}");
    view.refresh_all();
    assert_eq!(said(), drawn);
    window.destroy();
}

/// Where only what an item draws is the item, finding whether a point is on
/// an item not drawn since a refresh asks the presenter about it once.
#[gtk::test]
#[ignore = "needs a display"]
fn undrawn_hit_asks_once() {
    let (window, view, presenter, _) = shown(100);
    view.set_geometry(Geometry {
        hit_drawn_only: true,
        ..Geometry::grid(100, 48)
    });
    pump();
    let rect = view.item_rect(0).expect("the first item");
    view.refresh_all();
    presenter.asked.set(0);
    let hit = view.position_at(
        f64::from(rect.x() + rect.width() / 2.0),
        f64::from(rect.y() + 30.0),
    );
    assert_eq!((hit, presenter.asked.get()), (Some(0), 1));
    window.destroy();
}

/// A name being edited has its editor laid over it, following the item when
/// the list scrolls, and the editor goes when the edit ends.
#[gtk::test]
#[ignore = "needs a display"]
fn editor_covers_edited_name() {
    let (window, view, _, _) = shown(1000);
    let entry = gtk::Entry::new();
    view.begin_editing(3, &entry);
    // Laid out with the next frame.
    assert!(
        pump_until(|| entry.width() > 0),
        "the editor was never laid out"
    );
    assert_eq!(
        entry.parent().as_ref(),
        Some(view.upcast_ref::<gtk::Widget>())
    );
    let name = view.name_rect(3).unwrap();
    let placed = entry.compute_bounds(&view).unwrap();
    assert!(
        (placed.y() - name.y()).abs() < 24.0 && placed.x() <= name.x() + 1.0,
        "editor at {placed:?}, name at {name:?}"
    );
    view.end_editing();
    pump();
    assert!(entry.parent().is_none(), "the editor stayed in the view");
    window.destroy();
}

/// A cover lies over the whole of its item, follows it when the list
/// scrolls, and goes when it is taken away.
#[gtk::test]
#[ignore = "needs a display"]
fn cover_lies_over_its_item() {
    let (window, view, _, _) = shown(1000);
    let notice = gtk::Button::with_label("Undo");
    view.cover(40, &notice);
    view.scroll_to(40, gtk::ListScrollFlags::NONE);
    assert!(
        pump_until(|| notice.width() > 0 && view.item_rect(40).is_some()),
        "the cover was never laid out"
    );
    pump();
    let item = view.item_rect(40).expect("covered item on screen");
    let placed = notice.compute_bounds(&view).expect("cover bounds");
    assert!(
        (placed.x() - item.x()).abs() < 1.0 && (placed.y() - item.y()).abs() < 1.0,
        "cover at {placed:?}, item at {item:?}"
    );
    view.uncover();
    pump();
    assert!(notice.parent().is_none(), "the cover stayed in the view");
    window.destroy();
}

/// The footer sits under the last row, and the scroll reaches past it.
#[gtk::test]
#[ignore = "needs a display"]
fn footer_follows_last_row() {
    let (window, view, _, _) = shown(300);
    let footer = gtk::Button::with_label("More");
    view.set_footer(Some(footer.upcast_ref()));
    let last = view.model().map_or(0, |model| model.n_items()) - 1;
    view.scroll_to(last, gtk::ListScrollFlags::NONE);
    assert!(
        pump_until(|| footer.width() > 0 && view.item_rect(last).is_some()),
        "the footer was never laid out"
    );
    pump();
    let row = view.item_rect(last).expect("last row on screen");
    let placed = footer.compute_bounds(&view).expect("footer bounds");
    assert!(
        (placed.y() - (row.y() + row.height())).abs() < 1.0,
        "footer at {placed:?}, last row at {row:?}"
    );
    let adjustment = view.vadjustment().expect("scrolled");
    assert!(
        adjustment.upper()
            >= f64::from(row.y() + row.height() + placed.height()) + adjustment.value() - 1.0,
        "the scroll stops before the footer"
    );
    view.set_footer(None);
    pump();
    assert!(footer.parent().is_none(), "the footer stayed in the view");
    window.destroy();
}

/// The room after the last row lengthens the scroll by exactly its size.
#[gtk::test]
#[ignore = "needs a display"]
fn end_room_extends_scroll() {
    let (window, view, _, _) = shown(300);
    let adjustment = view.vadjustment().expect("scrolled");
    assert!(pump_until(|| adjustment.upper() > adjustment.page_size()));
    let before = adjustment.upper();
    view.set_end_room(64);
    assert!(
        pump_until(|| (adjustment.upper() - before - 64.0).abs() < 0.5),
        "upper {} after {before}",
        adjustment.upper()
    );
    window.destroy();
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_view_that_goes_keeps_nothing_alive() {
    let (window, view, presenter, _) = shown(1000);
    let weak = view.downgrade();
    drop(view);
    window.destroy();
    drop(window);
    pump();
    assert!(weak.upgrade().is_none(), "the view outlived its window");
    assert_eq!(
        Rc::strong_count(&presenter),
        1,
        "the view kept its presenter"
    );
}

#[gtk::test]
#[ignore = "needs a display"]
fn replaced_view_takes_its_wheel() {
    let (window, view, _, _) = shown(10);
    let scroller = view.parent().and_downcast::<gtk::ScrolledWindow>().unwrap();
    let controllers = || scroller.observe_controllers().n_items();
    let with_one = controllers();
    for _ in 0..3 {
        let next = ItemView::new(Rc::new(Counting::default()), Geometry::grid(100, 48));
        scroller.set_child(Some(&next));
        assert!(pump_until(|| next.is_mapped()), "the view never showed");
    }
    assert_eq!(controllers(), with_one);
    window.destroy();
}

/// The heading's title, the label inside its button.
fn heading_title(button: &gtk::Widget) -> Option<String> {
    let label = button.first_child()?.first_child()?;
    Some(label.downcast_ref::<gtk::Label>()?.label().to_string())
}

/// Press `key` with `state` on the focused `widget`, as the keyboard does.
fn press(widget: &gtk::Widget, key: gdk::Key, state: gdk::ModifierType) -> bool {
    let keys = widget
        .observe_controllers()
        .into_iter()
        .filter_map(Result::ok)
        .find_map(|controller| controller.downcast::<gtk::EventControllerKey>().ok())
        .expect("the widget's keys");
    keys.emit_by_name::<bool>("key-pressed", &[&key.into_glib(), &0_u32, &state])
}

/// Alt with an arrow widens the focused column and Alt+Shift moves it, and
/// the heading keeps the focus in its new place, as the pointer would.
#[gtk::test]
#[ignore = "needs a display"]
fn headings_resize_and_move_by_keys() {
    let column = |id, title: &str, shows, expand| Column {
        id,
        title: title.into(),
        shows,
        width: 100,
        expand,
        xalign: 0.0,
        sort: None,
    };
    let geometry = Geometry {
        columns: vec![
            column(0, "Name", ColumnShows::Primary, true),
            column(1, "Size", ColumnShows::Cell(0), false),
            column(2, "Kind", ColumnShows::Cell(1), false),
        ],
        ..Geometry::rows(22)
    };
    let view = ItemView::new(Rc::new(Counting::default()), geometry);
    view.set_model(Some(&gtk::MultiSelection::new(Some(strings(10)))));
    let header = ColumnHeader::new(&view);
    let resized = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = Rc::clone(&resized);
    header.connect_column_resized(move |_, id, width| seen.borrow_mut().push((id, width)));
    let weak = view.downgrade();
    header.connect_column_moved(move |_, id, to| {
        let Some(view) = weak.upgrade() else { return };
        let mut geometry = view.geometry();
        let from = geometry.columns.iter().position(|c| c.id == id).unwrap();
        let moved = geometry.columns.remove(from);
        geometry.columns.insert(to as usize, moved);
        view.set_geometry(geometry);
    });
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.append(&header);
    page.append(
        &gtk::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .build(),
    );
    let window = gtk::Window::builder()
        .default_width(600)
        .default_height(400)
        .child(&page)
        .build();
    window.present();
    assert!(
        pump_until(|| header.width() > 0),
        "the header was never shown"
    );
    let headings = || big_gtk_kit::widget_tree::children(&header).collect::<Vec<_>>();
    let size = headings()[1].clone();
    assert_eq!(heading_title(&size).as_deref(), Some("Size"));
    assert!(gtk::test_accessible_has_property(
        size.upcast_ref::<gtk::Accessible>(),
        gtk::AccessibleProperty::KeyShortcuts
    ));
    size.grab_focus();

    assert!(press(&size, gdk::Key::Right, gdk::ModifierType::ALT_MASK));
    assert_eq!(view.geometry().columns[1].width, 116);
    assert_eq!(*resized.borrow(), [(1, 116)]);
    assert!(press(&size, gdk::Key::Left, gdk::ModifierType::ALT_MASK));
    assert_eq!(view.geometry().columns[1].width, 100);

    let both = gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK;
    assert!(press(&size, gdk::Key::Right, both));
    pump();
    let order: Vec<u32> = view.geometry().columns.iter().map(|c| c.id).collect();
    assert_eq!(order, [0, 2, 1]);
    let focused = gtk::prelude::GtkWindowExt::focus(&window).expect("a focused heading");
    assert_eq!(heading_title(&focused).as_deref(), Some("Size"));
    assert_eq!(headings()[2], focused, "the moved heading kept the focus");
    assert_eq!(focused, size, "the moved heading is the same button");
    assert!(
        press(&focused, gdk::Key::Right, both),
        "the last place is an edge"
    );
    assert!(!press(
        &focused,
        gdk::Key::Right,
        gdk::ModifierType::CONTROL_MASK
    ));

    // Sorting by a column marks its heading in place; a column taken away
    // takes its heading with it.
    let mut geometry = view.geometry();
    geometry.columns[2].sort = Some(gtk::SortType::Descending);
    view.set_geometry(geometry);
    assert_eq!(headings()[2], size, "a sorted heading is the same button");
    let arrow = size.first_child().and_then(|content| content.last_child());
    assert!(
        arrow.is_some_and(|arrow| arrow.is::<gtk::Image>()),
        "no sort arrow"
    );
    let mut geometry = view.geometry();
    let kind = headings()[1].clone();
    geometry.columns.remove(1);
    view.set_geometry(geometry);
    assert_eq!(headings(), [headings()[0].clone(), size]);
    assert!(
        kind.parent().is_none(),
        "the heading of a removed column stayed"
    );

    let asked = Rc::new(Cell::new(0));
    let seen = Rc::clone(&asked);
    header.connect_context_menu(move |_, _, _, _| seen.set(seen.get() + 1));
    assert!(!press(
        &focused,
        gdk::Key::Menu,
        gdk::ModifierType::CONTROL_MASK
    ));
    assert!(press(&focused, gdk::Key::Menu, gdk::ModifierType::empty()));
    assert_eq!(asked.get(), 1, "only the bare Menu key asks for the menu");
    window.destroy();
}

/// WCAG 2.2 relative luminance of an sRGB pixel.
fn luminance(pixel: &[u8]) -> f64 {
    let linear = |channel: u8| {
        let c = f64::from(channel) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(pixel[0]) + 0.7152 * linear(pixel[1]) + 0.0722 * linear(pixel[2])
}

/// What `page` drew in its last frame, as RGBA rows of `stride` bytes, once
/// it has drawn one.
fn rendered(page: &gtk::Box) -> (glib::Bytes, usize) {
    let capture = || big_gtk_kit::capture::widget_texture(page);
    assert!(pump_until(|| capture().is_some()), "the page never painted");
    let texture = capture().expect("the page painted");
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    downloader.download_bytes()
}

/// Oracle: WCAG 2.2 success criterion 1.4.3 asks 4.5:1 of text this size,
/// measured between the strongest glyph pixel and the heading's background.
#[gtk::test]
#[ignore = "needs a display"]
fn heading_title_meets_text_contrast() {
    let geometry = Geometry {
        columns: vec![Column {
            id: 0,
            title: "Name".into(),
            shows: ColumnShows::Primary,
            width: 200,
            expand: true,
            xalign: 0.0,
            sort: None,
        }],
        ..Geometry::rows(22)
    };
    let view = ItemView::new(Rc::new(Counting::default()), geometry);
    let header = ColumnHeader::new(&view);
    // The theme's window background, painted by the widget rendered below.
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.add_css_class("background");
    page.append(&header);
    page.append(&view);
    let window = gtk::Window::builder()
        .default_width(300)
        .default_height(100)
        .child(&page)
        .build();
    window.present();
    let heading = header.first_child().expect("the Name heading");
    let title = heading
        .first_child()
        .and_then(|content| content.first_child())
        .expect("the heading's title");

    let (pixels, stride) = rendered(&page);
    let pixel = |x: usize, y: usize| &pixels[y * stride + x * 4..][..4];

    let corner = heading
        .compute_bounds(&page)
        .expect("the heading is laid out");
    let background = pixel(corner.x() as usize + 1, corner.y() as usize + 1);
    let ground = luminance(background);
    let bounds = title.compute_bounds(&page).expect("the title is laid out");
    let mut strongest = 1.0_f64;
    for y in bounds.y() as usize..(bounds.y() + bounds.height()) as usize {
        for x in bounds.x() as usize..(bounds.x() + bounds.width()) as usize {
            let glyph = luminance(pixel(x, y));
            let ratio = (glyph.max(ground) + 0.05) / (glyph.min(ground) + 0.05);
            strongest = strongest.max(ratio);
        }
    }
    assert!(
        strongest >= 4.5,
        "heading title contrast {strongest:.2}:1 on {background:?}"
    );
    window.destroy();
}

fn pump() {
    let context = glib::MainContext::default();
    let mut guard = 0;
    while context.pending() && guard < 10_000 {
        context.iteration(false);
        guard += 1;
    }
}

/// Pump until `is_ready`, for at most five seconds.
fn pump_until(is_ready: impl Fn() -> bool) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !is_ready() {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    true
}

/// A column flow of `Geometry::rows(16)` keeping `title_lines` lines,
/// showing `names`, laid out in a window.
fn column_flow(title_lines: u8, names: &[&str]) -> (gtk::Window, ItemView) {
    let presenter = Rc::new(Counting::default());
    let geometry = Geometry {
        flow: big_item_view::Flow::ColumnMajor,
        title_lines,
        cell_width: 1,
        ..Geometry::rows(16)
    };
    let view = ItemView::new(presenter.clone(), geometry);
    view.set_model(Some(&gtk::MultiSelection::new(Some(gtk::StringList::new(
        names,
    )))));
    let scroller = gtk::ScrolledWindow::builder()
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&view)
        .build();
    let window = gtk::Window::builder()
        .default_width(800)
        .default_height(300)
        .child(&scroller)
        .build();
    window.present();
    assert!(
        pump_until(|| presenter.asked.get() > 0),
        "nothing was drawn"
    );
    pump();
    (window, view)
}

/// Oracle: `Geometry::rows(16)` drawing no words is 2 + 4 + 16 + 4 + 2 wide,
/// with no gap kept for words, and a pixel more each side for rounding
/// (`measure.rs`).
#[gtk::test]
#[ignore = "needs a display"]
fn hidden_names_take_no_room() {
    let (window, view) = column_flow(0, &["a", "b"]);
    assert_eq!(view.name_rect(0), None);
    let width = view.item_rect(0).expect("the first item").width();
    assert_eq!(width, 30.0);
    window.destroy();
}

/// A view that draws names keeps their gap for an empty one. Oracle:
/// `Geometry::rows(16)` is 2 + 4 + 16 + 8 + 4 + 2 wide around its words,
/// and a pixel more each side for rounding (`measure.rs`).
#[gtk::test]
#[ignore = "needs a display"]
fn empty_names_keep_their_gap() {
    let (window, view) = column_flow(1, &["", ""]);
    let width = view.item_rect(0).expect("the first item").width();
    assert_eq!(width, 38.0);
    window.destroy();
}

/// A tick size outside 8 to 64 is held to that range.
#[gtk::test]
#[ignore = "needs a display"]
fn tick_size_held_to_range() {
    let view = ItemView::new(Rc::new(Counting::default()), Geometry::grid(100, 48));
    view.set_tick_placement(big_item_view::Corner::TopEnd, 7);
    assert_eq!(view.tick_placement(), (big_item_view::Corner::TopEnd, 8));
    view.set_tick_placement(big_item_view::Corner::TopEnd, 100);
    assert_eq!(view.tick_placement(), (big_item_view::Corner::TopEnd, 64));
}
