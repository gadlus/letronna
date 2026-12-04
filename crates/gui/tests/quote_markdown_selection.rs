use std::{cell::Cell, rc::Rc};

use gpui::{
    Context, IntoElement, Modifiers, MouseButton, ParentElement as _, Render, Styled as _,
    TestAppContext, Window, div, point, px,
};
use gpui_base::{TextSelection, TextSelectionLayer, TextView};

struct MarkdownMessages {
    first: Rc<Cell<Option<gpui::EntityId>>>,
    second: Rc<Cell<Option<gpui::EntityId>>>,
}

impl Render for MarkdownMessages {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(TextSelectionLayer).child(
            div().flex().flex_col()
                .child(div().w(px(240.)).h(px(32.)).child(
                    TextView::markdown("first", "**alpha** beta").selection_owner(self.first.clone()),
                ))
                .child(div().w(px(240.)).h(px(32.)).child(
                    TextView::markdown("second", "*gamma* delta").selection_owner(self.second.clone()),
                )),
        )
    }
}

#[gpui::test]
fn rendered_markdown_selection_belongs_to_one_message_only(cx: &mut TestAppContext) {
    cx.update(gpui_base::init);
    let (view, cx) = cx.add_window_view(|_, _| MarkdownMessages {
        first: Default::default(),
        second: Default::default(),
    });
    cx.run_until_parked();
    cx.update(|window, cx| { let _ = window.draw(cx); });
    cx.simulate_mouse_down(point(px(1.), px(12.)), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(point(px(220.), px(12.)), Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(point(px(220.), px(12.)), MouseButton::Left, Modifiers::default());
    cx.update(|window, cx| {
        let _ = window.draw(cx);
        assert_eq!(TextSelection::selected_text(window, cx), "alpha beta\n");
        assert!(TextSelection::selection_owned_by(view.read(cx).first.get().unwrap(), window, cx));
        assert!(!TextSelection::selection_owned_by(view.read(cx).second.get().unwrap(), window, cx));
    });
    cx.simulate_mouse_down(point(px(1.), px(12.)), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(point(px(220.), px(44.)), Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(point(px(220.), px(44.)), MouseButton::Left, Modifiers::default());
    cx.update(|window, cx| {
        let _ = window.draw(cx);
        let text = TextSelection::selected_text(window, cx);
        assert!(text.contains("alpha beta") && text.contains("gamma delta"), "{text:?}");
        assert!(!TextSelection::selection_owned_by(view.read(cx).first.get().unwrap(), window, cx));
        assert!(!TextSelection::selection_owned_by(view.read(cx).second.get().unwrap(), window, cx));
    });
}
