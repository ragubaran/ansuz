//! Headless core architecture for Ansuz applications.
//!
//! `ansuz-core` owns the application state transitions (`App`), side-effect descriptors (`Effect`),
//! the fixed terminal/UI `Screen` vocabulary, render/event typestate contexts (`RenderContext`,
//! `EventContext`), and cross-target action parity assertions.

#![allow(
    clippy::disallowed_methods,
    reason = "ansuz-core defines the contexts; clippy.toml bans creating them outside shells"
)]

use std::fmt;
use std::marker::PhantomData;

/// Platform-safe time wrappers that avoid `std::time::Instant::now` panics on `wasm32`.
pub mod time {
    /// Monotonic timestamp in milliseconds supplied by the host shell.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct InstantMillis(u64);

    impl InstantMillis {
        /// Creates a platform-supplied timestamp in milliseconds.
        #[must_use]
        pub const fn from_millis(millis: u64) -> Self {
            Self(millis)
        }

        /// Returns the raw millisecond value.
        #[must_use]
        pub const fn as_millis(self) -> u64 {
            self.0
        }

        /// Saturating duration in milliseconds elapsed since `earlier`.
        #[must_use]
        pub const fn saturating_duration_since(self, earlier: Self) -> u64 {
            self.0.saturating_sub(earlier.0)
        }
    }
}

/// Side-effect descriptor emitted by [`App::update`] and executed by the outer shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect<A, Custom = ()> {
    /// Emit a follow-up action immediately into the update loop.
    Dispatch(A),
    /// Schedule an action after `delay_ms` milliseconds on the host runtime timer.
    ScheduleAfter {
        /// Delay in milliseconds.
        delay_ms: u64,
        /// Action to dispatch when the timer fires.
        action: A,
    },
    /// Persist a serialized snapshot key/value locally for offline support.
    PersistLocal {
        /// Logical storage key.
        key: String,
        /// Serialized payload.
        payload: String,
    },
    /// Domain-specific or sync-specific effect handled by an opt-in shell extension.
    Custom(Custom),
}

/// Core Crux-shaped headless application contract shared across Desktop, Web, and TUI targets.
pub trait App: Sized {
    /// Application state owned exclusively by the core.
    type Model: fmt::Debug;
    /// Exhaustive feature-map enum of every user or system action.
    type Action: fmt::Debug + Clone + PartialEq + Eq;
    /// Pure projection consumed by target renderers.
    type ViewModel: fmt::Debug + Clone + PartialEq + Eq;
    /// Optional custom effect payload (defaults to `()` when unused).
    type CustomEffect: fmt::Debug + Clone + PartialEq + Eq;

    /// Pure state transition returning a batch of declarative [`Effect`]s.
    #[must_use]
    fn update(
        model: &mut Self::Model,
        action: Self::Action,
    ) -> Vec<Effect<Self::Action, Self::CustomEffect>>;

    /// Pure projection from [`Self::Model`] to [`Self::ViewModel`].
    #[must_use]
    fn view(model: &Self::Model, ctx: &RenderContext<'_>) -> Self::ViewModel;

    /// Maps the current [`Self::ViewModel`] into the fixed [`Screen`] vocabulary so
    /// `ansuz-tui` can render standard screens without per-screen terminal boilerplate.
    #[must_use]
    fn screen(view_model: &Self::ViewModel) -> Screen<Self::Action>;
}

/// Enumeration of all actions supported by an application, used for compile-time and test-time
/// target parity checks.
pub trait ActionCatalog: Clone + PartialEq + Eq + fmt::Debug {
    /// Returns every variant in the action catalog so parity tests can verify every target binds it.
    fn all_variants() -> &'static [Self];
}

/// Target binding declaration mapping every action in [`ActionCatalog`] to a trigger description.
pub trait TargetActionBinding<A: ActionCatalog> {
    /// Human-readable name of the target (e.g., `"dioxus-ui"`, `"ratatui-tui"`).
    fn target_name() -> &'static str;

    /// Returns the non-empty binding label (keybinding, button ID, command ID) for `action`.
    ///
    /// Implementations should use `#![deny(clippy::wildcard_enum_match_arm)]` so adding a new
    /// action variant fails compilation until every target binds it.
    fn binding_for(action: &A) -> &'static str;
}

/// Parity error returned when a target has an empty binding for an action in [`ActionCatalog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParityError<A> {
    /// Target that failed parity verification.
    pub target: &'static str,
    /// Unbound action variant.
    pub action: A,
}

/// Verifies that a target provides a non-empty binding for every action in `A::all_variants()`.
///
/// # Errors
///
/// Returns [`ParityError`] if any action variant in `A::all_variants()` maps to an empty or
/// whitespace-only binding string.
pub fn verify_action_parity<A, T>() -> Result<(), ParityError<A>>
where
    A: ActionCatalog + 'static,
    T: TargetActionBinding<A>,
{
    for action in A::all_variants() {
        if T::binding_for(action).trim().is_empty() {
            return Err(ParityError {
                target: T::target_name(),
                action: action.clone(),
            });
        }
    }
    Ok(())
}

/// Read-only typestate token available only during `view` rendering.
///
/// Signals can be read with a [`RenderContext`], but cannot be mutated because [`Signal::set`]
/// requires an [`EventContext`]. This eliminates mid-render signal writes at compile time.
#[derive(Debug)]
pub struct RenderContext<'a> {
    _lifetime: PhantomData<&'a ()>,
}

impl RenderContext<'_> {
    /// Creates a scoped read-only render context.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            _lifetime: PhantomData,
        }
    }
}

impl Default for RenderContext<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// Mutable typestate token available only inside event/action handlers outside the render pass.
#[derive(Debug)]
pub struct EventContext<'a> {
    _lifetime: PhantomData<&'a mut ()>,
}

impl EventContext<'_> {
    /// Creates a scoped event context capable of mutating [`Signal`] values.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            _lifetime: PhantomData,
        }
    }
}

impl Default for EventContext<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// Typestate-guarded reactive value whose writes are restricted to [`EventContext`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signal<T> {
    value: T,
}

impl<T> Signal<T> {
    /// Wraps an initial value inside a typestate-guarded [`Signal`].
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self { value }
    }

    /// Reads the current value during a render pass.
    #[must_use]
    pub const fn get_in_render<'a>(&'a self, _ctx: &RenderContext<'_>) -> &'a T {
        &self.value
    }

    /// Reads the current value during an event pass.
    #[must_use]
    pub const fn get_in_event<'a>(&'a self, _ctx: &EventContext<'_>) -> &'a T {
        &self.value
    }

    /// Mutates the signal value. Requires an [`EventContext`], making mid-render writes a compile error.
    pub fn set(&mut self, _ctx: &mut EventContext<'_>, next: T) {
        self.value = next;
    }
}

/// Fixed screen vocabulary shared across targets so standard screens need zero hand-written
/// terminal layout code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen<A> {
    /// Structured form with labeled fields and a submit action.
    Form {
        /// Screen title.
        title: String,
        /// Ordered input fields.
        fields: Vec<FormField>,
        /// Action emitted when the user submits the form.
        on_submit: A,
    },
    /// Selectable vertical list of items.
    List {
        /// Screen title.
        title: String,
        /// Items with labels and selection actions.
        items: Vec<ListItem<A>>,
        /// Currently highlighted index.
        selected: usize,
    },
    /// Tabular view with column headers and rows.
    Table {
        /// Screen title.
        title: String,
        /// Column headers.
        headers: Vec<String>,
        /// Row cells.
        rows: Vec<Vec<String>>,
    },
    /// Modal or full-screen confirmation prompt.
    Confirm {
        /// Prompt title.
        title: String,
        /// Detailed prompt message.
        prompt: String,
        /// Action emitted on confirmation.
        on_confirm: A,
        /// Action emitted on cancellation.
        on_cancel: A,
    },
    /// Append-only diagnostic or activity log view.
    Log {
        /// Screen title.
        title: String,
        /// Ordered log lines.
        entries: Vec<String>,
    },
}

/// A single field in a [`Screen::Form`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormField {
    /// Field label displayed to the user.
    pub label: String,
    /// Current text value.
    pub value: String,
}

/// A selectable entry in a [`Screen::List`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem<A> {
    /// Display text for the row.
    pub label: String,
    /// Action emitted when this row is activated.
    pub on_select: A,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum SampleAction {
        Increment,
        Decrement,
        Reset,
    }

    impl ActionCatalog for SampleAction {
        fn all_variants() -> &'static [Self] {
            &[Self::Increment, Self::Decrement, Self::Reset]
        }
    }

    struct CompleteTarget;

    impl TargetActionBinding<SampleAction> for CompleteTarget {
        fn target_name() -> &'static str {
            "sample-complete"
        }

        fn binding_for(action: &SampleAction) -> &'static str {
            match action {
                SampleAction::Increment => "key:+",
                SampleAction::Decrement => "key:-",
                SampleAction::Reset => "key:r",
            }
        }
    }

    struct IncompleteTarget;

    impl TargetActionBinding<SampleAction> for IncompleteTarget {
        fn target_name() -> &'static str {
            "sample-incomplete"
        }

        fn binding_for(action: &SampleAction) -> &'static str {
            match action {
                SampleAction::Increment => "key:+",
                SampleAction::Decrement => "key:-",
                SampleAction::Reset => "   ",
            }
        }
    }

    #[test]
    fn action_parity_succeeds_when_all_actions_bound() {
        let res = verify_action_parity::<SampleAction, CompleteTarget>();
        assert_eq!(res, Ok(()));
        assert_eq!(CompleteTarget::target_name(), "sample-complete");
    }

    #[test]
    fn instant_millis_reports_its_value_and_saturates() {
        let early = time::InstantMillis::from_millis(100);
        let late = time::InstantMillis::from_millis(250);
        assert_eq!(late.as_millis(), 250);
        assert_eq!(late.saturating_duration_since(early), 150);
        assert_eq!(early.saturating_duration_since(late), 0);
    }

    #[test]
    fn contexts_default_to_a_fresh_scope() {
        assert!(format!("{:?}", RenderContext::default()).contains("RenderContext"));
        assert!(format!("{:?}", EventContext::default()).contains("EventContext"));
    }

    #[test]
    fn action_parity_detects_missing_binding() {
        let res = verify_action_parity::<SampleAction, IncompleteTarget>();
        assert_eq!(
            res,
            Err(ParityError {
                target: "sample-incomplete",
                action: SampleAction::Reset,
            })
        );
    }

    #[test]
    fn signal_typestate_reads_and_writes_in_valid_contexts() {
        let mut sig = Signal::new(10_u32);
        let render_ctx = RenderContext::new();
        assert_eq!(*sig.get_in_render(&render_ctx), 10);

        let mut event_ctx = EventContext::new();
        sig.set(&mut event_ctx, 42);
        assert_eq!(*sig.get_in_event(&event_ctx), 42);
    }
}
