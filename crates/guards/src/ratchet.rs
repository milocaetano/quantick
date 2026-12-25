//! Recorded ceilings, once, for every guard that caps a measurable quantity.
//!
//! [`app_lines`](crate::app_lines), [`ui_test_lines`](crate::ui_test_lines) and the root caps of
//! [`extension_boundary`](crate::extension_boundary) are caps; [`docking`](crate::docking) counts
//! the old ways a capability docks. Everything between the measurement and the finding is shared
//! here as a [`Policy`]: recorded ceilings, a threshold below which a file needs no entry, and a
//! `!budget` line capping the sum of every ceiling. Going over a ceiling is a finding; a number
//! that fell asks for nothing, and `--tighten` lowers a ceiling for whoever wants it lowered.
//!
//! A policy does not own measurement: each guard measures its own tree and hands the counts here.
//!
//! A raise is a file of its own in the raises directory ([`Policy::raises_dir`]), never an edit to
//! the baseline, so two branches cannot conflict on one line. Each file holds signed deltas, `path
//! +239` and `!budget +239`, with the comment saying why, and the parser adds them to the numbers
//! the baseline records. A baseline of one entry has no `!budget` line: the entry is its own
//! budget, so a raise is the entry's line alone, and a cut to zero leaves a budget of zero.
//! `--tighten` writes its cuts the same way; `--tighten --fold` consolidates them into the
//! baseline.

use std::fs;
use std::path::Path;

use crate::Finding;
use crate::error::GuardError;

/// The line in a baseline that caps the *sum* of every recorded ceiling.
///
/// A directive rather than a comment, because the parser strips comments and a budget it cannot see
/// stops existing.
pub const BUDGET_DIRECTIVE: &str = "!budget";

/// Lines another reader of the same baseline owns, which the ratchet parser
/// leaves to it: [`crate::extension_boundary`]'s `!shape` declarations. Only
/// these, so a typo still fails as a malformed entry rather than vanishing.
pub const SHAPE_DIRECTIVE: &str = "!shape";

/// What follows `name` on a baseline line opening with it and whitespace.
pub fn directive<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let rest = line.trim_start().strip_prefix(name)?;
    rest.starts_with(char::is_whitespace)
        .then(|| rest.trim_start())
}

/// Whether a baseline line opens with [`SHAPE_DIRECTIVE`].
pub fn foreign(line: &str) -> bool {
    directive(line, SHAPE_DIRECTIVE).is_some()
}

/// What a guard's own walk measured, summed.
///
/// The *measurement*, not [`Baseline::recorded`]: the budget caps what the repository has signed
/// for, this is what its files weigh, and the gap is the debt `--tighten` has yet to write off.
pub fn total(counts: &[(String, usize)]) -> usize {
    counts.iter().map(|(_, count)| count).sum()
}

/// [`total`], refused when the walk did not measure every path it tracks.
///
/// A sum over a walk that skipped something is smaller than the tree, which is the flattering
/// direction. Each line of `missed` names one path or directory the walk could not measure; any at
/// all turns the total into a failure the caller has to print as one.
pub fn complete_total(counts: &[(String, usize)], missed: &[String]) -> Result<usize, Unmeasured> {
    if missed.is_empty() {
        return Ok(total(counts));
    }
    Err(Unmeasured {
        missed: missed.to_vec(),
    })
}

/// A measurement that could not be taken, and why.
///
/// Typed so a caller can enumerate what was missed without parsing prose;
/// [`Display`](std::fmt::Display) gives the sentence `--report` prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmeasured {
    /// One `"  <path>: <reason>"` line per path or directory the walk could
    /// not measure, in the order the walk met them.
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

/// One recorded ceiling, with the position that lets [`Policy::tighten`]
/// rewrite it.
#[derive(Debug, Clone)]
pub struct Entry {
    /// Workspace-relative path, with forward slashes.
    pub path: String,
    /// What this file has been signed for: the baseline's number plus every
    /// raise.
    pub ceiling: usize,
    /// Index into the baseline file's lines, so a rewrite touches the number
    /// and leaves every comment where its author put it. `None` for an entry
    /// only a raise file names.
    pub line: Option<usize>,
}

/// The cap on the sum of every recorded ceiling, with the position that lets
/// [`Policy::tighten`] rewrite it.
#[derive(Debug, Clone)]
pub struct Budget {
    /// The signed total.
    pub allowed: usize,
    /// Index into the baseline file's lines; `None` when the baseline holds
    /// one entry and no `!budget` line, so the entry is the budget.
    pub line: Option<usize>,
}

/// Everything a baseline file states: the per-file ceilings, and the cap on
/// their total.
#[derive(Debug)]
pub struct Baseline {
    /// Every `path ceiling` pair, in file order.
    pub entries: Vec<Entry>,
    /// Absent only when the directive is missing, which is itself a finding: a default would make
    /// deleting the line the cheapest way past the budget.
    pub budget: Option<Budget>,
    /// Every raise file applied, workspace-relative, in name order.
    pub raise_files: Vec<String>,
}

impl Baseline {
    /// The recorded debt: the sum of the ceilings, not of the counts. The budget rations
    /// *permission* to be large, so a file under its ceiling spends the whole entry until the entry
    /// is tightened.
    pub fn recorded(&self) -> usize {
        self.entries.iter().map(|entry| entry.ceiling).sum()
    }

    /// The entry for one path, if it has one.
    pub fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.path == path)
    }
}

/// One ratchet's numbers and wordings: everything that differs between the
/// guards that ration, and nothing that does not.
pub struct Policy {
    /// The recorded ceilings, as a workspace-relative path.
    pub baseline_file: &'static str,
    /// The `[section]` inside [`Policy::baseline_file`], and the `<section>--`
    /// filename prefix inside `raises/`.
    pub section: &'static str,
    /// The measurement above which a file must carry a baseline entry. Files below it are not
    /// tracked, so ordinary edits touch no baseline.
    pub threshold: usize,
    /// Whether the raise files in [`Policy::raises_dir`] move this policy's
    /// numbers. `false` for a cap that is never raised: a raise file named
    /// for it, such as one an older branch still carries, is left unread.
    pub raised: bool,
    /// How far below its ceiling a tracked file may sit before `--tighten`
    /// lowers the entry.
    pub slack: usize,
    /// How far below the budget the recorded total may sit before
    /// `--tighten` lowers the budget too.
    pub budget_slack: usize,
    /// How far *over* the budget the total may go before it is a finding.
    ///
    /// Zero for a ratchet whose budget sums permissions, since a ceiling raise is deliberate.
    /// Non-zero for one that sums measured sizes, where an ordinary edit moves the total.
    pub budget_headroom: usize,
    /// What is being counted, as it reads inside a finding, such as `production lines`.
    pub unit: &'static str,
    /// What the guard asks for when a file is over its ceiling.
    pub remedy: &'static str,
    /// What it asks for when the recorded total is over budget.
    pub budget_remedy: &'static str,
    /// What it asks for when the baseline itself cannot be read as data: a typo in a data file,
    /// which neither of the others would fix.
    pub baseline_remedy: &'static str,
}

impl Policy {
    /// Read the ceilings and the budget. Comments and blank lines are
    /// skipped; anything else must be `path ceiling` or the
    /// [`BUDGET_DIRECTIVE`] line, because a typo silently dropping an entry
    /// would leave a file unguarded and looking green.
    pub fn baseline(&self, root: &Path) -> Result<Baseline, GuardError> {
        let lines = crate::guard_manifest::read_section(root, self.baseline_file, self.section)?;
        let name = self.baseline_file;
        let mut entries = Vec::new();
        let mut budget: Option<Budget> = None;
        for section_line in &lines {
            let line = section_line.line;
            let raw = section_line.raw.as_str();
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
                // Two budgets is no harmless duplicate: whichever loses is a cap somebody wrote and
                // nothing enforces.
                if let Some(first) = &budget {
                    return Err(GuardError::located(
                        format!("{name}:{}", line + 1),
                        format!(
                            "a second `{BUDGET_DIRECTIVE}` — the first is on line {}, and only \
                             one of them could ever be the cap",
                            first.line.map_or(0, |at| at + 1)
                        ),
                    ));
                }
                budget = Some(Budget {
                    allowed,
                    line: Some(line),
                });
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
            // A path listed twice is refused rather than picked: [`Baseline::entry`] would answer
            // from the first while [`Baseline::recorded`] charged the budget for both.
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
        let raise_files = if self.raised {
            self.apply_raises(root, &mut entries, &mut budget)?
        } else {
            Vec::new()
        };
        // One entry written in the baseline is its own budget. An entry only a raise file names
        // does not count, so a fragment can never mint a budget the baseline lacks.
        if budget.is_none()
            && let [only] = entries.as_slice()
            && only.line.is_some()
        {
            budget = Some(Budget {
                allowed: only.ceiling,
                line: None,
            });
        }
        // A cut to zero is how a raise file drops an entry. Dropped only after the budget is read,
        // so a lone entry cut to zero leaves a budget of zero rather than no budget at all.
        entries.retain(|entry| entry.ceiling > 0);
        Ok(Baseline {
            entries,
            budget,
            raise_files,
        })
    }

    /// The directory of raise files beside [`Policy::baseline_file`],
    /// workspace-relative.
    pub fn raises_dir(&self) -> String {
        match self.baseline_file.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/raises"),
            None => "raises".to_owned(),
        }
    }

    /// The filename prefix a raise file in [`Policy::raises_dir`] carries for
    /// this policy: `<section>--`.
    pub fn raise_prefix(&self) -> String {
        format!("{}--", self.section)
    }

    /// Whether a workspace-relative path is this ratchet's data — the
    /// baseline or one of its raise files — so an edit to either asks the
    /// edit-time hook the whole question.
    pub fn owns(&self, relative: &str) -> bool {
        relative == self.baseline_file
            || relative
                .strip_prefix(&self.raises_dir())
                .and_then(|rest| rest.strip_prefix('/'))
                .is_some_and(|rest| rest.starts_with(&self.raise_prefix()))
    }

    /// Add every raise file's deltas to the entries and the budget, in file
    /// name order so the result never depends on how the directory lists.
    /// Returns the files applied. A missing directory is no raises.
    ///
    /// Each line is `path +N`, `path -N` or `!budget +N` (never for a baseline of one entry, whose
    /// entry is its budget). The sign is required: a bare number would read as a ceiling and be
    /// added to the one it meant to replace.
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
        // A file named for this policy must be a flat `.txt`: a raise saved under `fix/` because
        // the branch name has a slash would be signed and silently not applied. Any other name is
        // left unread, so a raise file for a ceiling that takes none breaks nothing.
        let mut names = Vec::new();
        let prefix = self.raise_prefix();
        for item in listing {
            let item = item.map_err(|e| GuardError::unreadable(&dir, e))?;
            let name = item.file_name().to_string_lossy().into_owned();
            if !name.starts_with(&prefix) {
                continue;
            }
            if !item.path().is_file() || !name.ends_with(".txt") || name.len() == prefix.len() + 4 {
                return Err(GuardError::located(
                    format!("{dir}/{name}"),
                    "a raise file is a flat `<policy>--<branch>.txt`, with any `/` in the branch spelled `-`",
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
                                 `{BUDGET_DIRECTIVE}` line to change; a baseline of one entry \
                                 is its own budget, so drop this line",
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
        Ok(applied)
    }

    /// A baseline that would not parse, worded once as the finding an author acts on.
    pub fn unparsed(&self, problem: impl std::fmt::Display) -> Finding {
        Finding::new(format!("  {problem}"), self.baseline_remedy)
    }

    /// How one measured file stands against its recorded ceiling: over it, or untracked past the
    /// threshold. A file under its ceiling is no finding. The single place the verdicts are worded,
    /// so the whole-repo scan and the edit-time check cannot disagree about a file.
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

    /// An entry whose file the scan no longer sees.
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
    /// `unrecorded` is what the guard measured in files that carry no entry. With `0`, the budget
    /// is a pure statement of signed permissions: growth is caught by [`Policy::verdict`], but a
    /// tracked file split into pieces that each sit under the threshold lowers the recorded total
    /// while the real weight does not move. Passing the real remainder closes that bypass, at the
    /// cost of a total that drifts with ordinary edits, which [`Policy::budget_slack`] and
    /// [`Policy::budget_headroom`] absorb.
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
        None
    }

    /// Every way a set of measurements and the recorded baseline disagree:
    /// each file against its ceiling, the total against the budget, and each
    /// entry whose file the scan no longer sees.
    ///
    /// `seen` answers "is this path still there?", not "did it measure?". A file that exists but
    /// could not be decoded or opened is present: dropping its entry would delete the ceiling over
    /// a live file and let it be re-added at whatever size it has grown to.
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

    /// [`Policy::against`] for a ratchet of one entry, `label`.
    pub fn against_one(&self, recorded: &Baseline, label: &str, actual: usize) -> Vec<Finding> {
        self.against(recorded, &[(label.to_owned(), actual)], 0, &|path| {
            path == label
        })
    }

    /// The whole check of a ratchet of one entry: a baseline that would not
    /// parse, a total that could not be taken, or [`Policy::against_one`].
    pub fn check_scalar(
        &self,
        root: &Path,
        label: &str,
        measured: Result<usize, Unmeasured>,
        unmeasured_remedy: &'static str,
    ) -> Vec<Finding> {
        let recorded = match self.baseline(root) {
            Ok(recorded) => recorded,
            Err(problem) => return vec![self.unparsed(&problem)],
        };
        match measured {
            Ok(actual) => self.against_one(&recorded, label, actual),
            Err(unmeasured) => vec![Finding::new(format!("  {unmeasured}"), unmeasured_remedy)],
        }
    }

    /// Apply the one direction that never needs an argument: a file that shrank more than
    /// [`Policy::slack`] below its ceiling has its entry cut to the size it is. Growth is
    /// untouched.
    ///
    /// The cut is written as a raise file of its own, named for the checked-out branch, and a
    /// second run on the branch appends to it. A cut includes the drift the branch inherited, so
    /// two branches cut from one base can both claim it: after merging main, a branch whose cut now
    /// overshoots deletes its own cut file and runs `--tighten` again.
    ///
    /// Returns one line per number cut.
    pub fn tighten(
        &self,
        root: &Path,
        counts: &[(String, usize)],
        unrecorded: usize,
    ) -> Result<Vec<String>, GuardError> {
        self.tighten_where(root, counts, unrecorded, &|_| true)
    }

    /// [`Policy::tighten`] for a ratchet whose budget covers only some of its
    /// entries: every entry is still tightened, but only those `budgeted`
    /// accepts count toward the budget written down.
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

        // The total once every cut below is applied, seeded with what the guard measured outside
        // the baseline: the same total `budget_verdict` compares.
        let mut tightened_total = unrecorded;

        for entry in &recorded.entries {
            // An entry with no measured file keeps its ceiling and still spends it. The check
            // reports it as stale; dropping it here would let a deleted file's budget finance the
            // next raise.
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

        // The budget follows the ceilings down, and **only** down: raising it here would let a tool
        // sign a raise only a person may. And only once the gap passes the budget slack, so signed
        // headroom is not revoked. An entry that is its own budget follows its cut with no line of
        // its own.
        if let Some(budget) = &recorded.budget
            && budget.line.is_some()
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

        self.write_cuts(root, &cuts)?;
        Ok(applied)
    }

    /// Append `cuts`, each a `<label> -N` line, to the checked-out branch's
    /// cut file in [`Policy::raises_dir`]; nothing at all when there are none.
    /// The one writer of a cut file, shared by [`Policy::tighten_where`] and
    /// any guard whose tightening also drops entries outright.
    pub fn write_cuts(&self, root: &Path, cuts: &[String]) -> Result<(), GuardError> {
        if cuts.is_empty() {
            return Ok(());
        }
        let dir = root.join(self.raises_dir());
        fs::create_dir_all(&dir).map_err(|e| GuardError::unwritable(dir.display(), e))?;
        let file = dir.join(format!("{}{}.txt", self.raise_prefix(), branch_slug(root)));
        let mut text = fs::read_to_string(&file).unwrap_or_default();
        text.push_str("# Written by `cargo run -p quantick-guards -- --tighten`: these shrank.\n");
        for cut in cuts {
            text.push_str(cut);
            text.push('\n');
        }
        fs::write(&file, text).map_err(|e| GuardError::unwritable(file.display(), e))
    }

    /// Where a budget finding's number comes from: the baseline's line, and every raise file that
    /// moved it.
    fn budget_source(&self, recorded: &Baseline, budget: &Budget) -> String {
        let at = match budget.line {
            Some(line) => format!("{}:{}", self.baseline_file, line + 1),
            None => self.baseline_file.to_owned(),
        };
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
/// Read rather than asked of `git`, because this crate runs no processes. A worktree's `.git` is a
/// file pointing at its git directory; the main checkout's is the directory itself.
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
            // A detached HEAD names its commit, so two detached runs on
            // different commits still write two files.
            None => format!("tighten-{}", head.trim().get(..8).unwrap_or("detached")),
        })
        .unwrap_or_else(|| "tighten".to_owned())
}

#[cfg(test)]
#[path = "ratchet_tests.rs"]
mod ratchet_tests;
