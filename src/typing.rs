// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Composed text, such as an accented letter, that goes to the window in use.

use std::sync::OnceLock;

use gtk::glib::translate::{FromGlibPtrFull, FromGlibPtrNone, IntoGlib};
use gtk::prelude::*;
use gtk::{ffi, glib};

/// `glib::WeakRef<gtk::Widget>` on an input context: the widget it types into.
const CLIENT_KEY: &str = "big-gtk-kit-typing-client";
/// `glib::WeakRef<gtk::IMContext>` on a window: the context that takes the input when
/// the window becomes active.
const WAITING_KEY: &str = "big-gtk-kit-typing-waiting";

/// The functions of GTK's Wayland input context that this module stands in front of.
struct Original {
    set_client_widget: unsafe extern "C" fn(*mut ffi::GtkIMContext, *mut ffi::GtkWidget),
    focus_in: unsafe extern "C" fn(*mut ffi::GtkIMContext),
    focus_out: unsafe extern "C" fn(*mut ffi::GtkIMContext),
}

static ORIGINAL: OnceLock<Original> = OnceLock::new();

/// Keep the text the compositor composes in the window in use. Called by
/// [`crate::install`].
///
/// A program has one Wayland text input, which goes to the last field told that it has
/// the focus. A window in the background tells a field so when its focus moves, as when
/// the focused row leaves a list (`gtk_window_root_set_focus`, GTK 4.24 and `main`).
/// Accents, emoji and input methods then type in that window, unseen, a password's
/// letters included. A field of a window in the background waits here for its window.
pub(crate) fn install() {
    if ORIGINAL.get().is_some() {
        return;
    }
    // GTK registers the type at start, where it runs on Wayland.
    let Some(context_type) = glib::Type::from_name("GtkIMContextWayland") else {
        return;
    };
    // SAFETY: the type is a class. The reference is never given back, so the class
    // stays where it is.
    let class = unsafe { glib::gobject_ffi::g_type_class_ref(context_type.into_glib()) }
        .cast::<ffi::GtkIMContextClass>();
    // SAFETY: GtkIMContextWayland derives from GtkIMContext. GTK calls these functions
    // on its main thread, where this runs.
    let class = unsafe { &mut *class };
    let (Some(set_client_widget), Some(focus_in), Some(focus_out)) =
        (class.set_client_widget, class.focus_in, class.focus_out)
    else {
        return;
    };
    let original = Original {
        set_client_widget,
        focus_in,
        focus_out,
    };
    if ORIGINAL.set(original).is_ok() {
        class.set_client_widget = Some(set_client_widget_noted);
        class.focus_in = Some(focus_in_when_active);
        class.focus_out = Some(focus_out_forgotten);
    }
}

unsafe extern "C" fn set_client_widget_noted(
    context: *mut ffi::GtkIMContext,
    widget: *mut ffi::GtkWidget,
) {
    // A context on its way out clears its widget, and takes no reference by then.
    if !widget.is_null() {
        // SAFETY: GTK passes a live context and a live widget, on its main thread.
        // CLIENT_KEY holds a `WeakRef<gtk::Widget>` (see its definition). A widget still
        // in its constructor keeps its floating reference: `from_glib_none` would take it,
        // and dropping it would free the widget.
        unsafe {
            glib::gobject_ffi::g_object_ref(widget.cast());
            let client = gtk::Widget::from_glib_full(widget).downgrade();
            gtk::IMContext::from_glib_none(context).set_data(CLIENT_KEY, client);
        }
    }
    if let Some(original) = ORIGINAL.get() {
        // SAFETY: the arguments are GTK's own.
        unsafe { (original.set_client_widget)(context, widget) };
    }
}

unsafe extern "C" fn focus_in_when_active(context: *mut ffi::GtkIMContext) {
    // SAFETY: GTK passes a live context.
    let held = unsafe { gtk::IMContext::from_glib_none(context) };
    if let Some(window) = window_of(&held).filter(|window| !window.is_active()) {
        wait_for(&window, &held);
    } else if let Some(original) = ORIGINAL.get() {
        // SAFETY: the argument is GTK's own.
        unsafe { (original.focus_in)(context) };
    }
}

unsafe extern "C" fn focus_out_forgotten(context: *mut ffi::GtkIMContext) {
    // SAFETY: GTK passes a live context.
    let held = unsafe { gtk::IMContext::from_glib_none(context) };
    if let Some(window) = window_of(&held)
        && waiting_in(&window).as_ref() == Some(&held)
    {
        set_waiting(&window, None);
    }
    if let Some(original) = ORIGINAL.get() {
        // SAFETY: the argument is GTK's own.
        unsafe { (original.focus_out)(context) };
    }
}

/// Give `context` the input once `window` is active, if its field is still there. The
/// field may lack the focus: a list that searches as one types has its search field's
/// context answer for it (`gtk_search_entry_set_key_capture_widget`).
fn wait_for(window: &gtk::Window, context: &gtk::IMContext) {
    // SAFETY: WAITING_KEY holds a `WeakRef<gtk::IMContext>` (see its definition).
    let followed = unsafe { window.data::<glib::WeakRef<gtk::IMContext>>(WAITING_KEY) }.is_some();
    set_waiting(window, Some(context));
    if followed {
        return;
    }
    window.connect_is_active_notify(|window| {
        if window.is_active()
            && let Some(context) = waiting_in(window)
        {
            set_waiting(window, None);
            if window_of(&context).as_ref() == Some(window) {
                context.focus_in();
            }
        }
    });
}

/// The window of the widget `context` types into.
fn window_of(context: &gtk::IMContext) -> Option<gtk::Window> {
    client_of(context)?.root()?.downcast().ok()
}

fn client_of(context: &gtk::IMContext) -> Option<gtk::Widget> {
    // SAFETY: CLIENT_KEY holds a `WeakRef<gtk::Widget>` (see its definition).
    let client = unsafe {
        context
            .data::<glib::WeakRef<gtk::Widget>>(CLIENT_KEY)?
            .as_ref()
    };
    client.upgrade()
}

fn waiting_in(window: &gtk::Window) -> Option<gtk::IMContext> {
    // SAFETY: WAITING_KEY holds a `WeakRef<gtk::IMContext>` (see its definition).
    let waiting = unsafe {
        window
            .data::<glib::WeakRef<gtk::IMContext>>(WAITING_KEY)?
            .as_ref()
    };
    waiting.upgrade()
}

fn set_waiting(window: &gtk::Window, context: Option<&gtk::IMContext>) {
    let waiting = glib::WeakRef::<gtk::IMContext>::new();
    waiting.set(context);
    // SAFETY: WAITING_KEY holds a `WeakRef<gtk::IMContext>` (see its definition).
    unsafe { window.set_data(WAITING_KEY, waiting) };
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use big_testkit::harness::{pump_until, require_gtk_test};
    use gtk::glib::translate::{FromGlibPtrNone, IntoGlib};
    use gtk::prelude::*;
    use gtk::{ffi, glib};

    use super::install;
    use crate::focus::holds_focus;

    thread_local! {
        static TOOK: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "C" fn record(context: *mut ffi::GtkIMContext) {
        TOOK.with_borrow_mut(|took| took.push(context as usize));
    }

    /// How many times a field took the input since the last call.
    fn takes() -> usize {
        TOOK.take().len()
    }

    /// Put [`record`] in place of what gives a field the input. Called before
    /// [`install`], which then stands in front of it.
    fn record_input() {
        if super::ORIGINAL.get().is_some() {
            return;
        }
        let context = glib::Type::from_name("GtkIMContextWayland").expect("GTK on Wayland");
        // SAFETY: the type is a class derived from GtkIMContext, used on GTK's thread.
        unsafe {
            let class = glib::gobject_ffi::g_type_class_ref(context.into_glib())
                .cast::<ffi::GtkIMContextClass>();
            (*class).focus_in = Some(record);
        }
    }

    /// A field that types through the Wayland text input, which the test session turns off.
    fn field() -> gtk::Entry {
        gtk::Entry::builder().im_module("wayland").build()
    }

    fn window_with(child: &impl IsA<gtk::Widget>) -> gtk::Window {
        let window = gtk::Window::builder().child(child).build();
        window.present();
        assert!(pump_until(|| window.is_active()), "the window came up");
        window
    }

    #[test]
    fn background_field_waits_for_its_window() {
        require_gtk_test(|| {
            record_input();
            install();
            let editor = field();
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let field = field();
            let row = gtk::Button::with_label("Row");
            column.append(&row);
            column.append(&field);
            let behind = window_with(&column);
            assert!(row.grab_focus());
            let front = window_with(&editor);
            assert!(editor.grab_focus() || editor.has_focus());
            assert!(pump_until(|| !behind.is_active()), "one window is in use");
            assert!(takes() >= 1, "the field in use takes the input");

            row.set_visible(false);
            assert!(pump_until(|| holds_focus(&field)), "the focus moved behind");
            assert_eq!(takes(), 0, "the window in use keeps the input");

            front.destroy();
            assert!(pump_until(|| behind.is_active()), "the window came back");
            assert_eq!(takes(), 1, "its field takes the input");
            behind.destroy();
        });
    }

    #[test]
    fn field_left_behind_is_forgotten() {
        require_gtk_test(|| {
            record_input();
            install();
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let field = field();
            let row = gtk::Button::with_label("Row");
            column.append(&row);
            column.append(&field);
            let behind = window_with(&column);
            assert!(row.grab_focus());
            let front = window_with(&gtk::Button::with_label("Front"));
            assert!(pump_until(|| !behind.is_active()), "one window is in use");
            assert!(field.grab_focus());
            assert!(row.grab_focus());
            takes();

            front.destroy();
            assert!(pump_until(|| behind.is_active()), "the window came back");
            assert_eq!(takes(), 0, "no field has the focus");
            behind.destroy();
        });
    }

    #[test]
    fn field_taken_away_is_forgotten() {
        require_gtk_test(|| {
            record_input();
            install();
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let field = field();
            let row = gtk::Button::with_label("Row");
            column.append(&row);
            column.append(&field);
            let behind = window_with(&column);
            assert!(row.grab_focus());
            let front = window_with(&gtk::Button::with_label("Front"));
            assert!(pump_until(|| !behind.is_active()), "one window is in use");
            assert!(field.grab_focus());
            column.remove(&field);
            takes();

            front.destroy();
            assert!(pump_until(|| behind.is_active()), "the window came back");
            assert_eq!(takes(), 0, "the field left the window");
            behind.destroy();
        });
    }

    /// The focus is on a row of a list whose search field takes what is typed.
    #[test]
    fn capturing_field_takes_the_input() {
        require_gtk_test(|| {
            record_input();
            install();
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let search = gtk::SearchEntry::new();
            search
                .delegate()
                .and_downcast::<gtk::Text>()
                .expect("a text field")
                .set_im_module(Some("wayland"));
            let row = gtk::Button::with_label("Row");
            column.append(&search);
            column.append(&row);
            search.set_key_capture_widget(Some(&column));
            let window = gtk::Window::builder().child(&column).build();
            gtk::prelude::GtkWindowExt::set_focus(&window, Some(&row));
            takes();

            window.present();
            assert!(pump_until(|| window.is_active()), "the window came up");
            assert!(row.is_focus());
            assert_eq!(takes(), 1, "the search field takes the input");
            window.destroy();
        });
    }

    /// A field sets itself as the client from its constructor.
    #[test]
    fn client_keeps_its_floating_reference() {
        require_gtk_test(|| {
            record_input();
            install();
            let context = glib::Type::from_name("GtkIMContextWayland").expect("GTK on Wayland");
            let context = glib::Object::with_type(context)
                .downcast::<gtk::IMContext>()
                .expect("an input context");
            // SAFETY: a new widget, whose floating reference is sunk and dropped here.
            unsafe {
                let field = ffi::gtk_text_new();
                ffi::gtk_im_context_set_client_widget(context.as_ptr(), field);
                assert_ne!(glib::gobject_ffi::g_object_is_floating(field.cast()), 0);
                ffi::gtk_im_context_set_client_widget(context.as_ptr(), std::ptr::null_mut());
                drop(gtk::Widget::from_glib_none(field));
            }
        });
    }
}
