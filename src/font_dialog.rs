// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Enter on a font of `GtkFontDialog`.

use gtk::glib;
use gtk::prelude::*;

thread_local! {
    static INSTALLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Choose the font Enter is pressed on. Called by [`crate::install`].
///
/// A search that hides the chosen font leaves none chosen, and the first arrow
/// moves only the focus to the list. Enter there closes the dialog with no font
/// and no error (GTK 4.24, still so on `main`), which gtk-rs 0.11 reads as a
/// font: the program crashes. The hook runs before the dialog's own handler.
pub(crate) fn install() {
    if INSTALLED.replace(true) {
        return;
    }
    crate::on_every_emission("activate", |list: gtk::ListView, parameters| {
        let in_font_dialog = glib::Type::from_name("GtkFontChooserWidget")
            .is_some_and(|chooser| list.ancestor(chooser).is_some());
        if in_font_dialog
            && let Some(position) = parameters.first().and_then(|value| value.get::<u32>().ok())
            && let Some(fonts) = list.model().and_downcast::<gtk::SingleSelection>()
        {
            fonts.set_selected(position);
        }
    });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use super::*;

    /// The list of fonts of the dialog on screen, once it is filled.
    fn listed_fonts() -> gtk::ListView {
        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            context.iteration(false);
            let filled = gtk::Window::list_toplevels()
                .iter()
                .filter(|window| window.type_().name() == "GtkFontChooserDialog")
                .flat_map(crate::widget_tree::subtree)
                .filter_map(|widget| widget.downcast::<gtk::ListView>().ok())
                .find(|list| {
                    list.is_mapped() && list.model().is_some_and(|fonts| fonts.n_items() > 1)
                });
            if let Some(list) = filled {
                return list;
            }
        }
        panic!("no font dialog with fonts");
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn entered_font_is_the_answer() {
        crate::testing::init();
        install();
        let answer = Rc::new(RefCell::new(None));
        let answered = answer.clone();
        gtk::FontDialog::new().choose_family(
            gtk::Window::NONE,
            None::<&gtk::pango::FontFamily>,
            gtk::gio::Cancellable::NONE,
            move |family| *answered.borrow_mut() = Some(family),
        );
        let list = listed_fonts();
        let fonts = list
            .model()
            .and_downcast::<gtk::SingleSelection>()
            .expect("one font chosen at a time");
        let family = fonts
            .item(1)
            .and_downcast::<gtk::pango::FontFamily>()
            .expect("a family");
        fonts.set_selected(gtk::INVALID_LIST_POSITION);
        list.emit_by_name::<()>("activate", &[&1u32]);
        crate::testing::pump();
        let answer = answer.borrow_mut().take().expect("an answer");
        assert_eq!(answer.expect("a font").name(), family.name());
    }
}
