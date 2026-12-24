// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT
//! Which desktop a program runs in, as `XDG_CURRENT_DESKTOP` names it: a list
//! of names separated by `:`, the session's own first. big-compositor's
//! session file sets `big-compositor:big`.

/// Whether `desktops`, a value of `XDG_CURRENT_DESKTOP`, names
/// big-compositor's session.
#[must_use]
pub fn names_big_compositor(desktops: &str) -> bool {
    desktops.split(':').any(|name| name == "big-compositor")
}

/// Whether this process runs in big-compositor's session.
#[must_use]
pub fn on_big_compositor() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktops| names_big_compositor(&desktops))
}

/// Whether the side of a settings window wears the desktop's color and picture:
/// in big-compositor's session, unless the person gave it back to the theme on
/// the desktop's "Colors and themes" page.
#[must_use]
pub fn painted_side() -> bool {
    on_big_compositor() && shell_allows("/appearance/painted_side")
}

/// Whether the desktop's own settings leave the choice at `key` on, a JSON pointer
/// into its configuration such as `/audio/volume_feedback`. For a choice the
/// desktop ships on: only an explicit `false` turns it off, and a settings file
/// that is missing, or that cannot be read, which is logged, leaves it on.
#[must_use]
pub fn shell_allows(key: &str) -> bool {
    /// It holds every setting of the desktop.
    const MAX_SETTINGS_BYTES: u64 = 4 * 1024 * 1024;
    let path = crate::settings::config_home().join("big-shell/settings.json");
    match crate::file_io::read_bounded_if_exists(&path, MAX_SETTINGS_BYTES) {
        Ok(settings) => settings.is_none_or(|settings| allows(&settings, key)),
        Err(error) => {
            log::warn!("{}: {error}", path.display());
            true
        }
    }
}

fn allows(settings: &[u8], key: &str) -> bool {
    match serde_json::from_slice::<serde_json::Value>(settings) {
        Ok(settings) => {
            settings.pointer(&format!("/settings/shell_config{key}"))
                != Some(&serde_json::Value::Bool(false))
        }
        Err(error) => {
            log::warn!("the desktop's settings file: {error}");
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{allows, names_big_compositor};

    /// The desktop writes no key that holds its default.
    #[test]
    fn choice_on_unless_refused() {
        for (settings, painted) in [
            (
                r#"{"_version":1,"settings":{"shell_config":{"appearance":{"painted_side":false}}}}"#,
                false,
            ),
            (
                r#"{"_version":1,"settings":{"shell_config":{"appearance":{"painted_side":true}}}}"#,
                true,
            ),
            (r#"{"_version":1,"settings":{"shell_config":{}}}"#, true),
            ("", true),
        ] {
            assert_eq!(
                allows(settings.as_bytes(), "/appearance/painted_side"),
                painted,
                "{settings}"
            );
        }
    }

    /// big-compositor's session is told by its whole name anywhere in the
    /// list; KWin's, a longer name that starts like it and an empty list
    /// are not it.
    #[test]
    fn big_compositor_named_whole() {
        for (desktops, named) in [
            ("big-compositor:big", true),
            ("big:big-compositor", true),
            ("big-compositor", true),
            ("KDE", false),
            ("big-compositor-test", false),
            ("", false),
        ] {
            assert_eq!(names_big_compositor(desktops), named, "{desktops:?}");
        }
    }
}
