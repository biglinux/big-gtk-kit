// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! One popover with the grab at a time, and transient ones that unparent
//! themselves.

use std::cell::RefCell;
use std::sync::OnceLock;

use gtk::glib::translate::{IntoGlib, from_glib_none};
use gtk::prelude::*;
use gtk::{glib, glib::gobject_ffi};

use crate::widget_tree::subtree;

type Show = unsafe extern "C" fn(*mut gtk::ffi::GtkWidget);

/// What `GtkPopover` itself does on `show`.
static GTK_SHOW: OnceLock<Show> = OnceLock::new();

thread_local! {
    /// The popovers shown with the grab; closed ones leave when the next is shown.
    static SHOWN: RefCell<Vec<glib::WeakRef<gtk::Popover>>> = const { RefCell::new(Vec::new()) };
    /// The refused popovers whose `closed` is being answered.
    static REFUSING: RefCell<Vec<gtk::Popover>> = const { RefCell::new(Vec::new()) };
}

/// Let one popover have the grab at a time, with the ones inside it. A drop-down
/// turns this on by itself, for a program without [`crate::install`].
///
/// GDK refuses a popup that takes the grab unless its parent is the popup that
/// took it last, and keeps the grab it took for it: no window of the program
/// answers a click after that. A popover about to show closes the ones it is not
/// inside of; where GDK would still refuse it, as inside a popover without
/// `autohide` that a menu holds, it stays closed.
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
    // Those a program opened first, each after the one it is inside of.
    let open = gtk::Window::list_toplevels()
        .into_iter()
        .flat_map(|window| subtree(&window))
        .filter_map(|widget| widget.downcast::<gtk::Popover>().ok())
        .filter(has_grab)
        .map(|popover| popover.downgrade());
    SHOWN.with_borrow_mut(|shown| shown.extend(open));
}

/// `GtkPopover`'s `show`; a subclass with its own chains up to it.
unsafe extern "C" fn show(widget: *mut gtk::ffi::GtkWidget) {
    // SAFETY: GTK shows a live popover through its own class.
    let popover: gtk::Popover = unsafe { from_glib_none(widget.cast::<gtk::ffi::GtkPopover>()) };
    if popover.is_autohide() {
        let free = close_beside(&popover);
        if popover.is_visible() {
            return; // Shown by what closed.
        }
        if !free {
            // Releases the button that asked for it, once: what answers `closed`
            // may ask again.
            if !REFUSING.with_borrow(|refusing| refusing.contains(&popover)) {
                release_button(&popover);
                REFUSING.with_borrow_mut(|refusing| refusing.push(popover.clone()));
                popover.emit_by_name::<()>("closed", &[]);
                REFUSING.with_borrow_mut(Vec::pop);
            }
            return;
        }
        SHOWN.with_borrow_mut(|shown| {
            shown.retain(|it| it.upgrade().is_some_and(|it| has_grab(&it)));
            shown.push(popover.downgrade());
        });
    }
    if let Some(gtk_show) = GTK_SHOW.get() {
        // SAFETY: the function this one stands in for, with its own argument.
        unsafe { gtk_show(widget) };
    }
}

/// Leave the menu button the refused `popover` hangs from as a closed one, to
/// the eye and to screen readers. In an idle: `GtkMenuButton` says it is open
/// once the call that asked for its popover returns, shown or not.
fn release_button(popover: &gtk::Popover) {
    let Some(button) = popover.parent().and_downcast::<gtk::MenuButton>() else {
        return;
    };
    glib::idle_add_local_once(move || {
        if button.popover().is_none_or(|own| !own.is_visible()) {
            button.reset_state(gtk::AccessibleState::Expanded);
            // Last: what hears it may open the menu.
            button.set_active(false);
        }
    });
}

fn has_grab(popover: &gtk::Popover) -> bool {
    popover.is_visible() && popover.is_autohide()
}

/// The popover shown last of those with the grab that `wanted` accepts.
fn newest(wanted: impl Fn(&gtk::Popover) -> bool) -> Option<gtk::Popover> {
    SHOWN.with_borrow(|shown| {
        let mut newest_first = shown.iter().rev().filter_map(glib::WeakRef::upgrade);
        newest_first.find(|it| has_grab(it) && wanted(it))
    })
}

/// Close the popovers `popover` is not inside of, and return whether GDK then
/// gives it the grab.
fn close_beside(popover: &gtk::Popover) -> bool {
    let mut closed = Vec::new();
    // Looked up again after each one: what closes may open another.
    while let Some(other) = newest(|it| it != popover && !popover.is_ancestor(it)) {
        if closed.contains(&other) {
            return false; // It opens itself again.
        }
        // `popdown` would close the menu both hang from too.
        other.set_visible(false);
        closed.push(other);
    }
    let surface = popover.parent().and_then(|parent| parent.native());
    newest(|it| it != popover).is_none_or(|holder| surface == Some(holder.upcast()))
}

/// Unparent `popover` once it closes, so a menu made per click does not pin
/// itself and its children to the widget it was attached to.
///
/// GTK 4 does not unparent a popover attached with `set_parent` when that
/// widget is disposed: the parent finalizes "with children left" and the live
/// popover keeps its whole subtree, one per use, forever. Call this right
/// after `set_parent` on a transient popover; for one kept and opened again, use
/// [`unparent_on_parent_teardown`].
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

/// Unparent `popover` when `parent` leaves its window or is destroyed, for a
/// popover its owner keeps and opens again.
///
/// GTK leaves this to the parent's `dispose`, which only a subclass can
/// extend: otherwise the parent finalizes "with children left" and the popover
/// leaks. A parent that was never shown does not unrealize, and one that
/// something else still holds is not destroyed yet, so both are watched.
///
/// A parent put back in a window (a tab moved, a window hidden and shown) gets
/// the popover back: GTK aborts on a `popup()` with no window under it. The
/// popover is held weakly.
pub fn unparent_on_parent_teardown(
    parent: &impl IsA<gtk::Widget>,
    popover: &impl IsA<gtk::Popover>,
) {
    let parent = parent.as_ref();
    let popover = popover.as_ref().downgrade();
    let attached = popover.clone();
    parent.connect_realize(move |parent| {
        if let Some(popover) = attached.upgrade()
            && popover.parent().is_none()
        {
            popover.set_parent(parent);
        }
    });
    let attached = popover.clone();
    parent.connect_unrealize(move |_| release(&attached));
    parent.connect_destroy(move |_| release(&popover));
}

fn release(popover: &glib::WeakRef<gtk::Popover>) {
    if let Some(popover) = popover.upgrade()
        && popover.parent().is_some()
    {
        popover.popdown();
        popover.unparent();
    }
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
        // As in every menu: `popdown` of a popover inside it closes it too.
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
    fn popover_open_before_install_closes() {
        gtk::init().expect("a display");
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let window = gtk::Window::builder().child(&content).build();
        window.present();
        pump();
        let [before, after] = [(); 2].map(|()| {
            let popover = gtk::Popover::builder().child(&gtk::Entry::new()).build();
            popover.set_parent(&content);
            popover
        });
        before.popup();
        pump();
        install();
        after.popup();
        pump();
        assert!(after.is_mapped() && !before.is_visible());
        for popover in [before, after] {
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
    fn menu_inside_a_pinned_one_stays_closed() {
        gtk::init().expect("a display");
        install();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let window = gtk::Window::builder().child(&content).build();
        window.present();
        pump();
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let [button, beside] = [(); 2].map(|()| {
            let button = gtk::MenuButton::builder()
                .popover(&gtk::Popover::builder().child(&gtk::Entry::new()).build())
                .build();
            buttons.append(&button);
            button
        });
        let inner = button.popover().expect("the popover of the button");
        let pinned = gtk::Popover::builder()
            .autohide(false)
            .child(&buttons)
            .build();
        let entry = gtk::Entry::new();
        let menu = gtk::Popover::builder().child(&entry).build();
        menu.set_parent(&content);
        pinned.set_parent(&entry);
        menu.popup();
        pinned.popup();
        pump();
        let (asks_itself, asks_beside) = (button.clone(), beside.clone());
        let asked_again = inner.connect_closed(move |inner| {
            inner.popup();
            asks_itself.popup();
            asks_beside.popup();
        });
        button.popup();
        pump();
        assert!(!inner.is_visible() && !button.is_active() && !beside.is_active());
        for button in [&button, &beside] {
            assert!(
                !gtk::test_accessible_has_state(button, gtk::AccessibleState::Expanded),
                "a button whose menu stayed closed says it is open"
            );
        }
        inner.disconnect(asked_again);
        assert!(menu.is_mapped() && pinned.is_mapped());
        menu.popdown();
        pump();
        for popover in [pinned, menu] {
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

    /// A control moved between boxes keeps a popover that still opens, while a
    /// parent that only leaves the tree lets its popover go.
    #[test]
    fn popover_survives_parent_reparent() {
        big_testkit::harness::require_gtk_test(|| {
            let first = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            let second = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            row.append(&first);
            row.append(&second);
            let window = gtk::Window::new();
            window.set_child(Some(&row));
            let button = gtk::Button::new();
            first.append(&button);
            let popover = gtk::Popover::new();
            popover.set_parent(&button);
            unparent_on_parent_teardown(&button, &popover);
            window.present();
            assert!(button.is_realized());

            button.unparent();
            second.append(&button);
            assert_eq!(popover.parent().as_ref(), Some(button.upcast_ref()));

            let detached_parent = gtk::Button::new();
            let detached = gtk::Popover::new();
            detached.set_parent(&detached_parent);
            unparent_on_parent_teardown(&detached_parent, &detached);
            second.append(&detached_parent);
            second.remove(&detached_parent);
            assert!(detached.parent().is_none());
            window.destroy();
        });
    }
}
