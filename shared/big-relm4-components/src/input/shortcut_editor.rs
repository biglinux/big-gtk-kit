// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Shared shortcut editor with click-to-rebind capture.
//!
//! Rows are grouped by section in the order the sections first appear:
//! editable rows first, then the fixed rows a widget owns.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use big_gtk_kit::tooltip::name_control;
use gtk::glib::translate::IntoGlib;
use gtk::{gdk, glib};
use relm4::{Component, ComponentParts, ComponentSender};

use super::shortcut_search::ShortcutSearch;

/// Where a row the editor made keeps its accelerators, for [`search_finds_row`].
const ROW_ACCELS: &str = "big-shortcut-editor-accels";

/// One editable shortcut row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BigShortcutEntry {
    /// User-visible title of the section that lists the row.
    pub section: String,
    /// User-visible row title.
    pub title: String,
    /// Stable action id used by persistence.
    pub action: String,
    /// Default GTK accelerators.
    pub default_accels: Vec<String>,
    /// Current GTK accelerators after custom overrides; none when the shortcut
    /// is off.
    pub current_accels: Vec<String>,
    /// Keys accepted by this row's capture dialog.
    pub capture_policy: BigShortcutCapturePolicy,
}

impl BigShortcutEntry {
    /// Create an editable shortcut entry; an empty accelerator is left out.
    pub fn new(
        section: impl Into<String>,
        title: impl Into<String>,
        action: impl Into<String>,
        default_accels: impl IntoIterator<Item = impl Into<String>>,
        current_accels: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            section: section.into(),
            title: title.into(),
            action: action.into(),
            default_accels: written_accels(default_accels),
            current_accels: written_accels(current_accels),
            capture_policy: BigShortcutCapturePolicy::Any,
        }
    }

    /// Restrict which kind of key the capture dialog accepts.
    #[must_use]
    pub const fn with_capture_policy(mut self, capture_policy: BigShortcutCapturePolicy) -> Self {
        self.capture_policy = capture_policy;
        self
    }
}

fn written_accels(accels: impl IntoIterator<Item = impl Into<String>>) -> Vec<String> {
    accels
        .into_iter()
        .map(Into::into)
        .filter(|accel| !accel.is_empty())
        .collect()
}

/// Key shape accepted by one shortcut editor row.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum BigShortcutCapturePolicy {
    /// Accept bare keys and modified shortcuts.
    #[default]
    Any,
    /// Require Ctrl, Alt, or Shift, for application/window accelerators.
    ModifiedKey,
}

/// A row of keys a widget handles itself: listed with its section, never
/// rebound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BigShortcutFixedRow {
    /// User-visible title of the section that lists the row.
    pub section: String,
    /// User-visible row title.
    pub title: String,
    /// GTK accelerators; a row without one is not shown.
    pub accels: Vec<String>,
}

impl BigShortcutFixedRow {
    /// Create a fixed shortcut row.
    pub fn new(section: impl Into<String>, title: impl Into<String>, accels: Vec<String>) -> Self {
        Self {
            section: section.into(),
            title: title.into(),
            accels,
        }
    }
}

/// Text supplied by the app for the shortcut editor controls.
#[derive(Debug, Clone)]
pub struct BigShortcutEditorLabels {
    /// Tooltip/name for the rebind button.
    pub change: String,
    /// Tooltip/name for the reset button.
    pub reset: String,
    /// Capture dialog title.
    pub capture_title: String,
    /// Capture dialog hint.
    pub capture_hint: String,
    /// Sentence naming the shortcut that already has the key, with `{owner}`.
    pub conflict: String,
    /// Capture dialog button that takes the key from its owner.
    pub replace: String,
    /// Capture dialog button that leaves the shortcut as it was.
    pub cancel: String,
    /// What a row with no key shows.
    pub disabled: String,
    /// Error shown when a modified-key row receives a bare key.
    pub modified_key_required: String,
}

impl BigShortcutEditorLabels {
    /// Translate the standard shortcut-editor vocabulary at the app boundary.
    #[must_use]
    pub fn translated(gettext: impl Fn(&str) -> String) -> Self {
        Self {
            change: gettext("Change shortcut"),
            reset: gettext("Reset shortcut"),
            capture_title: gettext("Set Shortcut"),
            capture_hint: gettext(
                "Press the new shortcut, Backspace to turn it off, or Esc to cancel.",
            ),
            conflict: gettext("“{owner}” already uses this shortcut."),
            replace: gettext("Replace"),
            cancel: gettext("Cancel"),
            disabled: gettext("Disabled"),
            modified_key_required: gettext("Press a shortcut with Ctrl, Alt, or Shift."),
        }
    }
}

/// A persisted shortcut change requested by the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BigShortcutChange {
    /// Action id being changed.
    pub action: String,
    /// Every accelerator it has from here on; none turns the shortcut off.
    pub accels: Vec<String>,
}

/// One shortcut that participates in conflict detection without being editable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BigShortcutReservation {
    /// User-visible owner name shown when a conflict is detected.
    pub title: String,
    /// Reserved GTK accelerator.
    pub accel: String,
}

impl BigShortcutReservation {
    /// Create a reserved shortcut.
    pub fn new(title: impl Into<String>, accel: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            accel: accel.into(),
        }
    }
}

/// Initialization data for [`BigShortcutEditor`].
#[derive(Debug, Clone)]
pub struct BigShortcutEditorInit {
    /// Preferences page title.
    pub title: String,
    /// Editable shortcut bindings.
    pub entries: Vec<BigShortcutEntry>,
    /// Keys widgets handle, listed after the editable rows of their section.
    pub fixed_rows: Vec<BigShortcutFixedRow>,
    /// Non-editable bindings used for conflict detection.
    pub reservations: Vec<BigShortcutReservation>,
    /// User-visible labels and accelerator formatter.
    pub labels: BigShortcutEditorLabels,
}

impl BigShortcutEditorInit {
    /// Build editor initialization data without fixed rows or reserved
    /// shortcuts.
    pub fn new(
        title: impl Into<String>,
        entries: Vec<BigShortcutEntry>,
        labels: BigShortcutEditorLabels,
    ) -> Self {
        Self {
            title: title.into(),
            entries,
            fixed_rows: Vec::new(),
            reservations: Vec::new(),
            labels,
        }
    }

    /// List keys widgets handle in their sections.
    #[must_use]
    pub fn with_fixed_rows(mut self, fixed_rows: Vec<BigShortcutFixedRow>) -> Self {
        self.fixed_rows = fixed_rows;
        self
    }

    /// Add non-editable shortcuts to conflict detection.
    #[must_use]
    pub fn with_reservations(mut self, reservations: Vec<BigShortcutReservation>) -> Self {
        self.reservations = reservations;
        self
    }
}

/// Typed messages accepted by [`BigShortcutEditor`].
#[derive(Debug, Clone)]
pub enum BigShortcutEditorInput {
    /// Begin keyboard capture for one stable action ID.
    BeginCapture(String),
    /// Reset one action to its default accelerators.
    Reset(String),
    /// Commit an accelerator captured by the shared dialog; empty turns the
    /// shortcut off.
    CommitCapture(String),
    /// Give the captured accelerator to the active row and take it from the
    /// row that had it, which keeps its other ones.
    ReplaceConflict,
    /// Cancel the active keyboard capture.
    CancelCapture,
    /// The capture dialog closed other than by the editor ending the capture.
    CaptureClosed,
}

/// Typed events emitted by [`BigShortcutEditor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BigShortcutEditorOutput {
    /// A valid binding change that the application should persist.
    Changed(BigShortcutChange),
    /// A proposed binding was rejected because a shortcut nobody can change
    /// owns it.
    ConflictRejected {
        /// The action whose binding was being changed.
        action: String,
        /// The action that owns the binding.
        owner: String,
    },
    /// Capture ended without changing the active action.
    CaptureCancelled {
        /// The action whose binding was being captured.
        action: String,
    },
}

/// Shared stateful shortcut editor component.
pub struct BigShortcutEditor {
    rows: Vec<BigShortcutRow>,
    reservations: Vec<BigShortcutReservation>,
    labels: BigShortcutEditorLabels,
    active_action: Option<String>,
    /// The accelerator another editable row holds, while the capture dialog
    /// offers to replace it.
    contested_accel: Option<String>,
}

struct BigShortcutRow {
    action: String,
    default_accels: Vec<String>,
    title: String,
    capture_policy: BigShortcutCapturePolicy,
    row: adw::ActionRow,
    current_label: gtk::Label,
    reset_button: gtk::Button,
    current_accels: Vec<String>,
}

impl BigShortcutRow {
    fn holds(&self, pressed: &AccelMatch) -> bool {
        self.current_accels
            .iter()
            .any(|accel| accel_match(accel).as_ref() == Some(pressed))
    }

    /// Show the row's accelerators, and Reset while they are not its defaults.
    fn show_accels(&self, labels: &BigShortcutEditorLabels) {
        let is_default = self.current_accels.len() == self.default_accels.len()
            && std::iter::zip(&self.current_accels, &self.default_accels)
                .all(|(current, default)| same_accel(current, default));
        self.reset_button.set_visible(!is_default);
        self.current_label
            .set_label(&if self.current_accels.is_empty() {
                labels.disabled.clone()
            } else {
                shown_keys(&self.current_accels)
            });
        keep_accels(&self.row, self.current_accels.clone());
    }
}

/// Internal widget collection maintained by the Relm4 component runtime.
pub struct BigShortcutEditorWidgets {
    dialog: adw::Dialog,
    capture_title: gtk::Label,
    conflict_label: gtk::Label,
    replace_button: gtk::Button,
    capture_content: gtk::Box,
    /// Set while [`close_capture`] closes the dialog.
    closing_itself: Rc<Cell<bool>>,
}

impl Component for BigShortcutEditor {
    type Init = BigShortcutEditorInit;
    type Input = BigShortcutEditorInput;
    type Output = BigShortcutEditorOutput;
    type CommandOutput = ();
    type Root = adw::PreferencesPage;
    type Widgets = BigShortcutEditorWidgets;

    fn init_root() -> Self::Root {
        adw::PreferencesPage::new()
    }

    fn init(
        init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        root.set_title(&init.title);
        let mut sections: Vec<&str> = Vec::new();
        let titles = init.entries.iter().map(|entry| entry.section.as_str());
        for section in titles.chain(init.fixed_rows.iter().map(|row| row.section.as_str())) {
            if !sections.contains(&section) {
                sections.push(section);
            }
        }
        let mut rows = Vec::new();
        for section in sections {
            let group = adw::PreferencesGroup::builder().title(section).build();
            let mut has_rows = false;
            for entry in init.entries.iter().filter(|entry| entry.section == section) {
                let editor_row = shortcut_row(entry, &init.labels, &sender);
                group.add(&editor_row.row);
                rows.push(editor_row);
                has_rows = true;
            }
            for fixed in init.fixed_rows.iter().filter(|row| row.section == section) {
                let accels = written_accels(fixed.accels.iter().cloned());
                if accels.is_empty() {
                    continue;
                }
                let row = adw::ActionRow::builder()
                    .use_markup(false)
                    .title(fixed.title.as_str())
                    .build();
                let label = gtk::Label::new(Some(&shown_keys(&accels)));
                label.add_css_class("dimmed");
                row.add_suffix(&label);
                keep_accels(&row, accels);
                group.add(&row);
                has_rows = true;
            }
            if has_rows {
                root.add(&group);
            }
        }
        let widgets = capture_dialog(&init.labels, &sender);
        let model = Self {
            rows,
            reservations: init.reservations,
            labels: init.labels,
            active_action: None,
            contested_accel: None,
        };
        ComponentParts { model, widgets }
    }

    fn update_with_view(
        &mut self,
        widgets: &mut Self::Widgets,
        message: Self::Input,
        sender: ComponentSender<Self>,
        root: &Self::Root,
    ) {
        match message {
            BigShortcutEditorInput::BeginCapture(action) => {
                self.begin_capture(widgets, root, action);
            }
            BigShortcutEditorInput::Reset(action) => {
                self.commit_default(&sender, &action);
            }
            BigShortcutEditorInput::CommitCapture(accel) => {
                self.commit_capture(widgets, &sender, accel);
            }
            BigShortcutEditorInput::ReplaceConflict => {
                self.replace_conflict(widgets, &sender);
            }
            BigShortcutEditorInput::CancelCapture => {
                if self.end_capture(&sender) {
                    close_capture(widgets);
                }
            }
            BigShortcutEditorInput::CaptureClosed => {
                self.end_capture(&sender);
            }
        }
    }
}

fn shortcut_row(
    entry: &BigShortcutEntry,
    labels: &BigShortcutEditorLabels,
    sender: &ComponentSender<BigShortcutEditor>,
) -> BigShortcutRow {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(entry.title.as_str())
        .build();
    let current_label = gtk::Label::builder().xalign(1.0).build();
    current_label.add_css_class("dimmed");

    let change_button = gtk::Button::builder()
        .icon_name("input-keyboard-symbolic")
        .valign(gtk::Align::Center)
        .build();
    name_control(&change_button, &labels.change);

    let reset_button = gtk::Button::builder()
        .icon_name("edit-undo-symbolic")
        .valign(gtk::Align::Center)
        .build();
    name_control(&reset_button, &labels.reset);

    let action = entry.action.clone();
    let sender_for_change = sender.input_sender().clone();
    change_button.connect_clicked(move |_| {
        let _ = sender_for_change.send(BigShortcutEditorInput::BeginCapture(action.clone()));
    });
    let action = entry.action.clone();
    let sender_for_reset = sender.input_sender().clone();
    reset_button.connect_clicked(move |_| {
        let _ = sender_for_reset.send(BigShortcutEditorInput::Reset(action.clone()));
    });

    row.add_suffix(&current_label);
    row.add_suffix(&change_button);
    row.add_suffix(&reset_button);
    // Activating the row changes the shortcut, as its button does.
    row.set_activatable_widget(Some(&change_button));
    let editor_row = BigShortcutRow {
        action: entry.action.clone(),
        default_accels: entry.default_accels.clone(),
        title: entry.title.clone(),
        capture_policy: entry.capture_policy,
        row,
        current_label,
        reset_button,
        current_accels: entry.current_accels.clone(),
    };
    editor_row.show_accels(labels);
    editor_row
}

fn keep_accels(row: &adw::ActionRow, accels: Vec<String>) {
    // SAFETY: `ROW_ACCELS` only ever holds a `Vec<String>`, here and in
    // `search_finds_row`.
    unsafe { row.set_data(ROW_ACCELS, accels) };
}

/// Whether `search` finds `row` of a [`BigShortcutEditor`] page: by its title,
/// or by its keys when the editor made it, as `ctrl+t` finds Ctrl+T.
#[must_use]
pub fn search_finds_row(search: &ShortcutSearch, row: &adw::PreferencesRow) -> bool {
    // SAFETY: `ROW_ACCELS` only ever holds a `Vec<String>` (`keep_accels`), which
    // the row owns while it lives.
    let accels: Vec<String> = unsafe { row.data::<Vec<String>>(ROW_ACCELS) }
        .map(|accels| {
            // SAFETY: the row holds the list while it lives.
            unsafe { accels.as_ref() }.clone()
        })
        .unwrap_or_default();
    let parsed: Vec<(gdk::Key, gdk::ModifierType)> = accels
        .iter()
        .map(String::as_str)
        .filter_map(gtk::accelerator_parse)
        .collect();
    let names: Vec<(gdk::ModifierType, String)> = parsed
        .iter()
        .filter_map(|(key, modifiers)| Some((*modifiers, key.name()?.to_string())))
        .collect();
    let keys: Vec<(gdk::ModifierType, &str)> = names
        .iter()
        .map(|(modifiers, name)| (*modifiers, name.as_str()))
        .collect();
    // The keys as the row shows them, in the person's language.
    let label = parsed
        .iter()
        .map(|(key, modifiers)| gtk::accelerator_get_label(*key, *modifiers).to_string())
        .collect::<Vec<_>>()
        .join(" ");
    search.finds(&row.title(), &label, &keys)
}

fn capture_dialog(
    labels: &BigShortcutEditorLabels,
    sender: &ComponentSender<BigShortcutEditor>,
) -> BigShortcutEditorWidgets {
    // Kept with the editor and presented again for every capture, so its
    // breakpoints are made once (not a pooled `big_gtk_kit::dialog::Dialog`,
    // which gives its child up when it closes).
    #[expect(
        clippy::disallowed_methods,
        reason = "one dialog for the editor's life"
    )]
    let dialog = adw::Dialog::builder()
        .title(&labels.capture_title)
        .content_width(360)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .focusable(true)
        .spacing(12)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();
    let capture_title = gtk::Label::builder().wrap(true).build();
    content.append(&capture_title);
    let capture_hint = gtk::Label::builder()
        .label(&labels.capture_hint)
        .wrap(true)
        .build();
    content.append(&capture_hint);
    // Under the capture area: why the shortcut pressed cannot be used.
    let conflict_label = gtk::Label::builder()
        .wrap(true)
        .visible(false)
        .css_classes(["error"])
        .accessible_role(gtk::AccessibleRole::Alert)
        .build();
    content.append(&conflict_label);
    let replace_button = gtk::Button::builder()
        .label(&labels.replace)
        .halign(gtk::Align::Center)
        .visible(false)
        .css_classes(["pill", "destructive-action"])
        .build();
    let input = sender.input_sender().clone();
    replace_button.connect_clicked(move |_| {
        let _ = input.send(BigShortcutEditorInput::ReplaceConflict);
    });
    content.append(&replace_button);

    let cancel_button = gtk::Button::with_label(&labels.cancel);
    let weak_dialog = dialog.downgrade();
    cancel_button.connect_clicked(move |_| {
        if let Some(dialog) = weak_dialog.upgrade() {
            dialog.close();
        }
    });
    let header = crate::layout::window_handle::header_bar(
        adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false),
    );
    header.pack_start(&cancel_button);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&content));
    dialog.set_child(Some(&toolbar));
    // However else the dialog goes (its Cancel, a click outside), the capture
    // ends with it. `closed` is emitted inside `close()`, so a close the editor
    // made itself, having ended its capture, sends nothing that a capture
    // begun after it could take for its own.
    let closing_itself = Rc::new(Cell::new(false));
    let input = sender.input_sender().clone();
    let closed_itself = Rc::clone(&closing_itself);
    dialog.connect_closed(move |_| {
        if !closed_itself.get() {
            let _ = input.send(BigShortcutEditorInput::CaptureClosed);
        }
    });

    let key = gtk::EventControllerKey::new();
    let input = sender.input_sender().clone();
    let replace = replace_button.downgrade();
    key.connect_key_pressed(move |controller, key, _, modifiers| {
        if key == gdk::Key::Escape {
            let _ = input.send(BigShortcutEditorInput::CancelCapture);
            return glib::Propagation::Stop;
        }
        // Tab and Shift+Tab are the keyboard's way to Replace and back while a
        // conflict shows it.
        let replace_shown = replace.upgrade().is_some_and(|button| button.is_visible());
        let held = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK;
        if replace_shown
            && matches!(key, gdk::Key::Tab | gdk::Key::ISO_Left_Tab)
            && !modifiers.intersects(held)
        {
            return glib::Propagation::Proceed;
        }
        let Some(event) = controller
            .current_event()
            .and_then(|event| event.downcast::<gdk::KeyEvent>().ok())
        else {
            return glib::Propagation::Proceed;
        };
        let Some(accel) = key_accel(key, modifiers, event.consumed_modifiers()) else {
            return glib::Propagation::Proceed;
        };
        let _ = input.send(BigShortcutEditorInput::CommitCapture(accel));
        glib::Propagation::Stop
    });
    content.add_controller(key);
    BigShortcutEditorWidgets {
        dialog,
        capture_title,
        conflict_label,
        replace_button,
        capture_content: content,
        closing_itself,
    }
}

/// Close the capture dialog for a capture the editor has already ended.
fn close_capture(widgets: &BigShortcutEditorWidgets) {
    widgets.closing_itself.set(true);
    widgets.dialog.close();
    widgets.closing_itself.set(false);
}

impl BigShortcutEditor {
    fn begin_capture(
        &mut self,
        widgets: &BigShortcutEditorWidgets,
        root: &adw::PreferencesPage,
        action: String,
    ) {
        let Some(row) = self.rows.iter().find(|row| row.action == action) else {
            return;
        };
        let Some(parent) = root.root().and_downcast::<gtk::Window>() else {
            return;
        };
        self.active_action = Some(action);
        self.contested_accel = None;
        widgets.capture_title.set_label(&row.title);
        widgets.conflict_label.set_visible(false);
        widgets.replace_button.set_visible(false);
        widgets.dialog.present(Some(&parent));
        widgets.capture_content.grab_focus();
    }

    fn commit_default(&mut self, sender: &ComponentSender<Self>, action: &str) {
        let Some(index) = self.rows.iter().position(|row| row.action == action) else {
            return;
        };
        let row = &self.rows[index];
        if let Some(owner) = defaults_owner(&self.rows, &self.reservations, row) {
            set_conflict_text(row, &self.labels.conflict, &owner);
            let _ = sender.output(BigShortcutEditorOutput::ConflictRejected {
                action: action.to_owned(),
                owner,
            });
            return;
        }
        let defaults = row.default_accels.clone();
        self.set_accels(sender, index, defaults);
    }

    /// Give row `index` these accelerators alone and tell the application.
    fn set_accels(&mut self, sender: &ComponentSender<Self>, index: usize, accels: Vec<String>) {
        let row = &mut self.rows[index];
        row.current_accels = accels;
        row.show_accels(&self.labels);
        clear_conflict_text(row);
        let _ = sender.output(BigShortcutEditorOutput::Changed(BigShortcutChange {
            action: row.action.clone(),
            accels: row.current_accels.clone(),
        }));
        refresh_conflicts(&self.rows, &self.reservations, &self.labels.conflict);
    }

    fn commit_capture(
        &mut self,
        widgets: &BigShortcutEditorWidgets,
        sender: &ComponentSender<Self>,
        accel: String,
    ) {
        let Some(action) = self.active_action.clone() else {
            return;
        };
        let Some(index) = self.rows.iter().position(|row| row.action == action) else {
            return;
        };
        // An empty one turns the shortcut off; a key is required otherwise.
        if !accel.is_empty() && parse_accel(&accel).is_none_or(|(key, _)| key.into_glib() == 0) {
            log::warn!("shortcut editor: {accel:?} names no key; capture kept open");
            return;
        }
        self.contested_accel = None;
        // Hiding a focused Replace would leave no widget to capture the next key.
        widgets.replace_button.set_visible(false);
        widgets.capture_content.grab_focus();
        if let Some(requirement) =
            capture_requirement(self.rows[index].capture_policy, &accel, &self.labels)
        {
            show_capture_error(widgets, requirement);
            return;
        }
        // A reservation first: a row may hold a reserved key, and Replace
        // would hand that key on.
        let pressed = accel_match(&accel);
        if let Some(owner) = pressed
            .as_ref()
            .and_then(|pressed| reservation_conflict_title(&self.reservations, pressed))
        {
            show_capture_error(widgets, &conflict_message(&self.labels.conflict, &owner));
            let _ = sender.output(BigShortcutEditorOutput::ConflictRejected { action, owner });
            return;
        }
        if let Some(owner) = pressed.and_then(|pressed| other_holder(&self.rows, &action, &pressed))
        {
            let owner = self.rows[owner].title.clone();
            show_capture_error(widgets, &conflict_message(&self.labels.conflict, &owner));
            // The focus stays on the capture box, so Space or Enter is captured
            // like any key; Tab moves to Replace.
            widgets.replace_button.set_visible(true);
            self.contested_accel = Some(accel);
            return;
        }
        self.active_action = None;
        close_capture(widgets);
        self.set_accels(sender, index, written_accels([accel]));
    }

    fn replace_conflict(
        &mut self,
        widgets: &BigShortcutEditorWidgets,
        sender: &ComponentSender<Self>,
    ) {
        let (Some(action), Some(accel)) = (self.active_action.clone(), self.contested_accel.take())
        else {
            return;
        };
        let Some(index) = self.rows.iter().position(|row| row.action == action) else {
            return;
        };
        if let Some(pressed) = accel_match(&accel)
            && let Some(owner) = other_holder(&self.rows, &action, &pressed)
        {
            let mut kept = self.rows[owner].current_accels.clone();
            kept.retain(|accel| accel_match(accel).as_ref() != Some(&pressed));
            self.set_accels(sender, owner, kept);
        }
        self.active_action = None;
        close_capture(widgets);
        self.set_accels(sender, index, vec![accel]);
    }

    /// End a capture still running, saying so; `false` when none was.
    fn end_capture(&mut self, sender: &ComponentSender<Self>) -> bool {
        let Some(action) = self.active_action.take() else {
            return false;
        };
        self.contested_accel = None;
        let _ = sender.output(BigShortcutEditorOutput::CaptureCancelled { action });
        true
    }
}

fn show_capture_error(widgets: &BigShortcutEditorWidgets, message: &str) {
    widgets.conflict_label.set_label(message);
    widgets.conflict_label.set_visible(true);
    // From the window: the line was hidden, a widget no screen reader has met.
    crate::feedback::announce::announce_from_window(
        &widgets.conflict_label,
        message,
        gtk::AccessibleAnnouncementPriority::High,
    );
}

fn same_accel(left: &str, right: &str) -> bool {
    accel_match(left) == accel_match(right)
}

fn capture_requirement<'a>(
    capture_policy: BigShortcutCapturePolicy,
    accel: &str,
    labels: &'a BigShortcutEditorLabels,
) -> Option<&'a str> {
    // Turning a shortcut off fits every policy.
    if accel.is_empty() {
        return None;
    }
    let has_modifiers = accel_has_modifiers(accel);
    match capture_policy {
        BigShortcutCapturePolicy::Any => None,
        BigShortcutCapturePolicy::ModifiedKey if !has_modifiers => {
            Some(&labels.modified_key_required)
        }
        BigShortcutCapturePolicy::ModifiedKey => None,
    }
}

/// Whether `accel` is written with Ctrl, Alt or Shift, the modifiers
/// [`key_accel`] captures; `<Shift>` counts only where it kept it, so Shift+?
/// (`question`) types text and is no shortcut.
fn accel_has_modifiers(accel: &str) -> bool {
    let captured = gdk::ModifierType::CONTROL_MASK
        | gdk::ModifierType::ALT_MASK
        | gdk::ModifierType::SHIFT_MASK;
    parse_accel(accel).is_some_and(|(_, modifiers)| modifiers.intersects(captured))
}

fn accelerator_label(accel: &str) -> String {
    gtk::accelerator_parse(accel).map_or_else(
        || accel.to_owned(),
        |(key, modifiers)| gtk::accelerator_get_label(key, modifiers).to_string(),
    )
}

/// The keys of a row; a run of digits such as Alt+1 to Alt+0 by its ends.
fn shown_keys(accels: &[String]) -> String {
    let labels: Vec<String> = accels
        .iter()
        .map(|accel| accelerator_label(accel))
        .collect();
    match labels.as_slice() {
        [first, .., last] if labels.len() > 3 && labels.array_windows().all(is_next_digit) => {
            let last = last.rsplit('+').next().unwrap_or_default();
            format!("{first}…{last}")
        }
        _ => labels.join("  "),
    }
}

/// Whether the second label is the first with the digit to its right on the
/// keyboard, where 0 follows 9.
fn is_next_digit([one, next]: &[String; 2]) -> bool {
    let digit = |label: &str| label.chars().next_back()?.to_digit(10);
    match (digit(one), digit(next)) {
        (Some(before), Some(after)) => {
            one[..one.len() - 1] == next[..next.len() - 1] && (before + 1) % 10 == after
        }
        _ => false,
    }
}

fn clear_conflict_text(row: &BigShortcutRow) {
    row.row.set_subtitle("");
}

fn set_conflict_text(row: &BigShortcutRow, template: &str, owner: &str) {
    row.row.set_subtitle(&conflict_message(template, owner));
}

fn conflict_message(template: &str, owner: &str) -> String {
    template.replace("{owner}", owner)
}

/// Keep each refused reset's line while the row's default is still taken,
/// naming whoever holds it now.
fn refresh_conflicts(
    rows: &[BigShortcutRow],
    reservations: &[BigShortcutReservation],
    template: &str,
) {
    let refused = rows
        .iter()
        .filter(|row| row.row.subtitle().is_some_and(|line| !line.is_empty()));
    for row in refused {
        match defaults_owner(rows, reservations, row) {
            Some(owner) => set_conflict_text(row, template, &owner),
            None => clear_conflict_text(row),
        }
    }
}

/// The index of the row other than `action`'s that holds `pressed`.
fn other_holder(rows: &[BigShortcutRow], action: &str, pressed: &AccelMatch) -> Option<usize> {
    rows.iter()
        .position(|row| row.action != action && row.holds(pressed))
}

/// The title of who else holds one of `row`'s default accelerators.
fn defaults_owner(
    rows: &[BigShortcutRow],
    reservations: &[BigShortcutReservation],
    row: &BigShortcutRow,
) -> Option<String> {
    row.default_accels
        .iter()
        .filter_map(|accel| accel_match(accel))
        .find_map(|pressed| {
            other_holder(rows, &row.action, &pressed)
                .map(|other| rows[other].title.clone())
                .or_else(|| reservation_conflict_title(reservations, &pressed))
        })
}

/// What two accelerators are compared by. GTK matches one press to `<Ctrl>plus`
/// and to `<Ctrl><Shift>plus` alike, since the Shift that typed `+` is consumed
/// (`gdk_key_event_matches`), so neither the text nor GTK's parse alone tells
/// two accelerators apart.
#[derive(Debug, PartialEq, Eq)]
enum AccelMatch {
    /// The keyval and modifiers a press carries once GTK sets the consumed
    /// Shift aside.
    Press(gdk::Key, gdk::ModifierType),
    /// Text GTK reads no key from, compared as written.
    Text(String),
}

/// `None` for the empty accelerator, a shortcut turned off.
fn accel_match(accel: &str) -> Option<AccelMatch> {
    let accel = accel.trim();
    if accel.is_empty() {
        return None;
    }
    let Some((key, modifiers)) = parse_accel(accel) else {
        return Some(AccelMatch::Text(accel.to_owned()));
    };
    let matched = gdk::ModifierType::CONTROL_MASK
        | gdk::ModifierType::SHIFT_MASK
        | gdk::ModifierType::ALT_MASK
        | gdk::ModifierType::SUPER_MASK
        | gdk::ModifierType::HYPER_MASK
        | gdk::ModifierType::META_MASK;
    let mut modifiers = modifiers & matched;
    // With Shift, GTK matches the keyval Shift gives.
    let key = match (modifiers.contains(gdk::ModifierType::SHIFT_MASK), key) {
        (true, gdk::Key::Tab) => gdk::Key::ISO_Left_Tab,
        (true, key) => key.to_upper(),
        (false, key) => key,
    };
    if shift_types(key) {
        modifiers.remove(gdk::ModifierType::SHIFT_MASK);
    }
    Some(AccelMatch::Press(key, modifiers))
}

/// `accel` in GTK's syntax (`<Primary>z`) or as people write keys
/// (`Ctrl+Space`), where GTK's names may be in any case.
fn parse_accel(accel: &str) -> Option<(gdk::Key, gdk::ModifierType)> {
    let written = match accel.rsplit_once('+') {
        Some((modifiers, key)) if !accel.starts_with('<') && !key.is_empty() => modifiers
            .split('+')
            .map(|modifier| format!("<{}>", modifier.trim()))
            .chain(std::iter::once(key.trim().to_owned()))
            .collect(),
        _ => accel.to_owned(),
    };
    gtk::accelerator_parse(&written).or_else(|| gtk::accelerator_parse(written.to_lowercase()))
}

/// Whether a Shift held for `key` chose it, so GTK sets it aside: a
/// [`caseless_character`] the keyboard's layout types only with Shift (`plus`,
/// `question`). A key reached without Shift keeps it (`bracketleft` on US and
/// ABNT2, the keypad's).
fn shift_types(key: gdk::Key) -> bool {
    caseless_character(key)
        && gdk::Display::default()
            .and_then(|display| display.map_keyval(key))
            .is_some_and(|places| places.iter().all(|place| place.level() > 0))
}

/// Whether `key` is a character without case, other than a space: a Shift
/// that chose it is no part of a shortcut, while a letter keeps its Shift, as
/// Ctrl+Shift+Z does.
fn caseless_character(key: gdk::Key) -> bool {
    key.to_lower() == key.to_upper()
        && key
            .to_unicode()
            .is_some_and(|character| !character.is_control() && !character.is_whitespace())
}

fn reservation_conflict_title(
    reservations: &[BigShortcutReservation],
    pressed: &AccelMatch,
) -> Option<String> {
    reservations
        .iter()
        .find(|reservation| accel_match(&reservation.accel).as_ref() == Some(pressed))
        .map(|reservation| reservation.title.clone())
}

/// The accelerator a key press asks for; empty for a bare Backspace, which
/// turns the shortcut off. `consumed` are the modifiers the press used to
/// choose `key` ([`gdk::KeyEvent::consumed_modifiers`]).
fn key_accel(
    key: gdk::Key,
    modifiers: gdk::ModifierType,
    consumed: gdk::ModifierType,
) -> Option<String> {
    if is_modifier_key(key) {
        return None;
    }
    if modifiers.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::HYPER_MASK) {
        return None;
    }
    let held = gdk::ModifierType::CONTROL_MASK
        | gdk::ModifierType::ALT_MASK
        | gdk::ModifierType::SHIFT_MASK;
    if key == gdk::Key::BackSpace && !modifiers.intersects(held) {
        return Some(String::new());
    }
    let key_name = key.name()?.to_string();
    let mut accel = String::new();
    if modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
        accel.push_str("<Ctrl>");
    }
    if modifiers.contains(gdk::ModifierType::ALT_MASK) {
        accel.push_str("<Alt>");
    }
    let shift_chose_key =
        consumed.contains(gdk::ModifierType::SHIFT_MASK) && caseless_character(key);
    if modifiers.contains(gdk::ModifierType::SHIFT_MASK) && !shift_chose_key {
        accel.push_str("<Shift>");
    }
    accel.push_str(&key_name);
    Some(accel)
}

/// Whether `key` only modifies the key pressed with it (Shift, Control, AltGr,
/// the locks): a shortcut capture waits past it for the key it modifies.
#[must_use]
pub fn is_modifier_key(key: gdk::Key) -> bool {
    matches!(
        key,
        gdk::Key::Alt_L
            | gdk::Key::Alt_R
            | gdk::Key::Caps_Lock
            | gdk::Key::Control_L
            | gdk::Key::Control_R
            | gdk::Key::Hyper_L
            | gdk::Key::Hyper_R
            | gdk::Key::ISO_Level3_Shift
            | gdk::Key::ISO_Level5_Shift
            | gdk::Key::Meta_L
            | gdk::Key::Meta_R
            | gdk::Key::Num_Lock
            | gdk::Key::Shift_L
            | gdk::Key::Shift_Lock
            | gdk::Key::Shift_R
            | gdk::Key::Super_L
            | gdk::Key::Super_R
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::widget_container::children;

    fn labels() -> BigShortcutEditorLabels {
        BigShortcutEditorLabels {
            change: "Change".to_string(),
            reset: "Reset".to_string(),
            capture_title: "Set Shortcut".to_string(),
            capture_hint: "Press a shortcut".to_string(),
            conflict: "{owner} has it".to_string(),
            replace: "Replace".to_string(),
            cancel: "Cancel".to_string(),
            disabled: "Disabled".to_string(),
            modified_key_required: "Press a modified key".to_string(),
        }
    }

    #[test]
    fn standard_labels_use_the_app_translator() {
        let labels = BigShortcutEditorLabels::translated(|msgid| format!("t:{msgid}"));
        assert_eq!(labels.change, "t:Change shortcut");
        assert_eq!(
            labels.modified_key_required,
            "t:Press a shortcut with Ctrl, Alt, or Shift."
        );
    }

    #[test]
    fn reservations_report_user_visible_titles() {
        big_testkit::harness::require_gtk_test(|| {
            let reservations = vec![BigShortcutReservation::new("Play / Pause", "space")];
            let pressed = accel_match("Space").expect("a key");
            assert_eq!(
                reservation_conflict_title(&reservations, &pressed),
                Some("Play / Pause".to_string())
            );
        });
    }

    #[test]
    fn canonicalization_matches_primary_and_control_syntaxes() {
        big_testkit::harness::require_gtk_test(|| {
            assert!(same_accel("<Primary><Shift>Z", "Shift+Ctrl+z"));
        });
    }

    /// The oracle is `gdk_key_event_matches`: a consumed Shift is set aside, and
    /// with Shift written the keyval is the one Shift gives.
    #[test]
    fn accels_compare_like_gtk() {
        big_testkit::harness::require_gtk_test(|| {
            assert!(same_accel("<Shift>Tab", "<Shift>ISO_Left_Tab"));
            assert!(!same_accel("<Ctrl><Shift>z", "<Ctrl>z"));
            assert!(!same_accel("<Shift>space", "space"));
            assert!(!same_accel("<Shift>F5", "F5"));
            assert!(!same_accel("<Shift>KP_Subtract", "KP_Subtract"));
            // Which characters need Shift is the layout's: these rows hold on
            // US and ABNT2, the layout tools/headless-gate.sh runs with.
            let level = |key: gdk::Key| {
                gdk::Display::default()
                    .and_then(|display| display.map_keyval(key))
                    .and_then(|places| places.first().map(gdk::KeymapKey::level))
            };
            if level(gdk::Key::plus) == Some(1) && level(gdk::Key::bracketleft) == Some(0) {
                assert!(same_accel("<Ctrl><Shift>plus", "<Primary>plus"));
                assert!(same_accel("<Shift>question", "question"));
                assert!(!same_accel("<Ctrl><Shift>bracketleft", "<Ctrl>bracketleft"));
            }
            assert!(same_accel("", " "));
            assert!(!same_accel("", "n"));
        });
    }

    #[test]
    fn modifiers_wait_for_main_key() {
        let none = gdk::ModifierType::empty();
        assert_eq!(
            key_accel(gdk::Key::Control_L, gdk::ModifierType::CONTROL_MASK, none),
            None
        );
        assert_eq!(
            key_accel(gdk::Key::k, gdk::ModifierType::CONTROL_MASK, none),
            Some("<Ctrl>k".to_string())
        );
    }

    #[test]
    fn super_and_hyper_are_refused() {
        let none = gdk::ModifierType::empty();
        for held in [gdk::ModifierType::SUPER_MASK, gdk::ModifierType::HYPER_MASK] {
            assert_eq!(
                key_accel(gdk::Key::k, gdk::ModifierType::CONTROL_MASK | held, none),
                None
            );
        }
    }

    /// Shift stays only where it did not choose the character pressed.
    #[test]
    fn captured_shift_follows_the_press() {
        let shift = gdk::ModifierType::SHIFT_MASK;
        let ctrl_shift = gdk::ModifierType::CONTROL_MASK | shift;
        let cases = [
            (gdk::Key::plus, ctrl_shift, shift, "<Ctrl>plus"),
            (
                gdk::Key::exclam,
                gdk::ModifierType::ALT_MASK | shift,
                shift,
                "<Alt>exclam",
            ),
            (gdk::Key::question, shift, shift, "question"),
            (gdk::Key::Z, ctrl_shift, shift, "<Ctrl><Shift>Z"),
            (gdk::Key::ISO_Left_Tab, shift, shift, "<Shift>ISO_Left_Tab"),
            (
                gdk::Key::space,
                shift,
                gdk::ModifierType::empty(),
                "<Shift>space",
            ),
            (
                gdk::Key::KP_Subtract,
                shift,
                gdk::ModifierType::empty(),
                "<Shift>KP_Subtract",
            ),
        ];
        for (key, modifiers, consumed, accel) in cases {
            assert_eq!(key_accel(key, modifiers, consumed).as_deref(), Some(accel));
        }
    }

    #[test]
    fn capture_policy_requires_modifiers() {
        big_testkit::harness::require_gtk_test(|| {
            let labels = labels();
            let modified = BigShortcutCapturePolicy::ModifiedKey;
            assert_eq!(
                capture_requirement(modified, "f", &labels),
                Some("Press a modified key")
            );
            assert_eq!(
                capture_requirement(modified, "question", &labels),
                Some("Press a modified key")
            );
            assert_eq!(capture_requirement(modified, "<Ctrl>f", &labels), None);
            assert_eq!(capture_requirement(modified, "<Shift>Z", &labels), None);
            assert_eq!(
                capture_requirement(modified, "<Super>k", &labels),
                Some("Press a modified key")
            );
        });
    }

    type Outputs = std::rc::Rc<std::cell::RefCell<Vec<BigShortcutEditorOutput>>>;

    /// An editor with Play on Space, Next on N and Zoom In, which takes only a
    /// modified key, on Ctrl++, shown in a window.
    fn shown_editor() -> (relm4::Controller<BigShortcutEditor>, gtk::Window, Outputs) {
        shown_editor_with(&["n"], Vec::new())
    }

    fn shown_editor_with(
        next: &[&str],
        reservations: Vec<BigShortcutReservation>,
    ) -> (relm4::Controller<BigShortcutEditor>, gtk::Window, Outputs) {
        use relm4::{Component, ComponentController};
        let outputs = Outputs::default();
        let sink = std::rc::Rc::clone(&outputs);
        let editor = BigShortcutEditor::builder()
            .launch(
                BigShortcutEditorInit::new(
                    "Shortcuts",
                    vec![
                        BigShortcutEntry::new("Playback", "Play", "play", ["space"], ["space"]),
                        BigShortcutEntry::new(
                            "Playback",
                            "Next",
                            "next",
                            next.iter().copied(),
                            next.iter().copied(),
                        ),
                        BigShortcutEntry::new(
                            "View",
                            "Zoom In",
                            "zoom-in",
                            ["<Primary>plus"],
                            ["<Primary>plus"],
                        )
                        .with_capture_policy(BigShortcutCapturePolicy::ModifiedKey),
                    ],
                    BigShortcutEditorLabels::translated(str::to_owned),
                )
                .with_reservations(reservations),
            )
            .connect_receiver(move |_, output| sink.borrow_mut().push(output));
        let window = gtk::Window::builder().child(editor.widget()).build();
        window.present();
        (editor, window, outputs)
    }

    fn descendants(root: &gtk::Widget) -> Vec<gtk::Widget> {
        let mut found = Vec::new();
        let mut pending = vec![root.clone()];
        while let Some(widget) = pending.pop() {
            for next in children(&widget) {
                pending.push(next);
            }
            found.push(widget);
        }
        found
    }

    fn button(root: &impl IsA<gtk::Widget>, name: &str) -> gtk::Button {
        descendants(root.upcast_ref())
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
            .find(|button| {
                button.label().as_deref() == Some(name)
                    || button.tooltip_text().as_deref() == Some(name)
            })
            .unwrap_or_else(|| panic!("no button {name}"))
    }

    fn changed(action: &str, accels: &[&str]) -> BigShortcutEditorOutput {
        BigShortcutEditorOutput::Changed(BigShortcutChange {
            action: action.to_owned(),
            accels: written_accels(accels.iter().copied()),
        })
    }

    #[test]
    fn backspace_captures_disable() {
        assert_eq!(
            key_accel(
                gdk::Key::BackSpace,
                gdk::ModifierType::empty(),
                gdk::ModifierType::empty()
            ),
            Some(String::new())
        );
    }

    /// A product's action title ("Save & Close") is shown as written.
    #[test]
    fn titles_are_plain_text() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, _) = shown_editor();
            assert!(editor.model().rows.iter().all(|row| !row.row.uses_markup()));
            window.destroy();
        });
    }

    #[test]
    fn disabled_row_says_disabled() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, outputs) = shown_editor();
            editor.emit(BigShortcutEditorInput::BeginCapture("next".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture(String::new()));
            big_testkit::harness::pump();
            assert_eq!(editor.model().rows[1].current_label.label(), "Disabled");
            assert_eq!(*outputs.borrow(), [changed("next", &[])]);
            window.destroy();
        });
    }

    #[test]
    fn reset_hidden_at_default() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, _) = shown_editor();
            big_testkit::harness::pump();
            let row = editor.model().rows[1].row.clone();
            assert!(!button(&row, "Reset shortcut").is_visible());
            editor.emit(BigShortcutEditorInput::BeginCapture("next".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture("m".to_owned()));
            big_testkit::harness::pump();
            assert!(button(&row, "Reset shortcut").is_visible());
            window.destroy();
        });
    }

    #[test]
    fn closing_capture_cancels_it() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, outputs) = shown_editor();
            editor.emit(BigShortcutEditorInput::BeginCapture("next".to_owned()));
            big_testkit::harness::pump();
            let dialog = editor.widgets().dialog.clone();
            dialog.close();
            big_testkit::harness::pump();
            assert_eq!(
                *outputs.borrow(),
                [BigShortcutEditorOutput::CaptureCancelled {
                    action: "next".to_owned()
                }]
            );
            window.destroy();
        });
    }

    /// The close of a cancelled capture's dialog leaves the next capture be.
    #[test]
    fn cancel_spares_next_capture() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, outputs) = shown_editor();
            editor.emit(BigShortcutEditorInput::BeginCapture("next".to_owned()));
            editor.emit(BigShortcutEditorInput::CancelCapture);
            editor.emit(BigShortcutEditorInput::BeginCapture("play".to_owned()));
            big_testkit::harness::pump();
            editor.emit(BigShortcutEditorInput::CommitCapture("p".to_owned()));
            big_testkit::harness::pump();
            assert_eq!(
                *outputs.borrow(),
                [
                    BigShortcutEditorOutput::CaptureCancelled {
                        action: "next".to_owned()
                    },
                    changed("play", &["p"]),
                ]
            );
            window.destroy();
        });
    }

    #[test]
    fn replace_disables_the_other() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, outputs) = shown_editor();
            editor.emit(BigShortcutEditorInput::BeginCapture("next".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture("space".to_owned()));
            big_testkit::harness::pump();
            assert!(outputs.borrow().is_empty());
            let dialog = editor.widgets().dialog.clone();
            button(&dialog, "Replace").emit_clicked();
            big_testkit::harness::pump();
            assert_eq!(
                *outputs.borrow(),
                [changed("play", &[]), changed("next", &["space"])]
            );
            assert_eq!(editor.model().rows[0].current_label.label(), "Disabled");
            window.destroy();
        });
    }

    #[test]
    fn conflict_keeps_capture_focus() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, _) = shown_editor();
            editor.emit(BigShortcutEditorInput::BeginCapture("next".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture("space".to_owned()));
            big_testkit::harness::pump();
            let widgets = editor.widgets();
            assert!(widgets.replace_button.is_visible());
            let focus = widgets.capture_content.root().and_then(|root| root.focus());
            assert_eq!(focus, Some(widgets.capture_content.clone().upcast()));
            window.destroy();
        });
    }

    /// A reservation wins over the row that holds the same key, so Replace
    /// never hands a reserved key on.
    #[test]
    fn reserved_key_is_refused() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let reservation = BigShortcutReservation::new("Main Menu", "space");
            let (editor, window, outputs) = shown_editor_with(&["n"], vec![reservation]);
            editor.emit(BigShortcutEditorInput::BeginCapture("next".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture("space".to_owned()));
            big_testkit::harness::pump();
            assert_eq!(
                *outputs.borrow(),
                [BigShortcutEditorOutput::ConflictRejected {
                    action: "next".to_owned(),
                    owner: "Main Menu".to_owned(),
                }]
            );
            assert!(!editor.widgets().replace_button.is_visible());
            assert_eq!(editor.model().rows[1].current_accels, ["n"]);
            window.destroy();
        });
    }

    #[test]
    fn run_of_keys_shown_by_ends() {
        big_testkit::harness::require_gtk_test(|| {
            let keys = |accels: &[&str]| shown_keys(&written_accels(accels.iter().copied()));
            let run = ["<Alt>7", "<Alt>8", "<Alt>9", "<Alt>0"];
            assert_eq!(keys(&run), "Alt+7…0");
            let apart = ["F5", "<Ctrl>r", "<Ctrl><Shift>r", "F6"];
            assert_eq!(keys(&apart), "F5  Ctrl+R  Shift+Ctrl+R  F6");
        });
    }

    /// A captured key takes the place of every key the action had, one of its
    /// own included; Reset brings all the default ones back.
    #[test]
    fn reset_returns_every_default_key() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let defaults = ["n", "<Primary>m"];
            let (editor, window, outputs) = shown_editor_with(&defaults, Vec::new());
            let shown = || editor.model().rows[1].current_label.label();
            assert_eq!(shown(), "N  Ctrl+M");
            editor.emit(BigShortcutEditorInput::BeginCapture("next".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture(
                "<Primary>m".to_owned(),
            ));
            big_testkit::harness::pump();
            assert_eq!(shown(), "Ctrl+M");
            let row = editor.model().rows[1].row.clone();
            button(&row, "Reset shortcut").emit_clicked();
            big_testkit::harness::pump();
            assert_eq!(shown(), "N  Ctrl+M");
            assert!(!button(&row, "Reset shortcut").is_visible());
            assert_eq!(
                *outputs.borrow(),
                [changed("next", &["<Primary>m"]), changed("next", &defaults)]
            );
            window.destroy();
        });
    }

    #[test]
    fn replace_takes_one_key_alone() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, outputs) = shown_editor_with(&["n", "<Primary>m"], Vec::new());
            editor.emit(BigShortcutEditorInput::BeginCapture("play".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture("n".to_owned()));
            editor.emit(BigShortcutEditorInput::ReplaceConflict);
            big_testkit::harness::pump();
            assert_eq!(
                *outputs.borrow(),
                [changed("next", &["<Primary>m"]), changed("play", &["n"])]
            );
            window.destroy();
        });
    }

    /// Text GTK reads no key from is never handed on to be saved; the capture
    /// waits for a key.
    #[test]
    fn unparsable_commit_is_refused() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, outputs) = shown_editor();
            editor.emit(BigShortcutEditorInput::BeginCapture("next".to_owned()));
            for written in ["not-a-key", "<Ctrl>"] {
                editor.emit(BigShortcutEditorInput::CommitCapture(written.to_owned()));
                big_testkit::harness::pump();
                assert!(outputs.borrow().is_empty(), "{written}");
                assert_eq!(editor.model().rows[1].current_accels, ["n"]);
            }
            editor.emit(BigShortcutEditorInput::CommitCapture("m".to_owned()));
            big_testkit::harness::pump();
            assert_eq!(*outputs.borrow(), [changed("next", &["m"])]);
            window.destroy();
        });
    }

    #[test]
    fn modified_row_refuses_bare_key() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, outputs) = shown_editor();
            editor.emit(BigShortcutEditorInput::BeginCapture("zoom-in".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture("w".to_owned()));
            big_testkit::harness::pump();
            assert!(outputs.borrow().is_empty());
            let widgets = editor.widgets();
            assert!(widgets.conflict_label.is_visible());
            assert_eq!(
                widgets.conflict_label.label(),
                "Press a shortcut with Ctrl, Alt, or Shift."
            );
            assert_eq!(editor.model().rows[2].current_accels, ["<Primary>plus"]);
            window.destroy();
        });
    }

    /// Ctrl+Shift+= is captured as GTK fires it, the same press as Ctrl++.
    #[test]
    fn shifted_symbol_meets_its_plain_default() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, outputs) = shown_editor();
            editor.emit(BigShortcutEditorInput::BeginCapture("next".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture(
                "<Ctrl><Shift>plus".to_owned(),
            ));
            big_testkit::harness::pump();
            assert!(outputs.borrow().is_empty());
            assert!(editor.widgets().replace_button.is_visible());
            editor.emit(BigShortcutEditorInput::CancelCapture);
            editor.emit(BigShortcutEditorInput::BeginCapture("zoom-in".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture(
                "<Ctrl><Shift>plus".to_owned(),
            ));
            big_testkit::harness::pump();
            let row = editor.model().rows[2].row.clone();
            assert!(!button(&row, "Reset shortcut").is_visible());
            window.destroy();
        });
    }

    #[test]
    fn reset_into_taken_key_is_refused() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, outputs) = shown_editor();
            editor.emit(BigShortcutEditorInput::BeginCapture("play".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture("n".to_owned()));
            editor.emit(BigShortcutEditorInput::ReplaceConflict);
            big_testkit::harness::pump();
            outputs.borrow_mut().clear();
            editor.emit(BigShortcutEditorInput::Reset("next".to_owned()));
            big_testkit::harness::pump();
            assert_eq!(
                *outputs.borrow(),
                [BigShortcutEditorOutput::ConflictRejected {
                    action: "next".to_owned(),
                    owner: "Play".to_owned(),
                }]
            );
            let next = &editor.model().rows[1];
            assert!(next.current_accels.is_empty());
            assert_eq!(
                next.row.subtitle().as_deref(),
                Some("“Play” already uses this shortcut.")
            );
            window.destroy();
        });
    }

    /// A refused reset stays explained while another row changes, and clears
    /// once its default is free.
    #[test]
    fn reset_refusal_outlives_unrelated_edit() {
        big_testkit::harness::require_gtk_test(|| {
            use relm4::ComponentController;
            let (editor, window, _) = shown_editor();
            editor.emit(BigShortcutEditorInput::BeginCapture("play".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture("n".to_owned()));
            editor.emit(BigShortcutEditorInput::ReplaceConflict);
            editor.emit(BigShortcutEditorInput::Reset("next".to_owned()));
            editor.emit(BigShortcutEditorInput::BeginCapture("zoom-in".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture("<Ctrl>z".to_owned()));
            big_testkit::harness::pump();
            let subtitle = || editor.model().rows[1].row.subtitle();
            assert_eq!(
                subtitle().as_deref(),
                Some("“Play” already uses this shortcut.")
            );
            editor.emit(BigShortcutEditorInput::BeginCapture("play".to_owned()));
            editor.emit(BigShortcutEditorInput::CommitCapture("p".to_owned()));
            big_testkit::harness::pump();
            assert_eq!(subtitle().as_deref(), Some(""));
            window.destroy();
        });
    }

    /// The first refusal is said aloud, though its line was hidden until then.
    #[test]
    #[ignore = "other-display: needs the AT-SPI bridge: tools/headless-gate.sh --accessible cargo test -p big-relm4-components -- --ignored"]
    fn capture_refusal_is_announced() {
        big_testkit::harness::require_gtk_test(|| {
            use big_testkit::atspi::{Announcements, accessibility_bus, settle};
            use relm4::ComponentController;
            let (editor, window, _) = shown_editor();
            editor.emit(BigShortcutEditorInput::BeginCapture("next".to_owned()));
            settle();
            let (bus, application) =
                accessibility_bus().expect("the AT-SPI bridge (headless-gate.sh --accessible)");
            let heard = Announcements::listen(&bus, &application);
            editor.emit(BigShortcutEditorInput::CommitCapture("space".to_owned()));
            settle();
            assert_eq!(heard.take(), ["“Play” already uses this shortcut."]);
            window.destroy();
        });
    }
}
