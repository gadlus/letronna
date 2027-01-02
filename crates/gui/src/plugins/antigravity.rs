//! Google's Antigravity CLI over ACP, offered in the model picker only while
//! this built-in plugin is switched on.

use super::{AppEvent, Plugin};
use crate::prelude::*;
use letronna_core::providers;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct Antigravity {
    enabled: AtomicBool,
}

impl Antigravity {
    pub(crate) fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
        }
    }
}

impl Plugin for Antigravity {
    fn id(&self) -> &'static str {
        letronna_core::gateway::ANTIGRAVITY_ACP_PLUGIN
    }
    fn name(&self) -> &'static str {
        letronna_core::gateway::ANTIGRAVITY_ACP
    }
    fn description(&self) -> &'static str {
        "Chat directly through Google's Antigravity CLI over ACP using your existing agy sign-in. Turn off to hide Antigravity from the model picker."
    }

    fn init(&self, _cx: &mut App) {}

    fn handle(&self, _event: &AppEvent) {}

    fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
        providers::plug(self.id(), enabled);
    }
    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    fn default_enabled(&self) -> bool {
        false
    }
}
