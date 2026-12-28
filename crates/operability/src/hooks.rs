//! The declaration half of the launch-hook registry, and the shared
//! readers over it: [`catalog`] and [`names`] join owner tables, and
//! [`CapturedInputs`] holds the values a composition root read for them.
//!
//! A *hook* is a `QUANTICK_*` environment variable the application reads to put
//! itself into a state a hand would otherwise have to click it into. Each
//! module that reads one declares it in its own `HOOKS` slice, beside the read;
//! `quantick-ui-egui`'s `hooks` module owns the `OWNERS` table that lists every
//! such slice, the `NOT_HOOKS` allowlist, and the startup warning for a
//! `QUANTICK_*` nothing declares. That module is where the story is written
//! down — read it first.
//!
//! The type and the macro sit at the lowest level that declares a hook: the
//! feed adapters and the headless launch scenario both declare here, and
//! neither may depend on the other. `quantick-feed` and `quantick-ui-egui`
//! re-export both, so the registry keeps exactly one definition of each.

/// One hook, declared where it is read.
///
/// Its description is written once, above its name in [`declare_hooks!`];
/// [`registry`] prints it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HookSpec {
    /// The environment variable, exactly as the application reads it.
    pub name: &'static str,
    /// What the hook reaches and the values it takes. Empty without this
    /// crate's `harness` feature, so a default binary carries no description.
    pub description: &'static str,
}

impl HookSpec {
    /// Declare a hook by the name the application reads, with its description.
    #[must_use]
    pub const fn new(name: &'static str, description: &'static str) -> Self {
        Self { name, description }
    }
}

/// Declare the launch hooks a module reads.
///
/// One row per hook where the reads are, its description above its name; a row
/// without a description does not compile:
///
/// ```ignore
/// crate::hooks::declare_hooks![
///     /// `=plain|undo`: the acknowledgement toast on screen
///     "QUANTICK_TOAST"
/// ];
/// ```
///
/// A macro rather than a hand-written `const` in forty files because that is
/// what "a registration line" means here. The doc comment, the type, the
/// visibility and the `use` are the same in every one of them, so writing them
/// out forty times spends the size ratchet's budget on boilerplate and gives a
/// reader forty chances to write a subtly different one.
///
/// The slice is `pub` because `quantick-ui-egui`'s `OWNERS` table names slices
/// declared in other crates. In the application — a binary with no library
/// target — `pub` and `pub(crate)` reach the same set of callers.
#[macro_export]
macro_rules! declare_hooks {
    ($($(#[doc = $line:literal])+ $name:literal),+ $(,)?) => {
        /// The launch hooks this module reads; see `quantick-ui-egui`'s `hooks`.
        pub const HOOKS: &[$crate::hooks::HookSpec] =
            &[$($crate::hooks::HookSpec::new($name, $crate::hook_description!($($line)+))),+];
    };
}

/// A [`declare_hooks!`] row's description, one source line to a line.
#[cfg(feature = "harness")]
#[doc(hidden)]
#[macro_export]
macro_rules! hook_description {
    ($($line:literal)+) => { concat!($($line, "\n"),+) };
}

/// Dropped: a default build must carry no description text.
#[cfg(not(feature = "harness"))]
#[doc(hidden)]
#[macro_export]
macro_rules! hook_description {
    ($($line:literal)+) => {
        ""
    };
}

pub use declare_hooks;

/// Every hook in `owners`, with the file that owns it, in name order.
#[must_use]
pub fn catalog<'a>(owners: &[(&'a str, &'a [HookSpec])]) -> Vec<(&'a str, &'a HookSpec)> {
    let mut out: Vec<(&str, &HookSpec)> = owners
        .iter()
        .flat_map(|(path, specs)| specs.iter().map(move |spec| (*path, spec)))
        .collect();
    out.sort_by_key(|(_, spec)| spec.name);
    out
}

/// The list `quantick-app --dump-hook-registry` prints: one line per hook, in
/// name order, with its owner and its description.
#[must_use]
pub fn registry(owners: &[(&str, &[HookSpec])]) -> String {
    let mut out = String::new();
    for (path, spec) in catalog(owners) {
        let words: Vec<&str> = spec.description.split_whitespace().collect();
        out.push_str(&format!("{} ({path}): {}\n", spec.name, words.join(" ")));
    }
    out
}

/// Every hook name `owners` declares.
#[must_use]
pub fn names(owners: &[(&str, &[HookSpec])]) -> std::collections::BTreeSet<&'static str> {
    owners
        .iter()
        .flat_map(|(_, specs)| specs.iter().map(|spec| spec.name))
        .collect()
}

/// Hook values a composition root captured once, by the names its owners
/// declare; owners ask it by name rather than reading the process environment.
///
/// Holds every declared name, set or not, so asking for a name no owner
/// declares is a bug caught in a debug build rather than a hook that silently
/// never fires.
#[derive(Debug, Default, Clone)]
pub struct CapturedInputs(std::collections::BTreeMap<&'static str, Option<String>>);

impl CapturedInputs {
    /// Read each name `owners` declare, once, through `lookup`; a value that
    /// is not Unicode counts as unset. Takes the owner table [`names`] does.
    pub fn capture(
        owners: &[(&str, &[HookSpec])],
        mut lookup: impl FnMut(&str) -> Option<std::ffi::OsString>,
    ) -> Self {
        let mut out = std::collections::BTreeMap::new();
        for spec in owners.iter().flat_map(|(_, specs)| specs.iter()) {
            let value = lookup(spec.name).and_then(|value| value.into_string().ok());
            let fresh = out.insert(spec.name, value).is_none();
            debug_assert!(fresh, "{} is declared by two owners", spec.name);
        }
        Self(out)
    }

    /// Inputs stated outright as `(name, value)` pairs, for `owners`' names.
    #[must_use]
    pub fn from_pairs(owners: &[(&str, &[HookSpec])], pairs: &[(&str, &str)]) -> Self {
        Self::capture(owners, |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).into())
        })
    }

    /// Every name the launch set, with its value.
    pub fn set_values(&self) -> impl Iterator<Item = (&'static str, &str)> {
        (self.0.iter()).filter_map(|(name, value)| Some((*name, value.as_deref()?)))
    }

    /// The captured value of `name`, when the launch set one.
    #[must_use]
    pub fn var(&self, name: &str) -> Option<String> {
        debug_assert!(
            self.0.is_empty() || self.0.contains_key(name),
            "{name} is not a captured input; declare it with its owner"
        );
        self.0.get(name).cloned().flatten()
    }
}

/// The `=1` shape most switch hooks share: the value exactly, untrimmed.
///
/// Exactly, because that is what each of these hooks did before they were
/// collected and the move changed no behaviour. Two of their neighbours —
/// `QUANTICK_AVWAP_DEMO` and `QUANTICK_FRVP_DEMO_SELECT` — trim first, an
/// inconsistency inherited rather than introduced; making them agree is a
/// change to what the hooks accept and belongs to a change that says so.
#[must_use]
pub fn flag(inputs: &CapturedInputs, name: &str) -> bool {
    inputs.var(name).is_some_and(|value| value == "1")
}

/// What one frame's tick of a budgeted hook came to.
///
/// A struct with defaulting fields: a budgeted hook that later needs to
/// report a third thing gains a field here that defaults to `false`, and
/// every existing caller keeps meaning what it meant.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HookFrame {
    /// This frame spent the last of the budget, and the hook has disarmed
    /// itself. The caller logs its own give-up sentence: only it knows what
    /// the chart was holding at the time.
    pub gave_up: bool,
}

/// A hook that owes some number of things and has a frame budget to wait in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budgeted<T> {
    /// What is still owed: pages, spans, or the ending whose sentence is held.
    pub owed: T,
    /// Frames left to wait for the application to be ready for it.
    pub frames: u32,
}

impl<T> Budgeted<T> {
    /// Spend one frame of budget. `None` means the budget just ran out and the
    /// caller should disarm.
    #[must_use]
    pub fn spend_frame(mut self) -> Option<Self> {
        self.frames = self.frames.checked_sub(1)?;
        Some(self)
    }
}

/// Spend one frame of a budgeted hook, disarming it when the budget runs out.
/// An unarmed hook never gave up, because it never waited.
pub fn spend<T: Copy>(hook: &mut Option<Budgeted<T>>) -> HookFrame {
    let Some(armed) = *hook else {
        return HookFrame::default();
    };
    *hook = armed.spend_frame();
    HookFrame {
        gave_up: hook.is_none(),
    }
}

#[cfg(test)]
mod tests;
