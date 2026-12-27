// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Accessible names, and the relations that name other widgets.

use gtk::glib;
use gtk::glib::translate::{IntoGlib, ToGlibContainerFromSlice, ToGlibPtr, ToGlibPtrMut};
use gtk::prelude::*;

use crate::widget_tree::descendants;

/// Say that `accessible` is `relation` (labeled by, described by, …) `targets`.
///
/// gtk-rs 0.11's `AccessibleExt::update_relation` hands GTK a `GList` of the
/// targets inside a `GValue` and never frees it, while GTK takes a copy of the
/// list (`gtkaccessiblevalue.c`): every call left one list behind, and the
/// rows of every window's menu made thousands. This frees it once GTK has
/// copied it.
pub fn relate(
    accessible: &impl IsA<gtk::Accessible>,
    relation: gtk::AccessibleRelation,
    targets: &[&gtk::Accessible],
) {
    let (list, _targets) =
        ToGlibContainerFromSlice::<*mut glib::ffi::GList>::to_glib_container_from_slice(targets);
    let mut value = glib::Value::from_type(glib::Type::POINTER);
    let mut relation = relation.into_glib();
    // SAFETY: `value` is a POINTER value; GTK reads the list during the call and
    // keeps a copy of it, so the list is ours to free afterwards. The targets
    // stay alive through `_targets` for the duration of the call.
    unsafe {
        glib::gobject_ffi::g_value_set_pointer(value.to_glib_none_mut().0, list.cast());
        gtk::ffi::gtk_accessible_update_relation_value(
            accessible.as_ref().to_glib_none().0,
            1,
            &raw mut relation,
            value.to_glib_none().0,
        );
        glib::ffi::g_list_free(list);
    }
}

/// Present, always `true`, on a button that [`name`] keeps from its content's text.
const NAMED_KEY: &str = "big-gtk-kit-named";

/// Announce `widget` as `name` to a screen reader, whatever text it shows.
///
/// A button is labeled by the text it shows, which outranks a label property,
/// so that relation goes. The name does not follow the text: call this again
/// when the text changes, and when a button that showed none gets its first.
/// An [`adw::SplitButton`] keeps the text of the button inside it.
pub fn name(widget: &impl IsA<gtk::Widget>, name: &str) {
    let widget = widget.upcast_ref::<gtk::Widget>();
    widget.reset_relation(gtk::AccessibleRelation::LabelledBy);
    widget.update_property(&[gtk::accessible::Property::Label(name)]);
    if widget.is::<gtk::Button>()
        && descendants(widget).any(|inside| inside.is::<adw::ButtonContent>())
    {
        // SAFETY: this function alone uses the key, always with a `bool`.
        unsafe {
            if widget.data::<bool>(NAMED_KEY).is_some() {
                return;
            }
            widget.set_data(NAMED_KEY, true);
        }
        // An `AdwButtonContent` relates its text to the button at each rooting.
        widget.connect_root_notify(|button| {
            button.reset_relation(gtk::AccessibleRelation::LabelledBy);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_button_takes_given_name() {
        big_testkit::harness::require_gtk_test(|| {
            let content = adw::ButtonContent::builder().label("Remove").build();
            for button in [
                gtk::Button::with_label("Remove"),
                gtk::Button::builder().child(&content).build(),
            ] {
                name(&button, "Remove a.txt");
                name(&button, "Remove b.txt");
                let window = gtk::Window::builder().child(&button).build();
                window.present();
                big_testkit::harness::pump();
                assert!(!gtk::test_accessible_has_relation(
                    &button,
                    gtk::AccessibleRelation::LabelledBy
                ));
                assert!(big_testkit::harness::has_named_descendant(
                    &button,
                    gtk::AccessibleRole::Button,
                    "Remove b.txt"
                ));
                window.destroy();
            }
        });
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn the_relation_is_set() {
        gtk::init().expect("a display");
        let row = gtk::ListBoxRow::new();
        let label = gtk::Label::new(Some("Name"));
        relate(
            &row,
            gtk::AccessibleRelation::LabelledBy,
            &[label.upcast_ref()],
        );
        assert!(gtk::test_accessible_has_relation(
            &row,
            gtk::AccessibleRelation::LabelledBy
        ));
    }
}
