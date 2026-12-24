// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! List rows a screen reader can act on.

use gtk::prelude::*;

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
    // The second press of a double click is kept from the list, which would
    // activate the row again.
    let activated = std::rc::Rc::new(std::cell::Cell::new(false));
    let ran = activated.clone();
    click.connect_pressed(move |gesture, presses, _, _| {
        if presses > 1 {
            gesture.set_state(gtk::EventSequenceState::Claimed);
        } else {
            ran.set(false);
        }
    });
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
