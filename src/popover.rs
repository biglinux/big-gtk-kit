// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Popovers that let go of themselves and of the pointer.

use std::cell::RefCell;
use std::sync::OnceLock;

use gtk::glib::translate::{IntoGlib, from_glib_none};
use gtk::prelude::*;
use gtk::{glib, glib::gobject_ffi};

type Show = unsafe extern "C" fn(*mut gtk::ffi::GtkWidget);

/// What `GtkPopover` itself does on `show`.
static GTK_SHOW: OnceLock<Show> = OnceLock::new();

thread_local! {
    /// The popovers shown with the grab; closed ones leave when the next is shown.
    static SHOWN: RefCell<Vec<glib::WeakRef<gtk::Popover>>> = const { RefCell::new(Vec::new()) };
}

/// Close the popover that has the grab before another one opens beside it.
/// Called by [`crate::install`] and for every drop-down of [`crate::dropdown`].
///
/// GDK refuses a popup that takes the grab unless its parent is the popup that
/// took it last, and keeps the grab it took for it: no window of the program
/// answers a click after that. A popover inside one without `autohide`, itself
/// inside a menu, is still refused: closing the menu would close it too.
pub(crate) fn install() {
    if GTK_SHOW.get().is_some() {
        return;
    }
    // SAFETY: a `GtkPopoverClass` starts with a `GtkWidgetClass`, and lives for
    // the whole program since nothing releases the reference taken here. GTK
    // reads it on the main thread alone, where this runs.
    unsafe {
        let class = gobject_ffi::g_type_class_ref(gtk::Popover::static_type().into_glib())
            .cast::<gtk::ffi::GtkWidgetClass>();
        if let Some(gtk_show) = (*class).show
            && GTK_SHOW.set(gtk_show).is_ok()
        {
            (*class).show = Some(show);
        }
    }
}

/// `GtkPopover`'s `show`; a subclass with its own chains up to it.
unsafe extern "C" fn show(widget: *mut gtk::ffi::GtkWidget) {
    // SAFETY: GTK shows a live popover through its own class.
    let popover: gtk::Popover = unsafe { from_glib_none(widget.cast::<gtk::ffi::GtkPopover>()) };
    if popover.is_autohide() {
        if !close_beside(&popover) || popover.is_visible() {
            return; // Refused, or shown by what closed.
        }
        SHOWN.with_borrow_mut(|shown| {
            shown.retain(|it| {
                it.upgrade()
                    .is_some_and(|it| it.is_visible() && it.is_autohide())
            });
            shown.push(popover.downgrade());
        });
    }
    if let Some(gtk_show) = GTK_SHOW.get() {
        // SAFETY: the function this one stands in for, with its own argument.
        unsafe { gtk_show(widget) };
    }
}

/// Whether every popover with the grab that `popover` does not hang from is
/// closed: one that opens itself again keeps the grab.
fn close_beside(popover: &gtk::Popover) -> bool {
    let mut closed = Vec::new();
    // Looked up again after each one: what closes may open another.
    while let Some(other) = SHOWN.with_borrow(|shown| {
        let mut newest_first = shown.iter().rev().filter_map(glib::WeakRef::upgrade);
        newest_first.find(|it| {
            it != popover && it.is_visible() && it.is_autohide() && !popover.is_ancestor(it)
        })
    }) {
        if closed.contains(&other) {
            return false;
        }
        // `popdown` would close the menu both hang from too.
        other.set_visible(false);
        closed.push(other);
    }
    true
}

/// Unparent `popover` once it closes, so a menu made per click does not pin
/// itself and its children to the widget it was attached to.
///
/// GTK 4 does not unparent a popover attached with `set_parent` when that
/// widget is disposed: the parent finalizes "with children left" and the live
/// popover keeps its whole subtree, one per use, forever. Call this right
/// after `set_parent` on a transient popover; one owned by a struct should be
/// unparented in that owner's `Drop` instead.
pub fn auto_unparent_on_close(popover: &impl IsA<gtk::Popover>) {
    // Actions finish after `closed`; keep their ancestry until an idle, and the
    // parent alive with it, in case the action closes the parent's owner. One
    // opened again before the idle runs stays where it is.
    popover.as_ref().connect_closed(move |popover| {
        let parent = popover.parent();
        let popover = popover.clone();
        gtk::glib::idle_add_local_once(move || {
            if !popover.is_visible() && popover.parent().is_some() {
                popover.unparent();
            }
            drop(parent);
        });
    });
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::testing::{pump, watch};

    #[gtk::test]
    #[ignore = "needs a display"]
    fn second_popover_closes_the_first() {
        gtk::init().expect("a display");
        install();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let popover_of = |parent: &gtk::Widget| {
            let popover = gtk::Popover::builder().child(&gtk::Entry::new()).build();
            popover.set_parent(parent);
            popover
        };
        let (left, right) = (gtk::Button::new(), gtk::Button::new());
        content.append(&left);
        content.append(&right);
        let window = gtk::Window::builder().child(&content).build();
        window.present();
        pump();
        let first = popover_of(left.upcast_ref());
        let second = popover_of(right.upcast_ref());
        let inside = [(); 2].map(|()| popover_of(&second.child().expect("the entry")));
        // As every menu does: closing what hangs from it by hand closes it too.
        second.set_cascade_popdown(true);
        first.popup();
        pump();
        second.popup();
        pump();
        assert!(second.is_mapped() && !first.is_visible());
        inside[0].popup();
        pump();
        assert!(inside[0].is_mapped() && second.is_mapped());
        inside[1].popup();
        pump();
        assert!(inside[1].is_mapped() && !inside[0].is_visible() && second.is_mapped());
        first.popup();
        pump();
        assert!(first.is_mapped() && !second.is_visible() && !inside[1].is_visible());
        let opened_on_close = popover_of(right.upcast_ref());
        first.connect_closed({
            let opened_on_close = opened_on_close.clone();
            move |_| opened_on_close.popup()
        });
        second.popup();
        pump();
        assert!(second.is_mapped() && !opened_on_close.is_visible());
        for popover in inside.into_iter().chain([first, second, opened_on_close]) {
            popover.unparent();
        }
        window.destroy();
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn popover_reopening_itself_keeps_the_grab() {
        gtk::init().expect("a display");
        install();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let window = gtk::Window::builder().child(&content).build();
        window.present();
        pump();
        let [stubborn, other] = [(); 2].map(|()| {
            let popover = gtk::Popover::builder().child(&gtk::Entry::new()).build();
            popover.set_parent(&content);
            popover
        });
        stubborn.popup();
        pump();
        let reopened = Rc::new(Cell::new(0));
        let handler = stubborn.connect_closed({
            let reopened = Rc::clone(&reopened);
            move |stubborn| {
                reopened.set(reopened.get() + 1);
                assert!(reopened.get() < 10, "closed and opened without end");
                stubborn.popup();
            }
        });
        other.popup();
        pump();
        assert_eq!(reopened.get(), 1);
        assert!(stubborn.is_mapped() && !other.is_visible());
        stubborn.disconnect(handler);
        for popover in [stubborn, other] {
            popover.unparent();
        }
        window.destroy();
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn pinned_popover_stays() {
        gtk::init().expect("a display");
        install();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let window = gtk::Window::builder().child(&content).build();
        window.present();
        pump();
        let [pinned, other] = [(); 2].map(|()| {
            let popover = gtk::Popover::builder().child(&gtk::Entry::new()).build();
            popover.set_parent(&content);
            popover
        });
        pinned.popup();
        pump();
        pinned.popdown();
        pinned.set_autohide(false);
        pinned.popup();
        pump();
        other.popup();
        pump();
        assert!(other.is_mapped() && pinned.is_mapped());
        for popover in [pinned, other] {
            popover.unparent();
        }
        window.destroy();
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn parent_finalizes_after_idle() {
        gtk::init().expect("a display");
        let finalized = Rc::new(Cell::new(0));
        for cycle in 1..=25 {
            let parent = gtk::Button::new();
            let popover = gtk::Popover::new();
            popover.set_parent(&parent);
            watch(&popover, &finalized);
            auto_unparent_on_close(&popover);
            popover.emit_by_name::<()>("closed", &[]);
            assert!(
                popover.parent().is_some(),
                "the action still needs its parent"
            );
            drop((parent, popover));
            pump();
            assert_eq!(finalized.get(), cycle);
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn reopened_popover_keeps_its_parent() {
        gtk::init().expect("a display");
        let button = gtk::Button::new();
        let window = gtk::Window::builder().child(&button).build();
        window.present();
        pump();
        let popover = gtk::Popover::new();
        popover.set_parent(&button);
        auto_unparent_on_close(&popover);
        popover.popup();
        pump();
        popover.popdown();
        popover.popup();
        pump();
        assert!(
            popover.parent().is_some(),
            "an open popover lost its parent"
        );
        popover.popdown();
        pump();
        assert!(popover.parent().is_none());
        window.destroy();
    }
}
