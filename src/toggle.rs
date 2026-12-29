// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! A toggle with a widget of its own that goes with its group.

use adw::prelude::*;
use gtk::glib::translate::ToGlibPtr;

/// Show `child` in `toggle`, in place of its icon and label, until the group
/// lets go of the toggle.
///
/// `AdwToggle` never releases the child it holds (libadwaita 1.7 to 1.10: its
/// finalize frees the strings alone), so every group built leaves one widget
/// tree per toggle behind. Here the toggle drops the child when the button
/// around it goes: one removed from its group and added again needs its child
/// set again. The label stays the toggle's accessible name.
pub fn set_child(toggle: &adw::Toggle, child: &impl IsA<gtk::Widget>) {
    let child = child.as_ref();
    if toggle.child().as_ref() == Some(child) {
        return;
    }
    let owner = toggle.downgrade();
    child.connect_parent_notify(move |child| {
        // SAFETY: reads the parent of a live widget. `WidgetExt::parent` would
        // take and drop a reference to the button, which floats until the
        // group owns it and would be freed.
        let orphan = unsafe { gtk::ffi::gtk_widget_get_parent(child.to_glib_none().0).is_null() };
        if orphan
            && let Some(toggle) = owner.upgrade()
            && toggle.child().as_ref() == Some(child)
        {
            #[expect(clippy::disallowed_methods, reason = "lets the child go")]
            toggle.set_child(None::<&gtk::Widget>);
        }
    });
    #[expect(clippy::disallowed_methods, reason = "released above")]
    toggle.set_child(Some(child));
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::testing::{pump, watch};

    #[test]
    fn children_go_with_their_group() {
        big_testkit::harness::require_gtk_test(|| {
            adw::init().expect("libadwaita");
            let finalized = Rc::new(Cell::new(0));
            let watched = |name: &str| {
                let label = gtk::Label::new(Some(name));
                watch(&label, &finalized);
                label
            };
            let group = adw::ToggleGroup::new();
            let before = adw::Toggle::builder().label("Before").build();
            set_child(&before, &watched("set before the group has it"));
            group.add(before.clone());
            let after = adw::Toggle::builder().label("After").build();
            group.add(after.clone());
            set_child(&after, &watched("set in the group"));
            let window = gtk::Window::builder().child(&group).build();
            window.present();
            pump();
            assert_eq!(finalized.get(), 0);

            let second = watched("in place of the first");
            set_child(&after, &second);
            pump();
            assert_eq!(finalized.get(), 1);
            assert_eq!(after.child().as_ref(), Some(second.upcast_ref()));

            group.remove(&before);
            pump();
            assert_eq!(finalized.get(), 2);

            drop((group, before, after, second));
            window.destroy();
            drop(window);
            pump();
            assert_eq!(finalized.get(), 3);
        });
    }
}
