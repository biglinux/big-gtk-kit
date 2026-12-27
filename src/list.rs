// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! List rows a screen reader can act on, and the card around them.

use std::cell::Cell;
use std::rc::Rc;

use gtk::glib::clone;
use gtk::prelude::*;

/// Keep the whole outline of a card that scrolls. Called by [`crate::install`].
///
/// libadwaita draws the outline of a `boxed-list` around the list, and the
/// viewport of a scrolled window cuts it at its own edge: only the arcs of the
/// round corners stay. A scrolled window that is the card itself needs no room.
pub(crate) fn install() {
    // Above libadwaita's sheet, below the program's own.
    crate::css::install(
        include_str!("list.css"),
        gtk::STYLE_PROVIDER_PRIORITY_THEME + 1,
    );
}

/// Give an activatable `row` a `row.activate` action, which activates it through
/// its `gtk::ListBox` as Enter does. AT-SPI lists a widget's own actions and GTK 4
/// gives a list row none, so without it a screen reader can focus the row and not
/// open or toggle it.
pub fn offer_activation(row: &impl IsA<gtk::ListBoxRow>) {
    let action = gtk::gio::SimpleAction::new("activate", None);
    // Weak: the action must not keep the row alive.
    let weak = row.as_ref().downgrade();
    action.connect_activate(move |_, _| {
        if let Some(row) = weak.upgrade() {
            row.activate();
        }
    });
    let actions = gtk::gio::SimpleActionGroup::new();
    actions.add_action(&action);
    row.as_ref().insert_action_group("row", Some(&actions));
}

/// Activate `item` when its `row` is clicked once, as a list view does with
/// `single-click-activate`, which would also select the row under a passing
/// pointer, so Enter would pick that row.
pub fn activate_on_one_click(item: &gtk::ListItem, row: &impl IsA<gtk::Widget>) {
    let click = gtk::GestureClick::new();
    let activated = Rc::new(Cell::new(false));
    // The second press of a double click is kept from the list, which would
    // activate the row again.
    click.connect_pressed(clone!(
        #[strong]
        activated,
        move |gesture, presses, _, _| {
            if presses > 1 {
                gesture.set_state(gtk::EventSequenceState::Claimed);
            } else {
                activated.set(false);
            }
        }
    ));
    let item = item.downgrade();
    click.connect_released(move |gesture, _, x, y| {
        let (Some(item), Some(row)) = (item.upgrade(), gesture.widget()) else {
            return;
        };
        // Let go outside the row, the press was taken back, and the next one
        // of the same series still counts.
        if !activated.get() && row.contains(x, y) {
            activated.set(true);
            let _ = row.activate_action("list.activate-item", Some(&item.position().to_variant()));
        }
    });
    row.as_ref().add_controller(click);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card alone in a scrolled window has room for its outline on every side,
    /// and a list whose scrolled window is the card fills it.
    #[test]
    fn scrolled_card_keeps_outline() {
        big_testkit::harness::require_gtk_test(|| {
            install();
            for (classes, room) in [([].as_slice(), 4.0), (&["card"], 0.0)] {
                let list = gtk::ListBox::builder().css_classes(["boxed-list"]).build();
                list.append(&gtk::Label::new(Some("row")));
                let scroller = gtk::ScrolledWindow::builder()
                    .hscrollbar_policy(gtk::PolicyType::Never)
                    .propagate_natural_height(true)
                    .child(&list)
                    .build();
                for class in classes {
                    scroller.add_css_class(class);
                }
                let window = gtk::Window::builder().child(&scroller).build();
                window.present();
                big_testkit::harness::pump();
                let viewport = scroller.child().expect("the list's viewport");
                let card = list.compute_bounds(&viewport).expect("a shown list");
                let sides = [
                    card.x(),
                    card.y(),
                    viewport.width() as f32 - card.x() - card.width(),
                    viewport.height() as f32 - card.y() - card.height(),
                ];
                assert_eq!(sides, [room; 4], "{classes:?}");
                window.destroy();
            }
        });
    }

    /// A press let go outside the row leaves the next one of its series to
    /// activate it, and a double click activates it once.
    #[test]
    fn series_activates_row_once() {
        big_testkit::harness::require_gtk_test(|| {
            let runs = Rc::new(Cell::new(0));
            let activate =
                gtk::gio::SimpleAction::new("activate-item", Some(gtk::glib::VariantTy::UINT32));
            activate.connect_activate(clone!(
                #[strong]
                runs,
                move |_, _| runs.set(runs.get() + 1)
            ));
            let actions = gtk::gio::SimpleActionGroup::new();
            actions.add_action(&activate);
            let row = gtk::Box::builder()
                .width_request(100)
                .height_request(40)
                .build();
            let window = gtk::Window::builder().child(&row).build();
            window.insert_action_group("list", Some(&actions));
            let item = gtk::glib::Object::new::<gtk::ListItem>();
            activate_on_one_click(&item, &row);
            window.present();
            big_testkit::harness::pump();

            let click = row
                .observe_controllers()
                .into_iter()
                .find_map(|found| found.ok()?.downcast::<gtk::GestureClick>().ok())
                .expect("the row's click");
            let send = |signal: &str, presses: i32, y: f64| {
                click.emit_by_name::<()>(signal, &[&presses, &10.0_f64, &y]);
            };
            send("pressed", 1, 10.0);
            send("released", 1, -5.0);
            assert_eq!(runs.get(), 0, "let go outside");
            send("pressed", 2, 10.0);
            send("released", 2, 10.0);
            assert_eq!(runs.get(), 1, "the retry");
            send("pressed", 3, 10.0);
            send("released", 3, 10.0);
            assert_eq!(runs.get(), 1, "the same series");
            send("pressed", 1, 10.0);
            send("released", 1, 10.0);
            assert_eq!(runs.get(), 2, "a new series");
            window.destroy();
        });
    }
}
