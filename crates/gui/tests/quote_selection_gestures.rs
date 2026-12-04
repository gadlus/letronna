use gpui::{
    Context, IntoElement, Modifiers, MouseButton, ParentElement as _, Render, Styled as _,
    TestAppContext, Window, div, point, px,
};
use gpui_base::{SelectableText, TextSelection, TextSelectionHandle, TextSelectionLayer};

struct Messages {
    first: TextSelectionHandle,
    second: TextSelectionHandle,
}

impl Render for Messages {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(TextSelectionLayer).child(
            div().flex().flex_col()
                .child(div().w(px(240.)).h(px(32.)).child(SelectableText::with_handle("first", self.first.clone(), "alpha beta")))
                .child(div().w(px(240.)).h(px(32.)).child(SelectableText::with_handle("second", self.second.clone(), "gamma delta"))),
        )
    }
}

#[gpui::test]
fn mouse_selection_requires_one_message_owner_and_clears(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| Messages {
        first: TextSelectionHandle::new("alpha beta", cx),
        second: TextSelectionHandle::new("gamma delta", cx),
    });
    cx.update(|window, cx| { let _ = window.draw(cx); });
    cx.simulate_mouse_down(point(px(1.), px(12.)), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(point(px(220.), px(12.)), Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(point(px(220.), px(12.)), MouseButton::Left, Modifiers::default());
    cx.update(|window, cx| {
        let _ = window.draw(cx);
        assert_eq!(TextSelection::selected_text(window, cx), "alpha beta");
        assert!(TextSelection::selection_owned_by(view.read(cx).first.entity_id(), window, cx));
        assert!(!TextSelection::selection_owned_by(view.read(cx).second.entity_id(), window, cx));
    });
    // Opening a context menu with the right button preserves the selection,
    // but the left press on its item clears it before the click handler runs.
    cx.simulate_mouse_down(point(px(10.), px(12.)), MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(point(px(10.), px(12.)), MouseButton::Right, Modifiers::default());
    cx.update(|window, cx| {
        assert_eq!(TextSelection::selected_text(window, cx), "alpha beta");
        assert!(TextSelection::selection_owned_by(view.read(cx).first.entity_id(), window, cx));
    });
    cx.simulate_mouse_down(point(px(250.), px(80.)), MouseButton::Left, Modifiers::default());
    cx.update(|window, cx| {
        assert_eq!(TextSelection::selected_text(window, cx), "");
        assert!(!TextSelection::selection_owned_by(view.read(cx).first.entity_id(), window, cx));
    });
    cx.simulate_mouse_up(point(px(250.), px(80.)), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_down(point(px(1.), px(12.)), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(point(px(220.), px(44.)), Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(point(px(220.), px(44.)), MouseButton::Left, Modifiers::default());
    cx.update(|window, cx| {
        let _ = window.draw(cx);
        let text = TextSelection::selected_text(window, cx);
        assert!(text.contains("alpha beta") && text.contains("gamma delta"), "{text:?}");
        assert!(!TextSelection::selection_owned_by(view.read(cx).first.entity_id(), window, cx));
        assert!(!TextSelection::selection_owned_by(view.read(cx).second.entity_id(), window, cx));
        TextSelection::clear(window, cx);
        assert_eq!(TextSelection::selected_text(window, cx), "");
        assert!(!TextSelection::has_selection(window, cx));
    });
}
