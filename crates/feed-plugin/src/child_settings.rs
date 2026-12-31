//! What a start hands to the process of a plugin, and what is kept out of its
//! log. Who keeps the settings is the shell's to say ([`set_child_settings`]):
//! this crate reads no store.

use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use quantick_sources::plugin::{ChildSettings, MIN_SECRET_BYTES, PluginManifest};
use sha2::{Digest as _, Sha256};

/// What one start of `manifest`'s plugin is handed, told its data folder and
/// the file `--config` would name.
pub type ChildSettingsSource =
    Box<dyn Fn(&PluginManifest, &Path, Option<&Path>) -> ChildSettings + Send + Sync>;

static SOURCE: OnceLock<ChildSettingsSource> = OnceLock::new();

/// Name who says what each later start is handed; the first call stands.
pub fn set_child_settings(source: ChildSettingsSource) {
    let _ = SOURCE.set(source);
}

pub(crate) fn for_start(
    manifest: &PluginManifest,
    data_dir: Option<&Path>,
    config: Option<&Path>,
) -> ChildSettings {
    match (SOURCE.get(), data_dir) {
        (Some(source), Some(data_dir)) => source(manifest, data_dir, config),
        _ => ChildSettings::default(),
    }
}

/// Set `settings` in the environment of `command`, the one place a secret
/// goes, and keep of each secret only what finds it again in a log line.
pub(crate) fn hand_over(settings: ChildSettings, command: &mut Command) -> Scrub {
    command.envs(settings.env);
    let mut marks = Vec::new();
    for (name, secret) in &settings.secrets {
        // One that is not text was not saved by quantick: not handed over.
        if let Ok(value) = std::str::from_utf8(secret.expose()) {
            command.env(name, value);
        }
    }
    let handed = settings.secrets.iter().map(|(_, secret)| secret);
    for secret in handed.chain(&settings.inherited) {
        let bytes = secret.expose();
        // A shorter one would blank ordinary words.
        if bytes.len() >= MIN_SECRET_BYTES {
            marks.push((bytes.len(), Sha256::digest(bytes).into()));
        }
    }
    // The longest first, so that one inside another does not leave the rest.
    marks.sort_by_key(|mark: &(usize, [u8; 32])| std::cmp::Reverse(mark.0));
    Scrub { marks }
}

/// The secrets of one process as length and digest: the text itself is not
/// held while the process runs.
#[derive(Default)]
pub(crate) struct Scrub {
    marks: Vec<(usize, [u8; 32])>,
}

impl Scrub {
    /// Blank every secret in `line`. `cut` says it stops at the read limit,
    /// so its end may be the start of one.
    pub(crate) fn line(&self, line: &mut Vec<u8>, cut: bool) {
        for (length, digest) in &self.marks {
            let mut at = 0;
            while at + length <= line.len() {
                if Sha256::digest(&line[at..at + length])[..] == digest[..] {
                    line.splice(at..at + length, *b"***");
                    at += 3;
                } else {
                    at += 1;
                }
            }
        }
        if cut {
            let longest = self.marks.first().map_or(1, |mark| mark.0);
            line.truncate(line.len().saturating_sub(longest - 1));
        }
    }
}
