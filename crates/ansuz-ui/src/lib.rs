//! Desktop and Web UI layer for Ansuz (`ansuz-ui`).
//!
//! Bridges [`ansuz_core::App`] view models and [`ansuz_core::Screen`] projections to Dioxus/Tauri
//! targets, and provides a deny-by-default capability guard for commands crossing from the UI into Rust.

#![allow(
    clippy::disallowed_methods,
    reason = "ansuz-ui is a shell: it owns creating render and event contexts"
)]

use ansuz_core::{App, Effect, EventContext, RenderContext, Screen};
use std::fmt;

mod screen_view;
pub use screen_view::ScreenView;

/// A permission capability identifier required by an IPC command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CapabilityId(&'static str);

impl CapabilityId {
    /// Defines a named capability identifier.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// Returns the capability identifier string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

/// Deny-by-default capability manifest checking every UI-to-host command invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityManifest {
    granted: Vec<CapabilityId>,
}

/// Error returned when a command lacks a required capability grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityDeniedError {
    /// Name of the blocked command.
    pub command: &'static str,
    /// Capability that was missing from the manifest (`None` if the command requested zero capabilities).
    pub missing_capability: CapabilityId,
}

impl fmt::Display for CapabilityDeniedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "command `{}` needs capability `{}`, which is not granted",
            self.command,
            self.missing_capability.as_str()
        )
    }
}

impl std::error::Error for CapabilityDeniedError {}

impl CapabilityManifest {
    /// Creates an empty, deny-by-default manifest.
    #[must_use]
    pub const fn deny_all() -> Self {
        Self {
            granted: Vec::new(),
        }
    }

    /// Grants a specific [`CapabilityId`] in this manifest.
    #[must_use]
    pub fn grant(mut self, capability: CapabilityId) -> Self {
        if !self.granted.contains(&capability) {
            self.granted.push(capability);
        }
        self
    }

    /// Checks whether `required` is explicitly granted for `command`.
    ///
    /// # Errors
    ///
    /// Returns [`CapabilityDeniedError`] if `required` is not in the granted list.
    pub fn authorize(
        &self,
        command: &'static str,
        required: CapabilityId,
    ) -> Result<(), CapabilityDeniedError> {
        if self.granted.contains(&required) {
            Ok(())
        } else {
            Err(CapabilityDeniedError {
                command,
                missing_capability: required,
            })
        }
    }
}

/// In-process UI test harness for agents to drive an [`App`], dispatch actions, and capture
/// semantic snapshots without launching a full browser or OS webview process.
#[derive(Debug)]
pub struct UiHarness<A: App> {
    model: A::Model,
    manifest: CapabilityManifest,
}

impl<A: App> UiHarness<A> {
    /// Creates a new in-process UI harness with an initial model and capability manifest.
    #[must_use]
    pub const fn new(model: A::Model, manifest: CapabilityManifest) -> Self {
        Self { model, manifest }
    }

    /// Dispatches an action through [`App::update`], processing any immediate [`Effect::Dispatch`]
    /// follow-ups and returning remaining host effects.
    pub fn dispatch(&mut self, action: A::Action) -> Vec<Effect<A::Action, A::CustomEffect>> {
        let _event_ctx = EventContext::new();
        let mut queue = vec![action];
        let mut external_effects = Vec::new();

        while let Some(next_action) = queue.pop() {
            for effect in A::update(&mut self.model, next_action) {
                match effect {
                    Effect::Dispatch(follow_up) => queue.push(follow_up),
                    Effect::ScheduleAfter { delay_ms, action } => {
                        external_effects.push(Effect::ScheduleAfter { delay_ms, action });
                    }
                    Effect::PersistLocal { key, payload } => {
                        external_effects.push(Effect::PersistLocal { key, payload });
                    }
                    Effect::Custom(custom) => {
                        external_effects.push(Effect::Custom(custom));
                    }
                }
            }
        }

        external_effects
    }

    /// Projects the current [`App::ViewModel`] using a scoped [`RenderContext`].
    #[must_use]
    pub fn view_model(&self) -> A::ViewModel {
        let render_ctx = RenderContext::new();
        A::view(&self.model, &render_ctx)
    }

    /// Projects the current [`Screen`] vocabulary representation for structural snapshot inspection.
    #[must_use]
    pub fn current_screen(&self) -> Screen<A::Action> {
        let vm = self.view_model();
        A::screen(&vm)
    }

    /// Returns a reference to the capability manifest.
    #[must_use]
    pub const fn manifest(&self) -> &CapabilityManifest {
        &self.manifest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Act {
        Add,
        AddTwice,
        Remind,
        Save,
        Sync,
    }

    struct Counter;

    impl App for Counter {
        type Model = u32;
        type Action = Act;
        type ViewModel = u32;
        type CustomEffect = &'static str;

        fn update(model: &mut u32, action: Act) -> Vec<Effect<Act, &'static str>> {
            match action {
                Act::Add => {
                    *model += 1;
                    vec![]
                }
                Act::AddTwice => vec![Effect::Dispatch(Act::Add), Effect::Dispatch(Act::Add)],
                Act::Remind => vec![Effect::ScheduleAfter {
                    delay_ms: 500,
                    action: Act::Add,
                }],
                Act::Save => vec![Effect::PersistLocal {
                    key: String::from("count"),
                    payload: model.to_string(),
                }],
                Act::Sync => vec![Effect::Custom("sync")],
            }
        }

        fn view(model: &u32, _ctx: &RenderContext<'_>) -> u32 {
            *model
        }

        fn screen(view_model: &u32) -> Screen<Act> {
            Screen::Log {
                title: String::from("Count"),
                entries: vec![view_model.to_string()],
            }
        }
    }

    #[test]
    fn harness_runs_follow_ups_and_returns_host_effects() {
        let mut harness = UiHarness::<Counter>::new(0, CapabilityManifest::deny_all());

        assert_eq!(harness.dispatch(Act::AddTwice), []);
        assert_eq!(harness.view_model(), 2);
        assert_eq!(
            harness.dispatch(Act::Remind),
            vec![Effect::ScheduleAfter {
                delay_ms: 500,
                action: Act::Add
            }]
        );
        assert_eq!(
            harness.dispatch(Act::Save),
            vec![Effect::PersistLocal {
                key: String::from("count"),
                payload: String::from("2")
            }]
        );
        assert_eq!(harness.dispatch(Act::Sync), vec![Effect::Custom("sync")]);
        assert_eq!(
            harness.current_screen(),
            Screen::Log {
                title: String::from("Count"),
                entries: vec![String::from("2")]
            }
        );
        assert_eq!(harness.manifest(), &CapabilityManifest::deny_all());
    }

    #[test]
    fn denied_error_reads_as_a_sentence_a_tauri_command_can_return() {
        let err = CapabilityManifest::deny_all()
            .authorize("sync_remote", CapabilityId::new("net:fetch"))
            .err()
            .map(|e| e.to_string());
        assert_eq!(
            err.as_deref(),
            Some("command `sync_remote` needs capability `net:fetch`, which is not granted")
        );
    }

    #[test]
    fn capability_id_exposes_its_name() {
        assert_eq!(CapabilityId::new("fs:read").as_str(), "fs:read");
    }

    #[test]
    fn capability_manifest_denies_by_default_and_allows_granted() {
        let fs_read = CapabilityId::new("fs:read");
        let net_fetch = CapabilityId::new("net:fetch");
        let manifest = CapabilityManifest::deny_all().grant(fs_read);

        assert_eq!(manifest.authorize("load_profile", fs_read), Ok(()));
        assert_eq!(
            manifest.authorize("sync_remote", net_fetch),
            Err(CapabilityDeniedError {
                command: "sync_remote",
                missing_capability: net_fetch,
            })
        );
    }
}
