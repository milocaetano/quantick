//! The top bar's door: a plugin says what its lamp and the card under it show,
//! quantick draws them, keeps them in the row's width and sends the card's acts
//! as the trader's hand.

/// The padlocks, as the window's icon font numbers them.
pub const LOCK: &str = "\u{e2fa}";
pub const LOCK_OPEN: &str = "\u{e306}";

/// A plugin with a lamp in the top bar.
pub trait TopBar {
    /// The named calls its card may send. Quantick shows no button for another.
    fn calls(&self) -> &'static [&'static str];

    /// The lamp now, the same for the same facts; `None` shows nothing. Asked
    /// at every frame.
    fn lamp(&self, facts: &Facts) -> Option<Lamp>;
}

/// What a lamp is told.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// The day the trading lock keeps, while it has a rule on, today or from
    /// tomorrow, or a lock standing.
    pub day: Option<Day>,
}

/// The locked day. Numbers are text as the trader reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    /// A recording's own day, not the live one.
    pub replay: bool,
    /// Edited rules wait for tomorrow.
    pub edited: bool,
    /// An edit made now counts today.
    pub edits_today: bool,
    /// A breach only warns.
    pub warns: bool,
    /// The daily loss limit; this, the stop and the pause are `None` while off.
    pub loss_limit: Option<String>,
    /// How the loss is counted against it.
    pub loss_basis: &'static str,
    /// The widest stop, in points per contract.
    pub stop_limit: Option<String>,
    /// After how many losing positions entries pause, and for how many minutes.
    pub pause: Option<(u32, u32)>,
    /// The route and asset the chart trades.
    pub here: RouteToday,
    /// Every route and asset, `here` too.
    pub routes: Vec<RouteToday>,
}

/// One route and asset today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteToday {
    /// `REAL WIN`, or `SIM` for a route's own row.
    pub place: String,
    /// In points times contracts, with its sign when below zero.
    pub result: String,
    /// The loss the daily limit counts, without a sign.
    pub loss: String,
    /// What is left of the limit; `None` while it is off.
    pub loss_left: Option<String>,
    /// The largest position an entry may leave; `None` while nothing caps it.
    pub size_allowed: Option<String>,
    pub losing_streak: u32,
    pub pause_left_ms: Option<i64>,
    /// No entry goes, or in warn mode each is warned about.
    pub locked: bool,
    /// The [`crate::Rule::id`] that stands; `None` while the lock cannot answer.
    pub rule: Option<&'static str>,
    /// The sentence of what stands.
    pub why: Option<String>,
}

/// What a lamp's colour says, weakest first: quantick shows the strongest lamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tone {
    /// Grey: nothing to act on.
    Calm,
    /// Red outline: near a limit.
    Near,
    /// Blue: something is running out; drawn again each second.
    Wait,
    /// Solid red: something stands against the trader.
    Stop,
}

/// One lamp.
#[derive(Debug, Clone, PartialEq)]
pub struct Lamp {
    /// The plugin's own, the same at every frame.
    pub id: &'static str,
    pub tone: Tone,
    /// A glyph of the window's icon font.
    pub icon: &'static str,
    pub word: String,
    pub figures: String,
    /// How much of a limit is used, `0..=1`, as a bar.
    pub fill: Option<f32>,
    pub hover: String,
    /// What a click opens.
    pub card: Option<Card>,
}

/// The card under a lamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub title: &'static str,
    /// At the right of the title.
    pub place: String,
    pub rows: Vec<Row>,
    /// What stands against the trader, in red.
    pub why: Option<String>,
    pub lines: Vec<String>,
    pub note: String,
    /// The buttons, from the right.
    pub acts: Vec<Act>,
}

/// One line of a card: a name, its value and a quieter detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub label: &'static str,
    pub value: String,
    pub detail: String,
}

/// A button: the named call it sends, with the texts it takes by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Act {
    pub label: &'static str,
    pub hover: Option<&'static str>,
    pub call: &'static str,
    pub input: &'static [(&'static str, &'static str)],
}
