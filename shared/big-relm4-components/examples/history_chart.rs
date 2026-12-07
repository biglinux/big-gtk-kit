// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! `HistoryChart` in a card, with a readout under the pointer and the arrow
//! keys. `BIG_DEMO_FOLLOW=1` anchors the card at the pointer, as a panel does.
//!
//! Run:   cargo run -p big-relm4-components --example history_chart

use adw::prelude::*;
use big_relm4_components::chart::{HistoryChart, Ink, Reading, Scale};

/// Seconds between two samples.
const INTERVAL: usize = 2;

fn main() -> gtk::glib::ExitCode {
    let app = adw::Application::builder()
        .application_id("br.com.biglinux.example.history-chart")
        .build();
    app.connect_startup(|_| {
        big_gtk_kit::install();
        big_gtk_kit::tooltip::set_follow_pointer(std::env::var_os("BIG_DEMO_FOLLOW").is_some());
    });
    app.connect_activate(|app| {
        let cards = gtk::Box::builder()
            .spacing(12)
            .margin_top(24)
            .margin_bottom(24)
            .margin_start(24)
            .margin_end(24)
            .homogeneous(true)
            .valign(gtk::Align::Start)
            .build();
        let internet = internet_chart();
        cards.append(&chart_card("Internet", &internet));
        let processor = processor_chart();
        cards.append(&chart_card("Processor", &processor));

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&big_relm4_components::layout::window_handle::header_bar(
            adw::HeaderBar::builder(),
        ));
        toolbar.set_content(Some(&cards));
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("HistoryChart example")
            .default_width(760)
            .default_height(360)
            .content(&toolbar)
            .build();
        // A graph draws only while its owner keeps it: here, the window.
        let charts = [internet, processor];
        window.connect_destroy(move |_| {
            let _ = &charts;
        });
        window.present();
    });
    app.run()
}

/// Two minutes of made-up readings.
fn wave(phase: f64, size: f64) -> Vec<f64> {
    (0..60)
        .map(|index| {
            let t = f64::from(index) + phase;
            size * (1.2 + (t / 5.0).sin() + 0.5 * (t / 1.7).cos()).max(0.1)
        })
        .collect()
}

/// A rate graph: what came in, in the accent, over what went out.
fn internet_chart() -> HistoryChart {
    let chart = HistoryChart::new(&[Ink::Accent, Ink::Quiet], 60, Scale::Auto, 96);
    let (received, sent) = (wave(0.0, 180.0), wave(3.0, 40.0));
    // At rest the graph reads its newest samples, as the readout words them.
    chart.set_description(&format!(
        "Internet: {}, {}",
        kilobytes("receiving", received.last().copied()),
        kilobytes("sending", sent.last().copied())
    ));
    chart.replace(&[received, sent]);
    chart.set_readout(|reading| match reading {
        Reading::Ago(samples) => format!("{} s ago", samples * INTERVAL),
        Reading::Value(0, value) => kilobytes("Receiving", value),
        Reading::Value(_, value) => kilobytes("Sending", value),
    });
    chart
}

/// A percentage graph beside the one that matters, in the text color.
fn processor_chart() -> HistoryChart {
    let chart = HistoryChart::new(&[Ink::Accent], 60, Scale::Fixed(100.0), 96);
    let busy = wave(7.0, 20.0);
    chart.set_description(&format!(
        "Processor: {:.0} % busy",
        busy.last().copied().unwrap_or_default()
    ));
    chart.replace(&[busy]);
    chart.set_neutral(true);
    chart.set_readout(|reading| match reading {
        Reading::Ago(samples) => format!("{} s ago", samples * INTERVAL),
        Reading::Value(_, value) => value.map_or_else(
            || "Busy: no reading".to_owned(),
            |value| format!("Busy {value:.0} %"),
        ),
    });
    chart
}

fn kilobytes(what: &str, value: Option<f64>) -> String {
    value.map_or_else(
        || format!("{what}: no reading"),
        |value| format!("{what} {value:.0} KB/s"),
    )
}

/// A card titled `title` with `chart` along its bottom edge.
fn chart_card(title: &str, chart: &HistoryChart) -> gtk::Box {
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .css_classes(["card"])
        .overflow(gtk::Overflow::Hidden)
        .build();
    card.append(
        &gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .margin_top(16)
            .margin_start(16)
            .css_classes(["heading"])
            .build(),
    );
    card.append(chart.widget());
    card
}
