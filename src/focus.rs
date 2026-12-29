// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Where the keyboard focus is, and what had it before.

use std::cell::{Cell, RefCell};

use gtk::glib;
use gtk::prelude::*;

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

/// `bool` on a window whose focus this module follows.
const FOLLOWED_KEY: &str = "big-gtk-kit-focus-followed";

/// Keep the widget that loses the keyboard until the change of focus is over.
/// Called by [`crate::install`].
///
/// A selectable `GtkLabel` that takes the focus asks afterwards where the
/// widget before it was, without a reference (`gtk_label_grab_focus`, GTK 4.24
/// and `main`). The window held the last one to a widget just removed, so the
/// label reads freed memory.
pub(crate) fn install() {
    if INSTALLED.replace(true) {
        return;
    }
    crate::on_every_emission("realize", |window: gtk::Window, _| {
        // SAFETY: FOLLOWED_KEY holds a `bool` (see its definition).
        if unsafe { window.data::<bool>(FOLLOWED_KEY).is_some() } {
            return;
        }
        // SAFETY: as above.
        unsafe { window.set_data(FOLLOWED_KEY, true) };
        let held = RefCell::new(GtkWindowExt::focus(&window));
        window.connect_focus_widget_notify(move |window| {
            if let Some(before) = held.replace(GtkWindowExt::focus(window)) {
                glib::idle_add_local_once(move || drop(before));
            }
        });
    });
}

/// Whether the keyboard focus of `widget`'s window is on `widget` or inside it.
///
/// Reads the window's focus widget, which stays put while the window is
/// inactive. GTK clears the `FOCUS_WITHIN` state flag for that time, so the
/// flag says no for a window the person will come back to, focus and all.
pub fn holds_focus(widget: &impl IsA<gtk::Widget>) -> bool {
    let widget = widget.as_ref();
    widget
        .root()
        .and_then(|root| root.focus())
        .is_some_and(|focus| focus == *widget || focus.is_ancestor(widget))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use big_testkit::harness::{pump_until, require_gtk_test};
    use gtk::prelude::*;

    use super::{holds_focus, install};

    /// GTK's label still reads the button after the focus left it.
    #[test]
    fn removed_button_outlives_focus_change() {
        require_gtk_test(|| {
            install();
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let button = gtk::Button::with_label("Remove");
            let label = gtk::Label::builder().label("Text").selectable(true).build();
            column.append(&button);
            column.append(&label);
            let window = gtk::Window::builder().child(&column).build();
            window.present();
            assert!(pump_until(|| window.is_active()));
            assert!(button.grab_focus());
            let gone = Rc::new(Cell::new(0));
            crate::testing::watch(&button, &gone);
            column.remove(&button);
            drop(button);

            assert!(label.grab_focus());
            assert_eq!(gone.get(), 0, "freed before the label was done");
            assert!(pump_until(|| gone.get() == 1), "released after it");
            window.destroy();
        });
    }

    #[test]
    fn focus_held_in_inactive_window() {
        require_gtk_test(|| {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let first = gtk::Button::with_label("First");
            let second = gtk::Button::with_label("Second");
            column.append(&first);
            column.append(&second);
            let window = gtk::Window::builder().child(&column).build();
            window.present();
            assert!(pump_until(|| window.is_active()));
            assert!(second.grab_focus());
            let other = gtk::Window::new();
            other.present();
            assert!(pump_until(|| other.is_active() && !window.is_active()));

            assert!(holds_focus(&second), "the focus widget itself");
            assert!(holds_focus(&column), "an ancestor of it");
            assert!(!holds_focus(&first), "a sibling");
            assert!(!second.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN));
            other.destroy();
            window.destroy();
        });
    }
}
