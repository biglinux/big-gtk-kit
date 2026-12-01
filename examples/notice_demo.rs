// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! The four kinds of `big_gtk_kit::notice` beside a failure's status page.
//! `cargo run --example notice_demo`; libadwaita's `ADW_DEBUG_COLOR_SCHEME=prefer-dark`
//! and `ADW_DEBUG_HIGH_CONTRAST=1` show dark and high contrast.

use adw::prelude::*;
use big_gtk_kit::notice::{self, Kind};
use gtk::glib;

fn main() -> glib::ExitCode {
    let app = adw::Application::new(Some("br.com.biglinux.GtkKitNoticeDemo"), Default::default());
    app.connect_activate(|app| {
        let content = gtk::Box::builder().homogeneous(true).build();
        content.append(&notices());
        content.append(&failed_page());
        let view = adw::ToolbarView::new();
        view.add_top_bar(&big_gtk_kit::window_handle::header_bar(
            adw::HeaderBar::builder(),
        ));
        view.set_content(Some(&content));
        adw::ApplicationWindow::builder()
            .application(app)
            .title("Notices")
            .default_width(1280)
            .default_height(720)
            .content(&view)
            .build()
            .present();
    });
    app.run()
}

fn notices() -> adw::Clamp {
    let notices = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .valign(gtk::Align::Center)
        .build();
    notices.append(&notice::build(
        Kind::Accent,
        "A backup runs tonight",
        Some("The computer can stay on; it takes about 20 minutes."),
        None,
    ));
    notices.append(&notice::build(
        Kind::Good,
        "Last backup finished",
        Some("Yesterday at 22:14, 4.2 GB copied."),
        None,
    ));
    notices.append(&notice::build(
        Kind::Warn,
        "The backup disk is almost full",
        Some("Older backups will be removed to make room."),
        Some(&gtk::Button::with_label("Choose what to keep")),
    ));
    notices.append(&notice::build(
        Kind::Bad,
        "The backup disk is not connected",
        Some("Connect it to back up your files."),
        None,
    ));
    adw::Clamp::builder()
        .maximum_size(520)
        .hexpand(true)
        .child(&notices)
        .build()
}

fn failed_page() -> adw::StatusPage {
    let retry = gtk::Button::builder()
        .label("Try again")
        .halign(gtk::Align::Center)
        .css_classes(["pill"])
        .build();
    let failed = adw::StatusPage::builder()
        .icon_name("dialog-error-symbolic")
        .title("The backup failed")
        .description(
            "The disk was removed while copying. Nothing was lost: \
             the last complete backup is from yesterday.",
        )
        .child(&retry)
        .hexpand(true)
        .build();
    notice::set_status_disc(&failed, Some(Kind::Bad));
    failed
}
