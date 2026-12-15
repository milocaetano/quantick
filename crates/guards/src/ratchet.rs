//! The ratchet mechanism, once, for every guard that rations a measurable
//! quantity per file.
//!
//! [`size`](crate::size) rations production lines; [`context`](crate::context)
//! rations the bytes a file adds to every Claude session. Everything between
//! the measurement and the finding is shared: a data file of recorded
//! ceilings, a threshold below which a file needs no entry, a slack that asks
//! for a ceiling to be tightened when a file shrinks, a `!budget` line capping
//! the sum of every ceiling, and a `--tighten` that only ever moves numbers
//! down. That shared half is a [`Policy`]: a third ratchet is a constant, not
//! a copy.
//!
//! A policy does not own measurement; each guard measures its own tree and
//! hands the counts here.
//!
//! A raise is a file of its own, never an edit to the baseline. Beside every
//! baseline sits a raises directory ([`Policy::raises_dir`]); each file in it
//! holds signed deltas, `crates/ui-egui +239` and `!budget +239`, with a
//! comment saying why, and the parser adds them to the baseline's numbers, so
//! two branches cannot conflict. `--tighten` writes its cuts the same way;
//! `--tighten --fold` consolidates them into the baseline.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;

/// The line in a baseline that caps the *sum* of every recorded ceiling. A
/// directive, not a comment, because the parser strips comments.
pub const BUDGET_DIRECTIVE: &str = "!budget";

/// Lines another reader of the same baseline owns, which the ratchet parser
/// leaves to it: [`crate::extension_boundary`]'s `!shape` declarations and
/// [`crate::ui_free`]'s `!exempt` signatures. Only these two, so a typo still
/// fails as a malformed entry.
pub const SHAPE_DIRECTIVE: &str = "!shape";
pub const EXEMPT_DIRECTIVE: &str = "!exempt";

pub fn directive<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let rest = line.trim_start().strip_prefix(name)?;
    rest.starts_with(char::is_whitespace)
        .then(|| rest.trim_start())
}

pub fn foreign(line: &str) -> bool {
    [SHAPE_DIRECTIVE, EXEMPT_DIRECTIVE]
        .iter()
        .any(|name| directive(line, name).is_some())
}

/// What a baseline's raises directory is called: `x-baseline.txt` takes `x-baseline.d/`.
pub const RAISES_SUFFIX: &str = ".d";

/// What a guard's own walk measured, summed: the *measurement*, not
/// [`Baseline::recorded`], which is what the repository has signed for.
pub fn total(counts: &[(String, usize)]) -> usize {
    counts.iter().map(|(_, count)| count).sum()
}

/// [`total`], refused when the walk did not measure every path it tracks.
///
/// A sum over a walk that skipped something is smaller than the tree, which is
/// the flattering direction. Each line of `missed` names one path or directory
/// the walk could not measure; any at all turns the total into a failure.
pub fn complete_total(counts: &[(String, usize)], missed: &[String]) -> Result<usize, Unmeasured> {
    if missed.is_empty() {
        return Ok(total(counts));
    }
    Err(Unmeasured {
        missed: missed.to_vec(),
    })
}

/// A measurement that could not be taken, and why; [`Display`](std::fmt::Display) is the `--report` sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmeasured {
    /// One `"  <path>: <reason>"` line per path or directory the walk could not measure.
    pub missed: Vec<String>,
}

impl std::error::Error for Unmeasured {}

impl std::fmt::Display for Unmeasured {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} path(s) could not be measured:\n{}",
            self.missed.len(),
            self.missed.join("\n")
        )
    }
}

/// One recorded ceiling, with the position that lets [`Policy::tighten`] rewrite it.
#[derive(Debug, Clone)]
pub struct Entry {
    pub path: String,
    /// What this file has been signed for: the baseline's number plus every raise.
    pub ceiling: usize,
    /// Index into the baseline file's lines; `None` for an entry only a raise file names.
    pub line: Option<usize>,
}

/// The cap on the sum of every recorded ceiling, with its position for [`Policy::tighten`].
#[derive(Debug, Clone)]
pub struct Budget {
    pub allowed: usize,
    pub line: usize,
}

/// Everything a baseline file states: the per-file ceilings and the cap on their total.
#[derive(Debug)]
pub struct Baseline {
    pub entries: Vec<Entry>,
    /// Absent only when the directive is missing, which is itself a finding; not defaulted, or deleting the line would bypass the budget.
    pub budget: Option<Budget>,
    pub raise_files: Vec<String>,
}

impl Baseline {
    /// The recorded debt: the *ceilings*, not what files measure now. A file
    /// under its ceiling still spends the whole entry; [`Policy::slack`] bounds
    /// that gap.
    pub fn recorded(&self) -> usize {
        self.entries.iter().map(|entry| entry.ceiling).sum()
    }

    pub fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.path == path)
    }
}

/// One ratchet's numbers and wordings: what differs between the size and context guards.
pub struct Policy {
    /// The recorded ceilings, as a workspace-relative path.
    pub baseline_file: &'static str,
    /// The measurement above which a file must carry a baseline entry.
    pub threshold: usize,
    /// How far below its ceiling a tracked file may sit before the entry must be tightened.
    pub slack: usize,
    /// How far below the budget the recorded total may sit before the budget must come down.
    pub budget_slack: usize,
    /// How far *over* the budget the total may go before it is a finding. Zero
    /// when the budget sums permissions; non-zero when it sums measured bytes.
    pub budget_headroom: usize,
    /// What is being counted, as it reads inside a finding.
    pub unit: &'static str,
    /// What the guard asks for when a file is over its ceiling.
    pub remedy: &'static str,
    /// What it asks for when the recorded total is over budget.
    pub budget_remedy: &'static str,
    /// What it asks for when the recorded total has fallen *below* budget: one command, not [`Policy::budget_remedy`].
    pub budget_slack_remedy: &'static str,
    /// What it asks for when the baseline cannot be read as data.
    pub baseline_remedy: &'static str,
}

impl Policy {
    /// Read the ceilings and the budget. Comments and blank lines are skipped;
    /// anything else must be `path ceiling` or the [`BUDGET_DIRECTIVE`] line, so
    /// a typo cannot leave a file unguarded.
    pub fn baseline(&self, root: &Path) -> Result<Baseline, GuardError> {
        let file = root.join(self.baseline_file);
        let text =
            fs::read_to_string(&file).map_err(|e| GuardError::unreadable(file.display(), e))?;
        let name = self.baseline_file;
        let mut entries = Vec::new();
        let mut budget: Option<Budget> = None;
        for (line, raw) in text.lines().enumerate() {
            let content = raw.split('#').next().unwrap_or("").trim();
            if content.is_empty() || foreign(raw) {
                continue;
            }
            if let Some(rest) = content.strip_prefix(BUDGET_DIRECTIVE) {
                let allowed = rest.trim().parse::<usize>().map_err(|e| {
                    GuardError::located(
                        format!("{name}:{}", line + 1),
                        format!("`{}` is not a count: {e}", rest.trim()),
                    )
                })?;
                // Two budgets: one is a cap nothing enforces.
                if let Some(first) = &budget {
                    return Err(GuardError::located(
                        format!("{name}:{}", line + 1),
                        format!(
                            "a second `{BUDGET_DIRECTIVE}` — the first is on line {}, and only \
                             one of them could ever be the cap",
                            first.line + 1
                        ),
                    ));
                }
                budget = Some(Budget { allowed, line });
                continue;
            }
            let (path, ceiling) = content.rsplit_once(char::is_whitespace).ok_or_else(|| {
                GuardError::located(format!("{name}:{}", line + 1), "expected `path ceiling`")
            })?;
            let ceiling = ceiling.parse::<usize>().map_err(|e| {
                GuardError::located(
                    format!("{name}:{}", line + 1),
                    format!("`{ceiling}` is not a count: {e}"),
                )
            })?;
            let path = path.trim().to_owned();
            // A path listed twice is refused, not picked: [`Baseline::entry`]
            // answers from the first while [`Baseline::recorded`] sums both.
            if let Some(first) = entries.iter().find(|e: &&Entry| e.path == path) {
                return Err(GuardError::located(
                    format!("{name}:{}", line + 1),
                    format!(
                        "`{path}` is already recorded on line {} — only one of the two ceilings \
                         could ever be enforced",
                        first.line.map_or(0, |at| at + 1)
                    ),
                ));
            }
            entries.push(Entry {
                path,
                ceiling,
                line: Some(line),
            });
        }
        let raise_files = self.apply_raises(root, &mut entries, &mut budget)?;
        Ok(Baseline {
            entries,
            budget,
            raise_files,
        })
    }

    pub fn raises_dir(&self) -> String {
        let stem = self
            .baseline_file
            .strip_suffix(".txt")
            .unwrap_or(self.baseline_file);
        format!("{stem}{RAISES_SUFFIX}")
    }

    pub fn owns(&self, relative: &str) -> bool {
        relative == self.baseline_file
            || relative
                .strip_prefix(&self.raises_dir())
                .is_some_and(|rest| rest.starts_with('/'))
    }

    /// Add every raise file's deltas to the entries and the budget, in file
    /// name order. Returns the files applied. A missing directory is no raises.
    ///
    /// Each line is `path +N`, `path -N` or `!budget +N`; the sign is required,
    /// or a bare number would read as a ceiling.
    fn apply_raises(
        &self,
        root: &Path,
        entries: &mut Vec<Entry>,
        budget: &mut Option<Budget>,
    ) -> Result<Vec<String>, GuardError> {
        let dir = self.raises_dir();
        let listing = match fs::read_dir(root.join(&dir)) {
            Ok(listing) => listing,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(GuardError::unreadable(&dir, e)),
        };
        // Anything but a flat `.txt` file is refused, so a misnamed raise is never silently unapplied.
        let mut names = Vec::new();
        for item in listing {
            let item = item.map_err(|e| GuardError::unreadable(&dir, e))?;
            let name = item.file_name().to_string_lossy().into_owned();
            if !item.path().is_file() || !name.ends_with(".txt") {
                return Err(GuardError::located(
                    format!("{dir}/{name}"),
                    "a raise file is a flat `<branch>.txt`, with any `/` in the branch spelled `-`",
                ));
            }
            names.push(name);
        }
        names.sort();
        let mut applied = Vec::new();
        for name in names {
            let relative = format!("{dir}/{name}");
            let text = fs::read_to_string(root.join(&relative))
                .map_err(|e| GuardError::unreadable(&relative, e))?;
            for (line, raw) in text.lines().enumerate() {
                let content = raw.split('#').next().unwrap_or("").trim();
                if content.is_empty() {
                    continue;
                }
                let at = format!("{relative}:{}", line + 1);
                let (label, delta) = content
                    .rsplit_once(char::is_whitespace)
                    .ok_or_else(|| GuardError::located(&at, "expected `path +N` or `path -N`"))?;
                let label = label.trim();
                let raise = delta.strip_prefix('+');
                let cut = delta.strip_prefix('-');
                let Some(amount) = raise.or(cut) else {
                    return Err(GuardError::located(
                        &at,
                        format!(
                            "`{delta}` has no sign — a raise file states a change, `+N` or `-N`"
                        ),
                    ));
                };
                let amount = amount.parse::<usize>().map_err(|e| {
                    GuardError::located(&at, format!("`{delta}` is not a count: {e}"))
                })?;
                let shift = |from: usize| {
                    if raise.is_some() {
                        from.checked_add(amount)
                    } else {
                        from.checked_sub(amount)
                    }
                };
                let below_zero =
                    || GuardError::located(&at, format!("`{label} {delta}` takes it below zero"));
                if label == BUDGET_DIRECTIVE {
                    let Some(budget) = budget.as_mut() else {
                        return Err(GuardError::located(
                            &at,
                            format!(
                                "a `{BUDGET_DIRECTIVE}` change, but {} has no \
                                 `{BUDGET_DIRECTIVE}` line to change",
                                self.baseline_file
                            ),
                        ));
                    };
                    budget.allowed = shift(budget.allowed).ok_or_else(below_zero)?;
                    continue;
                }
                let index = match entries.iter().position(|entry| entry.path == label) {
                    Some(index) => index,
                    None => {
                        entries.push(Entry {
                            path: label.to_owned(),
                            ceiling: 0,
                            line: None,
                        });
                        entries.len() - 1
                    }
                };
                let entry = &mut entries[index];
                entry.ceiling = shift(entry.ceiling).ok_or_else(below_zero)?;
            }
            applied.push(relative);
        }
        // A cut to zero is how a raise file drops an entry.
        entries.retain(|entry| entry.ceiling > 0);
        Ok(applied)
    }

    pub fn cleaned(&self, finding: &Finding) -> bool {
        finding.cleanup
            && (finding.remedy == self.remedy || finding.remedy == self.budget_slack_remedy)
    }

    pub fn unparsed(&self, problem: impl std::fmt::Display) -> Finding {
        Finding::new(format!("  {problem}"), self.baseline_remedy)
    }

    /// How one measured file stands against its recorded ceiling; one owner of
    /// the verdict wording, so the scan and the edit-time hook agree.
    pub fn verdict(&self, entry: Option<&Entry>, path: &str, actual: usize) -> Option<Finding> {
        let unit = self.unit;
        match entry {
            Some(entry) if actual > entry.ceiling => Some(Finding::new(
                format!(
                    "  {path}: {actual} {unit}, ceiling {} (+{})",
                    entry.ceiling,
                    actual - entry.ceiling
                ),
                self.remedy,
            )),
            Some(entry) if entry.ceiling.saturating_sub(actual) > self.slack => Some(
                Finding::new(
                    format!(
                        "  {path}: down to {actual} from {} — good news, tighten the entry to \
                         {actual}",
                        entry.ceiling
                    ),
                    self.remedy,
                )
                .cleanup(),
            ),
            None if actual > self.threshold => Some(Finding::new(
                format!(
                    "  {path}: {actual} {unit}, over the {} threshold and absent from the \
                     baseline — add `{path} +{actual}` in a raise file in {}/",
                    self.threshold,
                    self.raises_dir()
                ),
                self.remedy,
            )),
            _ => None,
        }
    }

    pub fn stale(&self, path: &str) -> Finding {
        Finding::new(
            format!(
                "  {path}: in the baseline but no longer scanned — drop the stale entry with \
                 `{path} -<its ceiling>` in a raise file in {}/",
                self.raises_dir()
            ),
            self.remedy,
        )
        .cleanup()
    }

    /// How the total stands against the budget.
    ///
    /// `unrecorded` is what the guard measured in files that carry no entry. A
    /// guard passes `0` to keep the budget a pure statement of signed
    /// permissions, or a real sum when a file below the threshold still costs
    /// something the budget should see: otherwise a tracked file split into
    /// sub-threshold pieces lowers the recorded total while the real weight
    /// does not move. A real sum drifts with ordinary edits, which
    /// [`Policy::budget_slack`] absorbs.
    pub fn budget_verdict(&self, recorded: &Baseline, unrecorded: usize) -> Option<Finding> {
        let name = self.baseline_file;
        let total = recorded.recorded() + unrecorded;
        let Some(budget) = &recorded.budget else {
            return Some(Finding::new(
                format!(
                    "  {name}: no `{BUDGET_DIRECTIVE}` line — the tracked total is {total} \
                     and nothing caps it. Restore the directive at {total} or lower; deleting \
                     it is the one edit that switches pay-as-you-go off for every file at once"
                ),
                self.budget_remedy,
            ));
        };
        if total > budget.allowed + self.budget_headroom {
            return Some(Finding::new(
                format!(
                    "  {}: the tracked total is {total}, over the \
                     {BUDGET_DIRECTIVE} of {} (+{}) — this branch added weight without taking \
                     any away",
                    self.budget_source(recorded, budget),
                    budget.allowed,
                    total - budget.allowed
                ),
                self.budget_remedy,
            ));
        }
        if budget.allowed.saturating_sub(total) > self.budget_slack {
            return Some(
                Finding::new(
                    format!(
                        "  {}: the tracked total is {total}, down from the \
                     {BUDGET_DIRECTIVE} of {} — good news, tighten the budget to {total}",
                        self.budget_source(recorded, budget),
                        budget.allowed
                    ),
                    self.budget_slack_remedy,
                )
                .cleanup(),
            );
        }
        None
    }

    /// Every way a set of measurements and the recorded baseline disagree.
    ///
    /// `seen` answers "is this path still there?", not "did it measure?": a
    /// file that could not be decoded is present, so its entry is not stale.
    pub fn against(
        &self,
        recorded: &Baseline,
        counts: &[(String, usize)],
        unrecorded: usize,
        seen: &dyn Fn(&str) -> bool,
    ) -> Vec<Finding> {
        let mut findings: Vec<Finding> = counts
            .iter()
            .filter_map(|(path, actual)| self.verdict(recorded.entry(path), path, *actual))
            .collect();
        findings.extend(self.budget_verdict(recorded, unrecorded));
        findings.extend(
            recorded
                .entries
                .iter()
                .filter(|entry| !seen(&entry.path))
                .map(|entry| self.stale(&entry.path)),
        );
        findings
    }

    /// Rewrite entries more than [`Policy::slack`] below their ceiling to their
    /// actual size. Growth is untouched: that is the decision a human signs.
    ///
    /// The cut is a raise file named for the checked-out branch; a second run
    /// appends to it. A branch whose cut overshoots after merging main deletes
    /// its cut file and runs `--tighten` again.
    /// Returns one line per number cut.
    pub fn tighten(
        &self,
        root: &Path,
        counts: &[(String, usize)],
        unrecorded: usize,
    ) -> Result<Vec<String>, GuardError> {
        self.tighten_where(root, counts, unrecorded, &|_| true)
    }

    /// [`Policy::tighten`] for a budget covering only some entries: every entry
    /// is tightened, but only those `budgeted` accepts count toward the budget.
    pub fn tighten_where(
        &self,
        root: &Path,
        counts: &[(String, usize)],
        unrecorded: usize,
        budgeted: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<String>, GuardError> {
        let recorded = self.baseline(root)?;
        let mut applied = Vec::new();
        let mut cuts = Vec::new();

        // The total as it will stand after every cut, seeded with what the guard measured outside the baseline.
        let mut tightened_total = unrecorded;

        for entry in &recorded.entries {
            // An entry with no measured file keeps its ceiling and still spends it, so a deleted file cannot finance a raise.
            let lowered = counts
                .iter()
                .find(|(path, _)| path == &entry.path)
                .map(|(_, actual)| *actual)
                .filter(|actual| entry.ceiling.saturating_sub(*actual) > self.slack);
            if budgeted(&entry.path) {
                tightened_total += lowered.unwrap_or(entry.ceiling);
            }
            if let Some(actual) = lowered {
                applied.push(format!("  {}: {} -> {actual}", entry.path, entry.ceiling));
                cuts.push(format!("{} -{}", entry.path, entry.ceiling - actual));
            }
        }

        // The budget follows the ceilings down and **only** down, or `--tighten`
        // would sign a raise for a person; and only once the gap is a finding,
        // as in `budget_verdict`.
        if let Some(budget) = &recorded.budget
            && budget.allowed.saturating_sub(tightened_total) > self.budget_slack
        {
            applied.push(format!(
                "  {BUDGET_DIRECTIVE}: {} -> {tightened_total}",
                budget.allowed
            ));
            cuts.push(format!(
                "{BUDGET_DIRECTIVE} -{}",
                budget.allowed - tightened_total
            ));
        }

        if cuts.is_empty() {
            return Ok(applied);
        }
        let dir = root.join(self.raises_dir());
        fs::create_dir_all(&dir).map_err(|e| GuardError::unwritable(dir.display(), e))?;
        let file = dir.join(format!("{}.txt", branch_slug(root)));
        let mut text = fs::read_to_string(&file).unwrap_or_default();
        text.push_str("# Written by `cargo run -p quantick-guards -- --tighten`: these shrank.\n");
        for cut in &cuts {
            text.push_str(cut);
            text.push('\n');
        }
        fs::write(&file, text).map_err(|e| GuardError::unwritable(file.display(), e))?;
        Ok(applied)
    }

    fn budget_source(&self, recorded: &Baseline, budget: &Budget) -> String {
        let at = format!("{}:{}", self.baseline_file, budget.line + 1);
        match recorded.raise_files.len() {
            0 => at,
            raised => format!("{at} plus {raised} raise file(s) in {}/", self.raises_dir()),
        }
    }
}

/// The checked-out branch as a raise file's name, `/` spelled `-`, read from
/// the worktree's own `HEAD`; `tighten-<commit>` on a detached `HEAD`, and
/// `tighten` with no repository at all.
///
/// Read, not asked of `git`: this crate has no dependencies and runs no
/// processes. A worktree's `.git` is a file pointing at its git directory.
fn branch_slug(root: &Path) -> String {
    let dot_git = root.join(".git");
    let git_dir = match fs::read_to_string(&dot_git) {
        Ok(pointer) => pointer
            .trim()
            .strip_prefix("gitdir:")
            .map(|dir| Path::new(dir.trim()).to_path_buf()),
        Err(_) => Some(dot_git),
    };
    git_dir
        .and_then(|dir| fs::read_to_string(dir.join("HEAD")).ok())
        .map(|head| match head.trim().strip_prefix("ref: refs/heads/") {
            Some(branch) => branch.replace('/', "-"),
            // A detached HEAD names its commit, so runs on different commits write different files.
            None => format!("tighten-{}", head.trim().get(..8).unwrap_or("detached")),
        })
        .unwrap_or_else(|| "tighten".to_owned())
}

#[cfg(test)]
#[path = "ratchet_tests.rs"]
mod ratchet_tests;
