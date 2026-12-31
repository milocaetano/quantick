//! The top bar's lamps: one from each built-in plugin that has something to
//! show, worst first, and the kill switch, quantick's own, over the first;
//! then one from each plugin's screen, which moves and covers none of those.
use std::cmp::Reverse;

use quantick_appearance::chrome_scene::{self, LAMP_WIDTH_PX};
use quantick_chart::toolbar_collapse::SEPARATOR_AIR_PX;
use quantick_control_handlers::built_in::PLUGINS;
use quantick_paper::PaperAccount;
use quantick_paper::plugin_api::plugin::Plugin;
use quantick_paper::plugin_api::top_bar::{Card, Facts, LOCK, Lamp, Tone};
use quantick_paper::route::{KillNotice, RouteTone};
use serde_json::Value;

use crate::plugin_panel::Button;

/// What a lamp and its air take from the row.
const RUN_PX: f32 = LAMP_WIDTH_PX + SEPARATOR_AIR_PX;
/// What "+N" takes from it.
const MORE_PX: f32 = 28.0;

/// The most characters of a script lamp's word or figures, and of its hover.
const WORD_CHARS: usize = 16;
const HOVER_CHARS: usize = 400;

/// What the lamp of one plugin's screen shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptLamp {
    /// The plugin's id: a click opens its drawer panel.
    pub plugin: String,
    pub tone: Tone,
    pub icon: String,
    pub word: String,
    pub figures: String,
    pub hover: String,
}

impl ScriptLamp {
    /// The lamp of a `plugin` whose screen owes its answer: no old word of it.
    #[must_use]
    pub fn waiting(plugin: &Button) -> Self {
        Self {
            plugin: plugin.id.clone(),
            tone: Tone::Near,
            icon: plugin.glyph.clone(),
            word: plugin.name.chars().take(WORD_CHARS).collect(),
            figures: "waiting".to_owned(),
            hover: format!("{}: no answer yet", plugin.name),
        }
    }

    /// The lamp of `plugin`: what its script answered, else the fault that
    /// stopped its screen. A null answer shows none; a stopped screen, or an
    /// answer that is no lamp, says so.
    #[must_use]
    pub fn read(plugin: &Button, answer: Result<&Value, &str>) -> Option<Self> {
        if answer.is_ok_and(Value::is_null) {
            return None;
        }
        let cut = |text: &str, most| text.chars().take(most).collect::<String>();
        let answer =
            answer.and_then(|a| a.is_object().then_some(a).ok_or("lamp() answered no lamp"));
        let (tone, word, figures, hover) = match answer {
            Ok(lamp) => {
                let text = |key: &str| lamp[key].as_str().unwrap_or_default();
                let tone = match text("tone") {
                    "near" => Tone::Near,
                    "wait" => Tone::Wait,
                    "stop" => Tone::Stop,
                    _ => Tone::Calm,
                };
                (tone, text("word"), text("figures"), text("hover"))
            }
            Err(fault) => (Tone::Near, plugin.name.as_str(), "stopped", fault),
        };
        let gap = if hover.is_empty() { "" } else { ": " };
        Some(Self {
            plugin: plugin.id.clone(),
            tone,
            icon: plugin.glyph.clone(),
            word: cut(word, WORD_CHARS),
            figures: cut(figures, WORD_CHARS),
            hover: cut(&format!("{}{gap}{hover}", plugin.name), HOVER_CHARS),
        })
    }
}

/// One lamp of the row.
#[derive(Debug, Clone, PartialEq)]
pub enum RowLamp {
    /// A built-in plugin's, or the kill switch.
    Own(Lamp),
    Script(ScriptLamp),
}

impl RowLamp {
    /// The card a click opens under it.
    #[must_use]
    pub fn card(&self) -> Option<&Card> {
        match self {
            Self::Own(lamp) => lamp.card.as_ref(),
            Self::Script(_) => None,
        }
    }

    /// Whether a click does something: a card, or a plugin's panel.
    fn opens(&self) -> bool {
        matches!(self, Self::Script(_)) || self.card().is_some()
    }

    /// Its word and figures, as the list of lamps left out writes it.
    #[must_use]
    pub fn words(&self) -> String {
        let lamp = self.scene(false);
        format!("{} {}", lamp.word, lamp.figures)
    }

    #[must_use]
    pub fn hover(&self) -> &str {
        match self {
            Self::Own(lamp) => &lamp.hover,
            Self::Script(lamp) => &lamp.hover,
        }
    }

    /// The lamp as painted on a `dark` or light window.
    #[must_use]
    pub fn scene(&self, dark: bool) -> chrome_scene::Lamp<'_> {
        let (tone, icon, word, figures, fill) = match self {
            Self::Own(l) => (l.tone, l.icon, &l.word, &l.figures, l.fill),
            Self::Script(l) => (l.tone, l.icon.as_str(), &l.word, &l.figures, None),
        };
        chrome_scene::Lamp {
            tone: rgb(tone, dark),
            solid: tone == Tone::Stop,
            icon,
            word,
            figures,
            fill,
        }
    }
}

/// `own` as they stand, then `scripts`, by tone among themselves.
#[must_use]
pub fn row(own: Vec<Lamp>, mut scripts: Vec<ScriptLamp>) -> Vec<RowLamp> {
    scripts.sort_by_key(|lamp| Reverse(lamp.tone));
    let own = own.into_iter().map(RowLamp::Own);
    own.chain(scripts.into_iter().map(RowLamp::Script))
        .collect()
}

/// The lamps on the chart `account` trades from.
#[must_use]
pub fn lit(
    account: &PaperAccount,
    kill: Option<&KillNotice>,
    scripts: Vec<ScriptLamp>,
) -> Vec<RowLamp> {
    let day = account.trading_lock().and_then(|lock| {
        let at = account.lock_at();
        lock.report().day_on(at.route.id(), at.asset)
    });
    row(of(PLUGINS, &Facts { day }, kill), scripts)
}

fn of(plugins: &[Plugin], facts: &Facts, kill: Option<&KillNotice>) -> Vec<Lamp> {
    let lamps = plugins.iter().filter_map(|plugin| {
        let mut lamp = plugin.top_bar?.lamp(facts)?;
        if let Some(card) = &mut lamp.card {
            card.acts.retain(|act| plugin.calls.contains(&act.call));
        }
        Some(lamp)
    });
    let mut lamps: Vec<Lamp> = lamps.collect();
    lamps.sort_by_key(|lamp| Reverse(lamp.tone));
    let Some(kill) = kill else { return lamps };
    let covered = (!lamps.is_empty()).then(|| lamps.remove(0));
    let (id, card) = covered.map_or(("kill-switch", None), |lamp| (lamp.id, lamp.card));
    let over = Lamp {
        id,
        tone: Tone::Stop,
        icon: LOCK,
        word: "KILL SWITCH".to_owned(),
        figures: kill.state.word().to_owned(),
        fill: None,
        hover: kill.sentence.clone(),
        card: card.map(|mut card| {
            let why = card.why.map(|why| format!(" {why}"));
            card.why = Some(kill.sentence.clone() + &why.unwrap_or_default());
            card
        }),
    };
    lamps.insert(0, over);
    lamps
}

/// The room the row's other groups leave: for the first lamp once a click on it
/// does something, and for the count of the others. The kill switch alone folds no group:
/// it takes free room or leaves it to the status line.
#[must_use]
pub fn reserved(lamps: &[RowLamp]) -> f32 {
    let first = lamps.first().is_some_and(RowLamp::opens);
    let first = if first { RUN_PX } else { 0.0 };
    first + if lamps.len() > 1 { MORE_PX } else { 0.0 }
}

/// Whether the lamp at `at` shows in `free` room; past the first, one that does
/// not is counted.
#[must_use]
pub fn fits(at: usize, lamp: &RowLamp, free: f32) -> bool {
    match at {
        0 => lamp.opens() || free >= RUN_PX,
        _ => free >= RUN_PX + MORE_PX,
    }
}

/// `tone` on a `dark` or light window: the REAL route's red, the DEMO route's
/// blue, and `None` for the window's quiet ink. Never gold, ochre or orange.
#[must_use]
pub const fn rgb(tone: Tone, dark: bool) -> Option<[u8; 3]> {
    match (tone, dark) {
        (Tone::Calm, _) => None,
        // Stop is a fill under white ink, so it keeps the deep red.
        (Tone::Near, false) | (Tone::Stop, _) => RouteTone::Real.rgb(),
        (Tone::Near, true) => Some([0xE5, 0x6A, 0x6A]),
        (Tone::Wait, false) => RouteTone::Demo.rgb(),
        (Tone::Wait, true) => Some([0x7F, 0xA8, 0xE8]),
    }
}

#[cfg(test)]
#[path = "lamps_tests.rs"]
pub(crate) mod lamps_tests;
