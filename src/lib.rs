// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! GTK4 building blocks shared by the BigLinux programs. Each one stands in for
//! a toolkit behavior that was measured to leak, stall or look different from
//! program to program, without patching GTK or libadwaita: a fixed library
//! version leaves every workaround here idle.
//!
//! `notice` draws the inline alert, and a failure page's icon, one way in
//! every program.

pub mod accessible;
pub mod alert;
pub mod announce;
pub mod breakpoint;
pub mod capture;
pub mod css;
pub mod dialog;
pub mod dialog_page;
pub mod directory;
pub mod dropdown;
pub mod file_dialog;
pub mod floating;
pub mod focus;
mod font_dialog;
pub mod hover_card;
pub mod immersion;
pub mod list;
#[cfg(target_os = "linux")]
mod lost_frame;
pub mod menu;
pub mod notice;
pub mod painted_side;
pub mod password;
pub mod popover;
pub mod print;
mod shadow;
pub mod side_card;
pub mod slider;
pub mod source;
pub mod split_view;
mod surface;
pub mod switch;
pub mod task;
pub mod timer;
pub mod toggle;
pub mod tooltip;
mod typing;
pub mod view_switcher;
pub mod widget_tree;
pub mod window_handle;

use gtk::glib;
use gtk::glib::translate::IntoGlib;
use gtk::prelude::*;

/// Turn on what every program gets without changing a call site: the
/// tooltip card, the closing-dialog focus fix, a removed widget kept until the
/// focus has left it, the popup-parent release, a window brought back after the
/// graphics driver lost one of its frames, the Cairo window shadows, switches
/// that turn while their window is not drawn, the whole outline of a card that
/// scrolls, Enter on a font of the font dialog, one popover with the
/// pointer's grab at a time and accents that type in the window in use.
///
/// Call once, after GTK and libadwaita are initialized (an application's
/// `startup`). Idempotent.
pub fn install() {
    tooltip::install();
    dialog::install();
    focus::install();
    surface::install();
    #[cfg(target_os = "linux")]
    lost_frame::install();
    shadow::install();
    switch::install();
    list::install();
    font_dialog::install();
    popover::install();
    typing::install();
}

/// Run `callback` with the object and the parameters of every `signal` emission
/// on `T` and its subclasses, for the rest of the process.
fn on_every_emission<T: IsA<glib::Object>>(signal: &str, callback: fn(T, &[glib::Value])) {
    let object_type = T::static_type();
    // A class's signals exist once the class is initialized.
    let _class = glib::Class::<glib::Object>::from_type(object_type);
    let Some(signal) = glib::subclass::SignalId::lookup(signal, object_type) else {
        return;
    };
    unsafe extern "C" fn trampoline<T: IsA<glib::Object>>(
        _hint: *mut glib::gobject_ffi::GSignalInvocationHint,
        n_values: std::ffi::c_uint,
        values: *const glib::gobject_ffi::GValue,
        data: glib::ffi::gpointer,
    ) -> glib::ffi::gboolean {
        // SAFETY: `data` is the function passed below; function and data
        // pointers have the same size on every platform GTK runs on.
        let callback =
            unsafe { std::mem::transmute::<glib::ffi::gpointer, fn(T, &[glib::Value])>(data) };
        // SAFETY: GLib hands `n_values` values, the emitting instance first,
        // which live for the call. `glib::Value` is a transparent `GValue`.
        let values =
            unsafe { std::slice::from_raw_parts(values.cast::<glib::Value>(), n_values as usize) };
        if let Some((instance, parameters)) = values.split_first()
            && let Ok(object) = instance.get::<glib::Object>()
            && let Ok(object) = object.downcast::<T>()
        {
            callback(object, parameters);
        }
        glib::ffi::GTRUE
    }
    // SAFETY: `trampoline::<T>` matches GSignalEmissionHook and reads `data`
    // back as the same function, which lives for the whole program.
    unsafe {
        glib::gobject_ffi::g_signal_add_emission_hook(
            signal.into_glib(),
            0,
            Some(trampoline::<T>),
            callback as *const () as glib::ffi::gpointer,
            None,
        );
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    use gtk::glib;
    use gtk::prelude::*;

    /// Counts its own drops: set as qdata, it drops when the object finalizes,
    /// which a weak reference alone does not prove.
    struct Finalized(Rc<Cell<u32>>);

    impl Drop for Finalized {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    pub fn watch(object: &impl IsA<glib::Object>, count: &Rc<Cell<u32>>) {
        // SAFETY: this key is only ever written with a `Finalized`.
        unsafe { object.set_data("big-gtk-kit-test-finalized", Finalized(count.clone())) };
    }

    pub fn pump() {
        let context = glib::MainContext::default();
        for _ in 0..50 {
            while context.iteration(false) {}
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn init() {
        gtk::init().expect("a display");
        adw::init().expect("libadwaita");
    }
}
