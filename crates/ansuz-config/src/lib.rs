//! Layered, typed configuration (`ansuz-config`).
//!
//! One typed struct per app, filled from three layers where later layers win:
//! `Ansuz.toml`, then `ANSUZ_*` environment variables, then explicit overrides (CLI flags).
//! A missing or mistyped value fails at startup with a message naming the key.
//!
//! This is the only crate allowed to depend on `figment` (see `deny.toml`), and the only
//! sanctioned way to read configuration: `std::env::set_var` is banned in `clippy.toml`.

use std::path::Path;

use figment::{
    Figment,
    providers::{Env, Format, Serialized, Toml},
};
use serde::{Serialize, de::DeserializeOwned};

pub use figment::Error as ConfigError;

/// Loads `T` from `file` (skipped if it does not exist), then `ANSUZ_*` environment variables
/// (`__` separates nesting, e.g. `ANSUZ_DB__URL`), then `overrides`.
///
/// Give `overrides` optional fields marked `#[serde(skip_serializing_if = "Option::is_none")]`
/// so flags the user did not pass do not clobber lower layers.
///
/// # Errors
///
/// Returns [`ConfigError`] naming the key when a value is missing or has the wrong type.
#[allow(
    clippy::result_large_err,
    reason = "called once at startup; keeping figment's own error type lets callers use `?` directly"
)]
pub fn load<T: DeserializeOwned>(
    file: impl AsRef<Path>,
    overrides: impl Serialize,
) -> Result<T, ConfigError> {
    Figment::new()
        .merge(Toml::file(file))
        .merge(Env::prefixed("ANSUZ_").split("__"))
        .merge(Serialized::defaults(overrides))
        .extract()
}

#[cfg(test)]
mod tests {
    use figment::Jail;
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, PartialEq, Deserialize)]
    struct App {
        name: String,
        port: u16,
    }

    #[derive(Serialize)]
    struct Flags {
        #[serde(skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
    }

    const NO_FLAGS: Flags = Flags { port: None };

    #[test]
    #[allow(
        clippy::result_large_err,
        reason = "Jail::expect_with fixes the closure's error type to figment::Error"
    )]
    fn later_layers_win() {
        Jail::expect_with(|jail| {
            jail.create_file("Ansuz.toml", "name = \"fnf\"\nport = 8080")?;
            assert_eq!(load::<App>("Ansuz.toml", NO_FLAGS)?.port, 8080);

            jail.set_env("ANSUZ_PORT", "9000");
            assert_eq!(load::<App>("Ansuz.toml", NO_FLAGS)?.port, 9000);

            assert_eq!(
                load::<App>("Ansuz.toml", Flags { port: Some(1234) })?.port,
                1234
            );
            Ok(())
        });
    }

    #[test]
    #[allow(
        clippy::result_large_err,
        reason = "Jail::expect_with fixes the closure's error type to figment::Error"
    )]
    fn bad_or_missing_values_name_the_key() {
        Jail::expect_with(|jail| {
            jail.create_file("Ansuz.toml", "name = \"fnf\"")?;
            let missing = load::<App>("Ansuz.toml", NO_FLAGS)
                .err()
                .map(|e| e.to_string());
            assert!(missing.is_some_and(|m| m.contains("port")));

            jail.set_env("ANSUZ_PORT", "not-a-number");
            let wrong = load::<App>("Ansuz.toml", NO_FLAGS)
                .err()
                .map(|e| e.to_string());
            // figment names env-sourced keys the way the variable spells them (`PORT`).
            assert!(wrong.is_some_and(|m| m.to_lowercase().contains("port")));
            Ok(())
        });
    }
}
