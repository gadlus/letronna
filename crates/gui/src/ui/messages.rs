use crate::prelude::*;
use crate::ui::motion::{Fold, Row};
use gpui_component::notification::Notification;
use letronna_core::failure::{self, Failure, FailureKind, Fix, Kept};
use letronna_core::tool_runs::Run;

actions!(messages, [ToggleRun]);

/// How far a tool's output is drawn in from the row above it: its 8px
/// margin, 12px padding and 2px rule.
const INSET: Pixels = px(22.);

/// A prompt of more lines than this rests folded: a pasted log, not a
/// question.
const PROMPT_LINES: usize = 8;

/// A prompt of more characters than this rests folded too: about ten lines
/// of the column, run together.
const PROMPT_CHARS: usize = 800;

/// Rows a folded prompt shows.
const PROMPT_ROWS: usize = 6;

/// About how wide a character of a prompt is: half its 15px size, as a
/// proportional face averages, to tell how many rows a long line takes.
const PROMPT_CHAR: Pixels = px(7.5);

/// Rows of a fenced block a reply shows until its fences are opened.
const FENCE_ROWS: usize = 16;

pub(crate) struct QuoteOwner {
    role: String,
    content: String,
    handle: std::rc::Rc<std::cell::Cell<Option<gpui::EntityId>>>,
}

impl QuoteOwner {
    pub(crate) fn matches(&self, message: &Message) -> bool {
        self.role == message.role && self.content == message.content
    }
}

/// A selection is tied to the message content as well as its position.
#[derive(Clone)]
pub(crate) struct QuoteSelection {
    session: u64,
    index: usize,
    role: String,
    content: String,
    pub(crate) text: String,
    pub(crate) owner: Option<gpui::EntityId>,
}

impl QuoteSelection {
    pub(crate) fn valid_for(&self, session: u64, messages: &[Message]) -> bool {
        self.session == session && messages.get(self.index).is_some_and(|message| {
            message.role == self.role && message.content == self.content
        })
    }

    fn from_gesture(session: u64, index: usize, message: &Message, text: String, owned: bool) -> Option<Self> {
        // The renderer supplies text as displayed, not the Markdown source.
        if !owned || text.trim().is_empty() {
            return None;
        }
        Some(Self { session, index, role: message.role.clone(), content: message.content.clone(), text, owner: None })
    }
}

/// Append a Markdown blockquote without changing the draft already written.
fn quote_for_reply(draft: &str, selection: &str) -> String {
    let prefix = if draft.is_empty() || draft.ends_with("\n\n") {
        ""
    } else if draft.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let quoted = selection.trim_end_matches('\n').split('\n')
        .map(|line| if line.is_empty() { ">".to_owned() } else { format!("> {line}") })
        .collect::<Vec<_>>()
        .join("\n");
    format!("{prefix}{quoted}\n\n")
}

/// What an edit call changed, as its row tells it: lines added and taken
/// away, and those lines with `+` and `-` in front.
pub(crate) struct Edited {
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) text: SharedString,
}

/// A failed turn set to be asked again when its provider's wait is over.
pub(crate) struct WaitingRetry {
    pub(crate) session: u64,
    /// When, in seconds since 1970.
    pub(crate) at: u64,
}

/// How long each call the window ran took, for its row to say: timed from
/// when it started to when its result came back, by the call's id while it
/// runs, then by the result's place in its session once kept there. Calls
/// run before the window opened, or by another Letronna, are not timed.
#[derive(Default)]
pub(crate) struct CallTimes {
    started: std::collections::HashMap<String, std::time::Instant>,
    ran: std::collections::HashMap<String, std::time::Duration>,
    kept: std::collections::HashMap<(u64, usize), std::time::Duration>,
}

impl CallTimes {
    /// Call `id` starts running.
    pub(crate) fn start(&mut self, id: &str) {
        let now = std::time::Instant::now();
        self.started.insert(id.to_owned(), now);
    }

    /// Call `id`'s result came back.
    pub(crate) fn stop(&mut self, id: &str) {
        if let Some(started) = self.started.remove(id) {
            self.ran.insert(id.to_owned(), started.elapsed());
        }
    }

    /// `results` are kept in `session`, from place `first` on.
    pub(crate) fn keep(&mut self, session: u64, first: usize, results: &[Message]) {
        for (n, result) in results.iter().enumerate() {
            if let Some(took) = self.ran.remove(&result.tool_call_id) {
                self.kept.insert((session, first + n), took);
            }
        }
    }

    /// How long the call whose result is at `key`, a session and a place,
    /// ran.
    pub(crate) fn took(&self, key: (u64, usize)) -> Option<std::time::Duration> {
        self.kept.get(&key).copied()
    }
}

impl Chat {
    pub(crate) fn sync_quote_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conversation = &self.store.conversations[self.store.active];
        let text = gpui_base::TextSelection::selected_text(window, cx);
        self.quote_selection = self.quote_owners.borrow().iter().find_map(|(&(session, index), entry)| {
            let message = conversation.messages.get(index)?;
            let owner = entry.handle.get()?;
            if session != conversation.id || !entry.matches(message)
                || !gpui_base::TextSelection::selection_owned_by(owner, window, cx) {
                return None;
            }
            let mut quote = QuoteSelection::from_gesture(session, index, message, text.clone(), true)?;
            quote.owner = Some(owner);
            Some(quote)
        });
        cx.notify();
    }

    pub(crate) fn can_quote_span(&self, span: crate::ui::actions::Span, window: &mut Window, cx: &mut App) -> bool {
        let conversation = &self.store.conversations[self.store.active];
        self.quote_selection.as_ref().is_some_and(|selection| {
            (span.first..=span.last).contains(&selection.index)
                && selection.valid_for(conversation.id, &conversation.messages)
                && selection.owner.is_some_and(|owner| gpui_base::TextSelection::selection_owned_by(owner, window, cx))
                && gpui_base::TextSelection::selected_text(window, cx) == selection.text
                && self.editing_message != Some((conversation.id, selection.index))
        })
    }

    pub(crate) fn quote_span(&mut self, span: crate::ui::actions::Span, selection: QuoteSelection, window: &mut Window, cx: &mut Context<Self>) {
        let conversation = &self.store.conversations[self.store.active];
        if (span.first..=span.last).contains(&selection.index)
            && selection.valid_for(conversation.id, &conversation.messages)
            && self.editing_message != Some((conversation.id, selection.index)) {
            self.quote_selection = None;
            let draft = self.composer.read(cx).value().to_string();
            let quote = quote_for_reply(&draft, &selection.text);
            self.draft_quotes.entry(self.draft_for).or_default().inserted(&draft, &quote);
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    /// An id for part of a message that also names its session, so state
    /// kept by id -- a reply's parsed markdown -- never shows
    /// in another session with a message at the same place.
    pub(crate) fn row_id(&self, name: &str, index: usize) -> ElementId {
        let session = self.store.conversations[self.store.active].id;
        (SharedString::from(format!("{name}-{session}")), index).into()
    }

    /// A row id for a text view that also names the theme it is drawn in:
    /// the view keeps the syntax colours of its first draw, so a new theme
    /// takes a new view.
    fn text_id(&self, name: &str, index: usize) -> ElementId {
        self.row_id(&format!("{name}-{}", crate::theme::generation()), index)
    }

    /// Whether a thought or a tool's output is shown open, by session and
    /// place, so opening one does not open its twin in another session.
    fn open_key(&self, index: usize) -> (u64, usize) {
        (self.store.conversations[self.store.active].id, index)
    }

    /// One message. `bar` is its turn's action buttons, when this message
    /// is the one that ends the turn.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn message_row(
        &self,
        index: usize,
        message: &Message,
        labeled: bool,
        streaming: bool,
        bar: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if message.role == "tool" {
            // A web search is a card of its own, its pages a click away.
            let row = if message.name == letronna_core::search::NAME {
                self.search_card(index, message, cx)
            } else {
                self.tool_row(index, message, window, cx).into_any_element()
            };
            // A turn stopped part way ends on a tool; its buttons go under it.
            return v_flex()
                .w_full()
                .gap_1()
                .child(row)
                .children(bar)
                .into_any_element();
        }
        if message.role == failure::ROLE {
            return self.failure_row(index, message, labeled, bar, cx);
        }
        if message.notice {
            return self.notice_row(index, message, window, cx);
        }
        let is_user = message.role == "user";
        let session = self.store.conversations[self.store.active].id;
        let editing = is_user && self.editing_message == Some((session, index));
        // The call the model is writing now, while this reply streams.
        let writing = self
            .turn
            .as_ref()
            .filter(|_| streaming && !is_user)
            .and_then(|turn| turn.live.drafts.last())
            .map(letronna_core::chat::Draft::label);
        // A reply coming in ends on a breathing dot, until it stops to write
        // a call, which then says so instead.
        let caret = !is_user && streaming && !message.content.is_empty() && writing.is_none();
        // Where the turn's buttons go: at the end of your prompt's label, in
        // a reply's copy-and-usage line, or under a reply that has neither.
        // In the two lines they take no room of their own.
        let usage_row =
            !is_user && !message.content.is_empty() && (!streaming || message.tokens > 0 || caret);
        let (on_label, in_usage, under) = match (is_user, usage_row) {
            (true, _) => (bar.filter(|_| !editing), None, None),
            (false, true) => (None, bar, None),
            (false, false) => (None, None, bar),
        };
        // A reply that only asked for tools: its tool rows say what happened.
        let tool_only = !is_user && message.content.is_empty() && !message.tool_calls.is_empty();
        let label: String = if message.model.is_empty() {
            self.store.model(self.store.active).1.to_owned()
        } else {
            message.model.clone()
        };
        let provider = self.provider_of(&label);
        let leading = px(24.);
        let cx_muted = cx.theme().muted_foreground;
        let md = self.text_id("md", index);
        // Not while a dialog is up: the text view starts a selection on any
        // press inside it, even one on a dialog drawn over it, and that press
        // never ends -- confirming a rewind left the reply half selected.
        let selectable = !window.has_active_dialog(cx);
        let mut quote_owners = self.quote_owners.borrow_mut();
        let entry = quote_owners.entry((session, index)).or_insert_with(|| QuoteOwner {
            role: message.role.clone(),
            content: message.content.clone(),
            handle: Default::default(),
        });
        if !entry.matches(message) {
            *entry = QuoteOwner { role: message.role.clone(), content: message.content.clone(), handle: Default::default() };
        }
        let selection_owner = entry.handle.clone();
        drop(quote_owners);
        let mut prompt_more = None;
        let body: AnyElement = if editing {
            // Sending takes back what followed, unless more was asked: that
            // stays, and the edit goes to a fork, which Send says first.
            let forks = self.asked_after(index);
            v_flex()
                .gap_2()
                .child(Textarea::new(&self.edit_message).appearance(false))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .justify_end()
                        .when(forks, |row| {
                            row.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(cx_muted)
                                    .child("What you asked after this stays here."),
                            )
                        })
                        .child(
                            Button::new("edit-cancel")
                                .plain(cx)
                                .small()
                                .label("Cancel")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.cancel_edit(window, cx)),
                                ),
                        )
                        .child(
                            Button::new("edit-send")
                                .primary()
                                .small()
                                .label(if forks { "Send in a fork" } else { "Send" })
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.send_edit(window, cx)),
                                ),
                        ),
                )
                .into_any_element()
        } else if is_user {
            // `/init`, a saved workflow's command and `@` references show
            // as typed, not as what they sent; a chat app's message can quote
            // someone else's, fenced.
            let content = letronna_core::references::typed(&message.content);
            let typed = letronna_core::init::typed(content).map(str::to_owned);
            let said = match typed.or_else(|| letronna_core::workflow::saved::typed(content)) {
                Some(typed) => typed,
                None => letronna_core::untrusted::shown("", content).0,
            };
            // A long paste rests as its first rows, the rest a key away.
            let per_row = (self.text_width(px(0.)) / PROMPT_CHAR) as usize;
            let rest = prompt_rest(&said, per_row);
            let long = rest.is_some();
            let cut = rest.filter(|_| !self.previews_open.contains(&self.open_key(index)));
            if long {
                let label = match &cut {
                    Some(cut) => crate::ui::more_lines(cut.hidden),
                    None => "Show less".to_owned(),
                };
                prompt_more = Some(
                    crate::ui::more_row(
                        self.row_id("prompt-more", index),
                        label,
                        cut.is_none(),
                        self.toggler(self.open_key(index), cx),
                        window,
                        cx,
                    )
                    .into_any_element(),
                );
            }
            match cut {
                // Its own view, so opening it does not wait on the whole
                // prompt being parsed again in the background.
                Some(cut) => div()
                    .max_h(leading * PROMPT_ROWS as f32)
                    .overflow_hidden()
                    .child(
                        gpui_base::TextView::markdown(self.text_id("md-cut", index), cut.shown)
                            .on_link_click(link_handler(cx))
                            .selection_owner(selection_owner.clone())
                            .selectable(selectable)
                            .text_size(px(15.))
                            .font_weight(FontWeight::NORMAL)
                            .line_height(leading),
                    )
                    .into_any_element(),
                None => gpui_base::TextView::markdown(md, said)
                    .on_link_click(link_handler(cx))
                    .selection_owner(selection_owner.clone())
                    .selectable(selectable)
                    .text_size(px(15.))
                    .font_weight(FontWeight::NORMAL)
                    .line_height(leading)
                    .into_any_element(),
            }
        } else if message.content.is_empty() && !streaming {
            // Stored with nothing said, by a run elsewhere -- the window keeps
            // no such reply of its own -- and long done thinking.
            div().into_any_element()
        } else if message.content.is_empty() {
            let live = self.turn.as_ref().filter(|_| streaming).map(|t| &t.live);
            let retrying = live.and_then(|l| l.retrying.as_ref());
            // Under the wait, on a line that wraps: cut to one row, a long
            // error lost the part that says what went wrong.
            let said = retrying.map(|retry| retry.said()).filter(|s| !s.is_empty());
            let doing = match (retrying, live.is_some_and(|l| l.compacting)) {
                (Some(retry), _) => Some(retry.waiting()),
                (None, true) => Some("Compacting…".to_owned()),
                // A long write streams for a while; say so, not Thinking.
                // Before the first word, a model on this computer may be
                // loading or waiting behind another chat, which it says.
                (None, false) => writing
                    .clone()
                    .or_else(|| live.and_then(|l| l.waiting.clone())),
            };
            // Thinking shown as it comes in says Thinking above this already.
            let thinking_shown = !message.reasoning.is_empty() && self.store.settings.thinking;
            if doing.is_none() && thinking_shown {
                div().into_any_element()
            } else {
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                crate::ui::busy::Spinner::new()
                                    .xsmall()
                                    .color(cx.theme().primary),
                            )
                            .child(crate::ui::busy::Shimmer::new(
                                doing.unwrap_or("Thinking…".to_owned()),
                            )),
                    )
                    .when_some(said, |row, said| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(said),
                        )
                    })
                    .into_any_element()
            }
        } else {
            // Each fence rests at its first rows; one button beside any long
            // one shows them all, and the reply is drawn again in a view of
            // its own, as the view keeps the buttons it was first given.
            let key = self.open_key(index);
            let fences_open = self.previews_open.contains(&key);
            let md = if fences_open {
                self.text_id("md-all", index)
            } else {
                md
            };
            let style = crate::theme::reply_text_style(cx.theme());
            let style = if fences_open {
                style
            } else {
                // The block's 12px padding above the rows, and a sliver of
                // the next row's leading below them to say it goes on.
                let cap = px(12.) + leading * FENCE_ROWS as f32 + px(4.);
                let mut code_block = style.code_block().clone();
                code_block.refine(&StyleRefinement::default().max_h(cap).overflow_hidden());
                style.with_code_block(code_block)
            };
            // At the size the block draws its code, less a little, as a row
            // breaks before a word that does not fit: an estimate short of
            // the real rows would cut a fence with no way to open it.
            let size = cx.theme().mono_font_size;
            let per_row = crate::ui::per_row(self.text_width(px(24.)), size, window);
            let per_row = per_row - per_row / 8;
            let chat = cx.weak_entity();
            gpui_base::TextView::markdown(md, message.content.clone())
                .on_link_click(link_handler(cx))
                .selection_owner(selection_owner.clone())
                .selectable(selectable)
                .line_height(leading)
                .motion(crate::ui::motion::settling())
                .style(style)
                .code_block_actions(move |block, _, cx| {
                    let code = block.code();
                    let mut hasher = std::hash::DefaultHasher::new();
                    std::hash::Hash::hash(&code, &mut hasher);
                    let id = std::hash::Hasher::finish(&hasher);
                    let lang = block.lang().unwrap_or_default();
                    let long = crate::ui::rows(&code, per_row) > FENCE_ROWS;
                    let chat = chat.clone();
                    h_flex()
                        .gap_2()
                        .items_center()
                        .when(long, |this| {
                            this.child(
                                Button::new(SharedString::from(format!("fences-{index}-{id}")))
                                    .plain(cx)
                                    .xsmall()
                                    .label(if fences_open { "Show less" } else { "Show all" })
                                    .on_click(move |_, _, cx| {
                                        let _ = chat.update(cx, |this, cx| {
                                            if !this.previews_open.remove(&key) {
                                                this.previews_open.insert(key);
                                            }
                                            cx.notify();
                                        });
                                    }),
                            )
                        })
                        .when(!lang.is_empty(), |this| {
                            this.child(div().text_xs().text_color(cx_muted).child(lang.to_string()))
                        })
                        .child(
                            gpui_component::clipboard::Clipboard::new(SharedString::from(format!(
                                "copy-{index}-{id}"
                            )))
                            .value(code),
                        )
                })
                .into_any_element()
        };

        v_flex()
            .w_full()
            // Closer to its own text than the turn's rows are to each other,
            // so a label reads as the head of what follows it.
            .gap_1p5()
            .when(labeled && !is_user, |this| {
                this.child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .font_family(HEADING_FONT)
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().link)
                                .child(label),
                        )
                        .when(!provider.is_empty(), |this| {
                            this.child(
                                div()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(provider),
                            )
                        }),
                )
            })
            // Thinking is shown when it was asked for, the same switch the
            // terminal reads. Without this the window showed it whatever the
            // setting said, and the two halves disagreed about the same file.
            .when(
                !is_user && !message.reasoning.is_empty() && self.store.settings.thinking,
                |this| this.child(self.thinking_block(index, message, streaming, window, cx)),
            )
            // The markdown renderer reports an intrinsic width wider than the
            // column for some documents (lists after a wrapped paragraph),
            // which pushes the whole chat past the composer. Clipping here
            // clamps it; min_w_0 would instead collapse list layout.
            // Your prompt sits in a bubble at the right, as on the phone;
            // a reply reads across the column.
            .when(!tool_only, |this| {
                if is_user && !editing {
                    this.child(
                        h_flex().w_full().justify_end().child(
                            div()
                                .max_w(relative(0.85))
                                .overflow_hidden()
                                .px_4()
                                .py_2()
                                .rounded(BUBBLE_RADIUS)
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().secondary)
                                .child(body),
                        ),
                    )
                } else {
                    this.child(div().w_full().overflow_hidden().pb_1().child(body))
                }
            })
            // Its buttons on a line of their own under it, which keeps its
            // height so nothing moves when they show.
            .when(is_user, |this| {
                this.child(
                    h_flex()
                        .h_5()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .children(on_label),
                )
            })
            // A reply that said a few words and goes on to write a call: the
            // call is named under them while it streams.
            .when_some(
                writing.filter(|_| !message.content.is_empty()),
                |this, label| {
                    this.child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                crate::ui::busy::Spinner::new()
                                    .xsmall()
                                    .color(cx.theme().primary),
                            )
                            .child(crate::ui::busy::Shimmer::new(label)),
                    )
                },
            )
            // Outside the clip above, which would cut the left of its fill.
            .children(prompt_more)
            .when(is_user && !message.images.is_empty(), |this| {
                this.child(crate::ui::pictures::sent_row(
                    index,
                    &message.images,
                    window,
                    cx,
                ))
            })
            // A reply is often wanted whole, and selecting it across
            // paragraphs and code blocks is fiddly.
            .when(usage_row, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        // In the copy button's place, so nothing moves as the
                        // button takes over at the end.
                        .when(caret, |row| {
                            row.child(
                                div().size_5().flex().items_center().justify_center().child(
                                    div()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(cx.theme().primary)
                                        .opacity(crate::ui::busy::breathing(window, cx)),
                                ),
                            )
                        })
                        // Read when copied, not copied out at every frame.
                        .when(!streaming, |row| {
                            let chat = cx.weak_entity();
                            row.child(
                                gpui_component::clipboard::Clipboard::new(("copy-reply", index))
                                    .value_fn(move |_, cx| {
                                        chat.upgrade()
                                            .and_then(|chat| {
                                                let store = &chat.read(cx).store;
                                                let ix = store.index_of(session)?;
                                                let said =
                                                    store.conversations[ix].messages.get(index)?;
                                                Some(said.content.clone())
                                            })
                                            .unwrap_or_default()
                                            .into()
                                    }),
                            )
                        })
                        .when(message.tokens > 0, |row| row.child(usage_line(message)))
                        .when(message.interrupted, |row| row.child("(stopped)"))
                        .children(in_usage),
                )
            })
            .children(under)
            .into_any_element()
    }

    /// A message sent while the reply runs, waiting for the reply's next
    /// step: your card, faded, with a way to take it back first.
    pub(crate) fn queued_row(&self, n: usize, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let key = if cfg!(target_os = "macos") {
            "⌘Enter"
        } else {
            "Ctrl+Enter"
        };
        // Sending now never stops a running tool, so then it waits for it.
        let now = if self.turn.as_ref().is_some_and(cuts_in) {
            format!("Send now, stopping the reply where it is ({key})")
        } else {
            format!("Send as soon as the tool is done ({key})")
        };
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .text_xs()
                    .font_family(BODY_FONT)
                    .text_color(cx.theme().muted_foreground)
                    .child("Queued · goes in after this step")
                    .child(
                        h_flex()
                            .gap_0p5()
                            .child(
                                Button::new(("queued-now", n))
                                    .plain(cx)
                                    .xsmall()
                                    .icon(Icon::new(IconName::ArrowUp))
                                    .tooltip(now)
                                    .on_click(cx.listener(|this, _, _, cx| this.send_now(cx))),
                            )
                            .child(
                                Button::new(("queued-back", n))
                                    .plain(cx)
                                    .xsmall()
                                    .icon(Icon::new(AppIcon::Pencil))
                                    .tooltip("Back to the box")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.unqueue(n, true, window, cx)
                                    })),
                            )
                            .child(
                                Button::new(("queued-drop", n))
                                    .plain(cx)
                                    .xsmall()
                                    .icon(Icon::new(IconName::Close))
                                    .tooltip("Don't send")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.unqueue(n, false, window, cx)
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .px_4()
                    .py_3()
                    .rounded(cx.theme().radius_lg)
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_color(cx.theme().muted_foreground)
                    .child(text.to_owned()),
            )
            .into_any_element()
    }

    /// The side question on show for `session`, under the conversation and
    /// in no turn of it, since the session does not keep it.
    pub(crate) fn aside_row(
        &self,
        session: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let aside = self
            .aside
            .as_ref()
            .filter(|aside| aside.session == session)?;
        let muted = cx.theme().muted_foreground;
        // Rendered and selectable as a reply is, since it is the only copy.
        let answer = match &aside.answer {
            None => div()
                .text_color(muted)
                .child(crate::ui::busy::Shimmer::new("Thinking…"))
                .into_any_element(),
            Some(Ok(reply)) => v_flex()
                .gap_1()
                .text_color(muted)
                .child(
                    TextView::markdown(self.row_id("aside", 0), reply.content.clone())
                        .on_link_click(link_handler(cx))
                        .selectable(!window.has_active_dialog(cx))
                        .line_height(px(26.)),
                )
                // A recap's cost is counted with the session's in /usage.
                .when(!aside.recap, |answer| {
                    answer.child(div().text_xs().child(usage_line(reply)))
                })
                .into_any_element(),
            Some(Err(error)) => div()
                .text_color(cx.theme().danger)
                .child(error.clone())
                .into_any_element(),
        };
        let row = v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .text_xs()
                    .font_family(HEADING_FONT)
                    .text_color(cx.theme().muted_foreground)
                    .child(if aside.recap {
                        "Recap · not kept in the session"
                    } else {
                        "Aside · not kept in the session"
                    })
                    .child(
                        Button::new("aside-close")
                            .plain(cx)
                            .xsmall()
                            .icon(Icon::new(IconName::Close))
                            .tooltip_with_action("Close", &Dismiss, None)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(aside) = this.aside.take() {
                                    aside.cancel.set();
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .rounded(cx.theme().radius_lg)
                    .border_1()
                    .border_color(cx.theme().border)
                    .when(!aside.recap, |card| card.child(aside.question.clone()))
                    .child(answer),
            );
        Some(row.into_any_element())
    }

    /// Keep the turn that just failed in its session, to be drawn where it
    /// failed; false when there is nothing to keep, as for a stopped turn.
    pub(crate) fn keep_failure(&mut self, failure: &Failure) -> bool {
        let Some(ix) = self.streaming_id.and_then(|id| self.store.index_of(id)) else {
            return false;
        };
        let Some(model) = self.turn.as_ref().map(|turn| turn.connection.model.clone()) else {
            return false;
        };
        // The gateway that failed, which after a switch is not the session's.
        let hosted = failure.hosted();
        let Some(mut message) = failure.kept(&model, hosted, backend::now()) else {
            return false;
        };
        // Who is signed in, as the file says now rather than as this window
        // last read it, decides between a sign-in, credit and a subscription;
        // a model another gateway listed is a way on without either.
        let elsewhere = (self.models.iter()).any(|(gateway, _)| gateway != LETRONNA);
        if let Some(kept) = message.failed.as_deref_mut() {
            kept.knowing(letronna_core::auth::account().as_ref(), elsewhere);
        }
        let session = self.store.conversations[ix].id;
        // A wait set for an earlier failure there is for a turn now gone by.
        if self
            .waiting_retry
            .as_ref()
            .is_some_and(|w| w.session == session)
        {
            self.waiting_retry = None;
        }
        self.store.conversations[ix].messages.push(message);
        if ix != self.store.active {
            self.unseen.insert(session);
        }
        self.save();
        true
    }

    /// Whether the session `session` still ends on a failed turn, the one
    /// thing a retry there carries on from.
    pub(crate) fn ends_failed(&self, session: u64) -> bool {
        self.store.index_of(session).is_some_and(|ix| {
            self.store.conversations[ix]
                .messages
                .last()
                .is_some_and(|m| m.role == failure::ROLE)
        })
    }

    /// Ask the failed turn in `session` again at `at`, counting down on its
    /// row until then. The count looks once a second and stops as soon as
    /// the wait is cancelled or replaced, so nothing ticks once it is over.
    pub(crate) fn wait_to_retry(&mut self, session: u64, at: u64, cx: &mut Context<Self>) {
        let same = move |w: &WaitingRetry| w.session == session && w.at == at;
        if self.waiting_retry.as_ref().is_some_and(same) {
            return;
        }
        self.waiting_retry = Some(WaitingRetry { session, at });
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let waiting = this.update(cx, |this, cx| {
                    // A turn since, or the session gone, leaves nothing to
                    // wait for, and the count must not tick on until `at`.
                    if this.waiting_retry.as_ref().is_some_and(same) && !this.ends_failed(session) {
                        this.waiting_retry = None;
                    }
                    let waiting = this.waiting_retry.as_ref().is_some_and(same);
                    // In the same update as the check, so nothing can take
                    // the agent in between.
                    if waiting && retry_due(backend::now(), at, this.busy) {
                        this.retry_failed(session, cx);
                        return false;
                    }
                    cx.notify();
                    waiting
                });
                if !matches!(waiting, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// A turn that failed: why, in a few words, one line of what the provider
    /// said, and on the newest, at most two ways out, the likely one first.
    fn failure_row(
        &self,
        index: usize,
        message: &Message,
        labeled: bool,
        bar: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let conversation = &self.store.conversations[self.store.active];
        let session = conversation.id;
        let kept = message.failed.as_deref().copied().unwrap_or(Kept {
            kind: FailureKind::Unknown,
            until: None,
            hosted: false,
            upgrade: false,
            elsewhere: false,
        });
        let now = backend::now();
        // One further up is history: something came after it.
        let newest = index + 1 == conversation.messages.len();
        let running_here = self.busy && self.streaming_id == Some(session);
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let waiting = self
            .waiting_retry
            .as_ref()
            .filter(|w| w.session == session && Some(w.at) == kept.until);
        let actions =
            if !newest || running_here {
                None
            } else if let Some(waiting) = waiting {
                let when = if now >= waiting.at {
                    "Retrying once the reply running now is done".to_owned()
                } else {
                    let left = countdown(waiting.at - now);
                    format!("Retrying at {}, in {left}", failure::clock(waiting.at))
                };
                Some(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().text_xs().text_color(muted).child(when))
                        .child(
                            Button::new(self.row_id("failure-cancel", index))
                                .plain(cx)
                                .small()
                                .label("Cancel")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.waiting_retry = None;
                                    cx.notify();
                                })),
                        ),
                )
            } else {
                let fixes = kept.fixes(now).into_iter().enumerate();
                Some(h_flex().gap_2().items_center().children(
                    fixes.map(|(n, fix)| self.fix_button(index, n == 0, fix, message, cx)),
                ))
            };
        v_flex()
            .w_full()
            .gap_1p5()
            // Heading its turn as a reply would, so one asked again after it
            // reads as the same turn going on.
            .when(labeled, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .text_xs()
                        .font_family(HEADING_FONT)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().link)
                        .child(message.model.clone())
                        .child(
                            div()
                                .font_weight(FontWeight::NORMAL)
                                .text_color(cx.theme().muted_foreground)
                                .child(self.provider_of(&message.model)),
                        ),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .pl_3()
                    .border_l_2()
                    .border_color(danger)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .size_3p5()
                                    .text_color(danger),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(kept.cause(failure::clock)),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_xs()
                            .text_color(muted)
                            // Wrapped, to four lines: cut to one, a long
                            // error lost the provider's own words at its end,
                            // which are what says what went wrong. Copy
                            // details has the rest.
                            .line_clamp(4)
                            .child(letronna_core::tools::one_line(&message.content)),
                    )
                    .children(actions.map(|actions| div().pt_1().child(actions))),
            )
            .children(bar)
            .into_any_element()
    }

    /// The button for one way out of the failure kept in `message`; the
    /// `first` is the likely one, and framed to say so.
    fn fix_button(
        &self,
        index: usize,
        first: bool,
        fix: Fix,
        message: &Message,
        cx: &mut Context<Self>,
    ) -> Button {
        let session = self.store.conversations[self.store.active].id;
        let (label, icon) = match fix {
            Fix::Retry => ("Retry".to_owned(), Icon::new(AppIcon::Reload)),
            Fix::RetryAt(at) => (
                format!("Retry at {}", failure::clock(at)),
                Icon::new(AppIcon::Clock),
            ),
            Fix::AddCredit => ("Add credit".to_owned(), Icon::new(AppIcon::PopOut)),
            Fix::Upgrade => (
                "Upgrade subscription".to_owned(),
                Icon::new(AppIcon::PopOut),
            ),
            Fix::ChooseModel => ("Choose a model".to_owned(), Icon::new(AppIcon::Sparkles)),
            Fix::SignIn => ("Sign in".to_owned(), Icon::new(AppIcon::User)),
            Fix::CopyDetails => ("Copy details".to_owned(), Icon::new(IconName::Copy)),
        };
        let button = Button::new(self.row_id(if first { "fix" } else { "fix-other" }, index))
            .small()
            .icon(icon)
            .label(label)
            // Another session's reply owns the agent until it is done.
            .disabled(self.busy && matches!(fix, Fix::Retry | Fix::RetryAt(_)));
        let button = if first {
            button.framed(cx)
        } else {
            button.plain(cx)
        };
        match fix {
            Fix::Retry => {
                button.on_click(cx.listener(move |this, _, _, cx| this.retry_failed(session, cx)))
            }
            Fix::RetryAt(at) => button
                .on_click(cx.listener(move |this, _, _, cx| this.wait_to_retry(session, at, cx))),
            // On the website, where credit and the plan are paid for;
            // Settings has nothing a Free plan out of credit can change.
            Fix::AddCredit => {
                button.on_click(|_, _, cx| cx.open_url(&letronna_core::auth::credit_checkout()))
            }
            Fix::Upgrade => {
                button.on_click(|_, _, cx| cx.open_url(&letronna_core::auth::checkout()))
            }
            Fix::ChooseModel => button.on_click(cx.listener(|this, _, window, cx| {
                this.model_open = true;
                this.model_search.update(cx, |search, cx| {
                    search.set_value("", window, cx);
                    search.focus(window, cx);
                });
                cx.notify();
            })),
            Fix::SignIn => button.on_click(cx.listener(|this, _, window, cx| {
                this.open_account(window, cx);
                this.sign_in(cx);
            })),
            Fix::CopyDetails => {
                let details = failure::details(message);
                button.on_click(move |_, window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(details.clone()));
                    window.push_notification(Notification::success("Copied."), cx);
                })
            }
        }
    }

    /// Something that happened meanwhile, such as a job exiting: one quiet
    /// line rather than a card, since nobody here said it; click to read it.
    fn notice_row(
        &self,
        index: usize,
        message: &Message,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = self.open_key(index);
        let open = self.thinking_open.contains(&key);
        // The first line tells the model what a notice is not; here the row's
        // look says so, and it starts at what happened.
        let body = message
            .content
            .split_once('\n')
            .map_or("", |(_, rest)| rest)
            .to_owned();
        let first = body.lines().next().unwrap_or_default();
        let headline = letronna_core::tools::one_line(first.strip_prefix("- ").unwrap_or(first));
        let focus = window
            .use_keyed_state(self.row_id("notice-focus", index), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone();
        let toggle = move |this: &mut Self, cx: &mut Context<Self>| {
            if !this.thinking_open.remove(&key) {
                this.thinking_open.insert(key);
            }
            cx.notify();
        };
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .id(("notice", index))
                    .track_focus(&focus)
                    .key_context("ToolRun")
                    .h(px(26.))
                    .min_w_0()
                    .w_full()
                    .px_2()
                    .gap_1p5()
                    .items_center()
                    .rounded(cx.theme().radius)
                    .cursor_pointer()
                    .text_xs()
                    .font_family(HEADING_FONT)
                    .text_color(cx.theme().muted_foreground)
                    .focus(|s| s.bg(cx.theme().secondary))
                    .active(|s| s.bg(cx.theme().secondary.opacity(0.5)))
                    .child(
                        Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size_3(),
                    )
                    .child("Notice")
                    .child(div().min_w_0().truncate().child(headline))
                    .on_any_mouse_down(|_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if !event.is_keyboard() {
                            toggle(this, cx);
                        }
                    }))
                    .on_action(cx.listener(move |this, _: &ToggleRun, _, cx| toggle(this, cx))),
            )
            .when(open, |this| {
                this.child(
                    div()
                        .ml_2()
                        .pl_3()
                        .min_w_0()
                        .border_l_2()
                        .border_color(cx.theme().border)
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::ui::code_block(
                            ("notice-out", index),
                            body,
                            px(220.),
                            window,
                            cx,
                        )),
                )
            })
            .into_any_element()
    }

    /// A tool result: one quiet line, which Enter or a click opens into a
    /// preview of the output, and the preview into all of it.
    fn tool_row(
        &self,
        index: usize,
        message: &Message,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let key = self.open_key(index);
        // A command that exited badly came back as output, not as an error,
        // but it failed all the same.
        let exit = (!message.is_error)
            .then(|| exit_code(&message.name, &message.content))
            .flatten();
        // A failure is the output you need to read, so it starts open. One
        // you declined yourself is no news, so it stays shut.
        let failed = letronna_core::tool_runs::failed(message) || exit.is_some();
        let open = self.thinking_open.contains(&key) != failed;
        let focus = window
            .use_keyed_state(self.row_id("tool-focus", index), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone();
        let summary = letronna_core::tools::summary_after(
            &message.name,
            &message.args,
            &message.content,
            !message.is_error,
        );
        // A call that used the browser can bring its page back up, at the
        // address it opened if the browser has since let it go.
        let page = matches!(message.name.as_str(), "browse" | "use_page");
        let address = page
            .then(|| serde_json::from_str::<serde_json::Value>(&message.args).ok())
            .flatten()
            .and_then(|args| args["url"].as_str().map(str::to_owned));
        // The fences' tags are for the model; here a few words say where the
        // text came from.
        let (content, from) = letronna_core::untrusted::shown(&message.name, &message.content);
        let lines = content.lines().count();
        let one_line = letronna_core::tools::one_line;
        // A file a media tool made, while it is still where it was saved.
        let made = (!message.is_error)
            .then(|| letronna_core::media::saved_by(&message.name, &message.content))
            .flatten()
            .filter(|path| path.exists());
        // What an edit changed, read from its call once and kept.
        let edited = (!message.is_error).then(|| self.edited.get(&key)).flatten();
        let (status, color) = if let Some(code) = exit {
            (format!("exit {code}"), cx.theme().danger)
        } else if failed {
            ("failed".to_owned(), cx.theme().danger)
        } else if message.is_error {
            ("declined".to_owned(), cx.theme().muted_foreground)
        } else if message.name == letronna_core::tools::ASK_USER {
            (
                format!("→ {}", one_line(&message.content)),
                cx.theme().foreground,
            )
        } else if let Some(name) = made.as_ref().and_then(|path| path.file_name()) {
            (
                name.to_string_lossy().into_owned(),
                cx.theme().muted_foreground,
            )
        } else if edited.is_some() {
            (String::new(), cx.theme().muted_foreground)
        } else {
            let count = if lines == 1 {
                "1 line".to_owned()
            } else {
                format!("{lines} lines")
            };
            (count, cx.theme().muted_foreground)
        };
        let toggle = move |this: &mut Self, cx: &mut Context<Self>| {
            if !this.thinking_open.remove(&key) {
                this.thinking_open.insert(key);
            }
            this.motion.opened.note(Fold::Output, key, cx);
            cx.notify();
        };
        // How it ended, for a call that ran: done, or failed. A call turned
        // down or a question answered says so in words.
        let mark = if failed {
            Some((IconName::Close, cx.theme().danger))
        } else if message.is_error || message.name == letronna_core::tools::ASK_USER {
            None
        } else {
            Some((IconName::Check, cx.theme().muted_foreground))
        };
        let ended = mark.map(|mark| {
            let came = self.motion.rows.came(Row::Message, index, cx);
            outcome(mark, self.call_times.took(key), came, window, cx)
        });
        let session = key.0;
        let copied = edited.map(|edit| edit.text.clone());
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .id(("tool", index))
                    .track_focus(&focus)
                    .key_context("ToolRun")
                    .h(px(26.))
                    // Without this the row's nowrap text sets a min width that
                    // widens the whole column past the composer. It belongs
                    // here, not on the turn: clipping a turn breaks the
                    // markdown renderer's list layout.
                    .min_w_0()
                    .w_full()
                    .px_2()
                    .gap_1p5()
                    .items_center()
                    .rounded(cx.theme().radius)
                    .cursor_pointer()
                    .text_xs()
                    .font_family(HEADING_FONT)
                    .text_color(cx.theme().muted_foreground)
                    .focus(|s| s.bg(cx.theme().secondary))
                    .active(|s| s.bg(cx.theme().secondary.opacity(0.5)))
                    .child(
                        Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size_3(),
                    )
                    .child(
                        div()
                            .text_color(cx.theme().foreground)
                            .child(message.name.clone()),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .min_w_0()
                            .max_w(relative(0.6))
                            .truncate()
                            .child(summary),
                    )
                    .when(!status.is_empty(), |row| {
                        row.child(div().min_w_0().text_color(color).truncate().child(status))
                    })
                    .when_some(edited, |row, edit| {
                        row.child(
                            div()
                                .flex_none()
                                .text_color(cx.theme().green)
                                .child(format!("+{}", edit.added)),
                        )
                        .when(edit.removed > 0, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .text_color(cx.theme().danger)
                                    .child(format!("−{}", edit.removed)),
                            )
                        })
                    })
                    .when_some(from, |row, from| {
                        row.child(
                            div()
                                .flex_none()
                                .text_color(cx.theme().muted_foreground)
                                .child(from),
                        )
                    })
                    .children(ended)
                    .when(open || page, |row| row.child(div().flex_1()))
                    // All of it, however little the preview shows; read when
                    // copied, not copied out at every frame.
                    .when(open, |row| {
                        let chat = cx.weak_entity();
                        row.child(crate::ui::copy_button(
                            ("copy-tool", index),
                            move |cx| {
                                if let Some(text) = &copied {
                                    return text.to_string();
                                }
                                chat.upgrade()
                                    .and_then(|chat| {
                                        let store = &chat.read(cx).store;
                                        let ix = store.index_of(session)?;
                                        let said = store.conversations[ix].messages.get(index)?;
                                        Some(
                                            letronna_core::untrusted::shown(
                                                &said.name,
                                                &said.content,
                                            )
                                            .0,
                                        )
                                    })
                                    .unwrap_or_default()
                            },
                            cx,
                        ))
                    })
                    // A call that used the browser: the page it left, small,
                    // in the corner, as the agent's browsing shows it.
                    .when(page, |row| {
                        row.child(
                            Button::new(("tool-page", index))
                                .plain(cx)
                                .xsmall()
                                .icon(Icon::new(IconName::Globe).size_3())
                                .tooltip("Show the page")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_browser_preview_at(address.clone(), window, cx);
                                })),
                        )
                    })
                    // As on a folded run: a press leaves the keys in the
                    // composer, and Enter is ToggleRun's, not the keyboard's
                    // own click as it comes back up.
                    .on_any_mouse_down(|_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if !event.is_keyboard() {
                            toggle(this, cx);
                        }
                    }))
                    // Only the row's own: Enter on its Copy or page button
                    // presses that button.
                    .on_action(cx.listener(move |this, _: &ToggleRun, window, cx| {
                        if !focus.is_focused(window) {
                            return cx.propagate();
                        }
                        toggle(this, cx)
                    })),
            )
            // What let the call run in Auto mode, lined up with its name.
            .when_some(self.row_tag(index), |this, tag| {
                this.child(
                    div()
                        .pl(px(26.))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tag),
                )
            })
            // What a rewind past the command would leave as it left it,
            // wrapped, as the names in it are what it is for.
            .when_some(rewind_leaves(message), |this, note| {
                this.child(
                    div()
                        .pl(px(26.))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(note),
                )
            })
            .when_some(made, |this, path| {
                let playing = self.video.as_ref().is_some_and(|v| v.path == path);
                let frame = self.video_frame.clone().filter(|_| playing);
                this.child(made_file(index, path, playing, frame, window, cx))
            })
            .when(open, |this| {
                // A command's errors and summary are at its end; a file or a
                // page starts at the top.
                let cut = if matches!(message.name.as_str(), "run_command" | "read_job") {
                    crate::ui::Cut::Tail
                } else {
                    crate::ui::Cut::Head
                };
                let (text, ink) = match edited {
                    Some(edit) => (edit.text.to_string(), crate::ui::Ink::Diff),
                    None if failed => (without_exit(&content).to_owned(), crate::ui::Ink::Failed),
                    None => (content, crate::ui::Ink::Plain),
                };
                let preview = self.preview(
                    self.row_id("tool-out", index),
                    &text,
                    cut,
                    ink,
                    index,
                    window,
                    cx,
                );
                let output = div()
                    .ml_2()
                    .pl_3()
                    .min_w_0()
                    .border_l_2()
                    .border_color(cx.theme().border)
                    .text_color(cx.theme().muted_foreground)
                    .child(preview)
                    .into_any_element();
                this.child((self.motion.opened).ease(Fold::Output, key, output, window, cx))
            })
    }

    /// `text` as a preview, open as far as the user took it, under message
    /// `index`: drawn inset under a row, as a tool's output is.
    #[allow(clippy::too_many_arguments)]
    fn preview(
        &self,
        id: ElementId,
        text: &str,
        cut: crate::ui::Cut,
        ink: crate::ui::Ink,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = self.open_key(index);
        let open = self.previews_open.contains(&key);
        crate::ui::preview_block(
            id,
            text,
            cut,
            ink,
            self.text_width(INSET),
            open,
            self.toggler(key, cx),
            window,
            cx,
        )
    }

    /// What opens or closes the preview at `key`, for a preview's own row.
    fn toggler(&self, key: (u64, usize), cx: &mut Context<Self>) -> crate::ui::Toggle {
        let chat = cx.weak_entity();
        std::rc::Rc::new(move |_, cx| {
            let _ = chat.update(cx, |this, cx| {
                if !this.previews_open.remove(&key) {
                    this.previews_open.insert(key);
                }
                cx.notify();
            });
        })
    }

    /// How wide text is drawn in the chat's column, `inset` in from its
    /// edges.
    fn text_width(&self, inset: Pixels) -> Pixels {
        // The column's own padding, either side.
        (self.column - px(48.) - inset).max(px(120.))
    }

    /// Work out once what each edit call among messages `first..=last` of
    /// the session on screen changed, for its row to say.
    pub(crate) fn note_edits(&mut self, first: usize, last: usize) {
        let conversation = &self.store.conversations[self.store.active];
        let id = conversation.id;
        let said = conversation.messages.iter().enumerate();
        let mut found = Vec::new();
        for (i, m) in said.skip(first).take(last + 1 - first) {
            if m.role == "tool" && !m.is_error && !self.edited.contains_key(&(id, i)) {
                found.extend(edited_by(&m.name, &m.args).map(|edit| ((id, i), edit)));
            }
        }
        self.edited.extend(found);
    }

    /// What the calls of a folded run made -- pictures, videos, sounds --
    /// as small tiles under its line, each opening its file on Enter or a
    /// click, so folding the run does not hide them.
    pub(crate) fn run_media(
        &self,
        run: Run,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let messages = &self.store.conversations[self.store.active].messages;
        let made: Vec<(usize, PathBuf)> = (run.first..=run.last)
            .filter_map(|i| {
                let m = messages
                    .get(i)
                    .filter(|m| m.role == "tool" && !m.is_error)?;
                let path = letronna_core::media::saved_by(&m.name, &m.content)?;
                path.exists().then_some((i, path))
            })
            .collect();
        if made.is_empty() {
            return None;
        }
        let tiles: Vec<AnyElement> = made
            .into_iter()
            .map(|(i, path)| self.made_tile(i, path, window, cx))
            .collect();
        // Lined up with the run line's words, past its chevron.
        Some(
            h_flex()
                .flex_wrap()
                .gap_2()
                .pl(px(26.))
                .children(tiles)
                .into_any_element(),
        )
    }

    /// One file a call in a folded run made, small: a picture or a video's
    /// still at the height of a sent picture, a sound as its name.
    fn made_tile(
        &self,
        index: usize,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = |known: &[&str]| {
            path.extension()
                .is_some_and(|extension| known.iter().any(|k| extension.eq_ignore_ascii_case(k)))
        };
        let video = kind(&["mp4", "webm", "mov"]);
        let still = kind(&["png", "jpg", "jpeg", "webp"]);
        let picture = video || still;
        let focus = window
            .use_keyed_state(self.row_id("made-tile", index), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone();
        let theme = cx.theme();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (open, on_key) = (path.clone(), path.clone());
        let menu_path = path.clone();
        let body = if picture {
            // Read through the picture cache, held only while shown.
            let blank = {
                let tile = theme.secondary;
                move || div().size(px(MADE_TILE)).bg(tile).into_any_element()
            };
            crate::ui::pictures::held_while_shown(&path, (MADE_TILE * 4.) as u32)
                .child(
                    img(path.clone())
                        .h(px(MADE_TILE))
                        .max_w(px(MADE_TILE * 2.))
                        .object_fit(ObjectFit::Contain)
                        .with_loading(blank)
                        .with_fallback(blank),
                )
                .into_any_element()
        } else {
            h_flex()
                .h(px(MADE_TILE))
                .max_w(px(MADE_TILE * 3.))
                .px_3()
                .gap_1p5()
                .items_center()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(Icon::new(AppIcon::Play).size_3p5())
                .child(div().min_w_0().truncate().child(name.clone()))
                .into_any_element()
        };
        div()
            .id(self.row_id("made-tile", index))
            .track_focus(&focus)
            .key_context("ToolRun")
            .relative()
            .flex_none()
            .overflow_hidden()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .cursor_pointer()
            .focus(|s| s.border_color(theme.ring))
            .active(|s| s.opacity(0.8))
            .child(body)
            // A video says so in the corner of its still.
            .when(video, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_1()
                        .bottom_1()
                        .size(px(18.))
                        .rounded_full()
                        .bg(theme.background.opacity(0.75))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(AppIcon::Play)
                                .size_2p5()
                                .text_color(theme.foreground),
                        ),
                )
            })
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(name.clone()).build(window, cx)
            })
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .on_click(move |event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    open_made(open.clone(), still, window, cx);
                }
            })
            .on_action(move |_: &ToggleRun, window, cx| {
                open_made(on_key.clone(), still, window, cx)
            })
            .context_menu(move |menu, _, _| {
                let copy = menu_path.clone();
                let open = menu_path.clone();
                menu.item(PopupMenuItem::new("Copy path").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.display().to_string()));
                }))
                .item(PopupMenuItem::new(open_with_label()).on_click(move |_, _, _| {
                    if let Err(e) = crate::platform::open_with::open(&open.to_string_lossy()) {
                        eprintln!("open_with: {e}");
                    }
                }))
            })
            .into_any_element()
    }

    /// A run of tool calls as one line, which Enter or a click opens into
    /// its rows and folds again. While the run is `going`, the line shows
    /// the call running now rather than what the run has done.
    pub(crate) fn run_row(
        &self,
        run: Run,
        going: bool,
        tools: &[std::sync::Arc<dyn letronna_core::tools::Tool>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let conversation = &self.store.conversations[self.store.active];
        let key = (conversation.id, run.first);
        let open = self.runs_open.contains(&key);
        let focus = window
            .use_keyed_state(self.row_id("run-focus", run.first), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone();
        // Only a call that runs without asking: one waiting on the user has
        // its card below, which says so.
        let running = self.turn.as_ref().filter(|_| going).and_then(|turn| {
            match turn.next(|call| self.decide(call, &self.rules)) {
                letronna_core::agent::Next::Run(call) => Some(call),
                _ => None,
            }
        });
        // Done, or with a call that failed, once nothing in it runs. While
        // one does, the line under the turn that says so has the sweep.
        let ended = running.is_none().then(|| {
            let failed = (run.first..=run.last).any(|i| {
                (conversation.messages.get(i)).is_some_and(letronna_core::tool_runs::failed)
            });
            let mark = if failed {
                (IconName::Close, cx.theme().danger)
            } else {
                (IconName::Check, cx.theme().muted_foreground)
            };
            let came = self.motion.rows.came(Row::Message, run.last, cx);
            outcome(mark, None, came, window, cx)
        });
        let theme = cx.theme();
        let (muted, plain, danger) = (theme.muted_foreground, theme.foreground, theme.danger);
        let idle = running.is_none();
        let line: Vec<AnyElement> = match running {
            Some(call) => {
                let summary = letronna_core::tools::summary(&call.name, &call.arguments);
                let (name, summary) = crate::ui::busy::Shimmer::label(call.name.clone(), summary);
                let mut line = vec![
                    crate::ui::busy::Spinner::new()
                        .xsmall()
                        .color(theme.primary)
                        .into_any_element(),
                    div().flex_none().child(name).into_any_element(),
                    div()
                        .font_family(MONO_FONT)
                        .min_w_0()
                        .truncate()
                        .child(summary)
                        .into_any_element(),
                ];
                // What a long call says it is doing now, such as a cloud
                // run's round and tools.
                if let Some(now) = letronna_core::tool_progress::of(conversation.id) {
                    line.push(div().flex_none().child("·").into_any_element());
                    line.push(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(muted)
                            .child(now)
                            .into_any_element(),
                    );
                }
                line
            }
            None => {
                let told = letronna_core::tool_runs::tell(&conversation.messages, run, tools);
                let coloured = [(told.did, plain), (told.failed, danger), (told.took, muted)];
                let mut parts = Vec::new();
                for (text, color) in coloured {
                    if text.is_empty() {
                        continue;
                    }
                    if !parts.is_empty() {
                        parts.push(div().flex_none().child("·").into_any_element());
                    }
                    parts.push(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(color)
                            .child(text)
                            .into_any_element(),
                    );
                }
                parts
            }
        };
        let toggle = move |this: &mut Self, cx: &mut Context<Self>| {
            if !this.runs_open.remove(&key) {
                this.runs_open.insert(key);
            }
            this.motion.opened.note(Fold::Run, key, cx);
            cx.notify();
        };
        h_flex()
            .id(self.row_id("run", run.first))
            .track_focus(&focus)
            .key_context("ToolRun")
            // The phone's work card: a raised, rounded head for what the
            // turn did, its steps opening under it.
            .h(px(40.))
            // As a tool row's: its nowrap text must not widen the column.
            .min_w_0()
            .w_full()
            .px_3()
            .gap_2()
            .items_center()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .cursor_pointer()
            .text_sm()
            .text_color(muted)
            .hover(|s| s.bg(theme.list_hover))
            .focus(|s| s.border_color(theme.ring))
            .active(|s| s.bg(theme.secondary.opacity(0.6)))
            .when(idle, |this| {
                this.child(
                    div()
                        .size(px(24.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(theme.radius)
                        .bg(theme.primary.opacity(0.12))
                        .child(
                            Icon::new(AppIcon::Terminal)
                                .size_3p5()
                                .text_color(theme.link),
                        ),
                )
            })
            .children(line)
            .child(div().flex_1())
            .children(ended)
            .child(
                Icon::new(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size_4(),
            )
            // As on a tool row, a press leaves the keys in the composer;
            // Tab is what picks the line out.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            // gpui also clicks a focused element when Enter comes back up,
            // which after ToggleRun folded the line straight back again.
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if !event.is_keyboard() {
                    toggle(this, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleRun, _, cx| toggle(this, cx)))
            .into_any_element()
    }

    /// The model's thinking for message `index`: its newest rows in a small
    /// window while it comes in, then one line saying how long it took,
    /// which Enter or a click opens into the whole of it.
    fn thinking_block(
        &self,
        index: usize,
        message: &Message,
        streaming: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let key = self.open_key(index);
        // Thinking is live until the reply says anything or starts writing
        // a call; the window stays open then unless closed, and shut
        // afterwards unless opened.
        let drafting = self
            .turn
            .as_ref()
            .is_some_and(|turn| !turn.live.drafts.is_empty());
        let live = streaming && message.content.is_empty() && !drafting;
        let open = live != self.thinking_open.contains(&key);
        let focus = window
            .use_keyed_state(self.row_id("think-focus", index), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone();
        let toggle = move |this: &mut Self, cx: &mut Context<Self>| {
            if !this.thinking_open.remove(&key) {
                this.thinking_open.insert(key);
            }
            this.motion.opened.note(Fold::Thought, key, cx);
            cx.notify();
        };
        let label = if live {
            "Thinking…".to_owned()
        } else {
            match self.thought_for.get(&key) {
                Some(took) => format!("Thought for {}", took_for(*took)),
                None => "Thought".to_owned(),
            }
        };
        let opened = open.then(|| {
            let theme = cx.theme();
            let inset = div()
                .ml_2()
                .pl_3()
                .border_l_2()
                .border_color(theme.border)
                .text_color(theme.muted_foreground);
            let body = if live {
                // Plain text, not markdown parsed again at every token: the
                // newest rows, held to the bottom of a box that grows to
                // eight rows and then stays.
                let rows = crate::ui::PREVIEW_ROWS;
                let tail = crate::ui::rest(&message.reasoning, crate::ui::Cut::Tail, 200, rows)
                    .map_or_else(
                        || message.reasoning.trim_end().to_owned(),
                        |rest| rest.shown,
                    );
                inset
                    .flex()
                    .flex_col()
                    .justify_end()
                    .max_h(crate::ui::CODE_LINE * rows as f32)
                    .overflow_hidden()
                    .text_xs()
                    .line_height(crate::ui::CODE_LINE)
                    .child(tail)
            } else {
                inset.text_sm().child(
                    TextView::markdown(self.text_id("reason", index), message.reasoning.clone())
                        .on_link_click(link_handler(cx))
                        .selectable(!window.has_active_dialog(cx))
                        .line_height(px(21.)),
                )
            };
            let body = body.into_any_element();
            (self.motion.opened).ease(Fold::Thought, key, body, window, cx)
        });
        let theme = cx.theme();
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .id(("think", index))
                    .track_focus(&focus)
                    .key_context("ToolRun")
                    .h(px(26.))
                    .px_2()
                    .gap_1p5()
                    .items_center()
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .text_xs()
                    .font_family(HEADING_FONT)
                    .text_color(theme.muted_foreground)
                    .focus(|s| s.bg(theme.secondary))
                    .active(|s| s.bg(theme.secondary.opacity(0.5)))
                    .child(
                        Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size_3(),
                    )
                    .map(|row| {
                        if live {
                            row.child(crate::ui::busy::Shimmer::new(label))
                        } else {
                            row.child(label)
                        }
                    })
                    .on_any_mouse_down(|_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if !event.is_keyboard() {
                            toggle(this, cx);
                        }
                    }))
                    .on_action(cx.listener(move |this, _: &ToggleRun, _, cx| toggle(this, cx))),
            )
            .children(opened)
    }

    /// Time the thinking of the reply coming in, from its first reasoning
    /// to its first words or its end, by its session and coming place.
    pub(crate) fn time_thinking(&mut self, event: &Event) {
        let Some(id) = self.streaming_id else {
            return;
        };
        let Some(ix) = self.store.index_of(id) else {
            return;
        };
        let key = (id, self.store.conversations[ix].messages.len());
        let thinking = matches!(self.thinking_since, Some((at, _)) if at == key);
        match event {
            Event::Reasoning(_) if !thinking && !self.thought_for.contains_key(&key) => {
                self.thinking_since = Some((key, std::time::Instant::now()));
            }
            event if thinking && ends_thinking(event) => {
                if let Some((at, since)) = self.thinking_since.take() {
                    self.thought_for.insert(at, since.elapsed());
                    // Closed while it came in is not opened once it is done.
                    self.thinking_open.remove(&at);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn empty_state(
        &self,
        composer: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // Without a project folder the tools have nowhere to read or write,
        // and the only other place that says so is a chip in the status bar.
        let no_project = self.store.conversations[self.store.active]
            .workspace
            .is_none();
        let page = v_flex()
            .w_full()
            // At least the pane's height, so it is centred there, and taller
            // when it must be, so a short window scrolls it rather than cut
            // the wordmark off at the top.
            .min_h_full()
            .py_6()
            .items_center()
            .justify_center()
            .gap_2()
            // The phone's opening: the mark grows in, then the greeting for
            // the time of day rises under it, and the session's line after.
            .child(
                Icon::new(AppIcon::Mark)
                    .size(px(44.))
                    .text_color(cx.theme().primary)
                    .with_animation(
                        "empty-mark",
                        crate::ui::motion::enter(MARK_IN),
                        |icon, t| {
                            let t = crate::ui::motion::overshoot(t);
                            icon.size(px(28. + 16. * t)).opacity(t.min(1.))
                        },
                    ),
            )
            .child(
                div()
                    .relative()
                    .mt_2()
                    .font_family(WORDMARK_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(40.))
                    .line_height(px(48.))
                    .child(time_of_day(chrono::Timelike::hour(&chrono::Local::now())))
                    .with_animation(
                        "empty-hello",
                        crate::ui::motion::enter(HELLO_IN),
                        crate::ui::motion::rise,
                    ),
            )
            .when(no_project, |this| {
                this.child(
                    Button::new("choose-project")
                        .framed(cx)
                        .small()
                        .mt_4()
                        .icon(Icon::new(AppIcon::Folder))
                        .label("Choose a project folder")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.attach_workspace(window, cx)),
                        ),
                )
            })
            // The composer itself, in the middle, then ways to start.
            .child(
                div()
                    .w_full()
                    .max_w(COLUMN)
                    .mt_6()
                    .relative()
                    .child(composer)
                    .with_animation(
                        "empty-composer",
                        crate::ui::motion::enter(LINE_IN + std::time::Duration::from_millis(80)),
                        crate::ui::motion::rise,
                    ),
            )
            .child(self.starters(cx))
            .children(self.continue_last(window, cx))
            // A side question asked before anything else still needs somewhere to show.
            .children(
                self.aside_row(self.store.conversations[self.store.active].id, window, cx)
                    .map(|row| div().w_full().max_w(COLUMN).px_6().mt_6().child(row)),
            );
        v_flex().relative().flex_1().min_h_0().child(
            div()
                .id("empty-chat")
                .size_full()
                .overflow_y_scroll()
                .child(page),
        )
    }

    /// Ways to start a session: a few rounded chips under the composer,
    /// each putting its prompt in the composer to be finished and sent.
    fn starters(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const STARTERS: [(&str, AppIcon, &str); 4] = [
            ("Fix a bug", AppIcon::Alert, "Find and fix the bug where "),
            (
                "Explain this project",
                AppIcon::FileText,
                "Explain how this project is laid out and how its parts fit together.",
            ),
            ("Write tests", AppIcon::Checklist, "Write tests for "),
            (
                "Review my changes",
                AppIcon::Branch,
                "Review the changes I have not committed yet and point out anything wrong.",
            ),
        ];
        let theme = cx.theme();
        let (border, muted, link, hover) = (
            theme.border,
            theme.muted_foreground,
            theme.link,
            theme.list_hover,
        );
        h_flex()
            .relative()
            .flex_wrap()
            .justify_center()
            .gap_2()
            .mt_4()
            .px_6()
            .children(
                STARTERS
                    .into_iter()
                    .enumerate()
                    .map(|(i, (label, icon, prompt))| {
                        h_flex()
                            .id(("starter", i))
                            .h(px(32.))
                            .px_3()
                            .gap_1p5()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(border)
                            .cursor_pointer()
                            .text_sm()
                            .text_color(muted)
                            .hover(move |s| s.bg(hover).text_color(link))
                            .child(Icon::new(icon).size_3p5().text_color(link))
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_composer(prompt, window, cx);
                                this.focus_composer(window, cx);
                                cx.notify();
                            }))
                    }),
            )
            .with_animation(
                "empty-starters",
                crate::ui::motion::enter(LINE_IN + std::time::Duration::from_millis(200)),
                crate::ui::motion::rise,
            )
    }

    /// One quiet line back to the last session, under a new session's
    /// greeting, or nothing when there is none. The sidebar keeps the rest,
    /// and the folder chip the folders. A tab stop that Enter opens.
    fn continue_last(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let here = self.store.conversations[self.store.active].id;
        let last = (self.store.conversations.iter())
            .filter(|c| c.id != here && c.length() > 0)
            .max_by_key(|c| c.updated)?;
        let id = last.id;
        let focus = window
            .use_keyed_state("continue-last-focus", cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone();
        let theme = cx.theme();
        Some(
            h_flex()
                .id("continue-last")
                .track_focus(&focus)
                .mt_8()
                .max_w(px(420.))
                .px_2()
                .py_1()
                .gap_1p5()
                .items_center()
                .rounded(theme.radius)
                // Always there, so the ring the keys bring moves nothing.
                .border_1()
                .border_color(theme.transparent)
                .cursor_pointer()
                .text_xs()
                .text_color(theme.muted_foreground.opacity(0.7))
                .hover(|s| s.text_color(theme.muted_foreground))
                .focus(|s| s.border_color(theme.ring))
                .child("Continue")
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.muted_foreground)
                        .child(format!("\u{201c}{}\u{201d}", last.shown_title())),
                )
                .child(format!(
                    "\u{b7} {}",
                    age_label(last.updated, backend::now())
                ))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.go_to_session(id, window, cx)),
                ),
        )
    }

    pub(crate) fn page_view(&self, page: Page, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .px_8()
            .py_6()
            .gap_2()
            .child(
                div()
                    .font_family(WORDMARK_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(30.))
                    .line_height(px(38.))
                    .child(page.title()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(page.blurb()),
            )
    }

    /// Play a video a tool made, in the chat; where it cannot play here, in
    /// the system player. One plays at a time, and it stops speech playing.
    fn play_video(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        use crate::platform::video::Event;
        self.stop_video(window);
        let playing = match crate::platform::video::play(&path) {
            Ok(playing) => playing,
            Err(_) => return cx.open_with_system(&path),
        };
        crate::platform::audio::stop();
        let (id, events) = (playing.id, playing.events.clone());
        self.video = Some(playing);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let ended = matches!(event, Event::Ended(_));
                let current = this.update_in(cx, |this, window, cx| {
                    // What a stopped video still sends is dropped unseen.
                    if this.video.as_ref().is_none_or(|v| v.id != id) {
                        return false;
                    }
                    match event {
                        Event::Frame(image) => {
                            if let Some(old) = this.video_frame.replace(image) {
                                let _ = window.drop_image(old);
                            }
                        }
                        Event::Ended(why) => {
                            this.stop_video(window);
                            if why.is_some() {
                                this.error = why;
                            }
                        }
                    }
                    cx.notify();
                    true
                });
                if ended || !matches!(current, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Stop the video playing, and give its last frame back to the GPU.
    pub(crate) fn stop_video(&mut self, window: &mut Window) {
        self.video = None;
        if let Some(frame) = self.video_frame.take() {
            let _ = window.drop_image(frame);
        }
    }
}

/// Whether a retry set for `at` goes at `now`. Another session's reply owns
/// the agent while `busy`, and the retry waits for it rather than being lost.
fn retry_due(now: u64, at: u64, busy: bool) -> bool {
    now >= at && !busy
}

/// What is left of a wait, as a clock counts it down: 0:45, 3:05, 1:02:03.
fn countdown(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// The line under a reply. Cached input is a fraction of the price of fresh
/// input, so the hit rate is worth showing whenever the provider reports it.
fn usage_line(message: &Message) -> String {
    let mut parts = vec![format!("{} out", message.tokens)];
    if message.per_second > 0. {
        parts.push(format!("{:.1} tok/s", message.per_second));
    }
    let input = message.input_tokens();
    if input > 0 {
        parts.push(format!("{input} in"));
        parts.extend(message.fullness());
        if message.cached_tokens > 0 {
            let share = 100 * message.cached_tokens / input;
            parts.push(format!("{share}% cached"));
        }
    }
    parts.join(" · ")
}

/// The exit code a command's output ends with, when it is not 0: the
/// command ran, but failed.
fn exit_code(tool: &str, output: &str) -> Option<i64> {
    if tool != "run_command" {
        return None;
    }
    let last = output.trim_end().lines().next_back()?;
    let code: i64 = last
        .strip_prefix("[exit code ")?
        .strip_suffix(']')?
        .parse()
        .ok()?;
    (code != 0).then_some(code)
}

/// What a rewind past the command `message` ran would leave as the command
/// left it, as core noted it; `None` for any other row, or one it undoes all of.
fn rewind_leaves(message: &Message) -> Option<String> {
    if message.role != "tool" || message.name != "run_command" {
        return None;
    }
    let why = message.unkept.as_deref().map(str::trim).unwrap_or_default();
    let mut chars = why.chars();
    let first = chars.next()?;
    Some(format!(
        "A rewind won't undo all of this. {}{}.",
        first.to_uppercase(),
        chars.as_str()
    ))
}

/// Whether `message` is a command's output that ends in a failing exit
/// code: a failure, though the call itself went through.
pub(crate) fn exited_badly(message: &Message) -> bool {
    message.role == "tool"
        && !message.is_error
        && exit_code(&message.name, &message.content).is_some()
}

/// A command's output without the exit code at its end, which its row
/// already says.
fn without_exit(output: &str) -> &str {
    let output = output.trim_end();
    match output.rsplit_once('\n') {
        Some((rest, last)) if last.starts_with("[exit code ") => rest.trim_end(),
        None if output.starts_with("[exit code ") => "",
        _ => output,
    }
}

/// How a call ended, as its row's end says it: how long it ran, when the
/// window timed it, and its mark, both coming in -- the mark growing to its
/// size -- if the call ended a moment ago, at `came`.
fn outcome(
    (mark, color): (IconName, Hsla),
    took: Option<std::time::Duration>,
    came: Option<std::time::Instant>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = came.map_or(1., |came| {
        crate::ui::motion::progress_ticked(came, crate::ui::motion::QUICK, window, cx)
    });
    let scale = crate::ui::motion::MARK_FROM + (1. - crate::ui::motion::MARK_FROM) * t;
    h_flex()
        .flex_none()
        .gap_1()
        .items_center()
        .opacity(t)
        .children(took.and_then(ran_for))
        .child(
            Icon::new(mark)
                .size_3()
                .text_color(color)
                .transform(Transformation::scale(size(scale, scale))),
        )
        .into_any_element()
}

/// How long a call ran: to a tenth of a second under ten seconds, then as
/// a thought's time; nothing for a call quicker than a tenth, which is no
/// news.
fn ran_for(took: std::time::Duration) -> Option<String> {
    match took.as_millis() {
        0..100 => None,
        100..10_000 => Some(format!("{:.1}s", took.as_secs_f32())),
        _ => Some(took_for(took)),
    }
}

/// How long thinking took, as its line says it: "12s", "1m 5s".
fn took_for(time: std::time::Duration) -> String {
    match time.as_secs() {
        0 => "a moment".to_owned(),
        seconds @ 1..60 => format!("{seconds}s"),
        seconds => format!("{}m {}s", seconds / 60, seconds % 60),
    }
}

/// What your prompt `said` shows at rest when it is long enough to fold
/// and does not fit `PROMPT_ROWS` rows of `per_row` characters anyway.
fn prompt_rest(said: &str, per_row: usize) -> Option<crate::ui::Rest> {
    let long = said.lines().count() > PROMPT_LINES || said.chars().count() > PROMPT_CHARS;
    long.then(|| crate::ui::rest(said, crate::ui::Cut::Head, per_row, PROMPT_ROWS))
        .flatten()
}

/// Whether `event` ends a reply's thinking: its first words, a call it
/// starts writing, which is the reply under way, its calls or its end.
fn ends_thinking(event: &Event) -> bool {
    match event {
        Event::Delta(text) => !text.is_empty(),
        Event::Drafting(drafts) => !drafts.is_empty(),
        Event::ToolCalls(_) | Event::Finished(_) => true,
        _ => false,
    }
}

/// What a call to `tool` with `args` changes, when it is an edit: an
/// edit_file's replacements compared line by line as the files card does,
/// a written file's lines all added, a patch's own `+` and `-` lines.
pub(crate) fn edited_by(tool: &str, args: &str) -> Option<Edited> {
    // Asked again at every frame of a call that is no edit, which is then
    // not worth parsing.
    if !matches!(tool, "edit_file" | "write_file" | "apply_patch") {
        return None;
    }
    let args: serde_json::Value = serde_json::from_str(args).ok()?;
    let mut lines: Vec<String> = Vec::new();
    let (mut added, mut removed) = (0, 0);
    match tool {
        "edit_file" => {
            let own = std::iter::once(&args).filter(|a| !a["old"].is_null());
            let listed = args["edits"].as_array().into_iter().flatten();
            for edit in own.chain(listed) {
                let (Some(old), Some(new)) = (edit["old"].as_str(), edit["new"].as_str()) else {
                    continue;
                };
                let diff = letronna_core::history::diff(old, new);
                added += diff.added;
                removed += diff.removed;
                lines.extend(diff.rows.iter().map(|row| match row {
                    letronna_core::history::Row::Same(text) => format!("  {text}"),
                    letronna_core::history::Row::Added(text) => format!("+ {text}"),
                    letronna_core::history::Row::Removed(text) => format!("- {text}"),
                    letronna_core::history::Row::Folded(n) => format!("  ⋯ {n} unchanged"),
                }));
            }
        }
        "write_file" => {
            let content = args["content"].as_str()?;
            lines.extend(content.lines().map(|line| format!("+ {line}")));
            added = lines.len();
        }
        "apply_patch" => {
            let patch = args["patch"].as_str().or(args["input"].as_str())?;
            for line in patch.lines() {
                if line.starts_with("*** Begin Patch") || line.starts_with("*** End Patch") {
                    continue;
                }
                if let Some(text) = line.strip_prefix("*** ") {
                    lines.push(text.to_owned());
                } else if let Some(text) = line.strip_prefix('+') {
                    added += 1;
                    lines.push(format!("+ {text}"));
                } else if let Some(text) = line.strip_prefix('-') {
                    removed += 1;
                    lines.push(format!("- {text}"));
                } else {
                    lines.push(format!("  {}", line.strip_prefix(' ').unwrap_or(line)));
                }
            }
        }
        _ => return None,
    }
    Some(Edited {
        added,
        removed,
        text: lines.join("\n").into(),
    })
}

/// The height of a file a folded run made, shown small under its line: as
/// tall as a picture sent with a prompt.
const MADE_TILE: f32 = 56.;

/// The longest side a picture a tool made is decoded at: twice as wide as
/// it is shown, for a screen up to twice as sharp.
const MADE_SIDE: u32 = 720;

/// What a media tool made, shown as itself: a picture, which Enter or a
/// click opens in the window, a video by its first frame until it plays
/// here, a sound with a button to play it. Each gets buttons to open the
/// file or find it. `frame` is the video's newest frame while `playing`.
fn made_file(
    index: usize,
    path: PathBuf,
    playing: bool,
    frame: Option<std::sync::Arc<RenderImage>>,
    window: &mut Window,
    cx: &mut Context<Chat>,
) -> impl IntoElement {
    let kind = |known: &[&str]| {
        path.extension()
            .is_some_and(|extension| known.iter().any(|k| extension.eq_ignore_ascii_case(k)))
    };
    let picture = kind(&["png", "jpg", "jpeg", "webp"]);
    let video = kind(&["mp4", "webm", "mov"]);
    let sound = kind(&["mp3", "wav", "ogg", "flac"]);
    let (open, reveal, copy) = (path.clone(), path.clone(), path.clone());
    let theme = cx.theme();
    let (radius, tile, mark, on_mark) = (
        theme.radius,
        theme.secondary,
        theme.background.opacity(0.75),
        theme.foreground,
    );
    // A video's still is read by the picture cache around it, as a
    // picture is, and let go of with it.
    let still: ImageSource = if let Some(frame) = frame {
        frame.into()
    } else {
        path.clone().into()
    };
    // Without a still, or until it comes, a video is a plain frame.
    let blank = move || {
        div()
            .w(px(320.))
            .h(px(180.))
            .rounded(radius)
            .bg(tile)
            .into_any_element()
    };
    let menu_path = path.clone();
    v_flex()
        .ml_2()
        .pl_3()
        .gap_1()
        .items_start()
        .context_menu(move |menu, _, _| {
            let copy = menu_path.clone();
            let open = menu_path.clone();
            menu.item(PopupMenuItem::new("Copy path").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy.display().to_string()));
            }))
            .item(PopupMenuItem::new(open_with_label()).on_click(move |_, _, _| {
                if let Err(e) = crate::platform::open_with::open(&open.to_string_lossy()) {
                    eprintln!("open_with: {e}");
                }
            }))
        })
        .when(picture || video, |this| {
            let (open, play) = (path.clone(), path.clone());
            this.child(
                div()
                    .id(("made-picture", index))
                    .relative()
                    .cursor_pointer()
                    .child(
                        crate::ui::pictures::held_while_shown(&path, MADE_SIDE).child(
                            img(still)
                                .h(px(220.))
                                .max_w(px(360.))
                                .object_fit(ObjectFit::Contain)
                                .rounded(radius)
                                .when(video, |img| img.with_loading(blank).with_fallback(blank)),
                        ),
                    )
                    .when(video, |this| {
                        // Big in the middle to start it; small in the corner
                        // while it plays, out of the picture's way.
                        this.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .map(|place| {
                                    if playing {
                                        place.items_end().justify_start().p_2()
                                    } else {
                                        place.items_center().justify_center()
                                    }
                                })
                                .child(
                                    div()
                                        .size(px(if playing { 28. } else { 44. }))
                                        .rounded_full()
                                        .bg(mark)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            Icon::new(if playing {
                                                AppIcon::Stop
                                            } else {
                                                AppIcon::Play
                                            })
                                            .map(|icon| {
                                                if playing {
                                                    icon.size_3p5()
                                                } else {
                                                    icon.size_5()
                                                }
                                            })
                                            .text_color(on_mark),
                                        ),
                                ),
                        )
                    })
                    .map(|this| {
                        if !video {
                            let focus = ("made-picture-focus", index);
                            return crate::ui::viewer::opens(this, focus, open, window, cx);
                        }
                        this.on_click(cx.listener(move |chat, _, window, cx| {
                            if playing {
                                chat.stop_video(window);
                                cx.notify();
                            } else {
                                chat.play_video(play.clone(), window, cx);
                            }
                        }))
                    }),
            )
        })
        .child(
            h_flex()
                .gap_1()
                .when(sound, |this| {
                    this.child(sound_button(index, path.clone(), cx))
                })
                .child(
                    Button::new(("open-made", index))
                        .plain(cx)
                        .xsmall()
                        .label("Open")
                        .on_click(move |_, _, cx| cx.open_with_system(&open)),
                )
                .child(
                    Button::new(("reveal-made", index))
                        .plain(cx)
                        .xsmall()
                        .icon(Icon::new(AppIcon::Folder))
                        .tooltip("Show in folder")
                        .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                )
                .child(
                    Button::new(("copy-made-path", index))
                        .plain(cx)
                        .xsmall()
                        .label("Copy path")
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                copy.display().to_string(),
                            ));
                        }),
                ),
        )
}

/// Play a sound a tool made, or stop it. While it plays, the chat looks every
/// quarter second whether it has ended, to turn the button back to Play.
fn sound_button(index: usize, path: PathBuf, cx: &mut Context<Chat>) -> Button {
    let playing = crate::platform::audio::playing(&path);
    Button::new(("play-made", index))
        .plain(cx)
        .xsmall()
        .icon(Icon::new(if playing {
            AppIcon::Stop
        } else {
            AppIcon::Play
        }))
        .label(if playing { "Stop" } else { "Play" })
        .on_click(cx.listener(move |this, _, window, cx| {
            if crate::platform::audio::playing(&path) {
                crate::platform::audio::stop();
            } else if let Err(why) = crate::platform::audio::play(&path) {
                this.error = Some(why);
            } else {
                this.stop_video(window);
                let sound = path.clone();
                cx.spawn(async move |this, cx| {
                    let quarter = std::time::Duration::from_millis(250);
                    loop {
                        cx.background_executor().timer(quarter).await;
                        let on = cx.update(|_| crate::platform::audio::playing(&sound));
                        if !on {
                            break;
                        }
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            cx.notify();
        }))
}

/// Open a file a call made: a picture in the window's own viewer, anything
/// else with the system.
fn open_made(path: PathBuf, picture: bool, window: &mut Window, cx: &mut App) {
    if picture {
        crate::ui::viewer::open(path, window, cx);
    } else {
        cx.open_with_system(&path);
    }
}

#[cfg(test)]
mod tests {
    // Deliberately not `use super::*`: the prelude re-exports gpui, whose own
    // `test` macro would shadow the built-in attribute here.
    use super::{
        CallTimes, countdown, edited_by, ends_thinking, exit_code, prompt_rest, ran_for, retry_due,
        QuoteSelection, quote_for_reply, rewind_leaves, took_for, usage_line, without_exit,
    };
    use letronna_core::chat::{Draft, Event, Message};

    #[test]
    fn quote_selection_requires_message_text_and_invalidates_on_changes() {
        let message = Message { role: "assistant".into(), content: "first reply".into(), ..Default::default() };
        assert!(QuoteSelection::from_gesture(1, 0, &message, " ".into(), true).is_none());
        // Identical text in another message and cross-message drags do not own this row.
        assert!(QuoteSelection::from_gesture(1, 0, &message, "first".into(), false).is_none());
        // Rendered Markdown need not be a literal substring of its source.
        assert!(QuoteSelection::from_gesture(1, 0, &message, "rendered text".into(), true).is_some());
        let quote = QuoteSelection::from_gesture(1, 0, &message, "first".into(), true).unwrap();
        assert!(quote.valid_for(1, std::slice::from_ref(&message)));
        assert!(!quote.valid_for(2, std::slice::from_ref(&message)));
        assert!(!quote.valid_for(1, &[]));
        let mut changed = message.clone();
        changed.content.push('!');
        assert!(!quote.valid_for(1, &[changed]));
        let mut changed = message;
        changed.role = "user".into();
        assert!(!quote.valid_for(1, &[changed]));
    }

    #[test]
    fn quote_keeps_draft_and_marks_each_line() {
        assert_eq!(quote_for_reply("", "first\n\nlast\n"), "> first\n>\n> last\n\n");
        assert_eq!(quote_for_reply("draft", "hello"), "\n\n> hello\n\n");
        assert_eq!(quote_for_reply("draft\n", "hello"), "\n> hello\n\n");
        assert_eq!(quote_for_reply("draft\n\n", "hello"), "> hello\n\n");
    }

    #[test]
    fn a_command_that_exits_badly_says_its_code() {
        let output = "running 3 tests\ntest result: FAILED\n\n[exit code 101]\n";
        assert_eq!(exit_code("run_command", output), Some(101));
        assert_eq!(exit_code("run_command", "ok\n[exit code 0]"), None);
        assert_eq!(exit_code("run_command", "all fine"), None);
        // Only a command's output is read for one.
        assert_eq!(exit_code("read_file", output), None);
        assert_eq!(without_exit(output), "running 3 tests\ntest result: FAILED");
        assert_eq!(without_exit("[exit code 2]"), "");
        assert_eq!(without_exit("no code here\n"), "no code here");
    }

    #[test]
    fn thinking_time_reads_as_seconds_then_minutes() {
        let secs = std::time::Duration::from_secs;
        assert_eq!(took_for(std::time::Duration::from_millis(400)), "a moment");
        assert_eq!(took_for(secs(12)), "12s");
        assert_eq!(took_for(secs(65)), "1m 5s");
    }

    #[test]
    fn an_edit_counts_only_the_lines_it_changed() {
        let args = serde_json::json!({
            "path": "a.rs",
            "old": "fn a() {\n    1\n}\n",
            "new": "fn a() {\n    2\n}\n",
        });
        let Some(edit) = edited_by("edit_file", &args.to_string()) else {
            panic!("an edit_file call is an edit");
        };
        assert_eq!((edit.added, edit.removed), (1, 1));
        assert_eq!(edit.text.as_ref(), "  fn a() {\n-     1\n+     2\n  }");
    }

    #[test]
    fn a_written_file_and_a_patch_tell_their_lines() {
        let write = serde_json::json!({"path": "n.md", "content": "one\ntwo\n"});
        let Some(written) = edited_by("write_file", &write.to_string()) else {
            panic!("a write_file call is an edit");
        };
        assert_eq!((written.added, written.removed), (2, 0));
        let patch = "*** Begin Patch\n*** Update File: a.rs\n@@\n-old\n+new\n same\n*** End Patch";
        let call = serde_json::json!({ "patch": patch });
        let Some(patched) = edited_by("apply_patch", &call.to_string()) else {
            panic!("an apply_patch call is an edit");
        };
        assert_eq!((patched.added, patched.removed), (1, 1));
        assert_eq!(
            patched.text.as_ref(),
            "Update File: a.rs\n  @@\n- old\n+ new\n  same"
        );
        assert!(edited_by("read_file", &write.to_string()).is_none());
    }

    #[test]
    fn a_retry_that_falls_due_while_busy_waits_rather_than_going() {
        assert!(!retry_due(999, 1_000, false));
        assert!(retry_due(1_000, 1_000, false));
        assert!(!retry_due(1_000, 1_000, true));
        assert!(retry_due(1_500, 1_000, false));
    }

    #[test]
    fn a_countdown_reads_as_a_clock_does() {
        assert_eq!(countdown(0), "0:00");
        assert_eq!(countdown(45), "0:45");
        assert_eq!(countdown(185), "3:05");
        assert_eq!(countdown(3_723), "1:02:03");
    }

    #[test]
    fn usage_line_reports_the_cache_hit_rate() {
        let message = Message {
            tokens: 16,
            per_second: 18.4,
            prompt_tokens: 3291,
            cached_tokens: 3200,
            ..Default::default()
        };
        assert_eq!(
            usage_line(&message),
            "16 out · 18.4 tok/s · 3291 in · 97% cached"
        );
        // A provider that reports no cache figure says nothing about caching.
        let uncached = Message {
            cached_tokens: 0,
            ..message.clone()
        };
        assert_eq!(usage_line(&uncached), "16 out · 18.4 tok/s · 3291 in");
    }

    #[test]
    fn usage_line_says_how_full_the_window_was_after_the_prompt() {
        let message = Message {
            tokens: 16,
            prompt_tokens: 76_000,
            cached_tokens: 72_200,
            window: 200_000,
            ..Default::default()
        };
        assert_eq!(
            usage_line(&message),
            "16 out · 76000 in · 38% of 200K · 95% cached"
        );
    }

    #[test]
    fn a_call_being_written_ends_the_thinking() {
        let draft = Draft {
            name: "write_file".into(),
            subject: "notes.md".into(),
        };
        assert!(ends_thinking(&Event::Drafting(vec![draft])));
        assert!(ends_thinking(&Event::Delta("Here".into())));
        assert!(!ends_thinking(&Event::Drafting(Vec::new())));
        assert!(!ends_thinking(&Event::Delta(String::new())));
        assert!(!ends_thinking(&Event::Reasoning("hmm".into())));
    }

    #[test]
    fn a_prompt_folds_only_when_it_does_not_fit_its_rows() {
        // Over 800 bytes, but 450 characters: five rows of a wide column.
        let cyrillic = "я".repeat(450);
        assert_eq!(prompt_rest(&cyrillic, 102), None);
        let pasted: Vec<String> = (1..=20).map(|n| format!("line {n}")).collect();
        let Some(rest) = prompt_rest(&pasted.join("\n"), 102) else {
            panic!("twenty lines do not fit in six rows");
        };
        assert_eq!(rest.hidden, 14);
        assert!(prompt_rest(&"x".repeat(900), 102).is_some());
        // Short, however narrow: a question, not a paste.
        assert_eq!(prompt_rest("why does this fail?", 10), None);
    }

    #[test]
    fn a_command_row_says_what_a_rewind_would_leave() {
        let ran = |unkept: Option<&str>| Message {
            role: "tool".into(),
            name: "run_command".into(),
            unkept: unkept.map(str::to_owned),
            ..Default::default()
        };
        let why = "links stay as the command left them: docs/README.md";
        assert_eq!(
            rewind_leaves(&ran(Some(why))).as_deref(),
            Some(
                "A rewind won't undo all of this. \
                 Links stay as the command left them: docs/README.md."
            )
        );
        // All of it undone, or nothing looked for, says nothing.
        assert_eq!(rewind_leaves(&ran(Some(""))), None);
        assert_eq!(rewind_leaves(&ran(None)), None);
        let wrote = Message {
            name: "write_file".into(),
            ..ran(Some(why))
        };
        assert_eq!(rewind_leaves(&wrote), None);
    }

    #[test]
    fn a_call_is_timed_from_its_start_to_its_result_and_kept_by_its_place() {
        let mut times = CallTimes::default();
        times.start("call_1");
        times.start("call_2");
        std::thread::sleep(std::time::Duration::from_millis(20));
        times.stop("call_2");
        // A result that comes back for a call never started has no time.
        times.stop("call_9");
        let result = |id: &str| Message {
            role: "tool".into(),
            tool_call_id: id.into(),
            ..Default::default()
        };
        times.keep(7, 4, &[result("call_9"), result("call_2")]);
        assert_eq!(times.took((7, 4)), None);
        let took = times.took((7, 5));
        assert!(took.is_some_and(|took| took.as_millis() >= 20));
        // Still running, so not kept yet; kept once, never again.
        times.keep(7, 6, &[result("call_1"), result("call_2")]);
        assert_eq!(times.took((7, 6)), None);
        assert_eq!(times.took((7, 7)), None);
    }

    #[test]
    fn how_long_a_call_ran_reads_in_tenths_then_whole_seconds_and_a_blink_not_at_all() {
        let ms = std::time::Duration::from_millis;
        assert_eq!(ran_for(ms(40)), None);
        assert_eq!(ran_for(ms(100)).as_deref(), Some("0.1s"));
        assert_eq!(ran_for(ms(4_260)).as_deref(), Some("4.3s"));
        assert_eq!(ran_for(ms(12_400)).as_deref(), Some("12s"));
        assert_eq!(ran_for(ms(125_000)).as_deref(), Some("2m 5s"));
    }
}

/// How long the empty chat's mark takes to grow in.
const MARK_IN: std::time::Duration = std::time::Duration::from_millis(520);
/// The greeting under it, a beat behind.
const HELLO_IN: std::time::Duration = std::time::Duration::from_millis(620);
/// The session's line, last.
const LINE_IN: std::time::Duration = std::time::Duration::from_millis(760);

/// What the empty chat says, by the hour on this computer's clock.
fn time_of_day(hour: u32) -> &'static str {
    match hour {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        18..=22 => "Good evening",
        _ => "Up late",
    }
}

#[cfg(test)]
mod time_of_day_tests {
    use super::time_of_day;

    #[test]
    fn each_hour_has_a_greeting_and_the_turns_fall_where_they_should() {
        assert_eq!(time_of_day(4), "Up late");
        assert_eq!(time_of_day(5), "Good morning");
        assert_eq!(time_of_day(12), "Good afternoon");
        assert_eq!(time_of_day(18), "Good evening");
        assert_eq!(time_of_day(23), "Up late");
    }
}

/// The label for "open with" menu items: on Linux the system chooser is not
/// universal, so we fall back to the configured handler and label it plainly.
pub(crate) fn open_with_label() -> &'static str {
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        "Open"
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        "Open With\u{2026}"
    }
}

/// The corners of your message's bubble, the phone's.
const BUBBLE_RADIUS: Pixels = px(20.);

pub(crate) fn link_handler(
    cx: &Context<Chat>,
) -> impl Fn(&SharedString, &ClickEvent, &mut Window, &mut App) + Send + Sync + 'static {
    let chat = cx.weak_entity();
    move |url, event, window, cx| {
        if let ClickEvent::Mouse(click) = event {
            if click.down.button == MouseButton::Right {
                let url = url.to_string();
                let _ = chat.update(cx, |chat, cx| {
                    chat.open_link_menu(url, click.down.position, window, cx)
                });
                return;
            }
            if !matches!(click.up.button, MouseButton::Left | MouseButton::Middle) {
                return;
            }
        }
        if !matches!(event, ClickEvent::Touch(click) if click.long_press) {
            cx.open_url(url);
        }
    }
}
