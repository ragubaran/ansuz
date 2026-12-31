//! Terminal renderer (`ansuz-tui`) for the [`ansuz_core::Screen`] vocabulary.
//!
//! Most terminal screens require zero hand-written layout code: [`render_screen`] interprets any
//! [`Screen`] value into a deterministic [`TerminalFrame`] that can be drawn to ratatui or asserted
//! in snapshot tests.
//!
//! Custom layouts outside the `Screen` vocabulary must implement [`CustomTuiOverride`] and include
//! the mandatory ceiling rationale so arbitrary per-screen overrides show up in review.

use ansuz_core::Screen;
use ratatui::{Frame, crossterm::event::KeyCode, widgets::Paragraph};
use std::fmt::Write as _;

/// Expected prefix for any custom terminal screen override rationale.
pub const NAMED_CEILING_PREFIX: &str = "ansuz: generic Screen vocabulary covers forms/lists/tables; custom layouts need a manual ansuz-tui view";

/// Deterministic character buffer representing a rendered terminal frame for snapshot testing
/// and immediate-mode terminal rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalFrame {
    /// Width of the terminal frame in character cells.
    pub width: u16,
    /// Ordered lines rendered inside the frame.
    pub lines: Vec<String>,
}

impl TerminalFrame {
    /// Formats the frame as a single newline-delimited snapshot string for agent verification.
    #[must_use]
    pub fn to_snapshot(&self) -> String {
        self.lines.join("\n")
    }
}

/// Generic terminal interpreter for the fixed [`Screen`] vocabulary.
#[must_use]
pub fn render_screen<A>(screen: &Screen<A>, width: u16) -> TerminalFrame {
    let mut lines = Vec::new();
    match screen {
        Screen::Form {
            title,
            fields,
            on_submit: _,
        } => {
            lines.push(format!("=== [Form] {title} ==="));
            for field in fields {
                lines.push(format!("  {}: [{}]", field.label, field.value));
            }
            lines.push(String::from("  [Enter: Submit]"));
        }
        Screen::List {
            title,
            items,
            selected,
        } => {
            lines.push(format!("=== [List] {title} ==="));
            for (idx, item) in items.iter().enumerate() {
                let cursor = if idx == *selected { ">" } else { " " };
                lines.push(format!(" {cursor} {}", item.label));
            }
        }
        Screen::Table {
            title,
            headers,
            rows,
        } => {
            lines.push(format!("=== [Table] {title} ==="));
            lines.push(format!("  {}", headers.join(" | ")));
            for row in rows {
                lines.push(format!("  {}", row.join(" | ")));
            }
        }
        Screen::Confirm {
            title,
            prompt,
            on_confirm: _,
            on_cancel: _,
        } => {
            lines.push(format!("=== [Confirm] {title} ==="));
            lines.push(format!("  {prompt}"));
            lines.push(String::from("  [y: Confirm] [n: Cancel]"));
        }
        Screen::Log { title, entries } => {
            lines.push(format!("=== [Log] {title} ==="));
            for (idx, entry) in entries.iter().enumerate() {
                let mut line = String::new();
                let _ = write!(line, "  {:03}: {entry}", idx + 1);
                lines.push(line);
            }
        }
    }

    TerminalFrame {
        width,
        lines: wrap(lines, width),
    }
}

/// Hard-wraps lines longer than `width` characters. A width of 0 disables wrapping.
// ponytail: counts `char`s, not display cells, so wide (CJK) glyphs can overflow; use
// unicode-width if a terminal app needs them.
fn wrap(lines: Vec<String>, width: u16) -> Vec<String> {
    let width = usize::from(width);
    if width == 0 {
        return lines;
    }
    lines
        .into_iter()
        .flat_map(|line| {
            let chars: Vec<char> = line.chars().collect();
            if chars.len() <= width {
                vec![line]
            } else {
                chars.chunks(width).map(|c| c.iter().collect()).collect()
            }
        })
        .collect()
}

/// Draws an already rendered frame into a ratatui [`Frame`].
pub fn draw(frame: &mut Frame<'_>, rendered: &TerminalFrame) {
    frame.render_widget(Paragraph::new(rendered.lines.join("\n")), frame.area());
}

/// Renders `screen` at the width of the ratatui frame, then draws it.
pub fn draw_screen<A>(frame: &mut Frame<'_>, screen: &Screen<A>) {
    let width = frame.area().width;
    draw(frame, &render_screen(screen, width));
}

/// The action a key press triggers on `screen`, if any: Enter submits a form or activates the
/// selected list row; `y` and `n` answer a confirm. Tables and logs take no keys.
#[must_use]
pub fn action_for_key<A: Clone>(screen: &Screen<A>, key: KeyCode) -> Option<A> {
    match screen {
        Screen::Form { on_submit, .. } => (key == KeyCode::Enter).then(|| on_submit.clone()),
        Screen::List {
            items, selected, ..
        } => {
            if key == KeyCode::Enter {
                items.get(*selected).map(|item| item.on_select.clone())
            } else {
                None
            }
        }
        Screen::Confirm {
            on_confirm,
            on_cancel,
            ..
        } => {
            if key == KeyCode::Char('y') {
                Some(on_confirm.clone())
            } else if key == KeyCode::Char('n') {
                Some(on_cancel.clone())
            } else {
                None
            }
        }
        Screen::Table { .. } | Screen::Log { .. } => None,
    }
}

/// Escape hatch for screens that genuinely exceed the fixed [`Screen`] vocabulary.
///
/// Every implementation must return a `ceiling_reason` starting with [`NAMED_CEILING_PREFIX`],
/// which [`render_custom_override`] validates before rendering.
pub trait CustomTuiOverride<VM> {
    /// Must start with [`NAMED_CEILING_PREFIX`] explaining why the fixed vocabulary is insufficient.
    fn ceiling_reason(&self) -> &'static str;

    /// Renders the custom view model into a [`TerminalFrame`].
    fn render_custom(&self, view_model: &VM, width: u16) -> TerminalFrame;
}

/// Error returned when a custom TUI override omits the required [`NAMED_CEILING_PREFIX`] rationale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingCeilingReasonError {
    /// The invalid reason string that was supplied.
    pub provided_reason: &'static str,
}

/// Validates the named-ceiling rationale and renders a custom TUI override.
///
/// # Errors
///
/// Returns [`MissingCeilingReasonError`] if [`CustomTuiOverride::ceiling_reason`] does not start
/// with [`NAMED_CEILING_PREFIX`].
pub fn render_custom_override<VM, O: CustomTuiOverride<VM>>(
    override_view: &O,
    view_model: &VM,
    width: u16,
) -> Result<TerminalFrame, MissingCeilingReasonError> {
    let reason = override_view.ceiling_reason();
    if !reason.starts_with(NAMED_CEILING_PREFIX) {
        return Err(MissingCeilingReasonError {
            provided_reason: reason,
        });
    }
    Ok(override_view.render_custom(view_model, width))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ansuz_core::{FormField, ListItem};

    #[test]
    fn renders_list_and_form_screens_into_deterministic_snapshots() {
        let list_screen = Screen::List {
            title: String::from("Tasks"),
            items: vec![
                ListItem {
                    label: String::from("Write guardrails"),
                    on_select: 1_u8,
                },
                ListItem {
                    label: String::from("Run parity check"),
                    on_select: 2_u8,
                },
            ],
            selected: 1,
        };

        let frame = render_screen(&list_screen, 80);
        assert_eq!(
            frame.to_snapshot(),
            "=== [List] Tasks ===\n   Write guardrails\n > Run parity check"
        );

        let form_screen = Screen::Form {
            title: String::from("Sign In"),
            fields: vec![FormField {
                label: String::from("Handle"),
                value: String::from("ragu"),
            }],
            on_submit: 1_u8,
        };
        let form_frame = render_screen(&form_screen, 80);
        assert_eq!(
            form_frame.to_snapshot(),
            "=== [Form] Sign In ===\n  Handle: [ragu]\n  [Enter: Submit]"
        );
    }

    #[test]
    fn renders_table_confirm_and_log_screens() {
        let table = Screen::<u8>::Table {
            title: String::from("Orders"),
            headers: vec![String::from("Id"), String::from("Total")],
            rows: vec![vec![String::from("1"), String::from("9")]],
        };
        let frame = render_screen(&table, 80);
        assert_eq!(frame.width, 80);
        assert_eq!(
            frame.to_snapshot(),
            "=== [Table] Orders ===\n  Id | Total\n  1 | 9"
        );

        let confirm = Screen::Confirm {
            title: String::from("Delete"),
            prompt: String::from("Remove item?"),
            on_confirm: 1_u8,
            on_cancel: 2_u8,
        };
        assert_eq!(
            render_screen(&confirm, 80).to_snapshot(),
            "=== [Confirm] Delete ===\n  Remove item?\n  [y: Confirm] [n: Cancel]"
        );

        let log = Screen::<u8>::Log {
            title: String::from("Activity"),
            entries: vec![String::from("started"), String::from("synced")],
        };
        assert_eq!(
            render_screen(&log, 80).to_snapshot(),
            "=== [Log] Activity ===\n  001: started\n  002: synced"
        );
    }

    #[test]
    fn long_lines_wrap_at_the_frame_width_and_zero_disables_wrapping() {
        let log = Screen::<u8>::Log {
            title: String::from("L"),
            entries: vec![String::from("abcdefghij")],
        };
        let wrapped = render_screen(&log, 8);
        assert_eq!(
            wrapped.lines,
            ["=== [Log", "] L ===", "  001: a", "bcdefghi", "j"]
        );
        assert_eq!(render_screen(&log, 0).lines.len(), 2);
    }

    #[test]
    fn keys_map_to_the_actions_each_screen_declares() {
        let form = Screen::Form {
            title: String::from("F"),
            fields: vec![],
            on_submit: 1_u8,
        };
        assert_eq!(action_for_key(&form, KeyCode::Enter), Some(1));
        assert_eq!(action_for_key(&form, KeyCode::Char('x')), None);

        let list = Screen::List {
            title: String::from("L"),
            items: vec![
                ListItem {
                    label: String::from("a"),
                    on_select: 10_u8,
                },
                ListItem {
                    label: String::from("b"),
                    on_select: 20_u8,
                },
            ],
            selected: 1,
        };
        assert_eq!(action_for_key(&list, KeyCode::Enter), Some(20));
        assert_eq!(action_for_key(&list, KeyCode::Esc), None);
        let empty = Screen::<u8>::List {
            title: String::new(),
            items: vec![],
            selected: 0,
        };
        assert_eq!(action_for_key(&empty, KeyCode::Enter), None);

        let confirm = Screen::Confirm {
            title: String::from("C"),
            prompt: String::from("?"),
            on_confirm: 7_u8,
            on_cancel: 8_u8,
        };
        assert_eq!(action_for_key(&confirm, KeyCode::Char('y')), Some(7));
        assert_eq!(action_for_key(&confirm, KeyCode::Char('n')), Some(8));
        assert_eq!(action_for_key(&confirm, KeyCode::Enter), None);

        let log = Screen::<u8>::Log {
            title: String::new(),
            entries: vec![],
        };
        assert_eq!(action_for_key(&log, KeyCode::Enter), None);
        let table = Screen::<u8>::Table {
            title: String::new(),
            headers: vec![],
            rows: vec![],
        };
        assert_eq!(action_for_key(&table, KeyCode::Enter), None);
    }

    #[test]
    fn draw_screen_paints_the_snapshot_into_a_ratatui_buffer()
    -> Result<(), Box<dyn std::error::Error>> {
        use ratatui::{Terminal, backend::TestBackend};

        let screen = Screen::<u8>::Log {
            title: String::from("Activity"),
            entries: vec![String::from("started")],
        };
        let mut terminal = Terminal::new(TestBackend::new(24, 3))?;
        terminal.draw(|frame| draw_screen(frame, &screen))?;
        terminal.backend().assert_buffer_lines([
            format!("{:<24}", "=== [Log] Activity ==="),
            format!("{:<24}", "  001: started"),
            " ".repeat(24),
        ]);
        Ok(())
    }

    struct Override(&'static str);

    impl CustomTuiOverride<u8> for Override {
        fn ceiling_reason(&self) -> &'static str {
            self.0
        }

        fn render_custom(&self, view_model: &u8, width: u16) -> TerminalFrame {
            TerminalFrame {
                width,
                lines: vec![format!("custom {view_model}")],
            }
        }
    }

    #[test]
    fn custom_override_renders_only_with_the_named_ceiling_reason() {
        let allowed = render_custom_override(&Override(NAMED_CEILING_PREFIX), &7, 40);
        assert_eq!(
            allowed,
            Ok(TerminalFrame {
                width: 40,
                lines: vec![String::from("custom 7")],
            })
        );

        let refused = render_custom_override(&Override("because"), &7, 40);
        assert_eq!(
            refused,
            Err(MissingCeilingReasonError {
                provided_reason: "because",
            })
        );
    }
}
