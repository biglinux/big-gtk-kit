// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Changing the page of an `AdwNavigationSplitView` that may close at once.

use gtk::glib;

/// Show the content page of `split`, or its sidebar, when it is collapsed.
///
/// `AdwNavigationSplitView` ends the change in an idle that holds no reference
/// to it (libadwaita 1.4 to 1.10): a window closed by the same click, or before
/// the main loop rests, has it write into freed memory. `split` lives here
/// until that idle has run. A change through the property, a breakpoint's
/// setter or the `navigation` actions does not pass here.
pub fn set_show_content(split: &adw::NavigationSplitView, show: bool) {
    #[expect(
        clippy::disallowed_methods,
        reason = "held below until its idle has run"
    )]
    split.set_show_content(show);
    // Idles of one priority run in the order they were added.
    let split = split.clone();
    glib::idle_add_local_once(move || drop(split));
}

#[cfg(test)]
mod tests {
    use adw::prelude::*;

    use super::*;
    use crate::testing::pump;

    #[test]
    fn split_outlives_its_idle() {
        big_testkit::harness::require_gtk_test(|| {
            adw::init().expect("libadwaita");
            let page = |title: &str| adw::NavigationPage::new(&gtk::Label::new(None), title);
            let split = adw::NavigationSplitView::builder()
                .collapsed(true)
                .sidebar(&page("List"))
                .content(&page("Item"))
                .build();
            let window = gtk::Window::builder().child(&split).build();
            window.present();
            pump();
            let alive = split.downgrade();

            set_show_content(&split, true);
            assert!(split.shows_content());
            drop(split);
            window.destroy();
            drop(window);

            assert!(alive.upgrade().is_some(), "freed before its idle ran");
            pump();
            assert!(alive.upgrade().is_none(), "kept after its idle ran");
        });
    }
}
