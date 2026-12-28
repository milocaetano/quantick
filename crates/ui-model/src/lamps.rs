//! The top bar's lamps: one from each built-in plugin that has something to
//! show, worst first, and the kill switch, quantick's own, over the first.
use std::cmp::Reverse;

use quantick_appearance::chrome_scene::LAMP_WIDTH_PX;
use quantick_chart::toolbar_collapse::SEPARATOR_AIR_PX;
use quantick_paper::PaperAccount;
use quantick_paper::plugin_api::top_bar::{Facts, LOCK, Lamp, Tone, TopBar};
use quantick_paper::route::{KillNotice, RouteTone};

/// The plugins with a lamp, one line each.
const PLUGINS: &[&dyn TopBar] = &[&quantick_trading_lock::DayLamp];

/// What a lamp and its air take from the row.
const RUN_PX: f32 = LAMP_WIDTH_PX + SEPARATOR_AIR_PX;
/// What "+N" takes from it.
const MORE_PX: f32 = 28.0;

/// The lamps on the chart `account` trades from.
#[must_use]
pub fn lit(account: &PaperAccount, kill: Option<&KillNotice>) -> Vec<Lamp> {
    let day = account.trading_lock().and_then(|lock| {
        let at = account.lock_at();
        lock.report().day_on(at.route.id(), at.asset)
    });
    of(PLUGINS, &Facts { day }, kill)
}

fn of(plugins: &[&dyn TopBar], facts: &Facts, kill: Option<&KillNotice>) -> Vec<Lamp> {
    let lamps = plugins.iter().filter_map(|plugin| {
        let mut lamp = plugin.lamp(facts)?;
        if let Some(card) = &mut lamp.card {
            card.acts.retain(|act| plugin.calls().contains(&act.call));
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

/// The room the row's other groups leave: for the first lamp once it has a
/// card, and for the count of the others. The kill switch alone folds no group:
/// it takes free room or leaves it to the status line.
#[must_use]
pub fn reserved(lamps: &[Lamp]) -> f32 {
    let first = lamps.first().is_some_and(|lamp| lamp.card.is_some());
    let first = if first { RUN_PX } else { 0.0 };
    first + if lamps.len() > 1 { MORE_PX } else { 0.0 }
}

/// Whether the lamp at `at` shows in `free` room; past the first, one that does
/// not is counted.
#[must_use]
pub fn fits(at: usize, lamp: &Lamp, free: f32) -> bool {
    match at {
        0 => lamp.card.is_some() || free >= RUN_PX,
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
