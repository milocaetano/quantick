//! What a start hands to the process of a plugin, and what is kept out of its
//! log. Who keeps the settings is the shell's to say ([`set_child_settings`]):
//! this crate reads no store.

use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use quantick_sources::plugin::{ChildSettings, MIN_SECRET_BYTES, PluginManifest, Secret};

/// What one start of `manifest`'s plugin is handed, told its data folder and
/// its own folder.
pub type ChildSettingsSource =
    Box<dyn Fn(&PluginManifest, &Path, &Path) -> ChildSettings + Send + Sync>;

static SOURCE: OnceLock<ChildSettingsSource> = OnceLock::new();

/// Name who says what each later start is handed; the first call stands.
pub fn set_child_settings(source: ChildSettingsSource) {
    let _ = SOURCE.set(source);
}

pub(crate) fn for_start(
    manifest: &PluginManifest,
    data_dir: Option<&Path>,
    install_dir: &Path,
) -> ChildSettings {
    match (SOURCE.get(), data_dir) {
        (Some(source), Some(data_dir)) => source(manifest, data_dir, install_dir),
        _ => ChildSettings::default(),
    }
}

/// Set `settings` in the environment of `command`, the one place a secret
/// goes, and keep the secrets to find them in its log lines.
pub(crate) fn hand_over(settings: ChildSettings, command: &mut Command) -> Scrub {
    command.envs(settings.env);
    for (name, secret) in &settings.secrets {
        if let Ok(value) = std::str::from_utf8(secret.expose()) {
            command.env(name, value);
        }
    }
    let handed = settings.secrets.into_iter().map(|(_, secret)| secret);
    let secrets = handed
        .chain(settings.inherited)
        // A shorter one would blank ordinary words.
        .filter(|secret| secret.expose().len() >= MIN_SECRET_BYTES)
        .collect();
    Scrub { secrets }
}

/// The secrets of one process, held as long as its log is read; each is wiped
/// when that ends. The copies the environment holds are not wiped.
#[derive(Default)]
pub(crate) struct Scrub {
    secrets: Vec<Secret>,
}

impl Scrub {
    /// Blank every byte of `line` that is part of a secret, written verbatim.
    /// `cut` says the line stops at the read limit, so its end may be the
    /// start of one.
    pub(crate) fn line(&self, line: &mut Vec<u8>, cut: bool) {
        // All found before any is blanked: two may overlap.
        let mut found = Vec::new();
        let mut longest = 1;
        for secret in &self.secrets {
            let bytes = secret.expose();
            longest = longest.max(bytes.len());
            let windows = line.windows(bytes.len()).enumerate();
            let matches = windows.filter(|(_, window)| *window == bytes);
            found.extend(matches.map(|(at, _)| (at, at + bytes.len())));
        }
        found.sort_unstable();
        let mut joined: Vec<(usize, usize)> = Vec::new();
        for (start, end) in found {
            match joined.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => joined.push((start, end)),
            }
        }
        for (start, end) in joined.into_iter().rev() {
            line.splice(start..end, *b"***");
        }
        if cut {
            line.truncate(line.len().saturating_sub(longest - 1));
        }
    }
}
