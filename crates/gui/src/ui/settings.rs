use crate::prelude::*;
use gpui_component::Selectable;
use gpui_component::radio::{Radio, RadioGroup};
use letronna_core::jev::KEY_SLOT;

actions!(
    settings,
    [
        PreviousSettingsPage,
        NextSettingsPage,
        SettingsTab,
        SettingsTabBack,
        TextLarger,
        TextSmaller,
        TextUsual
    ]
);

type ApplyMode = std::rc::Rc<dyn Fn(plugins::PresenceMode, &mut App)>;

pub(crate) const PAGES: &[(&str, AppIcon)] = &[
    ("Account", AppIcon::User),
    ("Usage", AppIcon::Clock),
    ("Accounts", AppIcon::Plugs),
    ("Search", AppIcon::Search),
    ("Model", AppIcon::Robot),
    ("On this computer", AppIcon::Cpu),
    ("Appearance", AppIcon::Palette),
    ("Thinking", AppIcon::Sparkles),
    ("Memory", AppIcon::FileText),
    ("Privacy", AppIcon::Shield),
    ("Permissions", AppIcon::Checklist),
    ("Wallet", AppIcon::Wallet),
    ("Import", AppIcon::PopIn),
    ("Shortcuts", AppIcon::Keyboard),
    ("About", AppIcon::Info),
];

/// The widest the settings sheet grows, and its corners.
const SHEET_WIDTH: f32 = 1000.;
const SHEET_RADIUS: f32 = 22.;

/// How far down the window toasts start: below settings' close button and
/// its focus ring, past settings' 44px margin and the button's row, 12px
/// in and 20px tall. At gpui-component's 50px an error covered both.
pub(crate) const TOASTS_TOP: Pixels = px(88.);

impl Chat {
    /// While Settings is open, look once, off the UI thread, for the
    /// language servers the project on screen could be checked with; with
    /// it closed, forget them, so opening it again looks again.
    pub(crate) fn look_for_servers(&mut self, cx: &mut Context<Self>) {
        let root = (self.store.conversations.get(self.store.active))
            .and_then(|conversation| conversation.workspace.clone());
        let Some(root) = root.filter(|_| self.settings_open) else {
            self.servers_found = None;
            return;
        };
        if self
            .servers_found
            .as_ref()
            .is_some_and(|(looked, _)| *looked == root)
        {
            return;
        }
        self.servers_found = Some((root.clone(), None));
        let looking = root.clone();
        let found =
            (cx.background_executor()).spawn(async move { letronna_core::lsp::found(&looking) });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                if let Some((looked, slot)) = this.servers_found.as_mut()
                    && *looked == root
                {
                    *slot = Some(found);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Draw the window's text a step larger or smaller by `by`, or at its
    /// usual size with `None`, and keep it so.
    pub(crate) fn step_text(
        &mut self,
        by: Option<i8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (low, high) = (
            *crate::theme::TEXT_STEPS.start(),
            *crate::theme::TEXT_STEPS.end(),
        );
        let now = self.store.settings.text_step;
        let step = by.map_or(0, |by| now.saturating_add(by).clamp(low, high));
        if step != now {
            self.store.settings.text_step = step;
            self.save();
            crate::theme::text_size(step, window, cx);
        }
        self.note = Some(text_said(step, by.is_some() && step == now));
        cx.notify();
    }

    /// Open a gateway's row to set it up, or close it if it is already open.
    pub(crate) fn select_gateway(
        &mut self,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = *self.gateway_pick.read(cx) == name;
        self.gateway_pick.update(cx, |g, cx| {
            *g = if open { String::new() } else { name.into() };
            cx.notify();
        });
        if open {
            return;
        }
        // Custom's address, or the one a gateway of the user's own has.
        let address = base_url(name, &self.store.settings.custom_endpoint);
        self.endpoint
            .update(cx, |input, cx| input.set_value(address, window, cx));
        let key = self.keys.get(key_slot(name)).cloned().unwrap_or_default();
        self.key
            .update(cx, |input, cx| input.set_value(key, window, cx));
        cx.notify();
    }

    fn save_browser_path(&mut self, path: String, cx: &mut Context<Self>) {
        if !path.is_empty()
            && !(cfg!(target_os = "macos") && path == "safari")
            && !(std::path::Path::new(&path).is_absolute() && std::path::Path::new(&path).is_file())
        {
            self.error = Some("Enter the absolute path to a browser executable, or leave it blank for automatic detection.".into());
            cx.notify();
            return;
        }
        self.error = None;
        self.store.settings.browser_path = path;
        self.save();
        letronna_core::browser::restart();
        cx.notify();
    }

    fn pick_browser_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.first() else { return };
            let _ = this.update_in(cx, |this, _, cx| {
                let Some(path) = path.to_str() else {
                    this.error = Some("The browser path is not valid UTF-8.".into());
                    cx.notify();
                    return;
                };
                this.save_browser_path(path.to_owned(), cx);
            });
        }).detach();
    }

    /// Use the browser at the address in the field, or with none this
    /// computer's; the one running now is let go of, its pages kept.
    pub(crate) fn save_browser_address(&mut self, cx: &mut Context<Self>) {
        let address = self.browser_address.read(cx).value().trim().to_string();
        let slot = letronna_core::browser::ELSEWHERE;
        if address.is_empty() {
            self.keys.remove(slot);
        } else {
            self.keys.insert(slot.to_owned(), address);
        }
        if self.write_keys(slot) {
            letronna_core::browser::restart();
        }
        cx.notify();
    }

    /// Go back to the browser on this computer.
    pub(crate) fn clear_browser_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browser_address
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.save_browser_address(cx);
    }

    /// Keep sessions for the number of days in the field, or for ever when it
    /// is empty or 0. Deleting happens at the next start.
    pub(crate) fn save_keep_days(&mut self, cx: &mut Context<Self>) {
        let text = self.keep_days.read(cx).value().trim().to_string();
        let days = if text.is_empty() {
            0
        } else {
            match text.parse::<u32>() {
                Ok(days) => days,
                Err(_) => {
                    self.error = Some(format!(
                        "\"{text}\" is not a number of days. Leave it empty to keep sessions."
                    ));
                    cx.notify();
                    return;
                }
            }
        };
        self.store.settings.keep_days = days;
        self.save();
        cx.notify();
    }

    /// Save the window's key for `slot`, or its removal, and nothing else, so
    /// a key the terminal saved meanwhile is kept and seen here too; one that
    /// could not be saved or removed is said, and the keys shown are the
    /// ones there are.
    fn write_keys(&mut self, slot: &str) -> bool {
        let key = self.keys.get(slot).map(String::as_str);
        let doing = if key.is_some() { "save" } else { "remove" };
        match save_key(slot, key) {
            Ok(keys) => {
                self.keys = keys;
                true
            }
            Err(why) => {
                self.error = Some(format!("Could not {doing} the key: {why}."));
                self.keys = letronna_core::store::load_keys();
                false
            }
        }
    }

    /// Save the open row's key (and URL, for Custom or a gateway of the
    /// user's own), close it, and reload every gateway's models. An address
    /// that cannot be used is said, and nothing is saved.
    pub(crate) fn save_gateway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editing = self.gateway_pick.read(cx).clone();
        if editing.is_empty() {
            return;
        }
        let address = self.endpoint.read(cx).value().trim().to_string();
        let kept = if is_own(&editing) {
            change_own(&editing, &address).map(|_| ())
        } else if gateway(&editing).base.is_empty() && address.is_empty() {
            self.store.settings.custom_endpoint.clear();
            self.store.settings.custom_models.remove("Custom");
            Ok(())
        } else if gateway(&editing).base.is_empty() {
            own_base(&address).map(|base| self.store.settings.custom_endpoint = base)
        } else {
            Ok(())
        };
        if let Err(why) = kept {
            self.error = Some(why);
            cx.notify();
            return;
        }
        let key = self.key.read(cx).value().trim().to_string();
        let slot = key_slot(&editing).to_string();
        if key.is_empty() {
            self.keys.remove(&slot);
        } else {
            self.keys.insert(slot, key);
        }
        self.write_keys(key_slot(&editing));
        self.save();
        self.gateway_pick.update(cx, |g, cx| {
            g.clear();
            cx.notify();
        });
        self.load_models(window, cx);
    }

    /// Save and register the quick entry shortcut typed on the Shortcuts
    /// page. Left as it was if the spec does not parse or nothing will grab
    /// it -- Wayland refuses every global key, so a failure there is expected
    /// rather than a typo.
    pub(crate) fn apply_hotkey(&mut self, cx: &mut Context<Self>) {
        let spec = self.hotkey.read(cx).value().trim().to_string();
        if spec.is_empty() || !crate::platform::hotkey::rebind(&spec, cx) {
            self.error = Some(
                "Couldn't set that shortcut. Check the spelling (e.g. \"ctrl+shift+space\"), \
                 or use the tray's Quick entry item instead -- Wayland lets nothing grab a \
                 global key at all."
                    .into(),
            );
            cx.notify();
            return;
        }
        self.store.settings.quick_entry_hotkey = spec;
        self.save();
        self.error = None;
        cx.notify();
    }

    /// Forget a gateway's key (and URL, for Custom), or a gateway of the
    /// user's own with its key; its models leave the list.
    pub(crate) fn remove_gateway(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A provider's further account goes, with its key or sign-in.
        let further = letronna_core::providers::accounts::get(name).is_some();
        if further || is_own(name) {
            let removed = match further {
                true => letronna_core::providers::accounts::remove(name),
                false => remove_own(name),
            };
            if let Err(why) = removed {
                self.error = Some(why);
            } else if self.store.settings.custom_models.remove(name).is_some() {
                self.save();
            }
            self.keys = letronna_core::store::load_keys();
            self.gateway_pick.update(cx, |g, cx| {
                g.clear();
                cx.notify();
            });
            self.load_models(window, cx);
            return;
        }
        self.keys.remove(key_slot(name));
        if gateway(name).base.is_empty() {
            self.store.settings.custom_endpoint.clear();
        }
        self.store.settings.custom_models.remove(name);
        self.write_keys(key_slot(name));
        self.save();
        self.gateway_pick.update(cx, |g, cx| {
            g.clear();
            cx.notify();
        });
        self.load_models(window, cx);
    }

    /// Open the form for adding a gateway of the user's own, its fields
    /// empty, or close it if it is open. It shares the gateways' fields: one
    /// row is open at a time.
    pub(crate) fn open_add_gateway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = *self.gateway_pick.read(cx) == ADD_ROW;
        self.gateway_pick.update(cx, |g, cx| {
            *g = if open { String::new() } else { ADD_ROW.into() };
            cx.notify();
        });
        if open {
            return;
        }
        for input in [&self.gateway_name, &self.endpoint, &self.key] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        cx.notify();
    }

    /// Add the gateway in the open form, with its key if one was given, and
    /// reload every gateway's models; or say why it cannot be added.
    pub(crate) fn add_gateway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.gateway_name.read(cx).value().trim().to_string();
        let address = self.endpoint.read(cx).value().trim().to_string();
        // A name a gateway has already: the field gets the next free one,
        // and Add again takes it. Nothing is replaced or renamed unasked.
        if let Some(free) = free_name(&name) {
            let spelled = holder(&name).unwrap_or(&name).to_owned();
            let free = free_name(&spelled).unwrap_or(free);
            let change = match holder(&name).is_some_and(is_own) {
                true => format!(", or close this and Edit {spelled} to change its address"),
                false => String::new(),
            };
            self.error = Some(format!(
                "There is a gateway called {spelled} already. Press Add gateway again to add this one as {free}{change}."
            ));
            self.gateway_name
                .update(cx, |input, cx| input.set_value(free, window, cx));
            cx.notify();
            return;
        }
        let name = match add_own(&name, &address) {
            Ok((name, _)) => name,
            Err(why) => {
                self.error = Some(why);
                cx.notify();
                return;
            }
        };
        let key = self.key.read(cx).value().trim().to_string();
        if !key.is_empty() {
            self.keys.insert(key_slot(name).to_owned(), key);
            self.write_keys(key_slot(name));
        }
        self.gateway_pick.update(cx, |g, cx| {
            g.clear();
            cx.notify();
        });
        self.load_models(window, cx);
    }

    /// Start a provider's browser sign-in. Its row waits, with a field for
    /// the address the browser ended on when it cannot reach this computer.
    pub(crate) fn provider_sign_in(
        &mut self,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use letronna_core::providers::auth;
        let flow = match auth::begin(name) {
            Ok(flow) => flow,
            Err(why) => {
                self.error = Some(why);
                cx.notify();
                return;
            }
        };
        cx.open_url(&flow.url);
        self.provider_sign_in = Some(flow.clone());
        self.key
            .update(cx, |input, cx| input.set_value("", window, cx));
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(flow.finish());
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.provider_sign_in = None;
                    match result {
                        Ok(_) => {
                            this.gateway_pick.update(cx, |g, _| g.clear());
                            this.load_models(window, cx);
                        }
                        Err(why) if why == "Sign-in cancelled." => {}
                        Err(why) => this.error = Some(why),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Hand the waiting sign-in the address pasted into the row's field.
    pub(crate) fn provider_paste(&mut self, cx: &mut Context<Self>) {
        let text = self.key.read(cx).value().trim().to_string();
        if let Some(flow) = &self.provider_sign_in
            && let Err(why) = flow.paste(&text)
        {
            self.error = Some(why);
            cx.notify();
        }
    }

    pub(crate) fn provider_sign_out(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(why) = letronna_core::providers::auth::sign_out(name) {
            self.error = Some(why);
        }
        self.load_models(window, cx);
        cx.notify();
    }

    /// Open the form for another account of `provider`, its name field
    /// holding the next free one, or close it if it is open.
    pub(crate) fn open_add_account(
        &mut self,
        provider: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = format!("{ADD_ACCOUNT}{provider}");
        let open = *self.gateway_pick.read(cx) == row;
        self.gateway_pick.update(cx, |g, cx| {
            *g = if open { String::new() } else { row };
            cx.notify();
        });
        if open {
            return;
        }
        let label = letronna_core::providers::accounts::next_label(provider);
        self.gateway_name
            .update(cx, |input, cx| input.set_value(label, window, cx));
        cx.notify();
    }

    /// Add the account named in the open form, then open its row for its
    /// key or its sign-in; or say why it cannot be added.
    pub(crate) fn add_account(
        &mut self,
        provider: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = self.gateway_name.read(cx).value().trim().to_string();
        match letronna_core::providers::accounts::add(provider, &label) {
            Ok(name) => {
                self.gateway_pick.update(cx, |g, _| g.clear());
                self.select_gateway(name, window, cx);
                self.load_models(window, cx);
            }
            Err(why) => {
                self.error = Some(why);
                cx.notify();
            }
        }
    }

    /// Reach for the account `name` one place earlier among its provider's.
    pub(crate) fn move_account(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(why) = letronna_core::providers::accounts::shift(name, true) {
            self.error = Some(why);
        }
        self.load_models(window, cx);
        cx.notify();
    }

    /// Ask each plan signed in to how much of it is left, off this thread,
    /// and show it once it is known. Opening the page asks at most once a
    /// minute, and each plan's page at most as `usage::check` allows.
    pub(crate) fn refresh_usage(&self, asked: bool, cx: &mut Context<Self>) {
        use letronna_core::providers::{self, Tier, usage};
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        static RUNNING: AtomicBool = AtomicBool::new(false);
        static LAST: AtomicU64 = AtomicU64::new(0);
        let now = letronna_core::chat::now();
        if RUNNING.load(Ordering::Relaxed) || (!asked && now < LAST.load(Ordering::Relaxed) + 60) {
            return;
        }
        let plans: Vec<&'static str> =
            (letronna_core::gateway::ready(&self.keys, &self.store.settings.custom_endpoint)
                .into_iter())
            .map(|(name, ..)| name)
            .filter(|name| {
                providers::find(name).is_some_and(|p| p.info().tier == Tier::Subscription)
            })
            .collect();
        if plans.is_empty() {
            return;
        }
        RUNNING.store(true, Ordering::Relaxed);
        LAST.store(now, Ordering::Relaxed);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            for name in plans {
                let _ = usage::check(name, asked);
            }
            RUNNING.store(false, Ordering::Relaxed);
            let _ = tx.send_blocking(());
        });
        cx.spawn(async move |this, cx| {
            if rx.recv().await.is_ok() {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    /// Move the tier at `at` one place earlier, or later, in the order the
    /// router reaches for accounts.
    pub(crate) fn move_tier(&mut self, at: usize, up: bool, cx: &mut Context<Self>) {
        use letronna_core::providers::router;
        let mut order = router::order(&self.store.settings);
        let to = if up { at.checked_sub(1) } else { Some(at + 1) };
        let Some(to) = to.filter(|&to| to < order.len()) else {
            return;
        };
        order.swap(at, to);
        router::reorder(&mut self.store.settings, &order);
        self.save();
        cx.notify();
    }

    /// Open a search service's row to set it up, or close it if it is open.
    /// It shares the gateways' fields: one row is open at a time.
    pub(crate) fn select_search(
        &mut self,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = format!("search:{name}");
        let open = *self.gateway_pick.read(cx) == row;
        self.gateway_pick.update(cx, |g, cx| {
            *g = if open { String::new() } else { row };
            cx.notify();
        });
        let Some(service) = letronna_core::search::service(name).filter(|_| !open) else {
            return;
        };
        let address = letronna_core::search::choice().address(service);
        self.endpoint
            .update(cx, |input, cx| input.set_value(address, window, cx));
        let key = self.keys.get(name).cloned().unwrap_or_default();
        self.key
            .update(cx, |input, cx| input.set_value(key, window, cx));
        cx.notify();
    }

    /// Open Jev's row to give it a key or an address, or close it if open.
    /// It shares the gateways' fields: one row is open at a time.
    pub(crate) fn select_jev(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = *self.gateway_pick.read(cx) == JEV_ROW;
        self.gateway_pick.update(cx, |g, cx| {
            *g = if open { String::new() } else { JEV_ROW.into() };
            cx.notify();
        });
        if open {
            return;
        }
        let address = self.store.settings.jev_endpoint.clone();
        self.endpoint
            .update(cx, |input, cx| input.set_value(address, window, cx));
        let key = self.keys.get(KEY_SLOT).cloned().unwrap_or_default();
        self.key
            .update(cx, |input, cx| input.set_value(key, window, cx));
        cx.notify();
    }

    /// Save Jev's open row: its key in the key store, its address in the
    /// settings, unless the address is one a key must not go to.
    pub(crate) fn save_jev(&mut self, cx: &mut Context<Self>) {
        let address = self.endpoint.read(cx).value().trim().to_string();
        let here = ["http://localhost", "http://127.0.0.1", "http://[::1]"];
        if !address.is_empty()
            && !address.starts_with("https://")
            && !here.iter().any(|h| address.starts_with(h))
        {
            self.error = Some(
                "Jev's address must start with https://, or be on this computer, as its key \
                 goes with every search."
                    .into(),
            );
            cx.notify();
            return;
        }
        let key = self.key.read(cx).value().trim().to_string();
        if key.is_empty() {
            self.keys.remove(KEY_SLOT);
        } else {
            self.keys.insert(KEY_SLOT.to_owned(), key);
        }
        self.write_keys(KEY_SLOT);
        self.store.settings.jev_endpoint = address;
        self.save();
        self.gateway_pick.update(cx, |g, cx| {
            g.clear();
            cx.notify();
        });
        cx.notify();
    }

    /// Forget Jev's key and address, so it is asked through the account.
    pub(crate) fn remove_jev(&mut self, cx: &mut Context<Self>) {
        self.keys.remove(KEY_SLOT);
        self.write_keys(KEY_SLOT);
        self.store.settings.jev_endpoint.clear();
        self.save();
        self.gateway_pick.update(cx, |g, cx| {
            g.clear();
            cx.notify();
        });
        cx.notify();
    }

    /// Where Jev is asked, as its row says it.
    pub(crate) fn jev_status(&self) -> String {
        let address = self.store.settings.jev_endpoint.trim();
        let own_key = self.keys.get(KEY_SLOT).is_some_and(|key| !key.is_empty());
        match (address, own_key) {
            ("", true) => "Your key, at TypeSafe".into(),
            ("", false) if self.account.is_none() => {
                "Signed out: ranked by words until you sign in or add a key".into()
            }
            ("", false) => "Through your Letronna account".into(),
            (address, _) => address.to_owned(),
        }
    }

    /// What Settings › Search says of Jev now.
    pub(crate) fn jev_lines(&self) -> JevLines {
        use letronna_core::jev::Outcome;
        let (last, good) = match letronna_core::jev::last() {
            None => ("No tools searched for yet".to_owned(), false),
            Some(Outcome::Jev(Some(took))) => (
                format!("Last search ranked by Jev in {:.1} s", took.as_secs_f64()),
                true,
            ),
            Some(Outcome::Jev(None)) => ("Last search ranked by Jev".to_owned(), true),
            Some(Outcome::Words(why)) => {
                (format!("Last search ranked by words; Jev: {why}"), false)
            }
            Some(Outcome::NotAsked(why)) => {
                (format!("Last search ranked by words, as {why}"), false)
            }
        };
        let checked = self.jev_checked.as_ref().map(|checked| match checked {
            Ok(took) => (format!("Jev answered in {:.1} s", took.as_secs_f64()), true),
            Err(why) => (why.clone(), false),
        });
        JevLines {
            place: self.jev_status(),
            last,
            good,
            checked,
            checking: self.jev_checking,
        }
    }

    /// Ask Jev one small question off the window's thread, and keep what it
    /// found for the Search page.
    pub(crate) fn check_jev(&mut self, cx: &mut Context<Self>) {
        if self.jev_checking {
            return;
        }
        self.jev_checking = true;
        self.jev_checked = None;
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(letronna_core::jev::check());
        });
        cx.spawn(async move |this, cx| {
            let checked = rx
                .recv()
                .await
                .unwrap_or_else(|_| Err("The check stopped before it finished.".into()));
            let _ = this.update(cx, |this, cx| {
                this.jev_checking = false;
                this.jev_checked = Some(checked);
                cx.notify();
            });
        })
        .detach();
    }

    /// Put the open search row's address back to the service's official one.
    pub(crate) fn reset_search_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.gateway_pick.read(cx).clone();
        let Some(service) = open
            .strip_prefix("search:")
            .and_then(letronna_core::search::service)
        else {
            return;
        };
        self.endpoint.update(cx, |input, cx| {
            input.set_value(service.official, window, cx)
        });
    }

    /// Save the open search row's key and address, and search with it from now on.
    pub(crate) fn save_search(&mut self, cx: &mut Context<Self>) {
        let open = self.gateway_pick.read(cx).clone();
        let Some(service) = open
            .strip_prefix("search:")
            .and_then(letronna_core::search::service)
        else {
            return;
        };
        let mut choice = letronna_core::search::choice();
        choice.set_address(service, self.endpoint.read(cx).value().as_ref());
        if !service.self_hosted() {
            let key = self.key.read(cx).value().trim().to_string();
            if key.is_empty() {
                self.keys.remove(service.name);
            } else {
                self.keys.insert(service.name.to_owned(), key);
            }
            self.write_keys(service.name);
        }
        choice.service = service.name.to_owned();
        if let Err(error) = letronna_core::search::choose(&choice) {
            self.error = Some(error);
        }
        self.gateway_pick.update(cx, |g, cx| {
            g.clear();
            cx.notify();
        });
        cx.notify();
    }

    /// Search with the keyless service alone, switched on, so no search goes
    /// through the gateway's paid search; or, `alone` false, choose none, so
    /// the gateway's search goes first where it sells one.
    pub(crate) fn use_search_alone(&mut self, name: &str, alone: bool, cx: &mut Context<Self>) {
        let mut choice = letronna_core::search::choice();
        choice.service = match alone {
            true => name.to_owned(),
            false => String::new(),
        };
        if let Err(error) = letronna_core::search::choose(&choice) {
            self.error = Some(error);
        }
        if alone {
            self.store.settings.keyless_search = true;
            self.save();
        }
        cx.notify();
    }

    /// Forget a search service's key and address; if it was the one in use,
    /// the agent no longer searches.
    pub(crate) fn remove_search(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(service) = letronna_core::search::service(name) else {
            return;
        };
        let mut choice = letronna_core::search::choice();
        choice.set_address(service, "");
        // Taken out even when the window could not read it.
        self.keys.remove(name);
        self.write_keys(name);
        if choice.service == name {
            choice.service.clear();
        }
        if let Err(error) = letronna_core::search::choose(&choice) {
            self.error = Some(error);
        }
        self.gateway_pick.update(cx, |g, cx| {
            g.clear();
            cx.notify();
        });
        cx.notify();
    }

    /// Changing the default here also changes the session on screen.
    fn apply_settings(
        &mut self,
        extra: &[(&str, Entity<InputState>)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let listed = self.fallbacks.read(cx).value().to_string();
        let listed: Vec<String> = (listed.split(','))
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .collect();
        // Nothing is saved while one of them does not read, so the page stays
        // open on what was typed, with the error saying which.
        let fallbacks = match letronna_core::fallback::Fallback::parse_all(&listed) {
            Ok(fallbacks) => fallbacks,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        for (gateway, input) in extra {
            self.store
                .settings
                .set_custom_models(gateway, &input.read(cx).value());
        }
        self.store.settings.fallbacks = fallbacks.iter().map(ToString::to_string).collect();
        // A model of the user's own names sessions; cleared, back to the
        // automatic choice unless a card was picked.
        let own = self.naming_model.read(cx).value().trim().to_string();
        let settings = &mut self.store.settings;
        match (own.as_str(), settings.title_model.as_str()) {
            ("", "" | "chat") => {}
            ("", _) => settings.title_model.clear(),
            (own, _) => settings.title_model = own.to_owned(),
        }
        let typed = self.model.read(cx).value().to_string();
        if typed != self.store.settings.model {
            let gateway = self.store.settings.gateway.clone();
            self.store.choose_model(self.store.active, &gateway, &typed);
        }
        // Cleared before saving, not after: clearing last threw away the very
        // error that says the save failed.
        self.error = None;
        self.save();
        self.load_models(window, cx);
        self.close_settings(window, cx);
    }

    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Snapshot the window before the overlay covers it. Platforms that
        // cannot sample it return None, which falls back to the plain scrim.
        self.drop_backdrop(cx);
        // macOS 26 reads it from the next frame drawn, which the overlay is
        // see-through for, so that frame is the window without it.
        self.settings_reading = crate::platform::backdrop::ask(window);
        if self.settings_reading {
            window.refresh();
            self.read_backdrop(0, window, cx);
        } else {
            self.settings_backdrop = crate::platform::backdrop::capture(window);
        }
        // Only as it opens: opened again on another page, the keys are in it.
        if !self.settings_open {
            self.settings_before = window.focused(cx);
            // Discovery can choose the first default after the input was built.
            self.model.update(cx, |field, cx| {
                field.set_value(self.store.settings.model.clone(), window, cx)
            });
        }
        self.settings_open = true;
        self.gateway_pick.update(cx, |g, _| g.clear());
        self.settings_closing = false;
        // Somewhere inside the chat has to hold focus for escape to reach
        // it; opened from a menu, nothing does.
        self.settings_focus.focus(window, cx);
        // The terminal may have signed in or out since this last looked.
        self.refresh_account(cx);
        if *self.settings_page.read(cx) == "Accounts" {
            self.refresh_antigravity_quota(cx);
        }
        if *self.settings_page.read(cx) == "Usage" {
            self.load_usage(cx);
        }
        if *self.settings_page.read(cx) == "Wallet" {
            self.read_wallet(false, cx);
        }
        if *self.settings_page.read(cx) == "Permissions" {
            self.read_rules();
        }
        // Memory may have been written since, by the model or by hand.
        let on_screen = self.store.conversations.get(self.store.active);
        let workspace = on_screen.and_then(|conversation| conversation.workspace.clone());
        let session = on_screen.map_or(0, |conversation| conversation.id);
        self.memory
            .update(cx, |page, cx| page.refresh(workspace, session, window, cx));
        cx.notify();
    }

    /// Pick up the frame asked for behind settings once it is drawn, a frame
    /// or two from now; a few frames without it, and settings opens over the
    /// plain scrim.
    fn read_backdrop(&mut self, tries: u8, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, move |this, window, cx| {
            if !this.settings_reading {
                return;
            }
            let read = crate::platform::backdrop::capture(window);
            if read.is_none() && tries < 3 {
                // Drawn again, so there is a frame to read.
                window.refresh();
                return this.read_backdrop(tries + 1, window, cx);
            }
            if read.is_none() {
                crate::platform::backdrop::forget(window);
            }
            // A blur from before wears the window as it was.
            this.drop_backdrop(cx);
            this.settings_backdrop = read;
            this.settings_reading = false;
            cx.notify();
        });
    }

    /// Blur the window behind settings again, as it now looks: once the
    /// theme changes, the snapshot taken on opening wears the old colours.
    /// Settings stays open meanwhile, drawn see-through for the frame read,
    /// and the old blur stays until the new one is in.
    pub(crate) fn retake_backdrop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Only where one was taken: anywhere else settings is over the plain
        // scrim.
        if !self.settings_open || self.settings_closing || self.settings_backdrop.is_none() {
            return;
        }
        self.settings_reading = true;
        window.refresh();
        if crate::platform::backdrop::ask(window) {
            self.read_backdrop(0, window, cx);
        } else {
            // Read off the screen, so once the frame without settings is on
            // it: drawn next frame, and shown by the one after.
            cx.on_next_frame(window, |this, window, cx| this.read_backdrop(0, window, cx));
        }
    }

    pub(crate) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_closing {
            return;
        }
        self.settings_closing = true;
        if std::mem::take(&mut self.settings_reading) {
            crate::platform::backdrop::forget(window);
        }
        // A readiness note on the Tools tab may have sent the user here.
        if self.page == Page::Capabilities {
            self.reload_tools();
        }
        match keys_back(self.settings_before.take(), window) {
            Some(before) => window.focus(&before, cx),
            None => self.focus_composer(window, cx),
        }
        cx.notify();
        // With motion off there is nothing to watch go.
        if cx.reduce_motion() {
            self.settings_open = false;
            self.settings_closing = false;
            self.drop_backdrop(cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(crate::ui::motion::QUICK)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.settings_open = false;
                this.settings_closing = false;
                this.drop_backdrop(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Let go of the blurred snapshot behind settings, and of its place on
    /// the GPU, where gpui keeps every picture it has drawn until told.
    pub(crate) fn drop_backdrop(&mut self, cx: &mut Context<Self>) {
        if let Some(backdrop) = self.settings_backdrop.take() {
            // Once the window is free: gpui leaves out the window being
            // updated, which is where this is called from.
            cx.defer(move |cx| cx.drop_image(backdrop, None));
        }
    }

    /// The settings overlay, mounted while open so both open and close animate.
    pub(crate) fn settings_overlay(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.settings_open {
            return None;
        }
        let closing = self.settings_closing;
        // In at the standard pace, out quicker, so the click after closing
        // never meets it.
        let anim = || {
            if closing {
                crate::ui::motion::exit(crate::ui::motion::QUICK)
            } else {
                crate::ui::motion::enter(crate::ui::motion::STANDARD)
            }
        };
        let blur = self.settings_backdrop.clone().map(|image| {
            img(image)
                .absolute()
                .size_full()
                .object_fit(ObjectFit::Fill)
                .with_animation(
                    if closing { "blur-out" } else { "blur-in" },
                    anim(),
                    move |el, delta| el.opacity(if closing { 1. - delta } else { delta }),
                )
        });
        let scrim = div()
            .id("settings-scrim")
            .absolute()
            .size_full()
            .bg(gpui::black())
            // Going, it leaves a click to what is under it.
            .when(!closing, |scrim| {
                scrim.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_settings(window, cx)),
                )
            })
            .with_animation(
                if closing { "scrim-out" } else { "scrim-in" },
                anim(),
                move |el, delta| {
                    el.opacity(if closing {
                        0.12 * (1. - delta)
                    } else {
                        0.12 * delta
                    })
                },
            );
        let panel = self
            .settings_panel(window, cx)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .with_animation(
                if closing { "panel-out" } else { "panel-in" },
                anim(),
                move |el, delta| {
                    // Up from below as a sheet, settling with a little give.
                    if closing {
                        el.opacity(1. - delta).mt(px(24. * delta))
                    } else {
                        let p = crate::ui::motion::overshoot(delta);
                        el.opacity(delta).mt(px(40. * (1. - p)))
                    }
                },
            );
        Some(
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                // See-through while the frame behind it is read, as that
                // frame is the window without it; still laid out, so it
                // keeps its focus and its animations do not start over.
                .when(self.settings_reading, |overlay| overlay.opacity(0.))
                .children(blur)
                .child(scrim)
                .children(self.grain(&self.grains.settings))
                .child(panel)
                .into_any_element(),
        )
    }

    fn settings_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let endpoint = self.endpoint.clone();
        let model = self.model.clone();
        let key = self.key.clone();
        let hotkey = self.hotkey.clone();
        let chat = cx.entity();
        let pick = self.gateway_pick.clone();
        let presence = self.presence_pick.clone();
        let page = self.settings_page.clone();
        let vp = window.viewport_size();
        let gap = px(44.);
        let height = vp.height - gap * 2.;
        let current_page = *page.read(cx);
        let body_scroll = super::scroll_of(&"settings-body".into(), window, cx);
        // A tab stop a row, so Tab reaches the pages, and Up and Down step
        // through them from the one with the keys.
        let handles: std::rc::Rc<[FocusHandle]> = PAGES
            .iter()
            .map(|(name, _)| {
                window
                    .use_keyed_state(
                        SharedString::from(format!("settings-nav-{name}")),
                        cx,
                        |_, cx| cx.focus_handle().tab_stop(true),
                    )
                    .read(cx)
                    .clone()
            })
            .collect();
        let step = {
            let (page, chat, handles) = (page.clone(), chat.clone(), handles.clone());
            move |down: bool, window: &mut Window, cx: &mut App| {
                let Some(at) = handles.iter().position(|handle| handle.is_focused(window)) else {
                    return;
                };
                let next = if down {
                    (at + 1).min(PAGES.len() - 1)
                } else {
                    at.saturating_sub(1)
                };
                show_page(PAGES[next].0, &page, &chat, cx);
                window.focus(&handles[next], cx);
            }
        };
        let back = step.clone();
        let nav = PAGES.iter().zip(handles.iter()).fold(
            v_flex()
                .id("settings-nav")
                .overflow_y_scroll()
                .w(px(210.))
                .h_full()
                .flex_shrink_0()
                .gap_0p5()
                .px_3()
                .pb_3()
                .pt_2()
                .bg(cx.theme().sidebar)
                .key_context("SettingsNav")
                .on_action(move |_: &PreviousSettingsPage, window, cx| back(false, window, cx))
                .on_action(move |_: &NextSettingsPage, window, cx| step(true, window, cx)),
            |nav, ((name, icon), focus)| {
                let page = page.clone();
                let chat = chat.clone();
                let active = *name == current_page;
                // The groups the pages fall in, as a phone's settings list
                // them, each under a small label.
                let label = match *name {
                    "Account" => Some("You"),
                    "Accounts" => Some("Models"),
                    "Appearance" => Some("App"),
                    "Privacy" => Some("Safety"),
                    "Import" => Some("More"),
                    _ => None,
                };
                // One quiet tile for every page; only the open one is blue.
                let (tile, glyph) = if active {
                    (cx.theme().primary, cx.theme().primary_foreground)
                } else {
                    (cx.theme().sidebar_accent, cx.theme().muted_foreground)
                };
                let nav = nav.children(label.map(|label| {
                    div()
                        .px_2()
                        .pt_3()
                        .pb_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(label).to_uppercase())
                }));
                nav.child(
                    h_flex()
                        .id(*name)
                        .track_focus(focus)
                        .h(px(34.))
                        .px_1p5()
                        .gap_2p5()
                        .items_center()
                        .rounded(px(9.))
                        // Always there, so the ring the keys bring moves
                        // nothing.
                        .border_1()
                        .border_color(cx.theme().transparent)
                        .cursor_pointer()
                        .text_sm()
                        .font_family(HEADING_FONT)
                        .font_weight(FontWeight::MEDIUM)
                        .when(active, |this| this.bg(cx.theme().sidebar_accent))
                        .focus(|s| s.border_color(cx.theme().ring))
                        .active(|s| s.bg(cx.theme().sidebar_accent.opacity(0.6)))
                        .child(
                            div()
                                .size(px(22.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .bg(tile)
                                .child(Icon::new(*icon).size_3p5().text_color(glyph)),
                        )
                        .child(tr(name))
                        .on_click(move |_, _, cx| show_page(name, &page, &chat, cx)),
                )
            },
        );
        let body: AnyElement = match current_page {
            "Model" => model_page(
                &model,
                &self.fallbacks,
                &self.naming_model,
                &self.store.settings,
                &chat,
                window,
                cx,
            )
            .into_any_element(),
            "Appearance" => {
                appearance_page(&chat, &self.store.settings, window, cx).into_any_element()
            }
            "Privacy" => privacy_page(
                &chat,
                &presence,
                &self.browser_address,
                &self.keep_days,
                &self.store.settings,
                self.account
                    .as_ref()
                    .map(|account| account.letronna_coauthor.unwrap_or(true)),
                cx,
            )
            .into_any_element(),
            "Account" => super::account::account_page(&chat, self, cx).into_any_element(),
            "Usage" => super::usage::usage_page(
                self.usage_report.as_ref(),
                self.usage_insights.as_ref(),
                cx,
            )
            .into_any_element(),
            "Thinking" => thinking_page(&chat, &self.store, self.servers_found.as_ref(), window, cx)
                .into_any_element(),
            "Permissions" => self.permissions_page(cx).into_any_element(),
            "Import" => {
                let to = chat.clone();
                v_flex()
                    .gap_5()
                    .child(heading(
                        "Import sessions",
                        "Carry on a session started in Claude Code or Codex, or in Cursor, \
                         Gemini CLI, opencode and others. Their sessions are only read; the \
                         originals are never changed.",
                        cx,
                    ))
                    .child(
                        h_flex().child(
                            Button::new("settings-open-import")
                                .primary()
                                .icon(Icon::new(AppIcon::PopIn))
                                .label(tr("Scan this computer"))
                                .on_click(move |_, window, cx| {
                                    to.update(cx, |this, cx| {
                                        this.close_settings(window, cx);
                                        this.open_import_page(window, cx);
                                    })
                                }),
                        ),
                    )
                    .into_any_element()
            }
            "Shortcuts" => shortcuts_page(&hotkey, &chat, cx).into_any_element(),
            "Wallet" => super::wallet::wallet_settings(&chat, &self.wallet, cx).into_any_element(),
            "Memory" => v_flex()
                .gap_5()
                .child(heading(
                    "Memory",
                    "What Letronna keeps from one chat to the next, as plain files you can open. What a chat loads goes into each of its requests, so the model keeps it short with its memory tool.",
                    cx,
                ))
                .child(super::remember::defaults(&chat, &self.store.settings, cx))
                .child(self.memory.clone())
                .into_any_element(),
            "About" => about_page(&chat, self, cx).into_any_element(),
            "On this computer" => self.on_device_page(cx).into_any_element(),
            "Search" => search_page(
                self.account_search(),
                self.search_rows(),
                self.store.settings.keyless_search,
                letronna_core::store::search_named(&self.store.settings.letronna_search),
                &pick,
                &endpoint,
                &key,
                &chat,
                cx,
            )
            .child(tool_search_section(
                &self.store.settings.tool_search,
                self.jev_lines(),
                &pick,
                &endpoint,
                &key,
                &chat,
                cx,
            ))
            .into_any_element(),
            _ => {
                // Each plan's windows, asked again as the page is opened.
                self.refresh_usage(false, cx);
                // As many tiles a row as fit at about 170 points each: the
                // body is the panel less its margins, the list of pages and
                // its own padding.
                let body = vp.width - gap * 2. - px(210. + 64.);
                let cols = ((body + px(8.)) / px(176.)).floor().clamp(2., 5.) as u16;
                gateway_page(
                    self.gateway_rows(),
                    super::account::antigravity_quota_section(&chat, self, cx),
                    cols,
                    &pick,
                    &endpoint,
                    &key,
                    &self.gateway_name,
                    &page,
                    (self.accounts_more, &self.store.settings),
                    &chat,
                    cx,
                )
                .into_any_element()
            }
        };
        // A sheet over the window: no wider than reads well, with the
        // phone's round corners and a deep shadow.
        keeps_keys(div(), &self.settings_focus)
            .w((vp.width - gap * 2.).min(px(SHEET_WIDTH)))
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(SHEET_RADIUS))
            .shadow_2xl()
            .child(
                h_flex()
                    .h(height)
                    .items_start()
                    .overflow_hidden()
                    .rounded(px(SHEET_RADIUS))
                    .child(nav)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(
                                div()
                                    .on_children_prepainted(super::follow_keys(&body_scroll))
                                    .id("settings-body")
                                    .track_scroll(&body_scroll)
                                    .size_full()
                                    .overflow_y_scroll()
                                    .px_10()
                                    .py_8()
                                    .child(div().max_w(px(680.)).child(body).with_animation(
                                        SharedString::from(format!("page-{current_page}")),
                                        crate::ui::motion::enter(crate::ui::motion::QUICK),
                                        |el, delta| el.opacity(delta).mt(px(6. * (1. - delta))),
                                    )),
                            )
                            .child(
                                div().absolute().top_3().right_3().child(
                                    Button::new("close-settings")
                                        .plain(cx)
                                        .xsmall()
                                        .icon(Icon::new(IconName::Close))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_settings(window, cx)
                                        })),
                                ),
                            ),
                    ),
            )
    }
}

/// `panel`'s own focus on `el`, with Tab and Shift-Tab going round the
/// controls inside it: settings is modal, so the keys never reach the
/// window behind it.
fn keeps_keys(el: Div, panel: &FocusHandle) -> Div {
    let (next, back) = (panel.clone(), panel.clone());
    el.track_focus(panel)
        .key_context("Settings")
        .on_action(move |_: &SettingsTab, window, cx| tab_within(&next, false, window, cx))
        .on_action(move |_: &SettingsTabBack, window, cx| tab_within(&back, true, window, cx))
}

/// Move the keys to the next control inside `panel`, or with `back` the one
/// before, from its last round to its first and from its first to its last.
/// Not gpui-component's focus trap, which steps through the whole window
/// behind to come round and gives up after a hundred stops.
fn tab_within(panel: &FocusHandle, back: bool, window: &mut Window, cx: &mut App) {
    if back {
        window.focus_prev(cx);
    } else {
        window.focus_next(cx);
    }
    if panel.contains_focused(window, cx) {
        return;
    }
    // Past one end, so to the other: the panel's own focus comes just before
    // its first control, and its last is the one the next after is outside.
    panel.focus(window, cx);
    window.focus_next(cx);
    let Some(first) = window.focused(cx).filter(|_| back) else {
        return;
    };
    let mut last = first.clone();
    loop {
        window.focus_next(cx);
        match window.focused(cx) {
            Some(at) if at != first && panel.contains_focused(window, cx) => last = at,
            _ => break,
        }
    }
    window.focus(&last, cx);
}

/// Where the keys go as settings closes: back to `before`, where they were
/// as it opened, while that is still drawn in the chat. A menu or the
/// palette it was opened from has gone by then.
fn keys_back(before: Option<FocusHandle>, window: &Window) -> Option<FocusHandle> {
    // Escape is the chat's own, so it is there for anything drawn in it.
    before.filter(|before| window.is_action_available_in(&Dismiss, before))
}

/// Show settings page `name`, reading usage afresh for its page.
fn show_page(name: &'static str, page: &Entity<&'static str>, chat: &Entity<Chat>, cx: &mut App) {
    page.update(cx, |p, cx| {
        *p = name;
        cx.notify();
    });
    if name == "Accounts" {
        chat.update(cx, |this, cx| this.refresh_antigravity_quota(cx));
    }
    if name == "Usage" {
        chat.update(cx, |this, cx| this.load_usage(cx));
    }
    if name == "On this computer" {
        chat.update(cx, |this, cx| this.look_at_this_computer(cx));
    }
    // The terminal may have changed the wallet since this last looked.
    if name == "Wallet" {
        chat.update(cx, |this, cx| this.read_wallet(false, cx));
    }
    // Or the rules, with its own /permissions.
    if name == "Permissions" {
        chat.update(cx, |this, cx| {
            this.read_rules();
            cx.notify();
        });
    }
}

pub(crate) fn heading(title: &'static str, blurb: &'static str, cx: &App) -> Div {
    v_flex()
        .gap_1()
        .child(
            div()
                .text_lg()
                .font_family(HEADING_FONT)
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr(title)),
        )
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr(blurb)),
        )
}

pub(crate) fn label(text: &'static str, cx: &App) -> Div {
    div()
        .text_xs()
        .font_family(HEADING_FONT)
        .text_color(cx.theme().muted_foreground)
        .child(tr(text))
}

/// Where the browser runs: this computer, or an address given for one
/// elsewhere.
fn elsewhere_row(chat: &Entity<Chat>, address: &Entity<InputState>, cx: &App) -> Div {
    let now = match letronna_core::browser::remote_place() {
        Some(place) => format!("Now the browser at {place}."),
        None => "Now Chrome or Edge on this computer.".to_owned(),
    };
    let (save, clear) = (chat.clone(), chat.clone());
    v_flex()
        .gap_2()
        .px_3()
        .py_2p5()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .child(
            v_flex()
                .gap_0p5()
                .child(div().text_sm().child(tr("Browser elsewhere")))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "A cloud browser's connect address, its key in it as the service \
                             gives it (wss://…?token=…), or Chrome on another machine started \
                             with --remote-debugging-port (http://its-address:9222). Empty, the \
                             browser runs on this computer. {now}"
                        )),
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .child(div().flex_1().child(Input::new(address)))
                .child(
                    Button::new("browser-elsewhere-clear")
                        .plain(cx)
                        .small()
                        .label(tr("This computer"))
                        .on_click(move |_, window, cx| {
                            clear.update(cx, |this, cx| this.clear_browser_address(window, cx))
                        }),
                )
                .child(
                    Button::new("browser-elsewhere-save")
                        .primary()
                        .small()
                        .label(tr("Save"))
                        .on_click(move |_, _, cx| {
                            save.update(cx, |this, cx| this.save_browser_address(cx))
                        }),
                ),
        )
}

fn local_browser_row(chat: &Entity<Chat>, saved: &str, cx: &App) -> Div {
    let current = match saved {
        "" => 0,
        "safari" if cfg!(target_os = "macos") => 1,
        _ => 2,
    };
    let labels = ["Automatic detection", "Safari (experimental)", "Other…"];
    let choose = chat.clone();
    v_flex()
        .gap_2()
        .child(div().text_sm().child(tr("Local browser")))
        .when(current == 2, |row| {
            row.child(div().text_xs().text_color(cx.theme().muted_foreground).child(saved.to_owned()))
        })
        .child(
            Button::new("local-browser-choice")
                .small()
                .child(h_flex().gap_1().items_center().child(tr(labels[current]))
                    .child(Icon::new(IconName::ChevronDown).size_3()))
                .dropdown_menu(move |mut menu, _, _| {
                    for (index, label) in labels.into_iter().enumerate() {
                        if index == 1 && !cfg!(target_os = "macos") { continue; }
                        let chat = choose.clone();
                        menu = menu.item(PopupMenuItem::new(tr(label)).checked(current == index)
                            .on_click(move |_, window, cx| {
                                chat.update(cx, |this, cx| match index {
                                    0 => this.save_browser_path(String::new(), cx),
                                    1 => this.save_browser_path("safari".into(), cx),
                                    _ => this.pick_browser_path(window, cx),
                                });
                            }));
                    }
                    menu
                }),
        )
}

fn keep_row(chat: &Entity<Chat>, days: &Entity<InputState>, kept: u32, cx: &App) -> Div {
    let now = match kept {
        0 => "Now every session is kept.".to_owned(),
        1 => "Now sessions untouched for a day are deleted.".to_owned(),
        n => format!("Now sessions untouched for {n} days are deleted."),
    };
    let save = chat.clone();
    v_flex()
        .gap_2()
        .px_3()
        .py_2p5()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .child(tr("Delete sessions older than N days")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "Looked for when Letronna starts with no other copy open, at \
                             most once a day. Pinned sessions and one in use are kept. Empty \
                             keeps them all. {now}"
                        )),
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .child(div().flex_1().child(Input::new(days)))
                .child(
                    Button::new("keep-days-save")
                        .primary()
                        .small()
                        .label(tr("Save"))
                        .on_click(move |_, _, cx| {
                            save.update(cx, |this, cx| this.save_keep_days(cx))
                        }),
                ),
        )
}

fn privacy_page(
    chat: &Entity<Chat>,
    presence: &Entity<String>,
    address: &Entity<InputState>,
    keep_days: &Entity<InputState>,
    settings: &Settings,
    cloud_coauthor: Option<bool>,
    cx: &App,
) -> Div {
    let (default_mode, shared) = (settings.mode, settings.browser_shared);
    let unseen = settings.browse_unseen;
    let notifications = settings.notifications;
    let current = plugins::PresenceMode::from_str(presence.read(cx));
    let enabled = plugins::list(cx)
        .iter()
        .find(|p| p.id == plugins::DISCORD)
        .map(|p| p.enabled)
        .unwrap_or(true);

    let apply: ApplyMode = {
        let chat = chat.clone();
        let presence = presence.clone();
        std::rc::Rc::new(move |mode: plugins::PresenceMode, cx: &mut App| {
            presence.update(cx, |p, cx| {
                *p = mode.as_str().into();
                cx.notify();
            });
            plugins::emit(cx, plugins::AppEvent::PresenceMode(mode));
            chat.update(cx, |this, cx| {
                this.store.settings.presence = mode.as_str().into();
                this.save();
                cx.notify();
            });
        })
    };

    let level_label = if current == plugins::PresenceMode::Minimal {
        "Hide activity details"
    } else {
        "Show what I am doing"
    };
    let detailed = apply.clone();
    let minimal = apply.clone();
    let level = h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2p5()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("What to share")),
        )
        .child(
            Button::new("presence-level")
                .plain(cx)
                .small()
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(level_label)
                        .child(Icon::new(IconName::ChevronDown).size_3()),
                )
                .dropdown_menu(move |menu, _, _| {
                    let detailed = detailed.clone();
                    let minimal = minimal.clone();
                    menu.min_w(px(220.))
                        .item(
                            PopupMenuItem::new("Show what I am doing")
                                .checked(current == plugins::PresenceMode::Detailed)
                                .on_click(move |_, _, cx| {
                                    detailed(plugins::PresenceMode::Detailed, cx)
                                }),
                        )
                        .item(
                            PopupMenuItem::new("Hide activity details")
                                .checked(current == plugins::PresenceMode::Minimal)
                                .on_click(move |_, _, cx| {
                                    minimal(plugins::PresenceMode::Minimal, cx)
                                }),
                        )
                }),
        );

    let approvals = h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2p5()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().child(tr("Default mode")))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(
                            "The mode a session starts in; its chip by the message box changes \
                             it for that session. Bypass writes files and runs commands without \
                             asking, but some commands that are hard to undo, such as recursive \
                             deletes and force pushes, still ask.",
                        )),
                ),
        )
        .child(
            Button::new("default-mode")
                .plain(cx)
                .small()
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(tr(default_mode.label()))
                        .child(Icon::new(IconName::ChevronDown).size_3()),
                )
                .dropdown_menu({
                    let chat = chat.clone();
                    move |menu, _, _| {
                        super::composer::offered().fold(menu, |menu, choice| {
                            let chat = chat.clone();
                            menu.item(
                                PopupMenuItem::new(tr(choice.label()))
                                    .checked(choice == default_mode)
                                    .on_click(move |_, _, cx| {
                                        chat.update(cx, |this, cx| {
                                            this.store.settings.mode = choice;
                                            this.save();
                                            this.approvals_changed(cx);
                                            cx.notify();
                                        })
                                    }),
                            )
                        })
                    }
                }),
        );

    let browser = h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2p5()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().child(tr("One browser for every session")))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            "Share the sign-ins and pages of one browser, remembered between \
                             runs. Off, each session gets a private one, forgotten when Letronna \
                             quits.",
                        ),
                ),
        )
        .child(
            div().flex_shrink_0().cursor_pointer().child(
                KeyedSwitch::new("browser-shared")
                    .checked(shared)
                    .on_click({
                        let chat = chat.clone();
                        move |_, _, cx| {
                            chat.update(cx, |this, cx| {
                                this.store.settings.browser_shared = !shared;
                                this.save();
                                letronna_core::browser::share_browser(!shared);
                                cx.notify();
                            })
                        }
                    }),
            ),
        );

    let seen = h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2p5()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .child(tr("Show the page as the agent browses")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            "The browser opens beside the chat when the agent uses it. Off, the \
                             agent browses unseen, lighter on memory; open the browser from the \
                             menu to look.",
                        ),
                ),
        )
        .child(div().flex_shrink_0().cursor_pointer().child(
            KeyedSwitch::new("browser-seen").checked(!unseen).on_click({
                let chat = chat.clone();
                move |_, _, cx| {
                    chat.update(cx, |this, cx| {
                        this.store.settings.browse_unseen = !unseen;
                        this.save();
                        cx.notify();
                    })
                }
            }),
        ));

    v_flex()
        .gap_4()
        .child(heading(
            "Agent",
            "Write and command tools ask before they act. Turn that off only for folders you trust.",
            cx,
        ))
        .child(approvals)
        .child(heading(
            "Commits and pull requests",
            "What Letronna adds to the commits and pull requests it writes.",
            cx,
        ))
        .child(coauthor_rows(settings.letronna_coauthor, cloud_coauthor, chat, cx))
        .child(heading(
            "Notifications",
            "What the computer is told while Letronna's window is hidden or behind others.",
            cx,
        ))
        .child(toggle_row(
            "notifications",
            "Notify when Letronna needs you",
            "A reply that ends, a card or question waiting, a helper or scheduled run done. Clicking one opens its session.",
            notifications,
            chat,
            cx,
            std::rc::Rc::new(move |this: &mut Chat| {
                this.store.settings.notifications = !notifications
            }),
        ))
        .child(heading(
            "Sessions",
            "Sessions stay on this computer until you delete them, unless you choose otherwise.",
            cx,
        ))
        .child(card(keep_row(chat, keep_days, settings.keep_days, cx), cx))
        .child(heading(
            "Browser",
            "Each session browses in a browser of its own, as a separate agent would.",
            cx,
        ))
        .child(browser)
        .child(seen)
        .child(card(local_browser_row(chat, &settings.browser_path, cx), cx))
        .child(card(elsewhere_row(chat, address, cx), cx))
        .child(heading(
            "Discord Rich Presence",
            "What Letronna shares with Discord. The integration is turned on or off on the Plugins page.",
            cx,
        ))
        .child(if enabled {
            level.into_any_element()
        } else {
            div()
                .p_3()
                .rounded(cx.theme().radius_lg)
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().secondary)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Discord Rich Presence is off. Turn it on on the Plugins page to choose what to share.")
                .into_any_element()
        })
}

/// Letronna as co-author: of what a session on this computer commits, kept
/// in this computer's settings; and of what Letronna Cloud's sessions commit,
/// the account's choice, which needs a sign-in to see or change.
fn coauthor_rows(here: bool, cloud: Option<bool>, chat: &Entity<Chat>, cx: &App) -> Div {
    let cloud_row = match cloud {
        Some(on) => {
            let chat = chat.clone();
            switch_row(
                "coauthor-cloud",
                "In Letronna Cloud",
                "The same for cloud sessions on a GitHub repository, wherever they start. Your Letronna account keeps this, so the phone app shows it too.",
                on,
                cx,
                move |cx| chat.update(cx, |this, cx| this.set_cloud_coauthor(!on, cx)),
            )
        }
        None => v_flex()
            .gap_0p5()
            .child(div().text_sm().child(tr("In Letronna Cloud")))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Sign in on the Account page to choose this for cloud sessions."),
            ),
    };
    v_flex()
        .gap_3()
        .child(toggle_row(
            "coauthor-here",
            "Letronna as co-author on this computer",
            "A commit a session makes here ends with \u{201c}Co-authored-by: Letronna\u{201d}, and a pull request it opens with Letronna's mark.",
            here,
            chat,
            cx,
            std::rc::Rc::new(move |this: &mut Chat| this.store.settings.letronna_coauthor = !here),
        ))
        .child(cloud_row)
}

fn about_page(chat: &Entity<Chat>, this: &Chat, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let line =
        |text: &'static str, size: f32| div().text_size(px(size)).text_color(muted).child(text);
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .text_center()
        .child(
            img("images/letronna.png")
                .size(px(150.))
                .rounded(cx.theme().radius_lg)
                .mb_3(),
        )
        .child(
            div()
                .font_family(WORDMARK_FONT)
                .italic()
                .text_size(px(36.))
                .child(BRAND),
        )
        .child(line(
            concat!(
                "Version ",
                env!("CARGO_PKG_VERSION"),
                "  ·  build ",
                env!("GIT_HASH")
            ),
            13.,
        ))
        .child(updates(chat, this, cx))
        .child(
            div()
                .pt_6()
                .child(line("© 2026 Gadlus LLC · MIT License", 12.)),
        )
}

/// Where updating stands, the button to look now, and whether to look alone.
fn updates(chat: &Entity<Chat>, this: &Chat, cx: &App) -> Div {
    use crate::ui::update::Updating;
    let looking = matches!(this.updating, Updating::Checking | Updating::Downloading(_));
    let (check, next) = (chat.clone(), chat.clone());
    let manual = this.store.settings.manual_updates;
    v_flex()
        .w(px(420.))
        .pt_3()
        .gap_3()
        .items_center()
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(this.update_status()),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("check-updates")
                        .secondary()
                        .small()
                        .label(tr("Check for updates"))
                        .disabled(looking)
                        .on_click(move |_, _, cx| {
                            check.update(cx, |this, cx| this.check_for_updates(true, cx))
                        }),
                )
                .when(
                    matches!(this.updating, Updating::Ready(_) | Updating::Out(_)),
                    |row| {
                        let out = matches!(this.updating, Updating::Out(_));
                        row.child(
                            Button::new("apply-update")
                                .primary()
                                .small()
                                .label(if out { "Download" } else { "Restart now" })
                                .disabled(this.busy)
                                .on_click(move |_, _, cx| {
                                    next.update(cx, |this, cx| {
                                        if out {
                                            this.download_update(cx)
                                        } else {
                                            this.restart_to_update(cx)
                                        }
                                    })
                                }),
                        )
                    },
                ),
        )
        .child(div().w_full().text_left().child(toggle_row(
            "auto-update",
            "Update automatically",
            "Download new versions in the background; they install when Letronna restarts.",
            !manual,
            chat,
            cx,
            std::rc::Rc::new(move |this: &mut Chat| this.store.settings.manual_updates = !manual),
        )))
}

/// Night, Paper or the computer's own, and the film grain on or off.
/// What a step of the text size says: how large it is now, and that it
/// goes no further when `at_end`.
fn text_said(step: i8, at_end: bool) -> String {
    let percent = (crate::theme::text_scale(step) * 100.).round();
    match at_end {
        true => format!("Text at {percent}%, as far as it goes."),
        false => format!("Text at {percent}%."),
    }
}

/// The row that steps the text size, with the keys that do it too.
fn text_size_row(chat: &Entity<Chat>, step: i8, cx: &App) -> Div {
    let percent = (crate::theme::text_scale(step) * 100.).round();
    let (low, high) = (
        *crate::theme::TEXT_STEPS.start(),
        *crate::theme::TEXT_STEPS.end(),
    );
    let stepper = |id: &'static str, icon: IconName, by: Option<i8>, tip: &'static str| {
        let chat = chat.clone();
        Button::new(id)
            .plain(cx)
            .xsmall()
            .icon(Icon::new(icon))
            .tooltip(tr(tip))
            .on_click(move |_, window, cx| {
                chat.update(cx, |this, cx| this.step_text(by, window, cx))
            })
    };
    h_flex()
        .justify_between()
        .items_center()
        .gap_4()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().child(tr("Text size")))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(if cfg!(target_os = "macos") {
                            tr("Everything in the window grows with it. ⌘= larger, ⌘- smaller, ⌘0 back to 100%.")
                        } else {
                            tr("Everything in the window grows with it. Ctrl+= larger, Ctrl+- smaller, Ctrl+0 back to 100%.")
                        }),
                ),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap_1()
                .items_center()
                .child(
                    stepper("text-smaller", IconName::Minus, Some(-1), "Smaller")
                        .disabled(step <= low),
                )
                .child(
                    Button::new("text-usual")
                        .plain(cx)
                        .xsmall()
                        .label(format!("{percent}%"))
                        .tooltip(tr("Back to 100%"))
                        .disabled(step == 0)
                        .on_click({
                            let chat = chat.clone();
                            move |_, window, cx| {
                                chat.update(cx, |this, cx| this.step_text(None, window, cx))
                            }
                        }),
                )
                .child(
                    stepper("text-larger", IconName::Plus, Some(1), "Larger")
                        .disabled(step >= high),
                ),
        )
}

fn appearance_page(
    chat: &Entity<Chat>,
    settings: &Settings,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    const LOOKS: [(&str, &str, &str); 5] = [
        ("", "night", "Night — midnight blue around a dark ink page"),
        (
            "ink",
            "ink",
            "Ink — Night on true black, for an OLED screen",
        ),
        (
            "paper",
            "paper",
            "Paper — ink on a light page, for daylight",
        ),
        ("sand", "sand", "Sand — Paper warmed, brown ink on sand"),
        (
            "system",
            "system",
            "Follow system — Night or Paper as the computer is set",
        ),
    ];

    let current = match settings.language.as_str() {
        "en" | "zh-CN" => settings.language.as_str(),
        _ => "system",
    };
    let mut languages = h_flex().gap_1().flex_wrap();
    for (code, name) in [
        ("system", tr("Follow system")),
        ("en", "English"),
        ("zh-CN", "简体中文"),
    ] {
        let chat = chat.clone();
        languages = languages.child(
            Button::new(SharedString::from(format!("language-{code}")))
                .framed(cx)
                .small()
                .label(name)
                .selected(current == code)
                .on_click(move |_, window, cx| {
                    chat.update(cx, |this, cx| {
                        this.store.settings.language = code.into();
                        this.apply_language(window, cx);
                        this.save();
                        cx.notify();
                    })
                }),
        );
    }
    let mut looks = card(v_flex(), cx).p_1().gap_0p5();
    for (value, id, text) in LOOKS {
        let active = settings.appearance == value;
        // A tab stop of its own, so Tab reaches each choice and Enter or
        // Space takes it.
        let focus = window
            .use_keyed_state(SharedString::from(format!("look-{id}")), cx, |_, cx| {
                cx.focus_handle()
            })
            .read(cx)
            .clone();
        let chat = chat.clone();
        looks = looks.child(
            h_flex()
                .id(id)
                .track_focus(&focus.tab_stop(true))
                .cursor_pointer()
                .items_center()
                .gap_2p5()
                .p_2p5()
                .rounded(cx.theme().radius)
                .when(active, |this| this.bg(cx.theme().primary.opacity(0.12)))
                .hover(|s| s.bg(cx.theme().list_hover))
                .focus(|s| s.border_color(cx.theme().ring))
                .child(div().flex_1().min_w_0().text_sm().child(tr(text)))
                // Paper's focus ring is its primary blue, so the chosen row
                // is told apart by its tick.
                .when(active, |row| {
                    row.child(
                        Icon::new(IconName::Check)
                            .small()
                            .text_color(cx.theme().primary),
                    )
                })
                .on_click(move |_, window, cx| {
                    chat.update(cx, |this, cx| {
                        this.store.settings.appearance = value.to_string();
                        this.save();
                        crate::theme::apply(value, window, cx);
                        // The blurred snapshot behind settings still wears
                        // the old colours.
                        this.retake_backdrop(window, cx);
                        cx.notify();
                    })
                }),
        );
    }

    let grain = settings.grain;
    let grain = toggle_row(
        "grain",
        "Film grain",
        "A faint grain on the frame and the empty pages, as letronna.ai has. Never over the conversation, code or diffs.",
        grain,
        chat,
        cx,
        std::rc::Rc::new(move |this: &mut Chat| this.store.settings.grain = !grain),
    );
    let motion = settings.motion;
    let motion = toggle_row(
        "motion",
        "Motion",
        "Dialogs, panels and new messages ease in. Always off while your computer is set to reduce motion.",
        motion,
        chat,
        cx,
        std::rc::Rc::new(move |this: &mut Chat| this.store.settings.motion = !motion),
    );

    v_flex()
        .gap_4()
        .child(heading(
            "Appearance",
            "How the window looks. Paper suits daylight; following the system switches with the computer.",
            cx,
        ))
        .child(v_flex().gap_1().child(label("Language", cx)).child(languages))
        .child(v_flex().gap_1().child(label("Theme", cx)).child(looks))
        .child(card(text_size_row(chat, settings.text_step, cx), cx))
        .child(grain)
        .child(motion)
}

fn model_page(
    model: &Entity<InputState>,
    fallbacks: &Entity<InputState>,
    naming_model: &Entity<InputState>,
    settings: &Settings,
    chat: &Entity<Chat>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let save = chat.clone();
    let mut extra = Vec::new();
    let mut fields = Vec::new();
    let fallback_hint = tr(
        "Asked in order when the model is overloaded, out of credit or gone. \
         Gateway:model for one on another gateway. One that fails is passed \
         over for {} minutes.",
    )
    .replace(
        "{}",
        &(letronna_core::fallback::COOLDOWN.as_secs() / 60).to_string(),
    );
    for gateway in settings.custom_gateways() {
        let key = SharedString::from(format!("custom-models-{gateway}"));
        let input = window.use_keyed_state(key, cx, |window, cx| {
            let saved = settings
                .custom_models
                .get(gateway)
                .map(|ids| ids.join(", "))
                .unwrap_or_default();
            InputState::new(window, cx)
                .placeholder("model-a, model-b")
                .default_value(saved)
        });
        let title = format!("{} · {gateway}", tr("Additional models"));
        let hint = tr("Separate model IDs with commas. Picking one changes only the current chat.");
        fields.push(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(title),
                )
                .child(Input::new(&input))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(hint),
                ),
        );
        extra.push((gateway, input));
    }
    v_flex()
        .gap_4()
        .child(heading(
            "Model",
            "The default for new chats. Changing it here also updates this chat.",
            cx,
        ))
        .child(
            v_flex()
                .gap_1()
                .child(label("Default model", cx))
                .child(Input::new(model)),
        )
        .children(fields)
        .child(
            v_flex()
                .gap_1()
                .child(label("Fallbacks", cx))
                .child(Input::new(fallbacks))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(fallback_hint),
                ),
        )
        .child(naming_section(settings, naming_model, chat, cx))
        .child(
            h_flex().justify_end().child(
                Button::new("save-model")
                    .primary()
                    .small()
                    .label(tr("Save"))
                    .on_click(move |_, window, cx| {
                        save.update(cx, |this, cx| this.apply_settings(&extra, window, cx))
                    }),
            ),
        )
}

/// Whether a model names each session once its first reply is in, and
/// which: automatically, the chat's own, or one of the user's own, whose
/// id the page's Save keeps.
fn naming_section(
    settings: &Settings,
    own: &Entity<InputState>,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    let on = settings.auto_title;
    let switch = toggle_row(
        "auto-title",
        "Name sessions with a model",
        "Once a session's first reply is in, a model gives it a short name from what was said. \
         Off, it keeps the first line of what you asked.",
        on,
        chat,
        cx,
        std::rc::Rc::new(|this: &mut Chat| this.store.settings.auto_title ^= true),
    );
    let section = v_flex()
        .gap_2()
        .child(label("Session names", cx))
        .child(switch);
    if !on {
        return section;
    }
    let choices = [
        (
            "",
            "Automatic",
            "Letronna's quick model for a chat on Letronna, checked by Jev; otherwise your side \
             model, or the chat's own. A chat on another gateway is named there.",
        ),
        (
            "chat",
            "This chat's model",
            "The model the chat is on names it.",
        ),
    ];
    // One card of choices, the picked one tinted and ticked.
    let mut group = card(v_flex(), cx).p_1().gap_0p5();
    for (at, (value, title, text)) in choices.into_iter().enumerate() {
        let active = settings.title_model.trim() == value;
        let (chat, own) = (chat.clone(), own.clone());
        group = group.child(
            h_flex()
                .id(("naming", at))
                .cursor_pointer()
                .items_center()
                .gap_2()
                .p_2p5()
                .rounded(cx.theme().radius)
                .when(active, |this| this.bg(cx.theme().primary.opacity(0.12)))
                .hover(|s| s.bg(cx.theme().list_hover))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child(tr(title)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(text)),
                        ),
                )
                .when(active, |this| {
                    this.child(
                        Icon::new(IconName::Check)
                            .size_4()
                            .text_color(cx.theme().link),
                    )
                })
                .on_click(move |_, window, cx| {
                    own.update(cx, |input, cx| input.set_value("", window, cx));
                    chat.update(cx, |this, cx| {
                        this.store.settings.title_model = value.to_owned();
                        this.save();
                        cx.notify();
                    })
                }),
        );
    }
    section.child(group).child(
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(
                        "Or a model of your own, kept with Save: it names sessions first, \
                         checked by Jev, and the chat's own model when it does not answer.",
                    )),
            )
            .child(Input::new(own)),
    )
}

/// How hard the model thinks in the session on screen and new ones, whether
/// that thinking is shown, and whether it may look things up.
///
/// The effort levels are the ones the session's model offers, from its
/// gateway's model list, or low, medium and high when the list does not say.
/// The one marked is what the next request sends, which for a level picked on
/// another model is the nearest this one offers.
fn thinking_page(
    chat: &Entity<Chat>,
    store: &Store,
    servers: Option<&Found>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let settings = &store.settings;
    let (gateway, model) = store.model(store.active);
    let endpoint = base_url(gateway, &settings.custom_endpoint);
    let offered = letronna_core::models::efforts(&endpoint, model);
    let effort = store.effort(store.active);
    let sent = letronna_core::models::clamp(&offered, effort).map(|level| &*level.id);
    let auto = ("", "Whatever the model likes");
    let choices = offered.iter().map(|level| (&*level.id, &*level.label));

    let mut levels = card(v_flex(), cx).p_1().gap_0p5();
    for (at, (value, text)) in std::iter::once(auto).chain(choices).enumerate() {
        let active = sent.unwrap_or_default() == value;
        let (chat, value) = (chat.clone(), value.to_owned());
        levels = levels.child(
            h_flex()
                .id(("effort", at))
                .cursor_pointer()
                .items_center()
                .gap_2p5()
                .p_2p5()
                .rounded(cx.theme().radius)
                .when(active, |this| this.bg(cx.theme().primary.opacity(0.12)))
                .hover(|s| s.bg(cx.theme().list_hover))
                .child(div().text_sm().child(text.to_owned()))
                .when(active, |this| {
                    this.child(div().flex_1()).child(
                        Icon::new(IconName::Check)
                            .size_4()
                            .text_color(cx.theme().link),
                    )
                })
                .on_click(move |_, _, cx| {
                    chat.update(cx, |this, cx| {
                        this.store.choose_effort(this.store.active, &value);
                        this.save();
                        cx.notify();
                    })
                }),
        );
    }

    // Read as the page opens, not on every frame: the window draws again for
    // each piece of a streamed reply, and this is a folder of files. The mark
    // is the settings file's, as requests read it; a saved name whose file
    // has gone reads as default, so it is marked so.
    let shown = window.use_keyed_state("styles", cx, |_, _| {
        let current = letronna_core::styles::current().map(|s| s.name);
        (letronna_core::styles::all(), current.unwrap_or_default())
    });
    let (all, current) = shown.read(cx).clone();
    let default = (
        String::new(),
        "Default — as Letronna usually writes".to_owned(),
    );
    let own = all.into_iter().map(|style| {
        let mut text = style.name.clone();
        if !style.about.is_empty() {
            text.push_str(&format!(" — {}", style.about));
        }
        if style.cut {
            text.push_str(&format!(
                " (cut at {} characters)",
                letronna_core::styles::LIMIT
            ));
        }
        (style.name, text)
    });
    let mut styles = card(v_flex(), cx).p_1().gap_0p5();
    for (at, (value, text)) in std::iter::once(default).chain(own).enumerate() {
        let active = current == value;
        let (chat, shown) = (chat.clone(), shown.clone());
        styles = styles.child(
            h_flex()
                .id(("style", at))
                .cursor_pointer()
                .items_center()
                .gap_2p5()
                .p_2p5()
                .rounded(cx.theme().radius)
                .when(active, |this| this.bg(cx.theme().primary.opacity(0.12)))
                .hover(|s| s.bg(cx.theme().list_hover))
                .child(div().text_sm().child(text))
                .when(active, |this| {
                    this.child(div().flex_1()).child(
                        Icon::new(IconName::Check)
                            .size_4()
                            .text_color(cx.theme().link),
                    )
                })
                .on_click(move |_, _, cx| {
                    chat.update(cx, |this, cx| {
                        this.store.choose_style(&value);
                        this.save();
                        cx.notify();
                    });
                    shown.update(cx, |(_, current), _| current.clone_from(&value));
                }),
        );
    }

    let showing = settings.thinking;
    let show = toggle_row(
        "show-thinking",
        "Show the thinking",
        "Print the model's reasoning as it arrives, not only the answer it settles on.",
        showing,
        chat,
        cx,
        std::rc::Rc::new(move |this: &mut Chat| this.store.settings.thinking = !showing),
    );

    let searching = settings.search;
    let search = toggle_row(
        "web-search",
        "Search the web",
        "Let the gateway look things up for an answer, and cite the pages it read.",
        searching,
        chat,
        cx,
        std::rc::Rc::new(move |this: &mut Chat| this.store.settings.search = !searching),
    );

    let speaking = settings.voice;
    let voice = toggle_row(
        "voice",
        "Read replies aloud",
        "Speak each reply as it streams, and answer a chat app's voice note with one. \
         Paid from your Letronna credit by the character.",
        speaking,
        chat,
        cx,
        std::rc::Rc::new(move |this: &mut Chat| {
            this.store.settings.voice = !speaking;
            this.match_voice();
        }),
    );
    let verifying = settings.verify_edits;
    let verify = toggle_row(
        "verify-edits",
        "Check changes before finishing",
        "After changing files, ask the model once to build or test before it says the work is done.",
        verifying,
        chat,
        cx,
        std::rc::Rc::new(move |this: &mut Chat| this.store.settings.verify_edits = !verifying),
    );

    v_flex()
        .gap_4()
        .child(heading(
            "Thinking",
            "Models that can be told how hard to think will; the rest carry on as they are. \
             The model menu in the chat box, and /effort, change it too.",
            cx,
        ))
        .child(v_flex().gap_1().child(label("Effort", cx)).child(levels))
        .child(v_flex().gap_1().child(label("Style", cx)).child(styles))
        .child(show)
        .child(search)
        .child(voice)
        .child(verify)
        .children(format_row(store, chat, cx))
        .children(lsp_row(store, servers, chat, cx))
}

/// The switch that runs the project's own formatter on each file Letronna
/// writes there, for the project of the session on screen, with what it
/// would use; none for a session with no project folder.
fn format_row(store: &Store, chat: &Entity<Chat>, cx: &App) -> Option<Div> {
    let root = store.conversations.get(store.active)?.workspace.clone()?;
    let on = letronna_core::formatter::on(&root);
    let found: Vec<String> = letronna_core::formatter::found(&root)
        .iter()
        .map(|(formatter, kinds)| format!("{} for {kinds}", formatter.name))
        .collect();
    let name = root.file_name().map_or_else(
        || root.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let here = if found.is_empty() {
        format!(
            "Nothing is set up at the top of {name}; one set up deeper in is used for the files under it."
        )
    } else {
        format!("In {name}: {}.", found.join(", "))
    };
    let row = toggle_row(
        "format-edits",
        "Format edits in this project",
        "Run the formatter this project already uses on each file Letronna writes, never one it \
         would have to fetch. Off for every project until you turn it on.",
        on,
        chat,
        cx,
        std::rc::Rc::new(move |this: &mut Chat| {
            if let Err(error) = letronna_core::formatter::switch(&root, !on) {
                this.error = Some(error);
            }
        }),
    );
    Some(
        v_flex().gap_1().child(row).child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(here),
        ),
    )
}

/// The project Settings looked for language servers in, and what it found
/// there once the look is back.
type Found = (PathBuf, Option<Vec<letronna_core::lsp::Available>>);

/// The switch that has language servers check the edits in the project of
/// the session on screen, with what checks it or what was found for it;
/// none for a session with no project folder.
fn lsp_row(store: &Store, servers: Option<&Found>, chat: &Entity<Chat>, cx: &App) -> Option<Div> {
    let root = store.conversations.get(store.active)?.workspace.clone()?;
    let serving = letronna_core::lsp::serving(&root);
    let on = !serving.is_empty();
    let found = servers
        .filter(|(looked, _)| *looked == root)
        .and_then(|(_, found)| found.clone());
    let name = root.file_name().map_or_else(
        || root.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let here = match &found {
        _ if on => format!("In {name}: checked by {}.", serving.join(", ")),
        None => format!("Looking for language servers for {name}…"),
        Some(found) if found.is_empty() => format!(
            "No language server for {name}'s languages is installed: rust-analyzer, \
             typescript-language-server, pyright, pylsp, gopls or clangd."
        ),
        Some(found) => {
            let named: Vec<String> = (found.iter())
                .map(|server| format!("{} for {}", server.name, server.language))
                .collect();
            format!("In {name}, this starts {}.", named.join(", "))
        }
    };
    let row = toggle_row(
        "lsp-check",
        "Check edits with language servers",
        "Errors an edit brings in are told to the model before its next step. A server runs \
         the project's own code as it checks it, so only turn this on where you would build.",
        on,
        chat,
        cx,
        std::rc::Rc::new(move |this: &mut Chat| {
            let done = match &found {
                _ if on => letronna_core::lsp::turn_off(&root),
                Some(found) if !found.is_empty() => letronna_core::lsp::set_up(&root, found),
                Some(_) => {
                    Err("No language server for this project's languages is installed.".into())
                }
                None => Err("Still looking for this project's language servers.".into()),
            };
            if let Err(error) = done {
                this.error = Some(error);
            }
        }),
    );
    Some(
        v_flex().gap_1().child(row).child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(here),
        ),
    )
}

/// A switch with a name and a line about what it does.
pub(crate) fn toggle_row(
    id: &'static str,
    title: &'static str,
    blurb: &'static str,
    on: bool,
    chat: &Entity<Chat>,
    cx: &App,
    set: std::rc::Rc<dyn Fn(&mut Chat)>,
) -> Div {
    let chat = chat.clone();
    switch_row(id, title, blurb, on, cx, move |cx| {
        let set = set.clone();
        chat.update(cx, |this, cx| {
            set(this);
            this.save();
            cx.notify();
        })
    })
}

/// `toggle_row`'s look, with `turn` doing whatever turning it does.
fn switch_row(
    id: &'static str,
    title: &'static str,
    blurb: &'static str,
    on: bool,
    cx: &App,
    turn: impl Fn(&mut App) + 'static,
) -> Div {
    card(h_flex(), cx)
        .justify_between()
        .items_center()
        .gap_4()
        .child(
            // Shrinks and wraps, so a long line never pushes the switch
            // off the page.
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().child(tr(title)))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(blurb)),
                ),
        )
        .child(
            div().cursor_pointer().child(
                KeyedSwitch::new(id)
                    .checked(on)
                    .on_click(move |_, _, cx| turn(cx)),
            ),
        )
}

/// A setting's row as the phone draws it: on a raised, rounded card of
/// its own, with room around what it holds.
pub(crate) fn card(el: Div, cx: &App) -> Div {
    el.px_4()
        .py_3()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
}

/// What turning a switch does, given whether it is now on.
type Turn = std::rc::Rc<dyn Fn(&bool, &mut Window, &mut App)>;

/// A switch on a settings page that Tab reaches and Space or Enter turns,
/// as they press a button: one stop, as gpui-component's own, a stop of
/// its own since GPUI Kit 0.7, is kept out of the order.
#[derive(IntoElement)]
pub(crate) struct KeyedSwitch {
    id: SharedString,
    checked: bool,
    on_click: Option<Turn>,
}

impl KeyedSwitch {
    pub(crate) fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            checked: false,
            on_click: None,
        }
    }

    pub(crate) fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// What turning it does, given whether it is now on.
    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(std::rc::Rc::new(handler));
        self
    }
}

impl RenderOnce for KeyedSwitch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state(
                SharedString::from(format!("{}-focus", self.id)),
                cx,
                |_, cx| cx.focus_handle(),
            )
            .read(cx)
            .clone();
        let shown = SharedString::from(format!("{}-shown", self.id));
        let (checked, turn) = (self.checked, self.on_click);
        let mut switch = gpui_component::switch::Switch::new(self.id.clone())
            .checked(checked)
            .tab_stop(false);
        if let Some(turn) = turn.clone() {
            switch = switch.on_click(move |on, window, cx| turn(on, window, cx));
        }
        // Ringed as the Capabilities page's switches are, the edge always
        // there so the ring the keys bring moves nothing.
        let row = div().id(self.id).track_focus(&focus.clone().tab_stop(true));
        super::shown_on_focus(row, shown, &focus, window, cx)
            .flex_shrink_0()
            .p_0p5()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().transparent)
            .focus(|s| s.border_color(cx.theme().ring))
            // A click stays the switch's own, turning it as it is pressed
            // and leaving the keys where they were, as a button's does:
            // stopped on the way in, before the switch inside takes them.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .when_some(turn, |this, turn| {
                this.on_click(move |event, window, cx| {
                    if event.is_keyboard() {
                        turn(&!checked, window, cx)
                    }
                })
            })
            .child(switch)
    }
}

/// One gateway as the settings list shows it.
pub(crate) struct GatewayRow {
    name: &'static str,
    /// What it is, or for one of the user's own, where it is.
    blurb: String,
    status: String,
    good: bool,
    /// The row's button: "Add key", "Add URL", "Edit", "Sign in", "Sign
    /// out", or none.
    action: Option<&'static str>,
    pub(crate) set_up: bool,
    /// Plan and usage, as `router::usage` reads them; empty when unknown.
    usage: String,
    /// Signed in to in the browser, not with a key.
    browser: bool,
    caveat: Option<&'static str>,
    /// Its browser sign-in is waiting now.
    waiting: bool,
    /// An account beyond its provider's first: shown by its label, under
    /// its provider.
    further: Option<String>,
    /// Each window of its plan, as last known.
    windows: Vec<letronna_core::providers::usage::Window>,
    /// The provider, when this is its last account and another can be
    /// added beneath it, with the field its name is typed in.
    more: Option<(&'static str, Entity<InputState>)>,
    /// Another account of its provider is reached for before it.
    behind: bool,
    /// What it takes, in a word or two, for its tile: "API key", "Plan ·
    /// sign in".
    tag: &'static str,
    /// It can be used now: always, but for one a plugin offers, while that
    /// plugin is off.
    offered: bool,
}

impl Chat {
    /// Every gateway with where it stands now, taken before the dialog is
    /// built so the dialog never has to read this entity.
    pub(crate) fn gateway_rows(&self) -> Vec<GatewayRow> {
        gateways()
            .iter()
            .map(|g| {
                let count = self.models.iter().filter(|(n, _)| n == g.name).count();
                let (status, good, set_up) = status(
                    g.name,
                    &self.keys,
                    &self.store.settings.custom_endpoint,
                    count,
                );
                let provider = letronna_core::providers::find(g.name);
                let browser = matches!(
                    provider.map(|p| p.auth()),
                    Some(letronna_core::providers::AuthKind::OAuth(_))
                );
                let action = match g.name {
                    _ if (browser || g.name == LETRONNA) && !set_up => Some("Sign in"),
                    _ if browser || g.name == LETRONNA => Some("Sign out"),
                    _ if provider.map(|p| p.auth())
                        == Some(letronna_core::providers::AuthKind::None) =>
                    {
                        None
                    }
                    "Custom" if !set_up => Some("Add URL"),
                    _ if !set_up => Some("Add key"),
                    _ => Some("Edit"),
                };
                let status = if self.loading_models && set_up {
                    "Checking…".into()
                } else {
                    status
                };
                use letronna_core::providers::accounts;
                let further = accounts::get(g.name);
                let provider_name = accounts::provider_of(g.name).unwrap_or(g.name);
                let order = match accounts::takes_more(provider_name) {
                    true => accounts::of(provider_name),
                    false => Vec::new(),
                };
                let first_set_up = order.first().is_some_and(|first| {
                    letronna_core::gateway::status(
                        first,
                        &self.keys,
                        &self.store.settings.custom_endpoint,
                        0,
                    )
                    .2
                });
                let usage = letronna_core::providers::usage::get(g.name).filter(|_| set_up);
                GatewayRow {
                    name: g.name,
                    blurb: match (&further, is_own(g.name)) {
                        (Some(_), _) => format!("Another {provider_name} account"),
                        (None, true) => base_url(g.name, ""),
                        (None, false) => g.blurb.to_owned(),
                    },
                    status,
                    good,
                    action,
                    set_up,
                    usage: match (&usage, set_up) {
                        // The windows have bars of their own; the plan stays.
                        (Some(known), true) if !known.windows.is_empty() => (known.plan.clone())
                            .or_else(|| {
                                letronna_core::providers::auth::tokens(g.name)
                                    .map(|t| t.plan)
                                    .filter(|p| !p.is_empty())
                            })
                            .map(|p| letronna_core::providers::usage::capitalised(&p))
                            .unwrap_or_default(),
                        (_, true) => letronna_core::providers::router::usage(g.name),
                        _ => String::new(),
                    },
                    browser,
                    caveat: provider.and_then(|p| p.caveat()),
                    waiting: self
                        .provider_sign_in
                        .as_ref()
                        .is_some_and(|f| f.name == g.name),
                    further: further.map(|a| a.label),
                    windows: usage.map(|u| u.windows).unwrap_or_default(),
                    more: (first_set_up && order.last() == Some(&g.name))
                        .then(|| (provider_name, self.gateway_name.clone())),
                    behind: order.len() > 1 && order.first() != Some(&g.name),
                    tag: {
                        use letronna_core::providers::{AuthKind, Tier};
                        let plan = provider.is_some_and(|p| p.info().tier == Tier::Subscription);
                        match provider.map(|p| p.auth()) {
                            Some(AuthKind::OAuth(_)) => "Plan · sign in",
                            Some(AuthKind::Account) => "Hosted · sign in",
                            Some(AuthKind::None) if g.name == letronna_core::on_device::NAME => {
                                "Models downloaded here"
                            }
                            Some(AuthKind::None) => "Runs on this computer",
                            Some(AuthKind::Url) | None => "Your server",
                            Some(AuthKind::ApiKey) if plan => "Plan · API key",
                            Some(AuthKind::ApiKey) => "API key",
                        }
                    },
                    offered: letronna_core::providers::offered(g.name),
                }
            })
            .collect()
    }

    /// The gateways that take a key or a URL, for the setup page's "Use my
    /// own key" step: Letronna is the Sign in step there, and Ollama the
    /// Local model one, so neither belongs in this list too.
    pub(crate) fn key_gateway_rows(&self) -> Vec<GatewayRow> {
        self.gateway_rows()
            .into_iter()
            .filter(|row| row.name != LETRONNA && row.name != "Ollama" && !row.browser)
            .collect()
    }
}

/// One search service as the settings list shows it.
pub(crate) struct SearchRow {
    name: &'static str,
    blurb: &'static str,
    status: &'static str,
    good: bool,
    set_up: bool,
    self_hosted: bool,
    /// Needs nothing set up, so it has no key or address to edit; its
    /// switch is below the list.
    keyless: bool,
    /// Chosen by name, so it is the only one asked.
    chosen: bool,
}

/// Searching through the Letronna account, as the first row of the search
/// list shows it.
pub(crate) struct AccountSearch {
    status: &'static str,
    blurb: &'static str,
    /// Searches go through the account now.
    good: bool,
    signed_in: bool,
    /// A service is chosen, which is then the only one asked.
    chosen: bool,
    /// The last check with the API found no credit to pay for a search.
    broke: bool,
}

impl Chat {
    /// Where searching through the Letronna account stands now.
    pub(crate) fn account_search(&self) -> AccountSearch {
        let chosen = !letronna_core::search::choice().service.is_empty();
        let Some(account) = &self.account else {
            return AccountSearch {
                status: "Signed out",
                blurb: "Sign in to search through your Letronna account, paid by the search from its credit.",
                good: false,
                signed_in: false,
                chosen,
                broke: false,
            };
        };
        // An account never checked with the API has no plan yet, and its
        // credit is not known.
        let credit = account
            .team
            .as_ref()
            .map_or(account.credits, |team| team.credits);
        let broke = !account.plan.is_empty() && credit <= 0;
        let (status, blurb) = match (chosen, broke) {
            (true, _) => (
                "Not in use",
                "Through your account, paid by the search from its credit. The service you chose is used instead.",
            ),
            (false, true) => (
                "No credit",
                "Through your account, paid by the search. Add credit to use it; DuckDuckGo answers until then.",
            ),
            (false, false) => (
                "In use",
                "Through your account, paid by the search from its credit, with DuckDuckGo behind it.",
            ),
        };
        AccountSearch {
            status,
            blurb,
            good: !chosen && !broke,
            signed_in: true,
            chosen,
            broke,
        }
    }

    /// Every search service with where it stands now.
    pub(crate) fn search_rows(&self) -> Vec<SearchRow> {
        let choice = letronna_core::search::choice();
        letronna_core::search::SERVICES
            .iter()
            .map(|s| {
                let (status, good, set_up) =
                    letronna_core::search::status(s.name, &choice, &self.keys);
                SearchRow {
                    name: s.name,
                    blurb: s.blurb,
                    status,
                    good,
                    set_up,
                    self_hosted: s.self_hosted(),
                    keyless: s.keyless,
                    chosen: choice.service == s.name,
                }
            })
            .collect()
    }
}

/// The Letronna row at the head of the search list: where searching through
/// the account stands, and what would change it.
fn account_search_row(row: AccountSearch, chat: &Entity<Chat>, cx: &App) -> Div {
    let dot = if row.good {
        cx.theme().green
    } else {
        cx.theme().muted_foreground.opacity(0.5)
    };
    let chat = chat.clone();
    let action = match (row.signed_in, row.chosen, row.broke) {
        (false, _, _) => Some(
            Button::new("search-account")
                .small()
                .primary()
                .label(tr("Sign in"))
                .on_click(move |_, window, cx| {
                    chat.update(cx, |this, cx| this.open_account(window, cx))
                }),
        ),
        (true, true, _) => Some(
            Button::new("search-account")
                .small()
                .plain(cx)
                .label(tr("Use"))
                .on_click(move |_, _, cx| {
                    chat.update(cx, |this, cx| this.use_search_alone("", false, cx))
                }),
        ),
        (true, false, true) => Some(
            Button::new("search-account")
                .small()
                .plain(cx)
                .label(tr("Add credit"))
                .on_click(|_, _, cx| cx.open_url(&letronna_core::auth::credit_checkout())),
        ),
        (true, false, false) => None,
    };
    h_flex()
        .px_4()
        .py_3()
        .gap_4()
        .items_center()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_family(HEADING_FONT)
                        .font_weight(FontWeight::MEDIUM)
                        .child(letronna_core::BRAND),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(row.blurb),
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_shrink_0()
                .child(div().size(px(7.)).rounded_full().bg(dot))
                .child(
                    div()
                        .text_xs()
                        .text_color(if row.good {
                            cx.theme().foreground
                        } else {
                            cx.theme().muted_foreground
                        })
                        .child(row.status),
                ),
        )
        .child(div().w(px(96.)).flex().justify_end().children(action))
}

#[allow(clippy::too_many_arguments)]
fn search_page(
    account: AccountSearch,
    rows: Vec<SearchRow>,
    keyless_search: bool,
    letronna_search: &'static str,
    pick: &Entity<String>,
    endpoint: &Entity<InputState>,
    key: &Entity<InputState>,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    let open = pick.read(cx).clone();
    // DuckDuckGo, in use with no service chosen, then answers only when the
    // account's search cannot.
    let behind_account = account.signed_in && !account.chosen;
    let back_to = match account.signed_in {
        true => "With Letronna",
        false => "With gateway",
    };
    let mut list = v_flex()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
        .child(account_search_row(account, chat, cx));
    for (i, row) in rows.into_iter().enumerate() {
        let name = row.name;
        let status = match (row.keyless && behind_account, row.status) {
            (true, "In use") => "If Letronna cannot",
            (_, status) => status,
        };
        let editing = open.strip_prefix("search:") == Some(name);
        let dot = if row.good {
            cx.theme().green
        } else {
            cx.theme().muted_foreground.opacity(0.5)
        };
        let action = match (row.set_up, row.self_hosted) {
            (true, _) => "Edit",
            (false, true) => "Add address",
            (false, false) => "Add key",
        };
        let button = {
            let chat = chat.clone();
            Button::new(("search-action", i))
                .small()
                .when(!row.set_up, |b| b.primary())
                .when(row.set_up, |b| b.plain(cx))
                .label(tr(if editing { "Close" } else { action }))
                .on_click(move |_, window, cx| {
                    chat.update(cx, |this, cx| this.select_search(name, window, cx))
                })
        };
        // DuckDuckGo has nothing to edit; it can be used alone, which keeps
        // every search off the gateway's paid search, or go back behind it.
        let alone = {
            let (chat, chosen) = (chat.clone(), row.chosen);
            Button::new(("search-alone", i))
                .small()
                .plain(cx)
                .label(if chosen { back_to } else { "Use alone" })
                .on_click(move |_, _, cx| {
                    chat.update(cx, |this, cx| this.use_search_alone(name, !chosen, cx))
                })
        };
        let head = h_flex()
            .px_4()
            .py_3()
            .gap_4()
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_family(HEADING_FONT)
                            .font_weight(FontWeight::MEDIUM)
                            .child(name),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(row.blurb),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_shrink_0()
                    .child(div().size(px(7.)).rounded_full().bg(dot))
                    .child(
                        div()
                            .text_xs()
                            .text_color(if row.good {
                                cx.theme().foreground
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(status),
                    ),
            )
            .child(
                div()
                    .w(px(96.))
                    .flex()
                    .justify_end()
                    .when(!row.keyless, |d| d.child(button))
                    .when(row.keyless, |d| d.child(alone)),
            );
        let mut item = v_flex()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(head);
        if editing {
            let (save, remove, reset) = (chat.clone(), chat.clone(), chat.clone());
            // A service's address starts as its official one; SearXNG has
            // none to go back to.
            let address = match row.self_hosted {
                true => v_flex()
                    .gap_1()
                    .child(label("Address, like http://mac-mini:8888", cx))
                    .child(Input::new(endpoint)),
                false => v_flex().gap_1().child(label("Address", cx)).child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().child(Input::new(endpoint)))
                        .child(
                            Button::new("search-reset")
                                .plain(cx)
                                .small()
                                .label(tr("Reset"))
                                .on_click(move |_, window, cx| {
                                    reset.update(cx, |this, cx| {
                                        this.reset_search_address(window, cx)
                                    })
                                }),
                        ),
                ),
            };
            item = item.child(
                v_flex()
                    .px_4()
                    .pb_4()
                    .gap_3()
                    .when(!row.self_hosted, |d| {
                        d.child(
                            v_flex()
                                .gap_1()
                                .child(label("API key", cx))
                                .child(Input::new(key)),
                        )
                    })
                    .child(address)
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .when(row.set_up, |d| {
                                d.child(
                                    Button::new("search-remove")
                                        .plain(cx)
                                        .small()
                                        .label(tr("Remove"))
                                        .on_click(move |_, _, cx| {
                                            remove
                                                .update(cx, |this, cx| this.remove_search(name, cx))
                                        }),
                                )
                            })
                            .child(
                                Button::new("search-save")
                                    .primary()
                                    .small()
                                    .label(tr("Save and use"))
                                    .on_click(move |_, _, cx| {
                                        save.update(cx, |this, cx| this.save_search(cx))
                                    }),
                            ),
                    ),
            );
        }
        list = list.child(item);
    }
    v_flex()
        .gap_5()
        .child(heading(
            "Search",
            "Where the agent searches the web, asking you before each search. Signed in, it searches through your Letronna account, paid by the search from its credit, with DuckDuckGo when that cannot answer; signed out, through the gateway where it sells search. A service of your own saved below is used instead, at its official address unless you give another, and DuckDuckGo's Use alone keeps every search off what is paid. Keys stay on this machine; the Web toggle is the gateway's own search inside a reply, where it has one.",
            cx,
        ))
        .child(list)
        .child(letronna_search_choice(letronna_search, chat, cx))
        .child(toggle_row(
            "keyless-search",
            "Search with DuckDuckGo when no search key is set",
            "DuckDuckGo has no official search API. Turned off, the agent searches only with \
             a service set up above, or through the gateway where it sells search.",
            keyless_search,
            chat,
            cx,
            std::rc::Rc::new(move |this: &mut Chat| {
                this.store.settings.keyless_search = !keyless_search
            }),
        ))
}

/// Which of Letronna's own searches a search through the account asks for:
/// its free search first, either alone, or the paid one.
fn letronna_search_choice(now: &'static str, chat: &Entity<Chat>, cx: &App) -> Div {
    const OFFERED: [(&str, &str, &str); 3] = [
        (
            "auto",
            "Auto",
            "Letronna's free search first, and the paid one, from your credit, when it finds nothing.",
        ),
        (
            "free",
            "Free",
            "Letronna's free search alone: no credit is used. It can find less, or nothing while it is busy.",
        ),
        (
            "paid",
            "Paid",
            "The paid search alone, by the search from your credit: the steadiest results.",
        ),
    ];
    let chat = chat.clone();
    let choice = RadioGroup::vertical("letronna-search")
        .selected_index(OFFERED.iter().position(|(name, _, _)| *name == now))
        .children(OFFERED.map(|(name, title, about)| {
            Radio::new(name).small().label(title).child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(about),
            )
        }))
        .on_click(move |at, _, cx| {
            chat.update(cx, |this, cx| {
                this.store.settings.letronna_search = OFFERED[*at].0.to_owned();
                this.save();
                cx.notify();
            })
        });
    v_flex()
        .gap_2()
        .child(label("Letronna's search", cx))
        .child(choice)
}

/// The row of the shared fields that Jev's address and key open in.
const JEV_ROW: &str = "jev";

/// What Settings › Search says of Jev: where it is asked, how the last
/// search was ranked, and what a check found.
pub(crate) struct JevLines {
    place: String,
    last: String,
    /// Jev ranked the last search.
    good: bool,
    /// What the last check found, and whether Jev answered.
    checked: Option<(String, bool)>,
    checking: bool,
}

/// How find_tools ranks the tools a request leaves out, by `mode`, how the
/// last search was ranked with a check of Jev, and Jev's row, saying where
/// it is asked, with its key and address in the shared fields when open.
fn tool_search_section(
    mode: &str,
    jev: JevLines,
    pick: &Entity<String>,
    endpoint: &Entity<InputState>,
    key: &Entity<InputState>,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    let choices = [
        (
            "auto",
            "Automatic",
            "Jev ranks them while the chat is on a hosted model; for a model on this computer, they are ranked here by their words.",
        ),
        (
            "jev",
            "Always Jev",
            "Jev ranks every search, a model on this computer included.",
        ),
        (
            "names",
            "Words only",
            "Ranked here by their names and descriptions; nothing is sent.",
        ),
    ];
    let mode = match mode {
        "jev" | "names" => mode,
        _ => "auto",
    };
    let mut ways = card(v_flex(), cx).p_1().gap_0p5();
    for (at, (value, title, text)) in choices.into_iter().enumerate() {
        let active = mode == value;
        let chat = chat.clone();
        ways = ways.child(
            h_flex()
                .id(("tool-search", at))
                .cursor_pointer()
                .items_center()
                .gap_2p5()
                .p_2p5()
                .rounded(cx.theme().radius)
                .when(active, |this| this.bg(cx.theme().primary.opacity(0.12)))
                .hover(|s| s.bg(cx.theme().list_hover))
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(text),
                        ),
                )
                .when(active, |this| {
                    this.child(div().flex_1()).child(
                        Icon::new(IconName::Check)
                            .size_4()
                            .text_color(cx.theme().link),
                    )
                })
                .on_click(move |_, _, cx| {
                    chat.update(cx, |this, cx| {
                        this.store.settings.tool_search = value.to_owned();
                        this.save();
                        cx.notify();
                    })
                }),
        );
    }
    let dot = |good: bool| {
        div().size(px(7.)).rounded_full().bg(if good {
            cx.theme().green
        } else {
            cx.theme().muted_foreground.opacity(0.5)
        })
    };
    let check = chat.clone();
    let last = h_flex()
        .gap_2()
        .items_center()
        .child(dot(jev.good))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(jev.last),
        )
        .child(
            Button::new("jev-check")
                .small()
                .plain(cx)
                .loading(jev.checking)
                .disabled(jev.checking)
                .label(if jev.checking {
                    "Checking"
                } else {
                    "Check Jev"
                })
                .on_click(move |_, _, cx| check.update(cx, |this, cx| this.check_jev(cx))),
        );
    let checked = jev.checked.map(|(said, good)| {
        h_flex().gap_2().items_center().child(dot(good)).child(
            div()
                .text_xs()
                .text_color(if good {
                    cx.theme().foreground
                } else {
                    cx.theme().muted_foreground
                })
                .child(said),
        )
    });
    let status = jev.place;
    let editing = pick.read(cx).as_str() == JEV_ROW;
    let open = chat.clone();
    let head = h_flex()
        .px_4()
        .py_3()
        .gap_4()
        .items_center()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_family(HEADING_FONT)
                        .font_weight(FontWeight::MEDIUM)
                        .child("Jev"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(status),
                ),
        )
        .child(
            Button::new("jev-edit")
                .small()
                .plain(cx)
                .label(if editing { "Close" } else { "Edit" })
                .on_click(move |_, window, cx| {
                    open.update(cx, |this, cx| this.select_jev(window, cx))
                }),
        );
    let mut row = v_flex()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
        .child(head);
    if editing {
        let (save, remove) = (chat.clone(), chat.clone());
        row = row.child(
            v_flex()
                .px_4()
                .pb_4()
                .gap_3()
                .child(
                    v_flex()
                        .gap_1()
                        .child(label("API key, blank for your Letronna account", cx))
                        .child(Input::new(key)),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(label(
                            "Address, blank for your Letronna account or, with a key, TypeSafe",
                            cx,
                        ))
                        .child(Input::new(endpoint)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("jev-remove")
                                .plain(cx)
                                .small()
                                .label(tr("Remove"))
                                .on_click(move |_, _, cx| {
                                    remove.update(cx, |this, cx| this.remove_jev(cx))
                                }),
                        )
                        .child(
                            Button::new("jev-save")
                                .primary()
                                .small()
                                .label(tr("Save"))
                                .on_click(move |_, _, cx| {
                                    save.update(cx, |this, cx| this.save_jev(cx))
                                }),
                        ),
                ),
        );
    }
    v_flex()
        .gap_3()
        .child(heading(
            "Finding tools",
            "A request can leave tools out -- the less used ones, an MCP server's when there are many -- and find_tools looks them up. Jev, a small decision model, ranks them by what they do; without it they are ranked here by their words, and the model can still pick one by what it does. Jev is sent the search's words and the tools' names and descriptions, nothing of the chat.",
            cx,
        ))
        .child(ways)
        .child(v_flex().gap_1p5().child(last).children(checked))
        .child(row)
}

fn shortcuts_page(hotkey: &Entity<InputState>, chat: &Entity<Chat>, cx: &App) -> Div {
    let save = chat.clone();
    v_flex()
        .gap_5()
        .child(heading(
            "Quick Entry",
            "Ctrl+Shift+Space by default. Press it from anywhere to pop a small bar over \
             whatever you are doing, even with Letronna in the tray.",
            cx,
        ))
        .child(
            v_flex()
                .gap_1()
                .child(label("Shortcut", cx))
                .child(Input::new(hotkey)),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(
                    "Modifiers first, then a key, joined with +: \"ctrl+shift+space\". \
                     Wayland lets nothing grab a global key at all; the tray's Quick entry \
                     item works there instead.",
                ),
        )
        .child(
            h_flex().justify_end().child(
                Button::new("save-hotkey")
                    .primary()
                    .small()
                    .label(tr("Save shortcut"))
                    .on_click(move |_, _, cx| save.update(cx, |this, cx| this.apply_hotkey(cx))),
            ),
        )
}

/// The gateway rows alone, each open to set up or close on click: the
/// Gateways settings page around it, and the setup page's "Use my own key"
/// step, which shows the same rows filtered to the ones that take a key.
pub(crate) fn gateway_list(
    rows: Vec<GatewayRow>,
    pick: &Entity<String>,
    endpoint: &Entity<InputState>,
    key: &Entity<InputState>,
    page: &Entity<&'static str>,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    let open = pick.read(cx).clone();
    let mut list = v_flex()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius);
    for (i, row) in rows.into_iter().enumerate() {
        let name = row.name;
        let editing = open == name;
        let (more, behind, windows) = (row.more.clone(), row.behind, row.windows.clone());
        let further = row.further.is_some();
        let dot = if row.good {
            cx.theme().green
        } else {
            cx.theme().muted_foreground.opacity(0.5)
        };
        let button = row.action.map(|action| {
            let chat = chat.clone();
            let page = page.clone();
            Button::new(("gw-action", i))
                .small()
                .when(!row.set_up, |b| b.primary())
                .when(row.set_up, |b| b.plain(cx))
                .label(tr(if editing { "Close" } else { action }))
                .on_click(move |_, window, cx| match (action, name) {
                    ("Sign in", LETRONNA) => {
                        chat.update(cx, |this, cx| this.sign_in(cx));
                        page.update(cx, |p, cx| {
                            *p = "Account";
                            cx.notify();
                        });
                    }
                    ("Sign out", LETRONNA) => chat.update(cx, |this, cx| this.sign_out(cx)),
                    ("Sign out", _) => {
                        chat.update(cx, |this, cx| this.provider_sign_out(name, window, cx))
                    }
                    _ => chat.update(cx, |this, cx| this.select_gateway(name, window, cx)),
                })
        });
        // Another account of the provider above sits under it, by its label.
        let shown: SharedString = row
            .further
            .clone()
            .unwrap_or_else(|| name.to_owned())
            .into();
        let first = behind.then(|| {
            let chat = chat.clone();
            Button::new(("gw-first", i))
                .plain(cx)
                .xsmall()
                .icon(Icon::new(IconName::ChevronUp))
                .tooltip("Reach for this account earlier")
                .on_click(move |_, window, cx| {
                    chat.update(cx, |this, cx| this.move_account(name, window, cx))
                })
        });
        let head = h_flex()
            .px_4()
            .when(further, |d| d.pl_10())
            .py_3()
            .gap_4()
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_family(HEADING_FONT)
                            .font_weight(FontWeight::MEDIUM)
                            .child(shown),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(row.blurb),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_shrink_0()
                    .child(div().size(px(7.)).rounded_full().bg(dot))
                    .child(
                        v_flex()
                            .items_end()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(if row.good {
                                        cx.theme().foreground
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(row.status),
                            )
                            .when(!row.usage.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(row.usage),
                                )
                            }),
                    ),
            )
            .children(first)
            .child(div().w(px(84.)).flex().justify_end().children(button));
        let mut item = v_flex()
            .when(i > 0 && !further, |d| {
                d.border_t_1().border_color(cx.theme().border)
            })
            .child(head);
        // Under the name, as far in as it is.
        let under = || {
            div()
                .pl(if further { px(40.) } else { px(16.) })
                .pr_4()
                .pb_4()
        };
        if row.set_up && !windows.is_empty() {
            item = item.child(under().child(usage_bars(&windows, cx)));
        }
        if editing && row.browser {
            item = item.child(under().child(browser_sign_in(
                name,
                row.caveat,
                row.waiting,
                further,
                None,
                key,
                chat,
                cx,
            )));
        } else if editing {
            item = item.child(under().child(key_form(
                name,
                row.set_up || further,
                None,
                endpoint,
                key,
                chat,
                cx,
            )));
        }
        list = list.child(item);
        if let Some((provider, label)) = more {
            list = list.child(add_account_row(provider, &label, &open, chat, cx));
        }
    }
    list
}

/// A keyed gateway's open row: its address where it takes one, its key, and
/// Save, with Remove once there is something to remove.
fn key_form(
    name: &'static str,
    removable: bool,
    first: Option<Button>,
    endpoint: &Entity<InputState>,
    key: &Entity<InputState>,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    {
        {
            let custom = gateway(name).base.is_empty();
            let needs_key = gateway(name).needs_key;
            let save = chat.clone();
            let remove = chat.clone();
            v_flex()
                .gap_3()
                .when(custom, |d| {
                    d.child(
                        v_flex()
                            .gap_1()
                            .child(label("Base URL", cx))
                            .child(Input::new(endpoint)),
                    )
                })
                .child(
                    v_flex()
                        .gap_1()
                        .child(label(
                            if needs_key {
                                "API key"
                            } else {
                                "API key (optional)"
                            },
                            cx,
                        ))
                        .child(Input::new(key).mask_toggle()),
                )
                .child(
                    action_row(first)
                        .when(removable, |d| {
                            d.child(
                                Button::new("gw-remove")
                                    .plain(cx)
                                    .small()
                                    .label(tr("Remove"))
                                    .on_click(move |_, window, cx| {
                                        remove.update(cx, |this, cx| {
                                            this.remove_gateway(name, window, cx)
                                        })
                                    }),
                            )
                        })
                        .child(
                            Button::new("gw-save")
                                .primary()
                                .small()
                                .label(tr("Save"))
                                .on_click(move |_, window, cx| {
                                    save.update(cx, |this, cx| this.save_gateway(window, cx))
                                }),
                        ),
                )
        }
    }
}

/// A row of buttons, `first` on its left and the rest, added after, on its
/// right.
fn action_row(first: Option<Button>) -> Div {
    h_flex()
        .gap_2()
        .items_center()
        .children(first)
        .child(div().flex_1())
}

/// Where an account's own name starts in its row: past the row's edge, its
/// dot and the gap after it; further in for another account of a provider.
fn name_inset(further: bool) -> Pixels {
    match further {
        true => px(59.),
        false => px(35.),
    }
}

/// Under a provider's last account: "Add another ChatGPT account", which
/// opens to a name for it, such as Work, before its key or sign-in.
fn add_account_row(
    provider: &'static str,
    name: &Entity<InputState>,
    open: &str,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    let editing = open == format!("{ADD_ACCOUNT}{provider}");
    let (toggle, add) = (chat.clone(), chat.clone());
    // The button's own padding brings its words in line with the names.
    let head = h_flex().pl(name_inset(true) - px(4.)).pr_4().pb_3().child(
        Button::new(("gw-more", provider_id(provider)))
            .plain(cx)
            .xsmall()
            .text_color(cx.theme().link)
            .label(if editing {
                "Cancel".to_owned()
            } else {
                format!("Add another {provider} account")
            })
            .on_click(move |_, window, cx| {
                toggle.update(cx, |this, cx| this.open_add_account(provider, window, cx))
            }),
    );
    if !editing {
        return v_flex().child(head);
    }
    let plan = letronna_core::providers::find(provider)
        .is_some_and(|p| p.info().tier == letronna_core::providers::Tier::Subscription);
    v_flex().child(head).child(
        v_flex()
            .pl(name_inset(true))
            .pr_4()
            .pb_4()
            .gap_3()
            .child(
                v_flex()
                    .gap_1()
                    .child(label("A name for it, such as Work", cx))
                    .child(Input::new(name)),
            )
            .when(plan, |d| {
                d.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(Icon::new(IconName::Info).size_3p5().flex_shrink_0())
                        // Wraps, so a narrow window keeps all of it.
                        .child(div().flex_1().min_w_0().child(
                            "When one account reaches its limit, the next one takes over. \
                             Using more accounts to get past a plan's limits may be against \
                             the provider's terms.",
                        )),
                )
            })
            .child(
                h_flex().justify_end().child(
                    Button::new("gw-add-account")
                        .primary()
                        .small()
                        .label(tr("Continue"))
                        .on_click(move |_, window, cx| {
                            add.update(cx, |this, cx| this.add_account(provider, window, cx))
                        }),
                ),
            ),
    )
}

/// A provider's place in the list, for an element id.
fn provider_id(provider: &str) -> usize {
    letronna_core::providers::all()
        .iter()
        .position(|p| p.info().name == provider)
        .unwrap_or(0)
}

/// How much of each window of an account's plan is left: a thin bar each
/// that shrinks as the plan is used, as the "left" beside it says, green
/// with room, amber with a fifth or less left, and when it starts again.
pub(super) fn usage_bars(windows: &[letronna_core::providers::usage::Window], cx: &App) -> Div {
    let now = letronna_core::chat::now();
    let mut bars = v_flex().gap_2();
    for window in windows.iter().take(4) {
        let left = (window.left_percent() / 100.0).clamp(0.0, 1.0) as f32;
        let full = window.full(now);
        let colour = match left {
            _ if full => cx.theme().danger,
            l if l <= 0.2 => cx.theme().warning,
            _ => cx.theme().green,
        };
        let when = match window.resets_at.filter(|&at| at > now) {
            Some(at) if full => format!("back at {}", letronna_core::failure::clock(at)),
            Some(at) => format!(
                "resets in {}",
                letronna_core::providers::usage::until(at - now)
            ),
            None => String::new(),
        };
        let said = match full {
            true => "Limit reached".to_owned(),
            false => format!("{:.0}% left", window.left_percent()),
        };
        bars = bars.child(
            h_flex()
                .gap_3()
                .items_center()
                .text_xs()
                .child(
                    div()
                        .w(px(96.))
                        .flex_shrink_0()
                        .text_color(cx.theme().muted_foreground)
                        .child(window.label.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(4.))
                        .rounded_full()
                        .bg(cx.theme().muted)
                        .child(div().h_full().rounded_full().bg(colour).w(relative(left))),
                )
                .child(
                    h_flex()
                        .w(px(184.))
                        .flex_shrink_0()
                        .justify_end()
                        .gap_1()
                        .child(
                            div()
                                .text_color(if full {
                                    cx.theme().danger
                                } else {
                                    cx.theme().foreground
                                })
                                .child(said),
                        )
                        .when(!when.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("· {when}")),
                            )
                        }),
                ),
        );
    }
    bars
}

/// A browser sign-in's open row: what to know first and the button, or,
/// while the browser has it, a field for the address it ended on.
#[allow(clippy::too_many_arguments)]
fn browser_sign_in(
    name: &'static str,
    caveat: Option<&'static str>,
    waiting: bool,
    further: bool,
    first: Option<Button>,
    key: &Entity<InputState>,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    let (go, paste, cancel) = (chat.clone(), chat.clone(), chat.clone());
    let remove = chat.clone();
    let body = v_flex().gap_3().children(caveat.map(|caveat| {
        // Wraps: a caveat runs longer than the box is wide.
        h_flex()
            .w_full()
            .gap_2()
            .items_start()
            .text_xs()
            .child(
                Icon::new(IconName::Info)
                    .size_3p5()
                    .mt(px(1.))
                    .flex_shrink_0()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(div().flex_1().min_w_0().child(caveat))
    }));
    if !waiting {
        return body.child(
            action_row(first)
                // A further account that is not wanted after all goes again.
                .when(further, |d| {
                    d.child(
                        Button::new("gw-remove-account")
                            .plain(cx)
                            .small()
                            .label(tr("Remove account"))
                            .on_click(move |_, window, cx| {
                                remove.update(cx, |this, cx| this.remove_gateway(name, window, cx))
                            }),
                    )
                })
                .child(
                    Button::new("gw-browser")
                        .primary()
                        .small()
                        .label(tr("Sign in with browser"))
                        .on_click(move |_, window, cx| {
                            go.update(cx, |this, cx| this.provider_sign_in(name, window, cx))
                        }),
                ),
        );
    }
    body.child(
        h_flex()
            .gap_2()
            .items_center()
            .child(
                crate::ui::busy::Spinner::new()
                    .small()
                    .color(cx.theme().primary),
            )
            .child(div().text_sm().child(tr("Waiting for the browser."))),
    )
    .child(
        v_flex()
            .gap_1()
            .child(label(
                "Browser could not reach Letronna? Paste the address it ended on",
                cx,
            ))
            .child(Input::new(key)),
    )
    .child(
        h_flex()
            .gap_2()
            .justify_end()
            .child(
                Button::new("gw-cancel")
                    .plain(cx)
                    .small()
                    .label(tr("Cancel"))
                    .on_click(move |_, _, cx| {
                        cancel.update(cx, |this, _| {
                            if let Some(flow) = &this.provider_sign_in {
                                flow.cancel();
                            }
                        })
                    }),
            )
            .child(
                Button::new("gw-paste")
                    .primary()
                    .small()
                    .label(tr("Use address"))
                    .on_click(move |_, _, cx| paste.update(cx, |this, cx| this.provider_paste(cx))),
            ),
    )
}

/// The tiers in the order the router reaches for accounts when one is rate
/// limited or out of quota, each movable up or down.
fn tier_order(
    order: Vec<letronna_core::providers::Tier>,
    switch_accounts: bool,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    use letronna_core::providers::Tier;
    let last = order.len().saturating_sub(1);
    let section = v_flex()
        .gap_2()
        .child(heading(
            "When one runs out",
            "A rate-limited or exhausted account hands the request to the next one with the same model, in this order.",
            cx,
        ))
        .child(toggle_row(
            "switch-accounts",
            "Go on with my next account of the same provider first",
            "When one of your ChatGPT, Claude or other accounts reaches its limit, your next account of that provider takes over, in the order on the Accounts list, until the first one resets. Some providers' terms do not allow using more accounts to get past a plan's limits.",
            switch_accounts,
            chat,
            cx,
            std::rc::Rc::new(move |this: &mut Chat| {
                this.store.settings.switch_accounts = !switch_accounts
            }),
        ));
    let mut list = v_flex()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius);
    for (i, tier) in order.into_iter().enumerate() {
        let title = match tier {
            Tier::Subscription => "Plans",
            Tier::ApiKey => "API keys",
            Tier::Credit => "Letronna credit",
            Tier::Free => "Free and local",
        };
        let names: Vec<&str> = letronna_core::providers::all()
            .into_iter()
            .filter(|p| letronna_core::providers::offered(p.info().name))
            .map(|p| p.info())
            .filter(|info| info.tier == tier)
            .map(|info| info.name)
            .collect();
        let (up, down) = (chat.clone(), chat.clone());
        list = list.child(
            h_flex()
                .when(i > 0, |d| d.border_t_1().border_color(cx.theme().border))
                .px_4()
                .py_2()
                .gap_3()
                .items_center()
                .child(
                    div()
                        .w(px(16.))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{}", i + 1)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_family(HEADING_FONT)
                                .font_weight(FontWeight::MEDIUM)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(names.join(", ")),
                        ),
                )
                .child(
                    Button::new(("tier-up", i))
                        .plain(cx)
                        .xsmall()
                        .icon(Icon::new(IconName::ChevronUp))
                        .disabled(i == 0)
                        .tooltip(tr("Earlier"))
                        .on_click(move |_, _, cx| {
                            up.update(cx, |this, cx| this.move_tier(i, true, cx))
                        }),
                )
                .child(
                    Button::new(("tier-down", i))
                        .plain(cx)
                        .xsmall()
                        .icon(Icon::new(IconName::ChevronDown))
                        .disabled(i == last)
                        .tooltip("Later")
                        .on_click(move |_, _, cx| {
                            down.update(cx, |this, cx| this.move_tier(i, false, cx))
                        }),
                ),
        );
    }
    section.child(list)
}

/// The switch for the endpoint other tools reach these accounts on, and,
/// while it is on, its address and token to copy.
fn local_endpoint(settings: &letronna_core::store::Settings, chat: &Entity<Chat>, cx: &App) -> Div {
    use letronna_core::providers::local;
    let on = settings.local_endpoint;
    let port = match settings.local_port {
        0 => local::DEFAULT_PORT,
        port => port,
    };
    let section = v_flex().gap_2().child(heading(
        "Local endpoint",
        "Other tools on this computer can use these accounts through an OpenAI-compatible API. It listens on 127.0.0.1 only and needs the token below.",
        cx,
    ));
    let section = section.child(toggle_row(
        "local-endpoint",
        "Serve these accounts on this computer",
        "Off by default. Set local_port in settings.json to use another port.",
        on,
        chat,
        cx,
        std::rc::Rc::new(move |this: &mut Chat| this.store.settings.local_endpoint = !on),
    ));
    if !on {
        return section;
    }
    let address = format!("http://127.0.0.1:{port}/v1");
    let row = |id: &'static str, label: &'static str, shown: String, copy: String| {
        h_flex()
            .gap_3()
            .items_center()
            .child(
                div()
                    .w(px(64.))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .font_family("monospace")
                    .child(shown),
            )
            .child(
                Button::new(id)
                    .framed(cx)
                    .xsmall()
                    .label(tr("Copy"))
                    .on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        window.push_notification(
                            gpui_component::notification::Notification::success("Copied."),
                            cx,
                        );
                    }),
            )
    };
    let token = local::token();
    let hidden = format!("{}…", &token[..token.len().min(8)]);
    section
        .child(row("local-address", "Address", address.clone(), address))
        .child(row("local-token", "Token", hidden, token))
}

/// The row the form for adding a gateway of the user's own opens in.
const ADD_ROW: &str = "add-gateway";

/// What the row the form for another account of a provider opens in starts
/// with, the provider's name after it.
const ADD_ACCOUNT: &str = "add-account:";

/// The Accounts page: the accounts set up, each a compact row that opens
/// to its limits and what can be done with it; the rest as tiles to add,
/// the one picked opening its key or sign-in under them; and the options
/// used least folded away.
#[allow(clippy::too_many_arguments)]
fn gateway_page(
    rows: Vec<GatewayRow>,
    antigravity: Div,
    cols: u16,
    pick: &Entity<String>,
    endpoint: &Entity<InputState>,
    key: &Entity<InputState>,
    name: &Entity<InputState>,
    page: &Entity<&'static str>,
    more: (bool, &letronna_core::store::Settings),
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    // When the plans' usage was last asked, for the line over the list.
    let checked = (letronna_core::providers::usage::all().into_values())
        .map(|u| u.checked_at)
        .max()
        .filter(|&at| at > 0);
    let refresh = chat.clone();
    // A provider's further account stays with it, set up or not yet.
    let (connected, to_add): (Vec<GatewayRow>, Vec<GatewayRow>) =
        (rows.into_iter()).partition(|row| row.set_up || row.further.is_some());
    // Custom's one address is what "Your own server" adds many of; it is
    // listed once it has one.
    let to_add: Vec<GatewayRow> = (to_add.into_iter())
        .filter(|row| row.name != "Custom")
        .collect();
    let count = connected.len();
    let usage_line = checked.map(|at| {
        h_flex()
            .gap_2()
            .items_center()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(format!(
                "Plan usage checked {}",
                letronna_core::chat::ago(at)
            ))
            .child(
                Button::new("usage-refresh")
                    .plain(cx)
                    .xsmall()
                    .text_color(cx.theme().link)
                    .label(tr("Check now"))
                    .on_click(move |_, _, cx| {
                        refresh.update(cx, |this, cx| {
                            this.refresh_usage(true, cx);
                            this.refresh_antigravity_quota(cx);
                        })
                    }),
            )
    });
    v_flex()
        .gap_6()
        .child(heading(
            "Accounts",
            "Where your models come from. Every account connected is used at once; keys and sign-ins stay on this computer.",
            cx,
        ))
        .child(
            v_flex()
                .gap_2()
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(section_title(&format!("{} · {count}", tr("Connected")), cx))
                        .children(usage_line),
                )
                .child(match count {
                    0 => div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("Nothing connected yet. Pick an account below.")),
                    _ => account_list(connected, pick, endpoint, key, page, chat, cx),
                }),
        )
        .child(antigravity)
        .child(add_tiles(to_add, cols, pick, endpoint, key, name, page, chat, cx))
        .child(more_options(more.0, more.1, chat, cx))
}

/// A small heading over a part of a page.
fn section_title(text: &str, cx: &App) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(tr(text).to_uppercase())
}

/// The accounts set up, one compact row each: its name, where it stands
/// and how much of its plan is left in one bar. A click opens it, to every
/// window of its plan and what can be done: its key, signing out, using it
/// first, another account of its provider.
fn account_list(
    rows: Vec<GatewayRow>,
    pick: &Entity<String>,
    endpoint: &Entity<InputState>,
    key: &Entity<InputState>,
    page: &Entity<&'static str>,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    let open = pick.read(cx).clone();
    let now = letronna_core::chat::now();
    let mut list = v_flex()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
        .overflow_hidden();
    for (i, row) in rows.into_iter().enumerate() {
        let name = row.name;
        let expanded = open == name;
        let further = row.further.is_some();
        let shown: SharedString = row
            .further
            .clone()
            .unwrap_or_else(|| name.to_owned())
            .into();
        let dot = match (row.good, row.set_up) {
            (true, _) => cx.theme().green,
            (false, true) => cx.theme().warning,
            _ => cx.theme().muted_foreground.opacity(0.5),
        };
        let detail = [row.status.clone(), row.usage.clone()]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        // The window nearest its limit, in one bar.
        let tightest = (row.windows.iter())
            .max_by(|a, b| a.used_percent.total_cmp(&b.used_percent))
            .cloned();
        let toggle = chat.clone();
        let head = h_flex()
            .id(("account", i))
            .cursor_pointer()
            .px_4()
            .when(further, |d| d.pl_10())
            .py_2p5()
            .gap_3()
            .items_center()
            .hover(|d| d.bg(cx.theme().muted.opacity(0.4)))
            .child(div().size(px(7.)).rounded_full().bg(dot).flex_shrink_0())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_family(HEADING_FONT)
                            .font_weight(FontWeight::MEDIUM)
                            .child(shown),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(detail),
                    ),
            )
            .children(tightest.filter(|_| !expanded).map(|w| meter(&w, now, cx)))
            .child(
                Icon::new(if expanded {
                    IconName::ChevronUp
                } else {
                    IconName::ChevronDown
                })
                .size_4()
                .text_color(cx.theme().muted_foreground),
            )
            .on_click(move |_, window, cx| {
                toggle.update(cx, |this, cx| this.select_gateway(name, window, cx))
            });
        let mut item = v_flex()
            .when(i > 0 && !further, |d| {
                d.border_t_1().border_color(cx.theme().border)
            })
            // The open one shaded, so what is under it reads as its own.
            .when(expanded, |d| d.bg(cx.theme().muted.opacity(0.25)))
            .child(head);
        if expanded {
            // In line with its name, under it.
            item = item.child(
                v_flex()
                    .pl(name_inset(further))
                    .pr_4()
                    .pt_1()
                    .pb_4()
                    .gap_4()
                    .when(!row.windows.is_empty(), |d| {
                        d.child(usage_bars(&row.windows, cx))
                    })
                    .child(account_actions(&row, endpoint, key, page, chat, cx)),
            );
        }
        list = list.child(item);
        if let Some((provider, label)) = row.more.clone() {
            list = list.child(add_account_row(provider, &label, &open, chat, cx));
        }
    }
    list
}

/// One window of a plan in a short bar beside an account's name: what is
/// left, or when it is back.
fn meter(window: &letronna_core::providers::usage::Window, now: u64, cx: &App) -> Div {
    let left = (window.left_percent() / 100.0).clamp(0.0, 1.0) as f32;
    let full = window.full(now);
    let colour = match left {
        _ if full => cx.theme().danger,
        l if l <= 0.2 => cx.theme().warning,
        _ => cx.theme().green,
    };
    let said = match (full, window.resets_at.filter(|&at| at > now)) {
        (true, Some(at)) => format!("back {}", letronna_core::failure::clock(at)),
        (true, None) => "Limit reached".to_owned(),
        (false, _) => format!("{:.0}% left", window.left_percent()),
    };
    h_flex()
        .flex_shrink_0()
        .gap_2()
        .items_center()
        .text_xs()
        .child(
            div()
                .w(px(64.))
                .h(px(4.))
                .rounded_full()
                .bg(cx.theme().muted)
                .child(div().h_full().rounded_full().bg(colour).w(relative(left))),
        )
        .child(
            div()
                .w(px(164.))
                .whitespace_nowrap()
                .truncate()
                .text_color(if full {
                    cx.theme().danger
                } else {
                    cx.theme().muted_foreground
                })
                .child(format!("{} · {said}", window.label)),
        )
}

/// What an open account row offers: its key or sign-in, and using it first,
/// on the left of the row its other buttons are in.
fn account_actions(
    row: &GatewayRow,
    endpoint: &Entity<InputState>,
    key: &Entity<InputState>,
    page: &Entity<&'static str>,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    let name = row.name;
    let further = row.further.is_some();
    let first = row.behind.then(|| {
        let chat = chat.clone();
        Button::new("account-first")
            .plain(cx)
            .small()
            .icon(Icon::new(IconName::ArrowUp))
            .label(tr("Use first"))
            .on_click(move |_, window, cx| {
                chat.update(cx, |this, cx| this.move_account(name, window, cx))
            })
    });
    let open_page = |id: &'static str, label: &'static str, to_page: &'static str| {
        let to = page.clone();
        Button::new(id)
            .plain(cx)
            .small()
            .label(label)
            .on_click(move |_, _, cx| {
                to.update(cx, |p, cx| {
                    *p = to_page;
                    cx.notify();
                })
            })
    };
    match row.action {
        // Letronna's own account, and models on this computer, are managed
        // on pages of their own.
        _ if name == LETRONNA => {
            let out = chat.clone();
            v_flex().child(
                action_row(first)
                    .child(open_page("account-page", "Account page", "Account"))
                    .child(
                        Button::new("account-out")
                            .plain(cx)
                            .small()
                            .label(tr("Sign out"))
                            .on_click(move |_, _, cx| out.update(cx, |this, cx| this.sign_out(cx))),
                    ),
            )
        }
        None => {
            let here = name == letronna_core::on_device::NAME;
            v_flex()
                .gap_3()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(row.blurb.clone()),
                )
                .when(here || first.is_some(), |d| {
                    d.child(action_row(first).when(here, |r| {
                        r.child(open_page(
                            "account-device",
                            "Manage downloads",
                            "On this computer",
                        ))
                    }))
                })
        }
        _ if row.browser && row.set_up => {
            let (out, remove) = (chat.clone(), chat.clone());
            v_flex().child(
                action_row(first)
                    .when(further, |d| {
                        d.child(
                            Button::new("account-remove")
                                .plain(cx)
                                .small()
                                .label(tr("Remove account"))
                                .on_click(move |_, window, cx| {
                                    remove.update(cx, |this, cx| {
                                        this.remove_gateway(name, window, cx)
                                    })
                                }),
                        )
                    })
                    .child(
                        Button::new("account-sign-out")
                            .plain(cx)
                            .small()
                            .label(tr("Sign out"))
                            .on_click(move |_, window, cx| {
                                out.update(cx, |this, cx| this.provider_sign_out(name, window, cx))
                            }),
                    ),
            )
        }
        _ if row.browser => {
            browser_sign_in(name, row.caveat, row.waiting, further, first, key, chat, cx)
        }
        _ => key_form(name, row.set_up || further, first, endpoint, key, chat, cx),
    }
}

/// The providers not set up, as tiles: a click opens its key or sign-in
/// under them. A gateway of your own is the last tile.
#[allow(clippy::too_many_arguments)]
fn add_tiles(
    rows: Vec<GatewayRow>,
    cols: u16,
    pick: &Entity<String>,
    endpoint: &Entity<InputState>,
    key: &Entity<InputState>,
    name: &Entity<InputState>,
    page: &Entity<&'static str>,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    let open = pick.read(cx).clone();
    let mut tiles = div().grid().grid_cols(cols).gap_2();
    let tile = |id: usize, title: SharedString, tag: &'static str, on: bool| {
        v_flex()
            .id(("tile", id))
            .cursor_pointer()
            .min_w_0()
            .px_3()
            .py_2()
            .gap_0p5()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(if on {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .when(on, |d| d.bg(cx.theme().primary.opacity(0.08)))
            .hover(|d| d.border_color(cx.theme().primary.opacity(0.6)))
            .child(
                div()
                    .text_sm()
                    .font_family(HEADING_FONT)
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(title),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .truncate()
                    .child(tag),
            )
    };
    let mut picked = None;
    for (i, row) in rows.into_iter().enumerate() {
        let on = open == row.name;
        let gname = row.name;
        let chat = chat.clone();
        let to = page.clone();
        // One a plugin offers, with its plugin off, is switched on there.
        let tag = if row.offered {
            row.tag
        } else {
            "Turn on in Plugins"
        };
        let offered = row.offered;
        tiles = tiles.child(
            tile(i, row.name.into(), tag, on).on_click(move |_, window, cx| {
                // Plugins are one page, outside Settings: there.
                if !offered {
                    return chat.update(cx, |this, cx| {
                        this.close_settings(window, cx);
                        this.open_page(Page::Plugins, window, cx);
                    });
                }
                if gname == LETRONNA {
                    chat.update(cx, |this, cx| this.sign_in(cx));
                    return to.update(cx, |p, cx| {
                        *p = "Account";
                        cx.notify();
                    });
                }
                chat.update(cx, |this, cx| this.select_gateway(gname, window, cx))
            }),
        );
        if on {
            picked = Some(row);
        }
    }
    let own_open = open == ADD_ROW;
    let toggle = chat.clone();
    tiles = tiles.child(
        tile(
            usize::MAX,
            tr("Your own server").into(),
            "LM Studio, vLLM, a proxy",
            own_open,
        )
        .on_click(move |_, window, cx| {
            toggle.update(cx, |this, cx| this.open_add_gateway(window, cx))
        }),
    );
    let panel = match (picked, own_open) {
        (_, true) => Some(own_gateway_form(name, endpoint, key, chat, cx)),
        (Some(row), _) => Some({
            let body = match row.action {
                None => div().text_xs().child(
                    "Nothing to set up: start it on this computer and its models show up here.",
                ),
                _ if row.browser => browser_sign_in(
                    row.name,
                    row.caveat,
                    row.waiting,
                    false,
                    None,
                    key,
                    chat,
                    cx,
                ),
                _ => key_form(row.name, false, None, endpoint, key, chat, cx),
            };
            tile_panel(row.name, row.blurb.clone(), cx).child(body)
        }),
        _ => None,
    };
    v_flex()
        .gap_3()
        .child(section_title("Add an account", cx))
        .child(tiles)
        .children(panel)
}

/// The box a tile opens under the tiles: its name and what it is, then
/// what is added after.
fn tile_panel(title: impl Into<SharedString>, blurb: impl Into<SharedString>, cx: &App) -> Div {
    v_flex()
        .p_4()
        .gap_4()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
        .child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_family(HEADING_FONT)
                        .font_weight(FontWeight::MEDIUM)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(blurb.into()),
                ),
        )
}

/// A gateway of the user's own: its name, address and key.
fn own_gateway_form(
    name: &Entity<InputState>,
    endpoint: &Entity<InputState>,
    key: &Entity<InputState>,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    let add = chat.clone();
    let field =
        |title: &'static str, input: Input| v_flex().gap_1().child(label(title, cx)).child(input);
    tile_panel(
        tr("Your own server"),
        tr("Any server that answers as OpenAI's API does. Add as many as you like."),
        cx,
    )
    .child(
        v_flex()
            .gap_3()
            .child(field("Name", Input::new(name)))
            .child(field(
                "Base URL, like http://localhost:1234/v1",
                Input::new(endpoint),
            ))
            .child(field("API key (optional)", Input::new(key).mask_toggle()))
            .child(
                h_flex().justify_end().child(
                    Button::new("gw-add")
                        .primary()
                        .small()
                        .label(tr("Add gateway"))
                        .on_click(move |_, window, cx| {
                            add.update(cx, |this, cx| this.add_gateway(window, cx))
                        }),
                ),
            ),
    )
}

/// What is set least often, folded away: the order accounts take over in,
/// with going on to the next account of a provider, and the endpoint other
/// tools reach these accounts on.
fn more_options(
    open: bool,
    settings: &letronna_core::store::Settings,
    chat: &Entity<Chat>,
    cx: &App,
) -> Div {
    let toggle = chat.clone();
    let head = h_flex()
        .id("accounts-more")
        .cursor_pointer()
        .gap_2()
        .items_center()
        .child(
            Icon::new(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size_4()
            .text_color(cx.theme().muted_foreground),
        )
        .child(section_title("More options", cx))
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("When one runs out · Local endpoint"),
        )
        .on_click(move |_, _, cx| {
            toggle.update(cx, |this, cx| {
                this.accounts_more = !this.accounts_more;
                cx.notify();
            })
        });
    let section = v_flex().gap_5().child(head);
    if !open {
        return section;
    }
    section
        .child(tier_order(
            letronna_core::providers::router::order(settings),
            settings.switch_accounts,
            chat,
            cx,
        ))
        .child(local_endpoint(settings, chat, cx))
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: the prelude re-exports gpui, whose `test` macro
    // would shadow the built-in attribute.
    use super::{KeyedSwitch, keeps_keys, keys_back, text_said};
    use crate::app::Dismiss;
    use gpui::{
        AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
        ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div,
        px,
    };
    use gpui_component::{Root, button::Button};

    /// A chat with a status bar of two stops, and settings over it: a page
    /// in its list, a switch and its close button.
    struct Over {
        behind: [FocusHandle; 2],
        panel: FocusHandle,
        page: FocusHandle,
    }

    impl Render for Over {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let stop = |focus: &FocusHandle| div().track_focus(focus).w(px(40.)).h(px(20.));
            div()
                .size_full()
                .key_context("Chat")
                .on_action(|_: &Dismiss, _, _| {})
                .child(stop(&self.behind[0]))
                .child(stop(&self.behind[1]))
                .child(
                    keeps_keys(div(), &self.panel)
                        .child(stop(&self.page))
                        .child(KeyedSwitch::new("grain"))
                        .child(Button::new("close-settings").label("Close")),
                )
        }
    }

    /// The window with settings open, its keys bound as the app binds them.
    fn open(cx: &mut TestAppContext) -> (Entity<Over>, &mut VisualTestContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            cx.bind_keys(
                crate::keys(&gpui::DummyKeyboardMapper)
                    .into_iter()
                    .map(|(binding, _)| binding),
            );
        });
        let over = cx.new(|cx| Over {
            behind: [
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
            ],
            panel: cx.focus_handle(),
            page: cx.focus_handle().tab_stop(true),
        });
        let chat = over.clone();
        let (_, cx) = cx.add_window_view(|window, cx| Root::new(chat, window, cx));
        (over, cx)
    }

    fn focused(cx: &mut VisualTestContext) -> Option<FocusHandle> {
        cx.update(|window, cx| window.focused(cx))
    }

    #[gpui::test]
    fn tab_goes_round_the_controls_in_settings_and_never_behind(cx: &mut TestAppContext) {
        let (over, cx) = open(cx);
        let (panel, page) = cx.read(|cx| (over.read(cx).panel.clone(), over.read(cx).page.clone()));
        // As settings opens: the panel itself holds the keys.
        cx.update(|window, cx| panel.focus(window, cx));
        let mut seen = Vec::new();
        for _ in 0..3 {
            cx.simulate_keystrokes("tab");
            let at = focused(cx).unwrap();
            assert!(cx.update(|window, cx| panel.contains_focused(window, cx)));
            assert!(!seen.contains(&at));
            seen.push(at);
        }
        // The page in the list, the switch, the close button, then round.
        assert_eq!(seen[0], page);
        cx.simulate_keystrokes("tab");
        assert_eq!(focused(cx), Some(page.clone()));
        // Back from the first goes round to the close button, and on back.
        cx.simulate_keystrokes("shift-tab");
        assert_eq!(focused(cx).as_ref(), Some(&seen[2]));
        cx.simulate_keystrokes("shift-tab");
        assert_eq!(focused(cx).as_ref(), Some(&seen[1]));
        // From the panel itself, as it opens, back goes to the last too.
        cx.update(|window, cx| panel.focus(window, cx));
        cx.simulate_keystrokes("shift-tab");
        assert_eq!(focused(cx).as_ref(), Some(&seen[2]));
    }

    #[gpui::test]
    fn the_keys_go_back_where_they_were_when_settings_closes(cx: &mut TestAppContext) {
        let (over, cx) = open(cx);
        let (panel, behind) =
            cx.read(|cx| (over.read(cx).panel.clone(), over.read(cx).behind[1].clone()));
        // The status bar had them as settings opened.
        cx.update(|window, cx| behind.focus(window, cx));
        let before = focused(cx);
        cx.update(|window, cx| panel.focus(window, cx));
        cx.simulate_keystrokes("tab tab");
        // As it closes.
        cx.update(|window, cx| {
            if let Some(back) = keys_back(before, window) {
                window.focus(&back, cx);
            }
        });
        assert_eq!(focused(cx), Some(behind));
        // A menu it was opened from is gone by then, so it gets nothing back.
        let menu = cx.update(|_, cx| cx.focus_handle().tab_stop(true));
        cx.update(|window, _| assert_eq!(keys_back(Some(menu), window), None));
    }

    #[test]
    fn the_text_size_steps_by_tenths_and_says_where_it_stops() {
        assert_eq!(text_said(0, false), "Text at 100%.");
        assert_eq!(text_said(2, false), "Text at 120%.");
        assert_eq!(text_said(-3, true), "Text at 70%, as far as it goes.");
        // A setting written by hand past the ends is drawn at the end.
        assert_eq!(crate::theme::text_scale(40), crate::theme::text_scale(6));
        assert!((crate::theme::text_scale(6) - 1.6).abs() < 1e-6);
    }
}
