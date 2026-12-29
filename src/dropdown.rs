// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Choice rows and drop-downs that name each choice for a screen reader.
//!
//! GTK's and libadwaita's own factories leave every choice unnamed, and
//! `AdwComboRow` cuts each one at 20 characters. `clippy.toml` sends every
//! choice row and drop-down of the suite through [`build`] and
//! [`build_drop_down`].

use crate::widget_tree::{children, descendants, subtree};
use adw::prelude::*;
use gtk::gdk;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Build a native choice row for preferences and dialog forms.
///
/// Labels are already translated plain text. The explicit combo-box role keeps
/// the selector reachable through AT-SPI in the consuming applications.
#[must_use]
pub fn choice_row(title: &str, labels: &[&str]) -> adw::ComboRow {
    build(
        adw::ComboRow::builder()
            .accessible_role(gtk::AccessibleRole::ComboBox)
            .title(title)
            .use_markup(false)
            .model(&gtk::StringList::new(labels)),
    )
}

/// The choice row `builder` describes, its choices shown whole and named.
/// `clippy.toml` sends every choice row of the suite through here.
#[must_use]
pub fn build(builder: adw::builders::ComboRowBuilder) -> adw::ComboRow {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place allowed to build it"
    )]
    let row = builder.build();
    show_whole_choices(&row);
    for factory in [row.factory(), row.list_factory()] {
        name_items(factory);
    }
    // libadwaita makes a new default factory when the expression changes,
    // and makes the items with it before it says so.
    row.connect_factory_notify(|row| {
        let factory = row.factory();
        let named = name_items(factory.clone());
        show_whole_choices(row);
        if named {
            make_popup_items_again(row.upcast_ref(), factory.as_ref());
        }
    });
    row.connect_list_factory_notify(|row| {
        let factory = row.list_factory();
        let named = name_items(factory.clone());
        show_whole_choices(row);
        if named {
            make_popup_items_again(row.upcast_ref(), factory.as_ref());
        }
    });
    focus_chosen_item_on_open(&row, |row| row.selected());
    search_without_accents(&row, |row| (row.expression(), row.search_match_mode()));
    row
}

/// The drop-down `builder` describes, its choices named and the chosen one
/// focused when it opens. `clippy.toml` sends every drop-down of the suite
/// through here.
#[must_use]
pub fn build_drop_down(builder: gtk::builders::DropDownBuilder) -> gtk::DropDown {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place allowed to build it"
    )]
    let dropdown = builder.build();
    for factory in [dropdown.factory(), dropdown.list_factory()] {
        name_items(factory);
    }
    // GTK makes new default factories when the expression changes, and makes
    // the items with them before it says so.
    dropdown.connect_factory_notify(|dropdown| {
        let factory = dropdown.factory();
        if name_items(factory.clone()) {
            make_popup_items_again(dropdown.upcast_ref(), factory.as_ref());
        }
    });
    dropdown.connect_list_factory_notify(|dropdown| {
        let factory = dropdown.list_factory();
        if name_items(factory.clone()) {
            make_popup_items_again(dropdown.upcast_ref(), factory.as_ref());
        }
    });
    focus_chosen_item_on_open(&dropdown, gtk::DropDown::selected);
    search_without_accents(&dropdown, |dropdown| {
        (dropdown.expression(), dropdown.search_match_mode())
    });
    dropdown
}

/// A drop-down offering `labels`, its choices named.
#[must_use]
pub fn from_strings(labels: &[&str]) -> gtk::DropDown {
    build_drop_down(gtk::DropDown::builder().model(&gtk::StringList::new(labels)))
}

/// The drop-down `builder` describes, as [`build_drop_down`] makes it, read by
/// a screen reader as the field `name` and its choice: "`name`: choice", or
/// `name` alone while nothing is chosen. `name` is already translated.
///
/// The choice is what the expression gives for the chosen item, followed as
/// the item's properties change; GTK's own factory shows the text as it was
/// when the item was bound, so items that change need a factory that binds it.
#[must_use]
pub fn named_drop_down(builder: gtk::builders::DropDownBuilder, name: &str) -> gtk::DropDown {
    let dropdown = build_drop_down(builder);
    let field: Rc<str> = name.into();
    // The shown text also changes when a property the expression reads
    // changes on the chosen item, which neither notify below reports.
    let watch = Rc::new(RefCell::new(None::<gtk::ExpressionWatch>));
    let follow = Rc::new({
        let watch = Rc::clone(&watch);
        move |dropdown: &gtk::DropDown| {
            if let Some(old) = watch.take() {
                old.unwatch();
            }
            label_with_choice(dropdown, &field);
            if let (Some(expression), Some(item)) =
                (dropdown.expression(), dropdown.selected_item())
            {
                let weak = dropdown.downgrade();
                let field = Rc::clone(&field);
                watch.replace(Some(expression.watch(Some(&item), move || {
                    if let Some(dropdown) = weak.upgrade() {
                        label_with_choice(&dropdown, &field);
                    }
                })));
            }
        }
    });
    follow(&dropdown);
    dropdown.connect_selected_item_notify({
        let follow = Rc::clone(&follow);
        move |dropdown| follow(dropdown)
    });
    dropdown.connect_expression_notify(move |dropdown| follow(dropdown));
    // The chosen item may outlive the drop-down, and its watch with it.
    dropdown.connect_destroy(move |_| {
        if let Some(old) = watch.take() {
            old.unwatch();
        }
    });
    dropdown
}

/// Label `dropdown` as the field `name` and its choice: the drop-down's
/// expression evaluated on the chosen item, else a [`gtk::StringObject`]'s
/// string.
fn label_with_choice(dropdown: &gtk::DropDown, name: &str) {
    let shown = dropdown
        .selected_item()
        .and_then(|item| choice_text(&item, dropdown.expression().as_ref()))
        .filter(|shown| !shown.is_empty());
    let label = match shown {
        Some(shown) => format!("{name}: {shown}"),
        None => name.to_owned(),
    };
    crate::accessible::name(dropdown, &label);
}

/// The widest a choice in the open list grows before it wraps, in characters.
const LIST_WRAP_CHARS: i32 = 40;

/// Show `row`'s choices whole. `AdwComboRow`'s own factory cuts every label at 20
/// characters, in the open list and on the row alike. In the list a long choice
/// wraps; on the row it takes the room the row has, is cut only past that, and
/// then shows itself whole in a tooltip.
///
/// Only that factory's labels change; a row with a factory of its own keeps it.
fn show_whole_choices(row: &adw::ComboRow) {
    for factory in [row.factory(), row.list_factory()] {
        show_whole_in(factory);
    }
    // The items made before this call.
    let mut pending = vec![row.clone().upcast::<gtk::Widget>()];
    while let Some(widget) = pending.pop() {
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            show_whole(label);
        }
        for node in children(&widget) {
            pending.push(node);
        }
    }
}

/// Show whole the labels `factory` makes from now on, once per factory.
fn show_whole_in(factory: Option<gtk::ListItemFactory>) {
    let Some(factory) = factory.and_then(|factory| first_dressing(&factory, Dressing::Whole))
    else {
        return;
    };
    // After the row's own setup, which made the label.
    factory.connect_setup(|_, item| {
        if let Some(label) = item
            .downcast_ref::<gtk::ListItem>()
            .and_then(gtk::ListItem::child)
            .and_then(|child| child.first_child())
            .and_downcast::<gtk::Label>()
        {
            show_whole(&label);
        }
    });
}

/// Make the items of `owner`'s popup list again when the list draws with
/// `factory`, so handlers connected after it made them reach them too. The
/// list's factory is set, not the owner's: setting the owner's would mark it
/// no longer the default one. A list of a factory of its own is left alone.
fn make_popup_items_again(owner: &gtk::Widget, factory: Option<&gtk::ListItemFactory>) {
    // In the popover: a choice row draws its current choice with a list too.
    let list = first_descendant::<gtk::Popover>(owner)
        .and_then(|popover| first_descendant::<gtk::ListView>(popover.upcast_ref()));
    if let Some(list) = list
        && factory.is_some()
        && list.factory().as_ref() == factory
    {
        list.set_factory(gtk::ListItemFactory::NONE);
        list.set_factory(factory);
    }
}

/// What was connected to a factory.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dressing {
    Whole,
    Named,
}

thread_local! {
    /// Each factory connected to, and to what: a factory set again, or used
    /// for both the button and the popup, is connected once.
    static DRESSED: RefCell<Vec<(gtk::glib::WeakRef<gtk::ListItemFactory>, Dressing)>> =
        const { RefCell::new(Vec::new()) };
}

/// `factory` as a signal factory, the first time it is given `dressing`;
/// `None` after that, or for a factory of another kind.
fn first_dressing(
    factory: &gtk::ListItemFactory,
    dressing: Dressing,
) -> Option<gtk::SignalListItemFactory> {
    let signals = factory
        .downcast_ref::<gtk::SignalListItemFactory>()?
        .clone();
    DRESSED.with_borrow_mut(|dressed| {
        dressed.retain(|(factory, _)| factory.upgrade().is_some());
        let done = dressed
            .iter()
            .any(|(other, kind)| *kind == dressing && other.upgrade().as_ref() == Some(factory));
        if done {
            return None;
        }
        dressed.push((factory.downgrade(), dressing));
        Some(signals)
    })
}

/// A choice this short is never cut: the row's title wraps instead.
const VALUE_WHOLE_CHARS: usize = 12;
/// The room, in characters, a longer choice keeps before it.
const VALUE_LEAST_CHARS: i32 = 12;

/// Take a label of `AdwComboRow`'s factory, which ellipsizes at 20 characters,
/// and let it show its whole text; any other label is left as it is.
fn show_whole(label: &gtk::Label) {
    if label.max_width_chars() != 20 || label.ellipsize() != gtk::pango::EllipsizeMode::End {
        return;
    }
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    fit_where_shown(label);
    label.connect_root_notify(fit_where_shown);
    label.connect_label_notify(fit_where_shown);
}

/// Say the whole choice in the tooltip of `row` while the row cuts it: the few
/// letters left of it are too small to point at. A row with a tooltip of its own
/// shows that one beside them.
fn tell_cut_choice(row: &adw::ComboRow) {
    if crate::tooltip::area_tips(row.upcast_ref()).is_some() {
        return;
    }
    crate::tooltip::set_area_tips(row, |row, x, y| {
        let cut = descendants(row)
            .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
            .filter(|label| {
                // The row draws its choice in a list; the title is outside it.
                label
                    .ancestor(gtk::ListView::static_type())
                    .is_some_and(|list| list.is_ancestor(row))
            })
            .find(|label| label.is_mapped() && label.layout().is_ellipsized())?;
        if !row.has_tooltip() {
            let whole_row = gdk::Rectangle::new(0, 0, row.width(), row.height());
            return Some((cut.text().into(), whole_row));
        }
        let bounds = cut.compute_bounds(row)?;
        let choice = gdk::Rectangle::new(
            bounds.x() as i32,
            bounds.y() as i32,
            bounds.width() as i32,
            bounds.height() as i32,
        );
        choice
            .contains_point(x as i32, y as i32)
            .then(|| (cut.text().into(), choice))
    });
}

/// Wrapped in the open list, one line on the row: the same factory draws both.
/// The list is the popover inside the row, not one the row itself sits in.
fn fit_where_shown(label: &gtk::Label) {
    let row = label
        .ancestor(adw::ComboRow::static_type())
        .and_downcast::<adw::ComboRow>();
    let in_list = match (label.ancestor(gtk::Popover::static_type()), &row) {
        (Some(popover), Some(row)) => popover.is_ancestor(row),
        _ => false,
    };
    label.set_wrap(in_list);
    if in_list {
        label.set_ellipsize(gtk::pango::EllipsizeMode::None);
        label.set_width_chars(-1);
        label.set_max_width_chars(LIST_WRAP_CHARS);
    } else {
        let short = label.text().chars().count() <= VALUE_WHOLE_CHARS;
        let (cut, least) = if short {
            (gtk::pango::EllipsizeMode::None, -1)
        } else {
            (gtk::pango::EllipsizeMode::End, VALUE_LEAST_CHARS)
        };
        label.set_ellipsize(cut);
        label.set_width_chars(least);
        label.set_max_width_chars(-1);
        if let Some(row) = row {
            tell_cut_choice(&row);
        }
    }
}

/// GTK opens the popup with the focus on its first item; once the popover has
/// shown, the chosen item takes it, or only scrolls into view where a search
/// field keeps the keyboard.
fn focus_chosen_item_on_open<W: IsA<gtk::Widget>>(owner: &W, selected: fn(&W) -> u32) {
    crate::popover::install();
    let Some(popover) = first_descendant::<gtk::Popover>(owner.upcast_ref()) else {
        return;
    };
    let owner = owner.downgrade();
    popover.connect_show(move |popover| {
        let Some(owner) = owner.upgrade() else {
            return;
        };
        let chosen = selected(&owner);
        if chosen != gtk::INVALID_LIST_POSITION
            && let Some(list) = first_descendant::<gtk::ListView>(popover.upcast_ref())
        {
            let searching = first_descendant::<gtk::SearchEntry>(popover.upcast_ref())
                .is_some_and(|search| search.is_visible());
            let flags = if searching {
                gtk::ListScrollFlags::NONE
            } else {
                gtk::ListScrollFlags::FOCUS
            };
            list.scroll_to(chosen, flags, None);
        }
    });
}

/// Let the list's search find a choice by its letters without their accents,
/// and search also the strings of an owner without an expression, for which GTK
/// and libadwaita go on listing every choice.
fn search_without_accents<W: IsA<gtk::Widget>>(
    owner: &W,
    searched: fn(&W) -> (Option<gtk::Expression>, gtk::StringFilterMatchMode),
) {
    let Some(popover) = first_descendant::<gtk::Popover>(owner.upcast_ref()) else {
        return;
    };
    let Some(search) = first_descendant::<gtk::SearchEntry>(popover.upcast_ref()) else {
        return;
    };
    let plain = Rc::new(PlainSearch {
        owner: owner.downgrade(),
        searched,
        filter: RefCell::new(None),
        nothing_found: NothingFound::below(&popover),
        followed: gtk::glib::WeakRef::new(),
        is_due: Cell::new(false),
    });
    // The owner lists every choice of another model, whatever was searched for.
    let (again, searching) = (Rc::clone(&plain), search.downgrade());
    owner.connect_notify_local(Some("model"), move |_, _| again.run_again(&searching));
    // After the owner's own handler, which filters by the text as typed.
    search.connect_search_changed(move |search| plain.run(search));
}

/// A drop-down's search by letters without their accents.
struct PlainSearch<W: IsA<gtk::Widget>> {
    owner: gtk::glib::WeakRef<W>,
    searched: fn(&W) -> (Option<gtk::Expression>, gtk::StringFilterMatchMode),
    filter: RefCell<Option<gtk::StringFilter>>,
    nothing_found: NothingFound,
    /// The list whose changes are heard.
    followed: gtk::glib::WeakRef<gtk::FilterListModel>,
    /// The choices changed since the last search, and another is on its way.
    is_due: Cell<bool>,
}

impl<W: IsA<gtk::Widget>> PlainSearch<W> {
    fn run(self: &Rc<Self>, search: &gtk::SearchEntry) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let Some(list) = first_descendant::<gtk::Popover>(owner.upcast_ref())
            .and_then(|popover| first_descendant::<gtk::ListView>(popover.upcast_ref()))
        else {
            return;
        };
        let Some(choices) = list
            .model()
            .and_downcast::<gtk::SingleSelection>()
            .and_then(|selection| selection.model())
            .and_downcast::<gtk::FilterListModel>()
        else {
            return;
        };
        if self.followed.upgrade().as_ref() != Some(&choices) {
            self.followed.set(Some(&choices));
            self.follow(&choices, search);
        }
        let (expression, match_mode) = (self.searched)(&owner);
        let first = choices.model().and_then(|all| all.item(0));
        if expression.is_some() || first.is_some_and(|choice| choice.is::<gtk::StringObject>()) {
            self.narrow(
                &choices,
                &plain_letters(&search.text()),
                expression,
                match_mode,
            );
        }
        self.nothing_found.tell(search, &list, &choices);
    }

    /// Search changed choices for what is still in `search`.
    fn run_again(self: &Rc<Self>, search: &gtk::glib::WeakRef<gtk::SearchEntry>) {
        if let Some(search) = search.upgrade().filter(|search| !search.text().is_empty()) {
            self.run(&search);
        }
    }

    /// Leave in `choices` the ones that hold `typed`.
    fn narrow(
        &self,
        choices: &gtk::FilterListModel,
        typed: &str,
        expression: Option<gtk::Expression>,
        match_mode: gtk::StringFilterMatchMode,
    ) {
        // The owner puts in a filter of its own when what it searches changes.
        // Kept otherwise, a longer search without accents goes on from what the
        // last one found.
        let kept = self
            .filter
            .borrow()
            .clone()
            .filter(|filter| choices.filter().as_ref() == Some(filter.upcast_ref()));
        if let Some(filter) = kept {
            filter.set_search(Some(typed));
            return;
        }
        let plain = gtk::ClosureExpression::with_callback(gtk::Expression::NONE, move |values| {
            let choice = values.first().and_then(|item| item.get().ok());
            choice
                .and_then(|choice| choice_text(&choice, expression.as_ref()))
                .map(|text| plain_letters(&text))
                .unwrap_or_default()
        });
        // A string filter, which the owner clears before it reads the position
        // of the choice picked.
        let filter = gtk::StringFilter::new(Some(plain));
        filter.set_match_mode(match_mode);
        filter.set_search(Some(typed));
        choices.set_filter(Some(&filter));
        self.filter.replace(Some(filter));
    }

    /// Search again once `choices` change under a search already made.
    fn follow(self: &Rc<Self>, choices: &gtk::FilterListModel, search: &gtk::SearchEntry) {
        let (plain, search) = (Rc::downgrade(self), search.downgrade());
        choices.connect_items_changed(move |_, _, _, _| {
            let Some(plain) = plain.upgrade().filter(|plain| !plain.is_due.replace(true)) else {
                return;
            };
            let search = search.clone();
            // As a person types, the owner filters by the text with its accents
            // first, which may find nothing until the search here has run.
            gtk::glib::idle_add_local_once(move || {
                plain.is_due.set(false);
                plain.run_again(&search);
            });
        });
    }
}

/// What a popup says in place of a list its search left empty.
struct NothingFound(gtk::Label);

impl NothingFound {
    fn below(popover: &gtk::Popover) -> Self {
        // libadwaita's words, already in the languages it is translated to.
        let label = gtk::Label::builder()
            .label(gtk::glib::dgettext(Some("libadwaita"), "No Results Found"))
            .css_classes(["dimmed"])
            .margin_top(12)
            .margin_bottom(12)
            .visible(false)
            .build();
        if let Some(scrolled) = first_descendant::<gtk::ScrolledWindow>(popover.upcast_ref())
            && let Some(content) = scrolled.parent()
        {
            label.insert_after(&content, Some(&scrolled));
        }
        Self(label)
    }

    fn tell(
        &self,
        search: &gtk::SearchEntry,
        list: &gtk::ListView,
        choices: &gtk::FilterListModel,
    ) {
        let Self(label) = self;
        let nothing = choices.n_items() == 0 && !plain_letters(&search.text()).is_empty();
        if label.get_visible() == nothing {
            return;
        }
        // The popup keeps the width its choices gave it.
        label.set_width_request(if nothing { list.width() } else { -1 });
        label.set_visible(nothing);
        if nothing {
            // From the field with the keyboard, which a screen reader follows.
            crate::announce::announce(
                search,
                &label.label(),
                gtk::AccessibleAnnouncementPriority::Medium,
            );
        }
    }
}

/// The text of the choice `item`: what `expression` gives for it, else a
/// [`gtk::StringObject`]'s string.
fn choice_text(item: &gtk::glib::Object, expression: Option<&gtk::Expression>) -> Option<String> {
    match expression {
        Some(expression) => expression
            .evaluate(Some(item))
            .and_then(|value| value.get::<Option<String>>().ok().flatten()),
        None => item
            .downcast_ref::<gtk::StringObject>()
            .map(|choice| choice.string().into()),
    }
}

/// `text` without its accents; the filter itself ignores case.
fn plain_letters(text: &str) -> String {
    if text.is_ascii() {
        return text.to_owned();
    }
    gtk::glib::normalize(text, gtk::glib::NormalizeMode::Default)
        .chars()
        .filter(|character| !('\u{300}'..='\u{36f}').contains(character))
        .collect()
}

fn first_descendant<T: IsA<gtk::Widget>>(widget: &gtk::Widget) -> Option<T> {
    descendants(widget).find_map(|widget| widget.downcast::<T>().ok())
}

/// The text `item` shows: its factory's label, which the drop-down's
/// expression filled, else a [`gtk::StringObject`]'s string.
fn shown_text(item: &gtk::ListItem) -> Option<String> {
    let label = item
        .child()
        .into_iter()
        .flat_map(|child| subtree(&child))
        .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
        .map(|label| label.text().to_string())
        .find(|text| !text.is_empty());
    label.or_else(|| {
        item.item()
            .and_downcast::<gtk::StringObject>()
            .map(|value| value.string().into())
    })
}

/// Name each item `factory` makes after the text it shows, once per factory.
/// GTK's and libadwaita's default factories draw a label and a check
/// mark but leave the list item unnamed, so a screen reader reads an empty
/// item; naming it keeps the factory's look. An item the factory named
/// itself, which binds first, keeps that name.
fn name_items(factory: Option<gtk::ListItemFactory>) -> bool {
    let Some(factory) = factory.and_then(|factory| first_dressing(&factory, Dressing::Named))
    else {
        return false;
    };
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        // The property, not `accessible_label()`, whose binding cannot
        // return the NULL an unnamed item has.
        let named = item
            .property::<Option<gtk::glib::GString>>("accessible-label")
            .is_some_and(|name| !name.is_empty());
        if !named && let Some(shown) = shown_text(item) {
            item.set_accessible_label(&shown);
        }
    });
    // A reused item starts unnamed, so the name above never outlives its choice.
    factory.connect_unbind(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            item.set_accessible_label("");
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each item `list` shows is named by the choice of the same index, so a
    /// screen reader reads the choice and not an empty row.
    fn assert_named(list: &gtk::ListView, choices: &[&std::ffi::CStr]) {
        // The compositor closes every popup when another window takes the
        // activation, which another test's window may do at any time, so the
        // wait is for the items to have been shown, not to be shown still.
        let shows_items =
            |list: &gtk::ListView| list.first_child().is_some_and(|item| item.is_mapped());
        let shown = std::rc::Rc::new(std::cell::Cell::new(false));
        list.connect_map({
            let shown = std::rc::Rc::clone(&shown);
            move |list| {
                if shows_items(list) {
                    shown.set(true);
                }
            }
        });
        assert!(big_testkit::harness::pump_until(
            || shown.get() || shows_items(list)
        ));
        let mut item = list.first_child();
        for choice in choices {
            let widget = item.expect("an item per choice");
            assert_eq!(name_mismatch(&widget, choice), None, "{choice:?}");
            item = widget.next_sibling();
        }
        assert!(item.is_none());
    }

    /// What `widget`'s accessible name is when it is not `name`.
    fn name_mismatch(widget: &gtk::Widget, name: &std::ffi::CStr) -> Option<gtk::glib::GString> {
        // SAFETY: the widget outlives the call, and the label property's
        // variadic value is a NUL-terminated string.
        unsafe {
            gtk::glib::translate::from_glib_full(gtk::ffi::gtk_test_accessible_check_property(
                gtk::glib::translate::ToGlibPtr::to_glib_none(
                    widget.upcast_ref::<gtk::Accessible>(),
                )
                .0,
                gtk::ffi::GTK_ACCESSIBLE_PROPERTY_LABEL,
                name.as_ptr(),
            ))
        }
    }

    #[test]
    fn choice_row_names_its_choices() {
        big_testkit::harness::require_gtk_test(|| {
            let row = choice_row("Theme", &["Light", "Dark"]);
            // The popup's list, built from the row's own model and factory.
            let list = gtk::ListView::new(
                row.model().map(|model| gtk::NoSelection::new(Some(model))),
                row.factory(),
            );
            let window = gtk::Window::builder().child(&list).build();
            window.present();
            assert_named(&list, &[c"Light", c"Dark"]);
            window.destroy();
        });
    }

    /// A narrow row gives its choice room to be read before the title takes it,
    /// and a longer choice is said whole by the row's tooltip.
    #[test]
    fn narrow_row_keeps_choice_readable() {
        big_testkit::harness::require_gtk_test(|| {
            let long = "Follow the system's appearance";
            let row = choice_row("A title long enough to fill a narrow row", &[long, "Dark"]);
            let list = gtk::ListBox::new();
            list.append(&row);
            let window = gtk::Window::builder()
                .child(&list)
                .default_width(300)
                .build();
            window.present();
            let shown = || {
                descendants(&row)
                    .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
                    .find(|label| label.width() > 0 && label.text() == row_choice(&row))
            };
            assert!(big_testkit::harness::pump_until(|| shown().is_some()));
            let label = shown().expect("the row shows its choice");
            let told = || {
                let tips = crate::tooltip::area_tips(row.upcast_ref())?;
                tips(row.upcast_ref(), 0.0, 0.0).map(|(text, _)| text)
            };
            assert_eq!(told().as_deref(), Some(long));
            row.set_tooltip_text(Some("Used by every window"));
            assert_eq!(told(), None, "the row's own away from the choice");
            let tips = crate::tooltip::area_tips(row.upcast_ref()).expect("tips");
            let middle = label.compute_bounds(&row).expect("in the row").center();
            let (text, _) = tips(row.upcast_ref(), middle.x().into(), middle.y().into())
                .expect("the choice over it");
            assert_eq!(text, long);
            row.set_tooltip_text(None);
            let (_, whole) = label.create_pango_layout(Some(long)).pixel_extents();
            assert!(label.width() * 3 > whole.width(), "{}", label.width());
            row.set_selected(1);
            assert!(big_testkit::harness::pump_until(
                || shown().is_some_and(|label| !label.layout().is_ellipsized())
            ));
            assert_eq!(told(), None, "a whole choice needs no tooltip");
            crate::tooltip::set_area_tips(&row, |_, _, _| {
                Some(("Help".to_owned(), gdk::Rectangle::new(0, 0, 1, 1)))
            });
            row.set_selected(0);
            assert!(big_testkit::harness::pump_until(|| shown().is_some()));
            assert_eq!(told().as_deref(), Some("Help"), "the program's own stay");
            window.destroy();
        });
    }

    fn row_choice(row: &adw::ComboRow) -> gtk::glib::GString {
        row.selected_item()
            .and_downcast::<gtk::StringObject>()
            .expect("a chosen item")
            .string()
    }

    #[test]
    fn drop_down_names_its_choices() {
        big_testkit::harness::require_gtk_test(|| {
            for dropdown in [
                from_strings(&["Light", "Dark"]),
                // A popup list of its own, as the greeter's session list has.
                build_drop_down(
                    gtk::DropDown::builder()
                        .model(&gtk::StringList::new(&["Light", "Dark"]))
                        .list_factory(&gtk::SignalListItemFactory::new()),
                ),
            ] {
                let window = gtk::Window::builder().child(&dropdown).build();
                window.present();
                big_testkit::harness::pump();
                gtk::prelude::WidgetExt::activate(&dropdown);
                let popover =
                    first_descendant::<gtk::Popover>(dropdown.upcast_ref()).expect("popup");
                let list = first_descendant::<gtk::ListView>(popover.upcast_ref()).expect("list");
                assert_named(&list, &[c"Light", c"Dark"]);
                window.destroy();
            }
        });
    }

    /// A search finds a choice by its words without their accents, also when no
    /// expression was given, and the choice picked from it is the one chosen.
    #[test]
    fn search_finds_choice_without_accents() {
        big_testkit::harness::require_gtk_test(|| {
            let cities = ["Belém", "Santos", "São Paulo", "São Luís"];
            let model = gtk::StringList::new(&cities);
            let row = build(adw::ComboRow::builder().model(&model).enable_search(true));
            let dropdown = build_drop_down(
                gtk::DropDown::builder()
                    .model(&model)
                    .enable_search(true)
                    .search_match_mode(gtk::StringFilterMatchMode::Substring)
                    .expression(gtk::PropertyExpression::new(
                        gtk::StringObject::static_type(),
                        gtk::Expression::NONE,
                        "string",
                    )),
            );
            let content = gtk::ListBox::new();
            content.append(&row);
            content.append(&dropdown);
            let window = gtk::Window::builder().child(&content).build();
            window.present();
            for (owner, typed, found, city) in [
                (row.upcast_ref::<gtk::Widget>(), "SAO", 2, 2),
                (dropdown.upcast_ref(), "luis", 1, 3),
                (dropdown.upcast_ref(), "são p", 1, 2),
            ] {
                let popup = first_descendant::<gtk::Popover>(owner).expect("popup");
                popup.popup();
                let search = first_descendant::<gtk::SearchEntry>(owner).expect("search");
                let list = first_descendant::<gtk::ListView>(popup.upcast_ref()).expect("list");
                let shown = || list.model().map_or(0, |model| model.n_items());
                search.set_text(typed);
                assert!(
                    big_testkit::harness::pump_until(|| shown() == found),
                    "{typed}: {}",
                    shown()
                );
                list.emit_by_name::<()>("activate", &[&0_u32]);
                let chosen = owner.property::<u32>("selected");
                assert_eq!(chosen, city, "{typed}");
                assert!(big_testkit::harness::pump_until(|| shown() == 4));
            }

            // A new expression applies to the next search.
            row.set_expression(Some(gtk::ConstantExpression::new("Olá")));
            dropdown.set_expression(Some(gtk::ConstantExpression::new("Olá")));
            for owner in [row.upcast_ref::<gtk::Widget>(), dropdown.upcast_ref()] {
                let popup = first_descendant::<gtk::Popover>(owner).expect("popup");
                popup.popup();
                let search = first_descendant::<gtk::SearchEntry>(owner).expect("search");
                let list = first_descendant::<gtk::ListView>(popup.upcast_ref()).expect("list");
                let shown = || list.model().map_or(0, |model| model.n_items());
                let nothing_found = descendants(&popup)
                    .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
                    .find(|label| label.label() == "No Results Found")
                    .expect("words for an empty list");
                assert!(!nothing_found.is_visible());
                for (typed, found) in [("luis", 0), ("ola", 4)] {
                    let width = popup.width();
                    search.set_text(typed);
                    assert!(
                        big_testkit::harness::pump_until(|| shown() == found),
                        "{typed}: {}",
                        shown()
                    );
                    assert_eq!(nothing_found.is_visible(), found == 0, "{typed}");
                    big_testkit::harness::pump();
                    assert!(
                        popup.width() >= width,
                        "{typed}: {} of {width}",
                        popup.width()
                    );
                }
                popup.popdown();
            }
            window.destroy();
        });
    }

    /// Choices no expression reads stay listed whatever is typed.
    #[test]
    fn unreadable_choices_stay_listed() {
        big_testkit::harness::require_gtk_test(|| {
            let choices = [1.0, 2.0].map(|value| gtk::Adjustment::builder().value(value).build());
            let choices = gtk::gio::ListStore::from_iter(choices);
            let row = build(adw::ComboRow::builder().model(&choices).enable_search(true));
            let window = gtk::Window::builder().child(&row).build();
            window.present();
            let popup = first_descendant::<gtk::Popover>(row.upcast_ref()).expect("popup");
            popup.popup();
            let search = first_descendant::<gtk::SearchEntry>(popup.upcast_ref()).expect("search");
            let searched = Rc::new(std::cell::Cell::new(false));
            let heard = Rc::clone(&searched);
            search.connect_search_changed(move |_| heard.set(true));
            search.set_text("a");
            assert!(big_testkit::harness::pump_until(|| searched.get()));
            let list = first_descendant::<gtk::ListView>(popup.upcast_ref()).expect("list");
            assert_eq!(list.model().map_or(0, |model| model.n_items()), 2);
            window.destroy();
        });
    }

    #[test]
    fn emptied_list_says_so() {
        big_testkit::harness::require_gtk_test(|| {
            let choices = gtk::StringList::new(&["Front", "Rear"]);
            let dropdown =
                build_drop_down(gtk::DropDown::builder().model(&choices).enable_search(true));
            let window = gtk::Window::builder().child(&dropdown).build();
            window.present();
            let popup = first_descendant::<gtk::Popover>(dropdown.upcast_ref()).expect("popup");
            popup.popup();
            let search = first_descendant::<gtk::SearchEntry>(popup.upcast_ref()).expect("search");
            choices.splice(0, 2, &[]);
            let nothing_found = descendants(&popup)
                .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
                .find(|label| label.label() == "No Results Found")
                .expect("what an empty list says");
            for (typed, said) in [("a", true), ("", false)] {
                search.set_text(typed);
                assert!(
                    big_testkit::harness::pump_until(|| nothing_found.is_visible() == said),
                    "{typed:?}, open: {}",
                    popup.is_visible()
                );
            }
            // The choices change under a search already made, first of a list that
            // had none.
            search.set_text("fr");
            assert!(big_testkit::harness::pump_until(
                || nothing_found.is_visible()
            ));
            let listed = || {
                let list = first_descendant::<gtk::ListView>(popup.upcast_ref()).expect("list");
                list.model().map_or(0, |model| model.n_items())
            };
            for (now, found) in [(&["Rear"][..], 0), (&["Rear", "Front"], 1), (&[], 0)] {
                choices.splice(0, choices.n_items(), now);
                big_testkit::harness::pump();
                assert_eq!(
                    (listed(), nothing_found.is_visible()),
                    (found, found == 0),
                    "{now:?}"
                );
            }
            // Other choices are searched for it too.
            for (others, said) in [(["Rear", "Left"], true), (["Rear", "Front"], false)] {
                dropdown.set_model(Some(&gtk::StringList::new(&others)));
                assert_eq!(
                    (listed(), nothing_found.is_visible()),
                    (u32::from(!said), said),
                    "{others:?}"
                );
            }
            window.destroy();
        });
    }

    /// A screen reader opens a drop-down with another one still open.
    #[test]
    fn second_popup_replaces_the_first() {
        big_testkit::harness::require_gtk_test(|| {
            let first = from_strings(&["Light", "Dark"]);
            let second = from_strings(&["Left", "Right"]);
            let row = choice_row("Corner", &["Round", "Square"]);
            let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
            content.append(&first);
            content.append(&second);
            let group = adw::PreferencesGroup::new();
            group.add(&row);
            content.append(&group);
            let window = gtk::Window::builder().child(&content).build();
            window.present();
            big_testkit::harness::pump();
            let popup = |owner: &gtk::Widget| {
                first_descendant::<gtk::Popover>(owner).expect("the owner's popup")
            };
            let mut before: Option<gtk::Popover> = None;
            for owner in [
                first.upcast_ref::<gtk::Widget>(),
                second.upcast_ref(),
                row.upcast_ref(),
            ] {
                let popup = popup(owner);
                let maps = big_testkit::harness::count_maps(&popup);
                if let Some(before) = &before {
                    assert!(before.is_mapped(), "still open under {owner:?}");
                }
                owner.activate();
                assert!(
                    big_testkit::harness::pump_until(|| maps.get() > 0),
                    "{owner:?}"
                );
                assert!(before.is_none_or(|before| !before.is_visible()));
                before = Some(popup);
            }
            window.destroy();
        });
    }

    /// The popup's list of `dropdown`, built from its own model and factory.
    fn list_of(dropdown: &gtk::DropDown) -> gtk::ListView {
        gtk::ListView::new(
            dropdown
                .model()
                .map(|model| gtk::NoSelection::new(Some(model))),
            dropdown.factory(),
        )
    }

    /// Items of a model shown through the drop-down's expression are named by
    /// the text they show.
    #[test]
    fn expression_choices_are_named() {
        big_testkit::harness::require_gtk_test(|| {
            let choices = gtk::gio::ListStore::new::<gtk::Label>();
            for name in ["Front", "Rear"] {
                choices.append(&gtk::Label::new(Some(name)));
            }
            let dropdown = build_drop_down(gtk::DropDown::builder().model(&choices).expression(
                gtk::PropertyExpression::new(
                    gtk::Label::static_type(),
                    None::<gtk::Expression>,
                    "label",
                ),
            ));
            let window = gtk::Window::builder().child(&dropdown).build();
            window.present();
            big_testkit::harness::pump();
            gtk::prelude::WidgetExt::activate(&dropdown);
            let popover = first_descendant::<gtk::Popover>(dropdown.upcast_ref()).expect("popup");
            let list = first_descendant::<gtk::ListView>(popover.upcast_ref()).expect("list");
            assert_named(&list, &[c"Front", c"Rear"]);
            window.destroy();
        });
    }

    /// The default factories GTK makes again for a new expression name their
    /// items too.
    #[test]
    fn new_expression_keeps_names() {
        big_testkit::harness::require_gtk_test(|| {
            let dropdown = from_strings(&["Front", "Rear"]);
            dropdown.set_expression(Some(gtk::PropertyExpression::new(
                gtk::StringObject::static_type(),
                None::<gtk::Expression>,
                "string",
            )));
            let window = gtk::Window::builder().child(&dropdown).build();
            window.present();
            big_testkit::harness::pump();
            gtk::prelude::WidgetExt::activate(&dropdown);
            let popover = first_descendant::<gtk::Popover>(dropdown.upcast_ref()).expect("popup");
            let list = first_descendant::<gtk::ListView>(popover.upcast_ref()).expect("list");
            assert_named(&list, &[c"Front", c"Rear"]);
            window.destroy();
        });
    }

    /// The default factory libadwaita makes again for a new expression shows
    /// its choices whole and names them.
    #[test]
    fn row_new_expression_keeps_names() {
        big_testkit::harness::require_gtk_test(|| {
            let row = choice_row("Camera", &["Front", "Rear"]);
            row.set_expression(Some(gtk::PropertyExpression::new(
                gtk::StringObject::static_type(),
                None::<gtk::Expression>,
                "string",
            )));
            let list = gtk::ListView::new(
                row.model().map(|model| gtk::NoSelection::new(Some(model))),
                row.factory(),
            );
            let window = gtk::Window::builder().child(&list).build();
            window.present();
            assert_named(&list, &[c"Front", c"Rear"]);
            window.destroy();
        });
    }

    /// Items GTK already made with the factory it made for a new expression
    /// are named too.
    #[test]
    fn expression_after_showing_keeps_names() {
        big_testkit::harness::require_gtk_test(|| {
            let dropdown = from_strings(&["Front", "Rear"]);
            let window = gtk::Window::builder().child(&dropdown).build();
            window.present();
            big_testkit::harness::pump();
            gtk::prelude::WidgetExt::activate(&dropdown);
            big_testkit::harness::pump();
            dropdown.set_expression(Some(gtk::PropertyExpression::new(
                gtk::StringObject::static_type(),
                None::<gtk::Expression>,
                "string",
            )));
            let popover = first_descendant::<gtk::Popover>(dropdown.upcast_ref()).expect("popup");
            let list = first_descendant::<gtk::ListView>(popover.upcast_ref()).expect("list");
            assert_named(&list, &[c"Front", c"Rear"]);
            window.destroy();
        });
    }

    /// The choices of a shown row stay whole, and its open popup's named,
    /// after its expression changes.
    #[test]
    fn row_expression_after_showing_keeps_whole() {
        big_testkit::harness::require_gtk_test(|| {
            let row = choice_row(
                "Camera",
                &["Front choice that is longer than twenty", "Rear"],
            );
            let list_box = gtk::ListBox::new();
            list_box.append(&row);
            let window = gtk::Window::builder().child(&list_box).build();
            window.present();
            big_testkit::harness::pump();
            gtk::prelude::WidgetExt::activate(&row);
            big_testkit::harness::pump();
            row.set_expression(Some(gtk::PropertyExpression::new(
                gtk::StringObject::static_type(),
                None::<gtk::Expression>,
                "string",
            )));
            big_testkit::harness::pump();
            let cut: Vec<_> = descendants(row.upcast_ref::<gtk::Widget>())
                .filter_map(|w| w.downcast::<gtk::Label>().ok())
                .filter(|l| l.max_width_chars() == 20)
                .map(|l| l.label().to_string())
                .collect();
            assert!(cut.is_empty(), "cut at 20: {cut:?}");
            let popover = first_descendant::<gtk::Popover>(row.upcast_ref()).expect("popup");
            let list = first_descendant::<gtk::ListView>(popover.upcast_ref()).expect("list");
            assert_named(
                &list,
                &[c"Front choice that is longer than twenty", c"Rear"],
            );
            window.destroy();
        });
    }

    /// A factory that names its items keeps its names.
    #[test]
    fn factory_names_are_kept() {
        big_testkit::harness::require_gtk_test(|| {
            let shown_as = |code: &str| match code {
                "pt_BR" => "Portuguese (Brazil)",
                _ => "English",
            };
            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(|_, item| {
                if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                    item.set_child(Some(&gtk::Label::new(None)));
                }
            });
            factory.connect_bind(move |_, item| {
                let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                    return;
                };
                if let Some(code) = item.item().and_downcast::<gtk::StringObject>() {
                    let name = shown_as(&code.string());
                    item.child()
                        .and_downcast::<gtk::Label>()
                        .expect("the label setup made")
                        .set_label(name);
                    item.set_accessible_label(name);
                }
            });
            let languages = gtk::StringList::new(&["pt_BR", "en"]);
            let named =
                build_drop_down(gtk::DropDown::builder().model(&languages).factory(&factory));
            let list = list_of(&named);
            let window = gtk::Window::builder().child(&list).build();
            window.present();
            assert_named(&list, &[c"Portuguese (Brazil)", c"English"]);
            window.destroy();
        });
    }

    /// The automatic name follows an item the list binds to another choice.
    #[test]
    fn reused_item_is_renamed() {
        big_testkit::harness::require_gtk_test(|| {
            // More choices than the 200 items a list view makes, so scrolling
            // binds the items it made to other choices.
            let choices: Vec<String> = (0..1000).map(|n| format!("Choice {n}")).collect();
            let dropdown = from_strings(&choices.iter().map(String::as_str).collect::<Vec<_>>());
            let list = list_of(&dropdown);
            let scrolled = gtk::ScrolledWindow::builder()
                .child(&list)
                .min_content_height(120)
                .build();
            let window = gtk::Window::builder().child(&scrolled).build();
            window.present();
            let shows = |text: &str| {
                children(&list).any(|item| {
                    item.is_mapped()
                        && descendants(&item).any(|widget| {
                            widget
                                .downcast::<gtk::Label>()
                                .is_ok_and(|label| label.label() == text)
                        })
                })
            };
            assert!(big_testkit::harness::pump_until(|| shows("Choice 0")));
            list.scroll_to(999, gtk::ListScrollFlags::NONE, None);
            assert!(big_testkit::harness::pump_until(|| shows("Choice 999")));
            for item in children(&list) {
                let shown = descendants(&item)
                    .find_map(|widget| widget.downcast::<gtk::Label>().ok())
                    .expect("the label the item shows")
                    .label();
                let shown = std::ffi::CString::new(shown.as_str()).expect("no NUL");
                assert_eq!(name_mismatch(&item, &shown), None, "{shown:?}");
            }
            window.destroy();
        });
    }

    /// A row inside another popover still shows its choice on one line; only
    /// its own open list wraps.
    #[test]
    fn row_in_popover_keeps_one_line() {
        big_testkit::harness::require_gtk_test(|| {
            let long = "A choice far longer than the row's twenty characters";
            let row = choice_row("Theme", &[long]);
            let list = gtk::ListBox::new();
            list.append(&row);
            let outer = gtk::Popover::builder().child(&list).build();
            let button = gtk::MenuButton::builder().popover(&outer).build();
            let window = gtk::Window::builder().child(&button).build();
            window.present();
            big_testkit::harness::pump();
            let label_in = |popover: &gtk::Widget| {
                descendants(row.upcast_ref::<gtk::Widget>())
                    .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
                    .find(|label| {
                        label.label().as_str() == long
                            && label.ancestor(gtk::Popover::static_type()).as_ref() == Some(popover)
                    })
            };
            let shown = label_in(outer.upcast_ref()).expect("the chosen label on the row");
            assert!(!shown.wraps());
            assert_eq!(shown.ellipsize(), gtk::pango::EllipsizeMode::End);

            button.popup();
            assert!(big_testkit::harness::pump_until(|| outer.is_mapped()));
            gtk::prelude::WidgetExt::activate(&row);
            let own = first_descendant::<gtk::Popover>(row.upcast_ref()).expect("popup");
            let own = own.upcast::<gtk::Widget>();
            assert!(big_testkit::harness::pump_until(|| label_in(&own).is_some()));
            assert!(label_in(&own).is_some_and(|label| label.wraps()));
            window.destroy();
        });
    }

    #[test]
    fn choice_popup_focuses_current_item() {
        big_testkit::harness::require_gtk_test(|| {
            let labels = ["Light", "Dark", "Auto"];
            for row in [
                choice_row("Theme", &labels),
                build(adw::ComboRow::builder().model(&gtk::StringList::new(&labels))),
            ] {
                row.set_selected(1);
                let group = adw::PreferencesGroup::new();
                group.add(&row);
                let window = adw::Window::builder().content(&group).build();
                window.present();
                big_testkit::harness::pump();
                gtk::prelude::WidgetExt::activate(&row);
                let popover = first_descendant::<gtk::Popover>(row.upcast_ref()).expect("popup");
                let list = first_descendant::<gtk::ListView>(popover.upcast_ref()).expect("list");
                let focused = || children(&list).position(|widget| widget.has_focus());
                assert!(big_testkit::harness::pump_until(|| focused().is_some()));
                assert_eq!(focused(), Some(1));
                window.destroy();
            }
            let dropdown = from_strings(&labels);
            dropdown.set_selected(2);
            let window = gtk::Window::builder().child(&dropdown).build();
            window.present();
            big_testkit::harness::pump();
            for opening in 0..2 {
                gtk::prelude::WidgetExt::activate(&dropdown);
                let popover =
                    first_descendant::<gtk::Popover>(dropdown.upcast_ref()).expect("popup");
                let list = first_descendant::<gtk::ListView>(popover.upcast_ref()).expect("list");
                let focused = || children(&list).position(|widget| widget.has_focus());
                assert!(big_testkit::harness::pump_until(|| focused().is_some()));
                assert_eq!(focused(), Some(2), "opening {opening}");
                popover.popdown();
                assert!(big_testkit::harness::pump_until(|| !popover.is_mapped()));
            }
            window.destroy();
        });
    }

    /// The field's name stays first through every change of what is chosen.
    #[test]
    fn named_drop_down_follows_choice() {
        big_testkit::harness::require_gtk_test(|| {
            let dropdown = named_drop_down(
                gtk::DropDown::builder().model(&gtk::StringList::new(&[])),
                "Camera",
            );
            let reads = |name: &std::ffi::CStr| name_mismatch(dropdown.upcast_ref(), name);
            assert!(!gtk::test_accessible_has_relation(
                &dropdown,
                gtk::AccessibleRelation::LabelledBy
            ));
            assert_eq!(reads(c"Camera"), None);
            dropdown.set_model(Some(&gtk::StringList::new(&["Front", "Rear"])));
            assert_eq!(reads(c"Camera: Front"), None);
            dropdown.set_selected(1);
            assert_eq!(reads(c"Camera: Rear"), None);
            // The drop-down shows what its expression says, not the item's string.
            dropdown.set_expression(Some(gtk::ClosureExpression::with_callback(
                [] as [gtk::Expression; 0],
                |values| {
                    let item = values[0].get::<gtk::StringObject>().expect("a choice");
                    format!("{} lens", item.string())
                },
            )));
            assert_eq!(reads(c"Camera: Rear lens"), None);
            dropdown.set_model(Some(&gtk::StringList::new(&[])));
            assert_eq!(reads(c"Camera"), None);
        });
    }

    /// The name follows a property the expression reads on the chosen item,
    /// changed without replacing the item.
    #[test]
    fn named_drop_down_follows_item_property() {
        big_testkit::harness::require_gtk_test(|| {
            let choices = gtk::gio::ListStore::new::<gtk::Label>();
            let front = gtk::Label::new(Some("Front"));
            choices.append(&front);
            let dropdown = named_drop_down(
                gtk::DropDown::builder()
                    .model(&choices)
                    .expression(gtk::PropertyExpression::new(
                        gtk::Label::static_type(),
                        None::<gtk::Expression>,
                        "label",
                    )),
                "Camera",
            );
            let reads = |name: &std::ffi::CStr| name_mismatch(dropdown.upcast_ref(), name);
            assert_eq!(reads(c"Camera: Front"), None);
            front.set_label("Rear");
            assert_eq!(reads(c"Camera: Rear"), None);
        });
    }

    /// The `(role, name)` of each node of `application` in tree order whose
    /// AT-SPI role is one of `roles`, as a screen reader reads them.
    fn heard(
        bus: &gtk::gio::DBusConnection,
        application: &str,
        roles: &[&str],
    ) -> Vec<(String, String)> {
        let call =
            |path: &str, interface: &str, method: &str, arguments: Option<gtk::glib::Variant>| {
                gtk::glib::MainContext::default()
                    .block_on(bus.call_future(
                        Some(application),
                        path,
                        interface,
                        method,
                        arguments.as_ref(),
                        None,
                        gtk::gio::DBusCallFlags::NONE,
                        5000,
                    ))
                    .expect("the application answers")
            };
        let mut found = Vec::new();
        let mut pending = vec!["/org/a11y/atspi/accessible/root".to_owned()];
        while let Some(path) = pending.pop() {
            let role = call(&path, "org.a11y.atspi.Accessible", "GetRoleName", None)
                .child_value(0)
                .get::<String>()
                .expect("a role name");
            if roles.contains(&role.as_str()) {
                let name = call(
                    &path,
                    "org.freedesktop.DBus.Properties",
                    "Get",
                    Some(("org.a11y.atspi.Accessible", "Name").to_variant()),
                )
                .child_value(0)
                .as_variant()
                .and_then(|name| name.get::<String>())
                .expect("a name");
                found.push((role, name));
            }
            let children = call(&path, "org.a11y.atspi.Accessible", "GetChildren", None);
            let children: Vec<String> = children
                .child_value(0)
                .iter()
                .filter_map(|child| child.child_value(1).get::<gtk::glib::variant::ObjectPath>())
                .map(|path| path.as_str().to_owned())
                .collect();
            pending.extend(children.into_iter().rev());
        }
        found
    }

    /// The combo box and the button that takes its focus are both read as the
    /// field and its choice, empty and after a choice made in its list.
    #[test]
    #[ignore = "other-display: needs the AT-SPI bridge: tools/headless-gate.sh --accessible cargo test -p big-gtk-kit -- --ignored"]
    fn named_drop_down_heard_with_choice() {
        big_testkit::harness::require_gtk_test(|| {
            use big_testkit::atspi::{accessibility_bus, settle};
            let empty = named_drop_down(
                gtk::DropDown::builder().model(&gtk::StringList::new(&[])),
                "Microphone",
            );
            let chosen = named_drop_down(
                gtk::DropDown::builder().model(&gtk::StringList::new(&["Front", "Rear"])),
                "Camera",
            );
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            column.append(&empty);
            column.append(&chosen);
            let window = gtk::Window::builder().child(&column).build();
            window.present();
            settle();
            let (bus, application) =
                accessibility_bus().expect("the AT-SPI bridge (headless-gate.sh --accessible)");
            let read = || heard(&bus, &application, &["combo box", "toggle button"]);
            let expected = |choice: &str| {
                [
                    ("combo box", "Microphone"),
                    ("toggle button", "Microphone"),
                    ("combo box", choice),
                    ("toggle button", choice),
                ]
                .map(|(role, name)| (role.to_owned(), name.to_owned()))
            };
            assert_eq!(read(), expected("Camera: Front"));

            gtk::prelude::WidgetExt::activate(&chosen);
            let popover = first_descendant::<gtk::Popover>(chosen.upcast_ref()).expect("popup");
            let list = first_descendant::<gtk::ListView>(popover.upcast_ref()).expect("list");
            // A click selects the row in the list, then activates it.
            list.model()
                .and_downcast::<gtk::SingleSelection>()
                .expect("the list's selection")
                .set_selected(1);
            list.emit_by_name::<()>("activate", &[&1_u32]);
            settle();
            assert_eq!(chosen.selected(), 1);
            assert_eq!(read(), expected("Camera: Rear"));
            window.destroy();
        });
    }
}
