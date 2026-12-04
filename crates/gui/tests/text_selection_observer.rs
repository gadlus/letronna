use std::{cell::Cell, rc::Rc};

use gpui::{
    Context, HitboxBehavior, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext,
    Window, div, prelude::FluentBuilder as _,
};
use gpui_base::{ElementExt as _, TextSelection, TextSelectionHandle, TextSelectionLayer, TextSelectionRegistration};

struct SelectionView {
    enabled: bool,
    selection: TextSelectionHandle,
}

impl Render for SelectionView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selection = self.selection.clone();
        div().when(self.enabled, |this| {
            this.child(TextSelectionLayer).child(div().size_full().on_prepaint(
                move |bounds, window, cx| {
                    let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                    selection.register(
                        TextSelectionRegistration::new(hitbox, bounds).with_text_bounds(vec![bounds]),
                        window,
                        cx,
                    );
                },
            ))
        })
    }
}

#[gpui::test]
fn observer_before_layer_receives_changes_and_stops_after_teardown(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| SelectionView {
        enabled: false,
        selection: TextSelectionHandle::new("observed", cx),
    });
    let notifications = Rc::new(Cell::new(0));
    let captured = Rc::new(());
    let weak_capture = Rc::downgrade(&captured);
    let observer = cx.update(|window, cx| {
        let notifications = notifications.clone();
        TextSelection::observe_selection(window, cx, move |_| {
            let _ = &captured;
            notifications.set(notifications.get() + 1);
        })
    });
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.enabled = true;
            cx.notify();
        });
        let _ = window.draw(cx);
        view.read(cx).selection.clone().set_local_selection(true, cx);
        assert!(TextSelection::has_selection(window, cx));
    });
    cx.run_until_parked();
    assert!(notifications.get() > 0);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.enabled = false;
            cx.notify();
        });
        let _ = window.draw(cx);
    });
    drop(observer);
    cx.run_until_parked();
    assert!(weak_capture.upgrade().is_none());
    let count = notifications.get();
    cx.update(|_, cx| view.read(cx).selection.clone().set_local_selection(false, cx));
    cx.run_until_parked();
    assert_eq!(notifications.get(), count);
}
