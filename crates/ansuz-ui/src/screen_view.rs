//! [`ScreenView`]: renders any [`Screen`] as Dioxus elements, for the web SPA and the desktop
//! webview alike. One component, so a standard screen needs no per-screen markup.

#![allow(
    unused_qualifications,
    reason = "the rsx! macro expands to fully qualified paths"
)]

use ansuz_core::Screen;
use dioxus::prelude::*;

/// Renders `screen` and reports the user's choice through `on_action`.
///
/// A form shows its fields read-only: the `Screen` vocabulary carries no field-edit action, so an
/// app that needs editable inputs writes its own component for that screen.
#[component]
pub fn ScreenView<A: Clone + PartialEq + 'static>(
    screen: Screen<A>,
    on_action: EventHandler<A>,
) -> Element {
    match screen {
        Screen::Form {
            title,
            fields,
            on_submit,
        } => rsx! {
            form {
                class: "ansuz-form",
                onsubmit: move |event| {
                    event.prevent_default();
                    on_action.call(on_submit.clone());
                },
                h2 { "{title}" }
                for field in fields {
                    label {
                        "{field.label}"
                        input { readonly: true, value: "{field.value}" }
                    }
                }
                button { r#type: "submit", "Submit" }
            }
        },
        Screen::List {
            title,
            items,
            selected,
        } => {
            let rows = items.into_iter().enumerate().map(|(index, item)| {
                let class = if index == selected { "selected" } else { "" };
                rsx! {
                    li { key: "{index}", class: "{class}",
                        button { onclick: move |_| on_action.call(item.on_select.clone()), "{item.label}" }
                    }
                }
            });
            rsx! {
                section { class: "ansuz-list",
                    h2 { "{title}" }
                    ul { {rows} }
                }
            }
        }
        Screen::Table {
            title,
            headers,
            rows,
        } => rsx! {
            section { class: "ansuz-table",
                h2 { "{title}" }
                table {
                    thead {
                        tr {
                            for header in headers {
                                th { "{header}" }
                            }
                        }
                    }
                    tbody {
                        for row in rows {
                            tr {
                                for cell in row {
                                    td { "{cell}" }
                                }
                            }
                        }
                    }
                }
            }
        },
        Screen::Confirm {
            title,
            prompt,
            on_confirm,
            on_cancel,
        } => rsx! {
            section { class: "ansuz-confirm",
                h2 { "{title}" }
                p { "{prompt}" }
                button { onclick: move |_| on_action.call(on_confirm.clone()), "Confirm" }
                button { onclick: move |_| on_action.call(on_cancel.clone()), "Cancel" }
            }
        },
        Screen::Log { title, entries } => rsx! {
            section { class: "ansuz-log",
                h2 { "{title}" }
                ol {
                    for entry in entries {
                        li { "{entry}" }
                    }
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use ansuz_core::{FormField, ListItem};

    use super::*;

    fn html(screen: Screen<u8>) -> String {
        #[derive(Props, Clone, PartialEq)]
        struct Root {
            screen: Screen<u8>,
        }
        #[component]
        fn Host(props: Root) -> Element {
            rsx! { ScreenView::<u8> { screen: props.screen.clone(), on_action: move |_| {} } }
        }
        let mut dom = VirtualDom::new_with_props(Host, Root { screen });
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn every_screen_shape_renders_its_content() {
        let form = html(Screen::Form {
            title: String::from("Sign In"),
            fields: vec![FormField {
                label: String::from("Handle"),
                value: String::from("ragu"),
            }],
            on_submit: 1,
        });
        assert!(form.contains("Sign In") && form.contains("Handle") && form.contains("ragu"));
        assert!(form.contains("Submit") && form.contains("readonly"));

        let list = html(Screen::List {
            title: String::from("Tasks"),
            items: vec![
                ListItem {
                    label: String::from("first"),
                    on_select: 1,
                },
                ListItem {
                    label: String::from("second"),
                    on_select: 2,
                },
            ],
            selected: 1,
        });
        assert!(list.contains("Tasks") && list.contains("first") && list.contains("second"));
        assert_eq!(list.matches("selected").count(), 1);

        let table = html(Screen::Table {
            title: String::from("Orders"),
            headers: vec![String::from("Id")],
            rows: vec![vec![String::from("42")]],
        });
        assert!(table.contains("<th") && table.contains("Id") && table.contains("42"));

        let confirm = html(Screen::Confirm {
            title: String::from("Delete"),
            prompt: String::from("Remove item?"),
            on_confirm: 1,
            on_cancel: 2,
        });
        assert!(confirm.contains("Remove item?") && confirm.contains("Confirm"));
        assert!(confirm.contains("Cancel"));

        let log = html(Screen::Log {
            title: String::from("Activity"),
            entries: vec![String::from("started")],
        });
        assert!(log.contains("Activity") && log.contains("started"));
    }
}
