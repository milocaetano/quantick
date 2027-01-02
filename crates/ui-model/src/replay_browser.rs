//! Global replay browser presentation. The host supplies IO completions;
//! replay and feed retain parsing, download and playback authority.
use crate::error::ModelError;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use quantick_control_wire::windows::{REPLAY_BROWSER, REPLAY_FORMAT_HELP};

use quantick_replay::recording::{book_path, is_recording};
use quantick_replay::{Library, ProblemKind, SessionDate, SessionEntry};
#[path = "replay_browser/page.rs"]
mod page;
pub use page::{
    AutoLookUp, HeldEnter, LookUpFacts, NO_SOURCE_LISTS, SavedList, is_ask, saved_list,
    while_searching,
};

use quantick_workspace::market_list::{
    CatalogMarket, MarketGroup, MarketListing, MarketRow, MarketSnapshot, MarketStatus, Venue,
    VenueKind, list_markets, no_match_heading,
};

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
    /// A Play by hand opens the recording paused.
    pub opens_paused: bool,
    pub day_before: bool,
    pub day_before_stored: Option<bool>,
    pub stored: Option<String>,
    /// `(provider, symbol)`; no provider on a symbol only the folder holds.
    pub offered_markets: Vec<(String, String)>,
    /// The folder's days, read once per scan.
    pub saved_days: Vec<SavedDay>,
    market_current: Option<(String, String)>,
    market_catalogue: Vec<(String, String)>,
    scan_selection: ScanSelection,
    /// The tab on screen.
    stand: Stand,
    /// The tab a download's Play was pressed in, then the one its file loads for.
    wanted: Option<Stand>,
    wanted_paused: bool,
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
            opens_paused: false,
            day_before: true,
            day_before_stored: None,
            stored: None,
            offered_markets: Vec::new(),
            saved_days: Vec::new(),
            market_current: None,
            market_catalogue: Vec::new(),
            scan_selection: ScanSelection::First,
            stand: Stand::default(),
            wanted: None,
            wanted_paused: false,
            landed: None,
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

    /// Why a replay must not take the tab on screen now.
    #[must_use]
    pub fn held(&self) -> Option<&'static str> {
        self.stand.held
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
        let offered = &mut self.offered_markets;
        offered.clear();
        let listed = self.market_current.iter().chain(&self.market_catalogue);
        let saved = self.library.iter().flat_map(|library| &library.sessions);
        let listed = listed.map(|(provider, symbol)| (provider.as_str(), symbol.as_str()));
        let saved = saved.map(|entry| {
            let whose = entry.provider.as_deref().unwrap_or_default();
            (whose, entry.symbol.as_str())
        });
        for (provider, symbol) in listed.chain(saved) {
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
        let (path, label) = (entry.path.clone(), entry.label());
        self.load(path, label)
    }

    /// Open `path`, listed by the last scan or not.
    fn play(&mut self, path: PathBuf, paused: bool) -> Effects {
        self.select_path(&path);
        self.autoplay = !paused;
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

/// One row of the saved-days list.
#[derive(Debug, PartialEq, Eq)]
pub struct SavedDay {
    pub path: PathBuf,
    /// Empty when the file names no source.
    pub provider: String,
    pub symbol: String,
    /// `YYYY-MM-DD`.
    pub day: String,
    pub size: String,
    pub holed: bool,
    /// Written by recording a live feed: never called complete.
    pub recorded: bool,
    /// The recording's book sits beside it.
    pub book: bool,
}

impl SavedDay {
    /// The row's words, `source` naming its provider.
    #[must_use]
    pub fn line(&self, source: &str) -> String {
        let source = if self.provider.is_empty() {
            "no source"
        } else {
            source
        };
        let (symbol, day, size) = (&self.symbol, &self.day, &self.size);
        let marks = self.marks().map(|mark| format!(" · {mark}"));
        format!(
            "{symbol} · {source} · {day} · {size}{}",
            marks.collect::<String>()
        )
    }

    /// What the row says beyond its day and size.
    pub fn marks(&self) -> impl Iterator<Item = &'static str> {
        let marks = [
            (self.holed, "with holes"),
            (self.recorded, "recorded"),
            (self.book, "with book"),
        ];
        marks
            .into_iter()
            .filter_map(|(held, mark)| held.then_some(mark))
    }
}

/// What the card says of a picked day the folder holds.
#[derive(Debug, PartialEq, Eq)]
pub struct PickedTape {
    pub line: String,
    /// A downloaded file is there, which Download replaces. A recording is
    /// never written over.
    pub again: bool,
}

/// `opens`, the file Play would open, among the saved rows. A file the rows
/// leave out, one naming no source, is a plain saved day of `size`.
#[must_use]
pub fn picked_tape(rows: &[SavedDay], opens: &Path, size: &str) -> PickedTape {
    let Some(held) = rows.iter().find(|row| row.path == opens) else {
        return PickedTape {
            line: format!("Saved, {size}. Opens at once."),
            again: false,
        };
    };
    let twin = |recorded: bool| {
        rows.iter().any(|row| {
            (&row.day, &row.symbol, &row.provider) == (&held.day, &held.symbol, &held.provider)
                && row.recorded == recorded
        })
    };
    let kind = match (held.recorded, held.book) {
        (true, true) => "Recorded with book",
        (true, false) => "Recorded",
        (false, _) => "Saved",
    };
    let mut line = format!("{kind}, {}. Opens at once.", held.size);
    if !held.recorded && twin(true) {
        line.push_str(" A recording is listed too.");
    }
    PickedTape {
        line,
        again: twin(false),
    }
}

/// The folder's days, newest first: one row per source, symbol and day. A
/// day's other files stay out, as does a file naming no source beside one
/// that does, which a source's Play would pass over.
#[must_use]
pub fn saved_days(library: &Library) -> Vec<SavedDay> {
    let dated = || {
        let sessions = library.sessions.iter();
        sessions.filter_map(|entry| Some((entry, entry.date?)))
    };
    let named: BTreeSet<_> = dated()
        .filter(|(entry, _)| entry.provider.is_some())
        .map(|(entry, date)| (&entry.symbol, date))
        .collect();
    let mut rows = BTreeMap::new();
    for (entry, date) in dated() {
        if entry.provider.is_some() || !named.contains(&(&entry.symbol, date)) {
            // A recorded day and a downloaded one are two rows.
            let recorded = is_recording(&entry.path);
            let key = (Reverse(date), &entry.symbol, &entry.provider, recorded);
            rows.entry(key).or_insert(entry);
        }
    }
    let row = |((Reverse(date), _, _, recorded), entry): (
        (Reverse<SessionDate>, _, _, bool),
        &SessionEntry,
    )| SavedDay {
        path: entry.path.clone(),
        provider: entry.provider.clone().unwrap_or_default(),
        symbol: entry.symbol.clone(),
        day: date.label(),
        size: entry.size_label(),
        holed: entry.holed,
        recorded,
        // Looked at once per scan, as the rows are read once.
        book: recorded && book_path(&entry.path).is_file(),
    };
    rows.into_iter().map(row).collect()
}

/// What the market field lists for `query`, through the New palette's own
/// list: the saved markets first, then each source's, the chart's
/// among them. `sources` holds every configured source, their markets and what
/// the plugins answered, all keyed by provider; `named` names a source only the
/// folder knows. A source with a missing plugin, or one `served` says downloads
/// no days, says so on its rows, which are never chosen; its saved days stay.
/// Text no market matches is asked only of a source `taken` says takes it, in
/// the case it reads it.
#[must_use]
pub fn market_list(
    state: &State,
    sources: &MarketSnapshot,
    named: impl Fn(&str) -> String,
    query: &str,
    served: impl Fn(&str) -> bool,
    taken: impl Fn(&str, &str) -> Option<String>,
) -> MarketListing {
    let held = |provider: &str, symbol: &str| {
        let mut saved = state.library.iter().flat_map(|library| &library.sessions);
        saved.any(|entry| entry.symbol == symbol && entry.is_of(provider))
    };
    let chart = state.chart_market();
    let cannot = cannot_serve(sources, served);
    let mut world = sources.clone();
    world.markets.clear();
    // Said by the rows below, as a saved day of such a source still plays.
    for venue in &mut world.venues {
        venue.missing = None;
    }
    world.extras.this_feed = chart.map_or_else(String::new, |chart| chart.0.to_owned());
    for (provider, symbol) in &state.offered_markets {
        let saved = held(provider, symbol);
        if !world.venues.iter().any(|venue| venue.feed_id == *provider) {
            // A source that downloads no days offers only what is saved.
            if !saved {
                continue;
            }
            let name = if provider.is_empty() {
                "no source".to_owned()
            } else {
                named(provider)
            };
            world.venues.push(Venue {
                feed_id: provider.clone(),
                chip: name.chars().next().unwrap_or('?').to_ascii_uppercase(),
                name,
                kind: VenueKind::Live,
                bar: None,
                bridged: false,
                // Only saved days of it are offered: they play without it.
                missing: None,
            });
        }
        let mut listed = sources.markets.iter();
        let listed = listed.find(|one| one.feed_id == *provider && one.symbol == *symbol);
        world.markets.push(listed.cloned().unwrap_or(CatalogMarket {
            feed_id: provider.clone(),
            symbol: symbol.clone(),
            asset: symbol.clone(),
            aliases: Vec::new(),
            user_added: false,
        }));
        if saved || chart == Some((provider.as_str(), symbol.as_str())) {
            let market = (provider.clone(), symbol.clone());
            world.extras.opened.push(market);
        }
    }
    // The page's one-click catalogue leaves these out; the list does not.
    for market in &sources.markets {
        let offered = (state.offered_markets.iter())
            .any(|(provider, symbol)| (provider, symbol) == (&market.feed_id, &market.symbol));
        if !offered && cannot.contains_key(market.feed_id.as_str()) {
            world.markets.push(market.clone());
        }
    }
    let days = |provider: &str, symbol: &str| {
        let saved = state.library.iter().flat_map(|library| &library.sessions);
        let own = saved.filter(|entry| entry.symbol == symbol && entry.is_of(provider));
        own.filter_map(|entry| entry.date)
            .collect::<BTreeSet<_>>()
            .len()
    };
    let mut catalogue: Vec<(bool, MarketRow)> = Vec::new();
    let mut listing = list_markets(&world.world(), query);
    let unmatched = no_match_heading(query.trim());
    listing.groups.retain_mut(|group| {
        let had = group.rows.len();
        // Text no market matches is asked of a configured source, and of no
        // other. Nothing is added to the config from here.
        group.rows.retain_mut(|row| {
            let add = row.status == MarketStatus::Add;
            if !add && !matches!(row.status, MarketStatus::Found(_)) {
                return true;
            }
            if !(sources.venues.iter()).any(|one| one.feed_id == row.feed_id) {
                return !add;
            }
            if let Some((why, advice)) = cannot.get(row.feed_id.as_str()) {
                row.status = MarketStatus::Unserved(*why);
                row.hover = Some(advice.clone());
            } else if add {
                let Some(symbol) = taken(&row.feed_id, &row.symbol) else {
                    return false;
                };
                row.symbol = symbol;
            }
            true
        });
        for row in &mut group.rows {
            if row.status == MarketStatus::Add {
                row.status = MarketStatus::Ask(std::mem::take(&mut row.venue));
                // Under a plugin's answers the heading speaks of adding.
                if group.heading != unmatched {
                    group.heading = format!("Or ask for \u{201c}{}\u{201d}", query.trim());
                }
            }
        }
        // Markets move to the page's own groups; asks and answers stay.
        group.rows.retain(|row| {
            if matches!(
                row.status,
                MarketStatus::Found(_) | MarketStatus::Ask(_) | MarketStatus::Unserved(_)
            ) {
                return true;
            }
            let (provider, symbol) = (&row.feed_id, &row.symbol);
            let mut row = row.clone();
            let saved = held(provider, symbol);
            row.status = MarketStatus::Found(match days(provider, symbol) {
                0 if saved => "saved".to_owned(),
                0 => "nothing saved yet".to_owned(),
                1 => "1 day saved".to_owned(),
                days => format!("{days} days saved"),
            });
            if !saved && let Some((why, advice)) = cannot.get(provider.as_str()) {
                row.status = MarketStatus::Unserved(*why);
                row.hover = Some(advice.clone());
            }
            let listed = |(_, one): &(bool, MarketRow)| {
                (&one.feed_id, &one.symbol) == (&row.feed_id, &row.symbol)
            };
            if !catalogue.iter().any(listed) {
                catalogue.push((saved, row));
            }
            false
        });
        if group.heading == unmatched {
            group.heading = NO_SOURCE_LISTS.to_owned();
        }
        // A source's status line stays under any match.
        let status_line = group.heading != NO_SOURCE_LISTS || catalogue.is_empty();
        !group.rows.is_empty() || had == 0 && status_line
    });
    // A symbol two sources list names its source on each row.
    let twice: BTreeSet<String> = catalogue
        .iter()
        .filter(|(_, row)| {
            let other = |(_, one): &&(bool, MarketRow)| {
                one.symbol == row.symbol && one.feed_id != row.feed_id
            };
            catalogue.iter().any(|held| other(&held))
        })
        .map(|(_, row)| row.symbol.clone())
        .collect();
    let mut groups: Vec<MarketGroup> = Vec::new();
    for downloaded in [true, false] {
        for (_, row) in catalogue.iter().filter(|(saved, _)| *saved == downloaded) {
            let mut row = row.clone();
            let heading = if downloaded {
                "Saved".to_owned()
            } else {
                format!("At {}", row.venue)
            };
            if !twice.contains(&row.symbol) {
                row.venue.clear();
            } else if row.hover.is_none() {
                // A narrow list cuts the source's name.
                row.hover = Some(row.venue.clone());
            }
            match groups.iter_mut().find(|group| group.heading == heading) {
                Some(group) => group.rows.push(row),
                None => groups.push(MarketGroup {
                    heading,
                    rows: vec![row],
                }),
            }
        }
    }
    // A narrow list cuts a source's name from the end: under a heading that
    // already says its start, the row keeps the part that differs.
    for group in &mut listing.groups {
        for row in &mut group.rows {
            if row.venue.is_empty() {
                continue;
            }
            row.hover.get_or_insert_with(|| row.venue.clone());
            let rest = row.venue.strip_prefix(&group.heading);
            if let Some(rest) = rest.and_then(|rest| rest.strip_prefix(' ')) {
                row.venue = rest.to_owned();
            }
        }
    }
    groups.append(&mut listing.groups);
    let said = |group: &MarketGroup| !group.rows.is_empty() || group.heading == NO_SOURCE_LISTS;
    if !groups.iter().any(said) && !query.trim().is_empty() {
        groups.push(MarketGroup {
            heading: NO_SOURCE_LISTS.to_owned(),
            rows: Vec::new(),
        });
    }
    listing.groups = groups;
    listing
}

/// Each source that cannot serve days: its reason, and the line on hover.
fn cannot_serve(
    sources: &MarketSnapshot,
    served: impl Fn(&str) -> bool,
) -> BTreeMap<&str, (&'static str, String)> {
    let reason = |venue: &Venue| match &venue.missing {
        Some(missing) => Some((missing.why.label(), missing.advice())),
        None if served(&venue.feed_id) => None,
        None => {
            let advice = format!("{} has no days to download", venue.name);
            Some(("no days to download", advice))
        }
    };
    let venues = sources.venues.iter();
    venues
        .filter_map(|venue| Some((venue.feed_id.as_str(), reason(venue)?)))
        .collect()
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
    /// Play was pressed on a day still to be downloaded; `true` to open it
    /// paused.
    WantPlay(bool),
    /// That day is on disk: play it if the tab still stands as it did.
    Landed(PathBuf),
    SetSpeed(f32),
    SetAutoplay(bool),
    SetOpensPaused(bool),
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
            Intent::Play(path) => return state.play(path, state.opens_paused),
            Intent::WantPlay(paused) => {
                state.wanted = Some(state.stand.clone());
                state.wanted_paused = paused;
            }
            Intent::Landed(path) => {
                let Some(pressed) = state.wanted.take() else {
                    return Effects::default();
                };
                if let Some(why) = pressed.refusal(&state.stand) {
                    state.keep_unplayed(why);
                } else {
                    let effects = state.play(path, state.wanted_paused);
                    state.landed = Some(pressed);
                    return effects;
                }
            }
            Intent::SetSpeed(speed) => state.speed = speed,
            Intent::SetAutoplay(autoplay) => state.autoplay = autoplay,
            Intent::SetOpensPaused(paused) => state.opens_paused = paused,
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
                state.saved_days = saved_days(&library);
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
