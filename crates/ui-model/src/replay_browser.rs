//! Global replay browser presentation. The host supplies IO completions;
//! replay and feed retain parsing, download and playback authority.
use crate::error::ModelError;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use quantick_control_wire::windows::{REPLAY_BROWSER, REPLAY_FORMAT_HELP};

use quantick_replay::{Library, SessionEntry};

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
    /// `(provider, symbol)`; no provider on a symbol only the folder holds.
    pub offered_markets: Vec<(String, String)>,
    market_current: Option<(String, String)>,
    market_catalogue: Vec<(String, String)>,
    scan_selection: ScanSelection,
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
            offered_markets: Vec::new(),
            market_current: None,
            market_catalogue: Vec::new(),
            scan_selection: ScanSelection::First,
        }
    }
}

impl State {
    pub fn selected_entry(&self) -> Option<&SessionEntry> {
        self.library.as_ref()?.sessions.get(self.selected?)
    }

    /// The active chart's market, as `(provider, symbol)`.
    #[must_use]
    pub fn chart_market(&self) -> Option<(&str, &str)> {
        let current = self.market_current.as_ref();
        current.map(|(provider, symbol)| (provider.as_str(), symbol.as_str()))
    }

    /// Compare the borrowed inputs before allocating or rebuilding offerings.
    pub fn observe_market(
        &mut self,
        current: Option<(&str, &str)>,
        catalogue: &[(&str, &str)],
    ) -> bool {
        // A replayed symbol stays on the feed it was opened from, which may not
        // list it: the one provider that does is its market, and of several none.
        let current = current.and_then(|chart| {
            let mut listers = catalogue.iter().filter(|listed| listed.1 == chart.1);
            match (listers.next(), listers.next()) {
                _ if catalogue.contains(&chart) => Some(chart),
                (None, _) => Some(chart),
                (Some(only), None) => Some(*only),
                _ => None,
            }
        });
        let held = self.market_catalogue.iter();
        let held = held.map(|(provider, symbol)| (provider.as_str(), symbol.as_str()));
        if self.chart_market() == current && held.eq(catalogue.iter().copied()) {
            return false;
        }
        let own = |(provider, symbol): (&str, &str)| (provider.to_owned(), symbol.to_owned());
        self.market_current = current.map(own);
        self.market_catalogue = catalogue.iter().copied().map(own).collect();
        self.rebuild_offerings();
        true
    }

    fn rebuild_offerings(&mut self) {
        let offered = &mut self.offered_markets;
        offered.clear();
        let listed = self.market_current.iter().chain(&self.market_catalogue);
        let saved = self.library.iter().flat_map(|library| &library.sessions);
        let listed = listed.map(|(provider, symbol)| (provider.as_str(), symbol.as_str()));
        for (provider, symbol) in listed.chain(saved.map(|entry| ("", entry.symbol.as_str()))) {
            let symbol = symbol.trim();
            // A saved symbol some provider lists has its chip already.
            let held = offered
                .iter()
                .any(|(whose, held)| held == symbol && (provider.is_empty() || whose == provider));
            if !symbol.is_empty() && !held {
                offered.push((provider.to_owned(), symbol.to_owned()));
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
        let path = entry.path.clone();
        self.loading = Some(entry.label());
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
    /// Ask the chart's provider which days `symbol` has.
    LookUp(String),
    /// Play this recording now.
    Play(PathBuf),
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
    Scan {
        folder: String,
    },
    PickFolder {
        folder: String,
    },
    Load {
        path: PathBuf,
        day_before: bool,
    },
    LookUp {
        folder: String,
        provider: String,
        symbol: String,
    },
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
                let provider = state.chart_market().map(|(provider, _)| provider);
                return Effects::local(LocalEffect::LookUp {
                    folder: state.folder.clone(),
                    provider: provider.unwrap_or_default().to_owned(),
                    symbol,
                });
            }
            Intent::Play(path) => {
                state.select_path(&path);
                state.autoplay = true;
                return state.load_selected();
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
                match result {
                    Ok(()) => {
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
