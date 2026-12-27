// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Password fields that leave no copy of the password behind.

use adw::prelude::*;
use gtk::glib;
use gtk::glib::translate::ToGlibPtr;

/// Build a password row and release the extra reference libadwaita keeps on its
/// buffer.
///
/// libadwaita 1.9 (`adw_password_entry_row_init`) passes a fresh
/// `gtk_password_entry_buffer_new ()` straight to `gtk_text_set_buffer`, which
/// takes a reference of its own, so the creation reference is never dropped:
/// every row leaves a `GtkPasswordEntryBuffer`, and the password typed into it,
/// behind after it closes. The release is conditional, so a libadwaita that
/// fixes this is left alone instead of being unreferenced twice.
pub fn password_row(builder: adw::builders::PasswordEntryRowBuilder) -> adw::PasswordEntryRow {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place allowed to build it"
    )]
    let row = builder.build();
    let buffer = row
        .delegate()
        .and_then(|delegate| delegate.downcast::<gtk::Text>().ok())
        .map(|text| text.buffer());
    // Held by the GtkText, by the leaked creation reference, and by `buffer` here.
    if let Some(buffer) = buffer.filter(|buffer| buffer.ref_count() == 3) {
        // SAFETY: drops the reference libadwaita created and never released; the
        // GtkText and `buffer` still hold theirs.
        unsafe { glib::gobject_ffi::g_object_unref(buffer.as_ptr().cast()) };
    }
    row
}

/// Take the text of `field`, which is then empty. The returned copy is the
/// caller's to wipe, and the only one made here.
///
/// `EditableExt::text` returns a `GString`, which is freed with the password
/// still in it. GTK keeps what it holds itself (the undo history and the
/// input method's state), which cannot be wiped from outside.
pub fn take_text(field: &impl IsA<gtk::Editable>) -> String {
    // SAFETY: gtk_editable_get_text returns a NUL-terminated string owned by
    // the field and valid until its next change, after the copy is made.
    let text = unsafe {
        std::ffi::CStr::from_ptr(gtk::ffi::gtk_editable_get_text(
            field.upcast_ref::<gtk::Editable>().to_glib_none().0,
        ))
    };
    let taken = text.to_str().unwrap_or_default().to_owned();
    field.set_text("");
    taken
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::testing::{init, watch};

    #[gtk::test]
    #[ignore = "needs a display"]
    fn buffers_finalize_with_their_rows() {
        init();
        let finalized = Rc::new(Cell::new(0));
        for size in [0, 5, 25] {
            for _ in 0..25 {
                let row = password_row(adw::PasswordEntryRow::builder());
                row.set_text(&"x".repeat(size));
                let text = row.delegate().and_downcast::<gtk::Text>().expect("a text");
                watch(&text.buffer(), &finalized);
                drop((text, row));
            }
        }
        assert_eq!(finalized.get(), 75, "password buffers outlived their rows");
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn taken_text_leaves_the_field_empty() {
        init();
        let field = gtk::PasswordEntry::new();
        field.set_text("s3cret ç");
        assert_eq!(take_text(&field), "s3cret ç");
        assert_eq!(field.text(), "");
        assert_eq!(take_text(&field), "");
    }
}
