//! Global replay browser presentation. The host supplies IO completions;
//! replay and feed retain parsing, download and playback authority.
use crate::error::ModelError;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use quantick_control_wire::windows::{REPLAY_BROWSER, REPLAY_FORMAT_HELP};

use quantick_replay::{Library, ProblemKind, SessionEntry};

#[derive(Debug, Default)]
enum ScanSelection {
    #[default]
    First,
    Path(PathBuf),
}

#[derive(Debug)]
pub struct State {
    pub browser_open: bool,
    pub folder: String,
    pub library: Option<Library>,
    pub selected: Option<usize>,
    pub loading: Option<String>,
    pub picker_pending: bool,
    pub error: Option<String>,
    pub show_format: bool,
    pub speed: f32,
    pub autoplay: bool,
    pub day_before: bool,
    pub day_before_stored: Option<bool>,
    pub stored: Option<String>,
    pub offered_symbols: Vec<String>,
    market_current: Option<String>,
    market_catalogue: Vec<String>,
    market_unserved: Vec<String>,
    scan_selection: ScanSelection,
    /// The tab on screen.
    stand: Stand,
    /// The tab a download's Play was pressed in, then the one its file loads for.
    wanted: Option<Stand>,
    landed: Option<Stand>,
}

/// A chart tab, as far as a download's Play cares.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stand {
    pub tab: u64,
    pub feed: String,
    pub symbol: String,
    /// The recording it plays.
    pub replay: Option<PathBuf>,
    /// Why a replay must not take this tab now.
    pub held: Option<&'static str>,
}

impl Stand {
    /// Why a Play pressed on `self` may no longer happen on `now`.
    fn refusal(&self, now: &Self) -> Option<&'static str> {
        if self.tab != now.tab {
            Some("you changed tabs")
        } else if (&self.feed, &self.symbol, &self.replay) != (&now.feed, &now.symbol, &now.replay)
        {
            Some("the chart's source changed")
        } else {
            now.held
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            browser_open: false,
            folder: String::new(),
            library: None,
            selected: None,
            loading: None,
            picker_pending: false,
            error: None,
            show_format: false,
            speed: 1.0,
            autoplay: false,
            day_before: true,
            day_before_stored: None,
            stored: None,
            offered_symbols: Vec::new(),
            market_current: None,
            market_catalogue: Vec::new(),
            market_unserved: Vec::new(),
            scan_selection: ScanSelection::First,
            stand: Stand::default(),
            wanted: None,
            landed: None,
        }
    }
}

impl State {
    pub fn selected_entry(&self) -> Option<&SessionEntry> {
        self.library.as_ref()?.sessions.get(self.selected?)
    }

    /// Compare the borrowed inputs before allocating or rebuilding offerings.
    /// The active chart's instrument.
    #[must_use]
    pub fn chart_symbol(&self) -> Option<&str> {
        self.market_current.as_deref()
    }

    /// Whether `symbol` belongs only to feeds that no source downloads.
    #[must_use]
    pub fn unserved(&self, symbol: &str) -> bool {
        self.market_unserved.iter().any(|one| one == symbol)
    }

    pub fn observe_market(
        &mut self,
        current: Option<&str>,
        catalogue: &[&str],
        unserved: &[&str],
    ) -> bool {
        if !(self.market_unserved.iter().map(String::as_str)).eq(unserved.iter().copied()) {
            self.market_unserved = unserved.iter().map(|one| (*one).to_owned()).collect();
        }
        if self.market_current.as_deref() == current
            && self
                .market_catalogue
                .iter()
                .map(String::as_str)
                .eq(catalogue.iter().copied())
        {
            return false;
        }
        self.market_current = current.map(str::to_owned);
        self.market_catalogue = catalogue
            .iter()
            .map(|symbol| (*symbol).to_owned())
            .collect();
        self.rebuild_offerings();
        true
    }

    /// The tab on screen, told every pass.
    pub fn observe_stand(
        &mut self,
        tab: u64,
        (feed, symbol): (&str, &str),
        replay: Option<&Path>,
        held: Option<&'static str>,
    ) {
        let now = &mut self.stand;
        (now.tab, now.held) = (tab, held);
        if now.feed != feed || now.symbol != symbol || now.replay.as_deref() != replay {
            now.feed = feed.to_owned();
            now.symbol = symbol.to_owned();
            now.replay = replay.map(Path::to_owned);
        }
    }

    /// Why the folder offers no day, as the calendar's line says it.
    #[must_use]
    pub fn folder_problem(&self) -> Option<&'static str> {
        let Some(library) = &self.library else {
            return self
                .folder
                .trim()
                .is_empty()
                .then_some("no replay folder set");
        };
        let mut about_folder = library.problems.iter().filter(|one| one.path.is_none());
        about_folder.find_map(|one| match one.kind {
            ProblemKind::FolderMissing => Some("the folder does not exist"),
            ProblemKind::NotAFolder => Some("the folder is a file"),
            ProblemKind::FolderUnreadable => Some("the folder cannot be read"),
            ProblemKind::NoSessions => Some("the folder holds no recording"),
            ProblemKind::ScanTruncated => Some("the folder scan stopped early"),
            _ => None,
        })
    }

    /// Say that the landed day stays unplayed.
    fn keep_unplayed(&mut self, why: &str) {
        self.error = Some(format!("Saved, not played: {why}."));
    }

    fn rebuild_offerings(&mut self) {
        self.offered_symbols.clear();
        let mut push = |symbol: &str| {
            let symbol = symbol.trim();
            if !symbol.is_empty() && !self.offered_symbols.iter().any(|held| held == symbol) {
                self.offered_symbols.push(symbol.to_owned());
            }
        };
        if let Some(current) = self.market_current.as_deref() {
            push(current);
        }
        for symbol in &self.market_catalogue {
            push(symbol);
        }
        if let Some(library) = &self.library {
            for entry in &library.sessions {
                push(&entry.symbol);
            }
        }
    }

    fn select_day(&mut self, wanted: &str) -> bool {
        let wanted = wanted.trim();
        let found = self.library.as_ref().and_then(|library| {
            library.sessions.iter().position(|entry| {
                entry.date.is_some_and(|date| date.label() == wanted)
                    || entry
                        .path
                        .file_stem()
                        .is_some_and(|stem| stem.eq_ignore_ascii_case(wanted))
            })
        });
        if let Some(index) = found {
            self.selected = Some(index);
        }
        found.is_some()
    }

    fn select_path(&mut self, path: &Path) {
        if let Some(library) = &self.library {
            self.selected = library.sessions.iter().position(|entry| entry.path == path);
        }
    }

    fn scan(&mut self, selection: ScanSelection) -> Effects {
        self.scan_selection = selection;
        Effects::local(LocalEffect::Scan {
            folder: self.folder.trim().to_owned(),
        })
    }

    fn choose_folder(&mut self) -> Effects {
        let folder = self.folder.trim();
        self.stored = (!folder.is_empty()).then(|| folder.to_owned());
        Effects {
            folder_change: Some(self.stored.clone()),
            ..self.scan(ScanSelection::First)
        }
    }

    fn load_selected(&mut self) -> Effects {
        let Some(entry) = self.selected_entry() else {
            return Effects::default();
        };
        let (path, label) = (entry.path.clone(), entry.label());
        self.load(path, label)
    }

    /// Open `path`, listed by the last scan or not.
    fn play(&mut self, path: PathBuf) -> Effects {
        self.select_path(&path);
        self.autoplay = true;
        let listed = self.selected_entry().map(SessionEntry::label);
        let label = listed.unwrap_or_else(|| path.display().to_string());
        self.load(path, label)
    }

    fn load(&mut self, path: PathBuf, label: String) -> Effects {
        self.landed = None;
        self.loading = Some(label);
        self.error = None;
        Effects {
            local: Some(LocalEffect::Load {
                path,
                day_before: self.day_before,
            }),
            load_started: true,
            ..Effects::default()
        }
    }
}

/// The intents the windows asked open of the browser, taking their asks.
pub fn asked<'a>(windows: &'a mut BTreeSet<&'static str>) -> impl Iterator<Item = Intent> + 'a {
    let rows = [
        (REPLAY_BROWSER, Intent::OpenBrowser),
        (REPLAY_FORMAT_HELP, Intent::OpenFormatHelp),
    ];
    rows.into_iter()
        .filter_map(move |(id, intent)| windows.remove(id).then_some(intent))
}

#[derive(Debug)]
pub enum Intent {
    Initialize {
        folder: String,
        stored: Option<String>,
        day_before: Option<bool>,
    },
    OpenBrowser,
    OpenFormatHelp,
    SetOpen(bool),
    SetFolderDraft(String),
    ChooseFolder,
    Rescan,
    SetDayBefore(bool),
    StageDayBefore(bool),
    Select(usize),
    SelectDay(String),
    SelectPath(PathBuf),
    AutostartSelection {
        speed: f32,
        day: Option<String>,
        play: bool,
    },
    LoadSelected,
    /// Ask the download source which days `symbol` has.
    LookUp(String),
    /// Play this recording now.
    Play(PathBuf),
    /// Play was pressed on a day still to be downloaded.
    WantPlay,
    /// That day is on disk: play it if the tab still stands as it did.
    Landed(PathBuf),
    SetSpeed(f32),
    SetAutoplay(bool),
    SetShowFormat(bool),
    PickFolder,
    PickerCompleted(Option<String>),
    PickerStarted,
    LoadStarted,
    LookedUp,
    LoadCompleted(Result<(), ModelError>),
    ScanCompleted(Library),
    Downloaded(PathBuf),
    DownloadRefreshed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LocalEffect {
    Scan { folder: String },
    PickFolder { folder: String },
    Load { path: PathBuf, day_before: bool },
    LookUp { folder: String, symbol: String },
}

#[derive(Debug, Default, PartialEq)]
pub struct Effects {
    pub local: Option<LocalEffect>,
    pub open_loaded: Option<(f32, bool)>,
    pub folder_change: Option<Option<String>>,
    pub day_before_change: Option<bool>,
    pub selected_day: Option<bool>,
    pub load_started: bool,
}

impl Effects {
    fn local(local: LocalEffect) -> Self {
        Self {
            local: Some(local),
            ..Self::default()
        }
    }

    /// Take in a later update's effects: its choices replace these, while the
    /// first loaded session stays the one to open.
    pub fn merge(&mut self, later: Self) {
        self.open_loaded = self.open_loaded.or(later.open_loaded);
        self.folder_change = later.folder_change.or(self.folder_change.take());
        self.day_before_change = later.day_before_change.or(self.day_before_change);
        self.selected_day = later.selected_day.or(self.selected_day);
        self.load_started |= later.load_started;
    }
}

pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;

    fn update(state: &mut State, intent: Intent) -> Effects {
        match intent {
            Intent::Initialize {
                folder,
                stored,
                day_before,
            } => {
                *state = State {
                    folder,
                    stored,
                    day_before: day_before.unwrap_or(true),
                    day_before_stored: day_before,
                    ..State::default()
                };
            }
            Intent::OpenBrowser => {
                state.browser_open = true;
                if state.library.is_none() && !state.folder.trim().is_empty() {
                    return state.scan(ScanSelection::First);
                }
            }
            Intent::OpenFormatHelp => {
                state.browser_open = true;
                state.show_format = true;
            }
            Intent::SetOpen(open) => state.browser_open = open,
            Intent::SetFolderDraft(folder) => state.folder = folder,
            Intent::ChooseFolder => return state.choose_folder(),
            Intent::Rescan => return state.scan(ScanSelection::First),
            Intent::SetDayBefore(enabled) => {
                if state.day_before != enabled || state.day_before_stored != Some(enabled) {
                    state.day_before = enabled;
                    state.day_before_stored = Some(enabled);
                    return Effects {
                        day_before_change: Some(enabled),
                        ..Effects::default()
                    };
                }
            }
            Intent::StageDayBefore(enabled) => state.day_before = enabled,
            Intent::Select(index) => state.selected = Some(index),
            Intent::SelectDay(day) => {
                return Effects {
                    selected_day: Some(state.select_day(&day)),
                    ..Effects::default()
                };
            }
            Intent::SelectPath(path) => state.select_path(&path),
            Intent::AutostartSelection { speed, day, play } => {
                state.speed = speed;
                state.autoplay = play;
                if day.is_some_and(|day| !state.select_day(&day)) {
                    state.selected = None;
                    state.browser_open = true;
                } else if state.selected_entry().is_none() {
                    state.browser_open = true;
                } else {
                    return state.load_selected();
                }
            }
            Intent::LoadSelected => return state.load_selected(),
            Intent::LookUp(symbol) => {
                state.browser_open = true;
                return Effects::local(LocalEffect::LookUp {
                    folder: state.folder.clone(),
                    symbol,
                });
            }
            Intent::Play(path) => return state.play(path),
            Intent::WantPlay => state.wanted = Some(state.stand.clone()),
            Intent::Landed(path) => {
                let Some(pressed) = state.wanted.take() else {
                    return Effects::default();
                };
                if let Some(why) = pressed.refusal(&state.stand) {
                    state.keep_unplayed(why);
                } else {
                    let effects = state.play(path);
                    state.landed = Some(pressed);
                    return effects;
                }
            }
            Intent::SetSpeed(speed) => state.speed = speed,
            Intent::SetAutoplay(autoplay) => state.autoplay = autoplay,
            Intent::SetShowFormat(show) => state.show_format = show,
            Intent::PickFolder => {
                if !state.picker_pending {
                    return Effects::local(LocalEffect::PickFolder {
                        folder: state.folder.trim().to_owned(),
                    });
                }
            }
            Intent::PickerCompleted(folder) => {
                state.picker_pending = false;
                if let Some(folder) = folder {
                    state.folder = folder;
                    return state.choose_folder();
                }
            }
            Intent::PickerStarted => state.picker_pending = true,
            Intent::LoadStarted | Intent::LookedUp => {}
            Intent::LoadCompleted(result) => {
                state.loading = None;
                let pressed = state.landed.take();
                match result {
                    Ok(()) => {
                        let refusal = pressed.and_then(|one| one.refusal(&state.stand));
                        if let Some(why) = refusal {
                            state.keep_unplayed(why);
                            return Effects::default();
                        }
                        state.browser_open = false;
                        state.error = None;
                        return Effects {
                            open_loaded: Some((state.speed, state.autoplay)),
                            ..Effects::default()
                        };
                    }
                    Err(error) => state.error = Some(error.to_string()),
                }
            }
            Intent::ScanCompleted(library) => {
                state.selected = (!library.sessions.is_empty()).then_some(0);
                state.library = Some(library);
                if let ScanSelection::Path(path) = std::mem::take(&mut state.scan_selection) {
                    state.select_path(&path);
                }
                state.error = None;
                state.rebuild_offerings();
            }
            Intent::Downloaded(path) => {
                return state.scan(ScanSelection::Path(path));
            }
            Intent::DownloadRefreshed => {
                let selection = state
                    .selected_entry()
                    .map_or(ScanSelection::First, |entry| {
                        ScanSelection::Path(entry.path.clone())
                    });
                return state.scan(selection);
            }
        }
        Effects::default()
    }
}

#[cfg(test)]
#[path = "replay_browser/tests.rs"]
mod tests;
