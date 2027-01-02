//! The Letronna account, in the window.
//!
//! The terminal and the window share `account.json`, so this only ever reads
//! that file and asks the API about it: sign in with `/login` in one and the
//! other shows it the next time it looks. The network work runs on a thread
//! of its own and reports back, the way the model list does.

use letronna_core::auth::{self, Account};

use crate::prelude::*;

impl Chat {
    /// Re-read the file, then check it with the API. Called when the page is
    /// opened, so a sign-in or sign-out from the terminal shows up here.
    pub(crate) fn refresh_account(&mut self, cx: &mut Context<Self>) {
        self.account = auth::account();
        if self.account.is_none() {
            cx.notify();
            return;
        }
        self.off_thread(auth::refresh, cx);
        self.load_teams(cx);
    }

    /// Fetch Antigravity CLI quota (`agy usage --json`) off the window's thread.
    pub(crate) fn refresh_antigravity_quota(&mut self, cx: &mut Context<Self>) {
        if self.antigravity_quota_loading {
            return;
        }
        self.antigravity_quota_loading = true;
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(crate::antigravity::usage());
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.antigravity_quota = Some(result);
                    this.antigravity_quota_loading = false;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn sign_in_antigravity(&mut self, cx: &mut Context<Self>) {
        if self.antigravity_login_busy {
            return;
        }
        self.antigravity_login_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::antigravity::login() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.antigravity_login_busy = false;
                match result {
                    Ok(()) => {
                        this.refresh_antigravity_quota(cx);
                        this.load_acp_models(cx);
                    }
                    Err(err) => {
                        this.antigravity_quota = Some(Err(err));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The teams this account is in, fetched off the window's thread.
    fn load_teams(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(auth::teams());
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(teams)) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.teams = teams;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Bill hosted models to a team's pool, or (`None`) to your own credit.
    /// Shared with the terminal: `/team` there and this are the same choice.
    pub(crate) fn pick_team(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.signing_in = true;
        self.off_thread(move || auth::use_team(id.as_deref()), cx);
    }

    /// Whether Letronna Cloud's sessions name Letronna as co-author: the
    /// account's choice, so the phone app shows the same. Turned at once,
    /// and back again if the account service could not keep it.
    pub(crate) fn set_cloud_coauthor(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(account) = &mut self.account {
            account.letronna_coauthor = Some(on);
        }
        self.off_thread(move || auth::set_letronna_coauthor(on), cx);
    }

    /// Settings, open on this page.
    pub(crate) fn open_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_page.update(cx, |page, cx| {
            *page = "Account";
            cx.notify();
        });
        self.open_settings(window, cx);
    }

    /// Open the browser and wait for it to hand a token back. Asked again
    /// while it waits, it shows the same page again: the tab may have been
    /// closed, or never opened in the browser that is in use.
    pub(crate) fn sign_in(&mut self, cx: &mut Context<Self>) {
        if let Some(url) = &self.sign_in_url {
            cx.open_url(url);
            return;
        }
        if self.signing_in {
            return;
        }
        let pending = match auth::begin(auth::Client::App) {
            Ok(pending) => pending,
            Err(error) => {
                self.account_note = Some(error);
                cx.notify();
                return;
            }
        };
        cx.open_url(&pending.url);
        self.signing_in = true;
        self.sign_in_url = Some(pending.url.clone());
        self.sign_in_cancel = Some(pending.cancel());
        // The waiting card on the Account page says what to do now.
        self.account_note = None;
        self.off_thread(move || pending.finish(), cx);
    }

    /// Stop waiting for the browser; the port closes at once.
    pub(crate) fn cancel_sign_in(&mut self) {
        if let Some(cancel) = &self.sign_in_cancel {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub(crate) fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.signing_in = true;
        self.off_thread(
            || {
                Err(match auth::sign_out() {
                    Ok(None) => "Signed out. Your chats and settings stay where they are.".into(),
                    Ok(Some(note)) => format!("Signed out here. {note}"),
                    Err(why) => why,
                })
            },
            cx,
        );
    }

    /// Do account work off the window's thread and take in what it found.
    fn off_thread(
        &mut self,
        work: impl FnOnce() -> Result<Account, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(work());
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.signing_in = false;
                    // A sign-in that was waiting is over, however it ended.
                    this.sign_in_url = None;
                    this.sign_in_cancel = None;
                    // Whatever happened, the file says who is signed in now.
                    let was = this.account.is_some();
                    this.account = auth::account();
                    // Letronna's models come with the sign-in and go with
                    // it, so the list is asked for again when it changed:
                    // before, they joined it only at the next start, and
                    // stayed in it after a sign-out, refused when picked.
                    if this.account.is_some() != was {
                        this.reload_models(cx);
                        // The relay connection is the account's too.
                        this.restart_phone(cx);
                    }
                    this.account_note = match result {
                        Ok(account) if this.account.is_some() => {
                            this.account = Some(account);
                            None
                        }
                        Ok(_) => None,
                        Err(note) => Some(note),
                    };
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

/// Drawn while the window is itself being drawn, so it is handed what it
/// shows rather than reading the chat, which is mid-update and would panic.
pub(crate) fn account_page(chat: &Entity<Chat>, this: &Chat, cx: &App) -> Div {
    let busy = this.signing_in;
    let muted = cx.theme().muted_foreground;
    let note = this
        .account_note
        .clone()
        .map(|note| div().text_sm().text_color(muted).child(note));

    let Some(account) = this.account.clone() else {
        if let Some(url) = this.sign_in_url.clone() {
            return v_flex()
                .gap_4()
                .child(super::settings::heading(
                    "Account",
                    "Hosted models and cloud runs need a Letronna account. Your own keys do not.",
                    cx,
                ))
                .child(waiting_card(chat, url, cx));
        }
        let sign_in_chat = chat.clone();
        return v_flex()
            .gap_4()
            .child(super::settings::heading(
                "Account",
                "Hosted models and cloud runs need a Letronna account. Your own keys do not.",
                cx,
            ))
            .child(
                h_flex().child(
                    Button::new("sign-in")
                        .primary()
                        .small()
                        .loading(busy)
                        .disabled(busy)
                        .label(tr("Sign in in the browser"))
                        .on_click(move |_, _, cx| sign_in_chat.update(cx, |this, cx| this.sign_in(cx))),
                ),
            )
            .children(note);
    };

    let row = |name: &'static str, value: String| {
        h_flex()
            .justify_between()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(super::settings::label(name, cx))
            .child(div().text_sm().child(value))
    };
    let plan = match account.plan_name() {
        "" => "Not checked yet".to_owned(),
        plan => plan.to_owned(),
    };
    let (refresh, out) = (chat.clone(), chat.clone());
    v_flex()
        .gap_4()
        .child(super::settings::heading(
            "Account",
            "Signed in here and in the terminal alike; sign out in either and both are.",
            cx,
        ))
        .child(
            v_flex()
                .child(row("Name", account.name.clone()))
                .child(row("Email", account.email.clone()))
                .child(row("Plan", plan))
                .child(row("Credits", account.credit()))
                .child(row(
                    "Team",
                    match &account.team {
                        Some(t) => format!(
                            "{} · pool ${}.{:02}",
                            t.name,
                            t.credits / 100,
                            t.credits.rem_euclid(100)
                        ),
                        None => "None · your own credit".to_owned(),
                    },
                )),
        )
        .child(billing(chat, this, &account, cx))
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("dashboard")
                        .secondary()
                        .small()
                        .label(tr("Open dashboard"))
                        .on_click(|_, _, cx| cx.open_url(&auth::dashboard())),
                )
                .child(
                    Button::new("refresh-account")
                        .secondary()
                        .small()
                        .loading(busy)
                        .disabled(busy)
                        .label(tr("Refresh"))
                        .on_click(move |_, _, cx| {
                            refresh.update(cx, |this, cx| this.refresh_account(cx))
                        }),
                )
                .child(
                    Button::new("sign-out")
                        .secondary()
                        .small()
                        .disabled(busy)
                        .label(tr("Sign out"))
                        .on_click(move |_, _, cx| out.update(cx, |this, cx| this.sign_out(cx))),
                ),
        )
        .children(note)
}

fn antigravity_status(quota: &Result<Vec<crate::antigravity::QuotaGroup>, String>) -> &'static str {
    let Err(error) = quota else { return "Signed in" };
    let error = error.to_ascii_lowercase();
    if ["not signed in", "not logged in", "unauthenticated", "not authenticated",
        "login required", "please run agy login", "authentication required"]
        .iter().any(|phrase| error.contains(*phrase))
    {
        "Not signed in"
    } else {
        "Sign-in status unavailable"
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn antigravity_sign_in_status() {
    assert_eq!(antigravity_status(&Ok(vec![])), "Signed in");
    assert_eq!(antigravity_status(&Err("Not signed in".into())), "Not signed in");
    assert_eq!(antigravity_status(&Err("Network timeout".into())), "Sign-in status unavailable");
}

pub(super) fn antigravity_quota_section(chat: &Entity<Chat>, this: &Chat, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let installed = crate::antigravity::is_installed();
    let loading = this.antigravity_quota_loading;
    let login_busy = this.antigravity_login_busy;
    let refresh = chat.clone();
    let sign_in = chat.clone();

    let status = if !installed {
        "CLI not installed"
    } else if login_busy {
        "Signing in…"
    } else if loading {
        "Checking sign-in…"
    } else {
        this.antigravity_quota.as_ref().map(antigravity_status).unwrap_or("Not checked yet")
    };
    let body = if !installed {
        div()
            .text_sm()
            .text_color(muted)
            .child("Antigravity CLI (agy) is not installed. Install agy to check your quota and use Antigravity (ACP).")
            .into_any_element()
    } else {
        match &this.antigravity_quota {
        None if loading => div()
            .text_sm()
            .text_color(muted)
            .child("Checking Antigravity quota…")
            .into_any_element(),
        None => div()
            .text_sm()
            .text_color(muted)
            .child("Quota not checked yet.")
            .into_any_element(),
        Some(Err(err)) => div()
            .text_sm()
            .text_color(muted)
            .child(err.clone())
            .into_any_element(),
        Some(Ok(groups)) if groups.is_empty() => div()
            .text_sm()
            .text_color(muted)
            .child("No quota data reported.")
            .into_any_element(),
        Some(Ok(groups)) => {
            let mut list = v_flex().gap_2();
            for group in groups {
                let windows: Vec<_> = group.buckets.iter().map(|bucket| bucket.window()).collect();
                list = list.child(div().text_sm().child(group.name.clone()));
                for chunk in windows.chunks(4) {
                    list = list.child(super::settings::usage_bars(chunk, cx));
                }
            }
            list.into_any_element()
        }
    }
    };

    let actions = if !installed {
        h_flex()
            .gap_2()
            .child(
                Button::new("install-antigravity-cli")
                    .primary()
                    .small()
                    .label(tr("Install agy"))
                    .on_click(|_, _, cx| cx.open_url("https://antigravity.google")),
            )
            .child(
                Button::new("refresh-antigravity-quota")
                    .secondary()
                    .small()
                    .loading(loading)
                    .disabled(loading)
                    .label(tr("Refresh quota"))
                    .on_click(move |_, _, cx| {
                        refresh.update(cx, |this, cx| this.refresh_antigravity_quota(cx))
                    }),
            )
    } else {
        h_flex()
            .gap_2()
            .child(
                Button::new("sign-in-antigravity-cli")
                    .secondary()
                    .small()
                    .loading(login_busy)
                    .disabled(login_busy)
                    .label(tr("Sign in with agy"))
                    .on_click(move |_, _, cx| {
                        sign_in.update(cx, |this, cx| this.sign_in_antigravity(cx))
                    }),
            )
            .child(
                Button::new("refresh-antigravity-quota")
                    .secondary()
                    .small()
                    .loading(loading)
                    .disabled(loading)
                    .label(tr("Refresh quota"))
                    .on_click(move |_, _, cx| {
                        refresh.update(cx, |this, cx| this.refresh_antigravity_quota(cx))
                    }),
            )
    };

    v_flex()
        .gap_3()
        .pt_4()
        .border_t_1()
        .border_color(cx.theme().border)
        .px_4()
        .child(
            h_flex().justify_between().items_center()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Antigravity (agy)"))
                .child(div().text_xs().text_color(muted).child(status)),
        )
        .child(body)
        .child(actions)
}

/// Who hosted models bill: your own credit, or one of your teams' pools. One
/// pays for a call, never both; the stake allowance, if any, is spent first.
fn billing(chat: &Entity<Chat>, this: &Chat, account: &Account, cx: &App) -> Div {
    let busy = this.signing_in;
    let current = account.team.as_ref().map(|t| t.id.clone());
    let choice = |key: usize, label: String, id: Option<String>| {
        let chat = chat.clone();
        let on = current == id;
        Button::new(("bill", key))
            .small()
            .when(on, |b| b.primary())
            .when(!on, |b| b.secondary())
            .disabled(busy || on)
            .label(label)
            .on_click(move |_, _, cx| {
                let id = id.clone();
                chat.update(cx, |this, cx| this.pick_team(id, cx))
            })
    };
    let mut row = h_flex()
        .gap_2()
        .flex_wrap()
        .child(choice(0, "Personal".into(), None));
    for (i, t) in this.teams.iter().enumerate() {
        row = row.child(choice(i + 1, t.name.clone(), Some(t.id.clone())));
    }
    v_flex()
        .gap_2()
        .child(super::settings::label("Bill hosted models to", cx))
        .child(row)
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(if this.teams.is_empty() {
                    "Not in a team. Create or join one at letronna.ai/dashboard/team."
                } else {
                    "One pays for each call, never both. Same choice as /team in the terminal."
                }),
        )
}

/// What to do while the browser has the sign-in: the page may have been
/// closed, may not have opened at all, or may have opened in a browser that
/// is not the one in use -- carrying it across part way fails, so the link
/// is offered to start over in the right one. Shared with the setup page's
/// Sign in step, which waits on the same browser round trip.
pub(crate) fn waiting_card(chat: &Entity<Chat>, url: String, cx: &App) -> Div {
    let (again, copy, cancel) = (chat.clone(), url, chat.clone());
    v_flex()
        .gap_3()
        .p_4()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    crate::ui::busy::Spinner::new()
                        .small()
                        .color(cx.theme().primary),
                )
                .child(
                    div()
                        .text_sm()
                        .child(tr("Waiting for you to allow Letronna in the browser.")),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(
                    "No page opened, or not in the browser you use? Copy the link into the one \
                     you are signed in to, and finish there.",
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("sign-in-again")
                        .primary()
                        .small()
                        .label(tr("Open the page again"))
                        .on_click(move |_, _, cx| again.update(cx, |this, cx| this.sign_in(cx))),
                )
                .child(
                    Button::new("sign-in-copy")
                        .framed(cx)
                        .small()
                        .label(tr("Copy link"))
                        .on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            window.push_notification(
                                gpui_component::notification::Notification::success(
                                    "Link copied. Open it in the browser you use.",
                                ),
                                cx,
                            );
                        }),
                )
                .child(
                    Button::new("sign-in-cancel")
                        .plain(cx)
                        .small()
                        .label(tr("Cancel"))
                        .on_click(move |_, _, cx| {
                            cancel.update(cx, |this, cx| {
                                this.cancel_sign_in();
                                cx.notify();
                            })
                        }),
                ),
        )
}
