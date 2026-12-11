use super::*;

fn plain(id: u32) -> crate::ItemControl {
    crate::ItemControl {
        id,
        corner: crate::Corner::TopStart,
        icon: "view-more-symbolic".into(),
        label: format!("control {id}"),
        on: None,
        always: true,
    }
}

fn ids(proxy: &ItemProxy) -> Vec<u32> {
    big_gtk_kit::widget_tree::children(proxy)
        .filter_map(|child| child.downcast::<ControlProxy>().ok())
        .map(|control| control.imp().id.get())
        .collect()
}

/// A button assistive technology holds keeps standing for its control
/// when the item's controls change order: it never turns into another.
#[gtk::test]
#[ignore = "needs a display"]
fn reordered_controls_keep_their_buttons() {
    let proxy = ItemProxy::new();
    describe_controls(&proxy, &[plain(1), plain(2)]);
    let held: Vec<ControlProxy> = big_gtk_kit::widget_tree::children(&proxy)
        .filter_map(|child| child.downcast::<ControlProxy>().ok())
        .collect();
    describe_controls(&proxy, &[plain(2), plain(1)]);
    assert_eq!(ids(&proxy), [2, 1]);
    for (button, id) in held.iter().zip([1, 2]) {
        assert_eq!(button.imp().id.get(), id, "a held button changed control");
    }
}

/// A control left after another goes keeps its button.
#[gtk::test]
#[ignore = "needs a display"]
fn remaining_control_keeps_its_button() {
    let proxy = ItemProxy::new();
    describe_controls(&proxy, &[plain(1), plain(2)]);
    let second = proxy.last_child().expect("two buttons");
    describe_controls(&proxy, &[plain(2)]);
    assert_eq!(ids(&proxy), [2]);
    assert_eq!(proxy.first_child(), Some(second));
}
