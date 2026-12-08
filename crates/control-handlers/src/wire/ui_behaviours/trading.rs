//! The paper ticket: what a trader does to an order or a position.
//!
//! Read [`super`] first: it says why the rows are written, how they are
//! joined, and what the drift guard does with them.

use super::{Mapping, Source, UiBehaviour};

/// Every row this family owns.
pub const ROWS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "trade.account.route",
        title: "Choose where orders go: the simulator or the broker account",
        reach: "the Trading panel's Account selector, the toolbar's orders notice",
        keys: &[
            (Source::Authored, "the Trading panel Account selector"),
            (Source::ToolbarAction, "OpenAccountList"),
        ],
        mapping: capability!("trade.account.select"),
    },
    UiBehaviour {
        id: "trade.aim.bracket",
        title: "Send an entry with its stop and target attached",
        reach: "the ticket's bracket fields, and the aim on the chart",
        keys: &[(
            Source::Authored,
            "the ticket bracket fields and the aim on the chart",
        )],
        mapping: capability!("trade.order.bracket"),
    },
    UiBehaviour {
        id: "trade.instrument.money.set",
        title: "Declare what one point of an instrument is worth",
        reach: "the Trading panel's instrument section",
        keys: &[(Source::Authored, "the Trading panel instrument section")],
        mapping: capability!("trade.instrument.set_money"),
    },
    UiBehaviour {
        id: "trade.journal.filter",
        title: "Filter the trades ledger by source, dates, #tags or session name",
        reach: "the Trades tab's filter row",
        keys: &[(
            Source::Authored,
            "the Trades tab source pills, date picker and search box",
        )],
        mapping: capability!("session.journal.set"),
    },
    UiBehaviour {
        id: "trade.journal.session.delete",
        title: "Delete a saved trading session behind an inline confirm",
        reach: "a session row's menu in the Trades tab, Del over the ledger",
        keys: &[(
            Source::Authored,
            "the Trades tab session menu and Del over the ledger",
        )],
        mapping: capability!("session.journal.delete"),
    },
    UiBehaviour {
        id: "trade.journal.session.fold",
        title: "Fold a trading session shut inside its day, or open it",
        reach: "a session row's caret in the Trades tab",
        keys: &[(Source::Authored, "the Trades tab session row caret")],
        mapping: capability!("session.journal.set"),
    },
    UiBehaviour {
        id: "trade.journal.session.rename",
        title: "Name a trading session",
        reach: "a session row's menu in the Trades tab, F2 over the ledger",
        keys: &[(
            Source::Authored,
            "the Trades tab session menu and F2 over the ledger",
        )],
        mapping: capability!("session.journal.set"),
    },
    UiBehaviour {
        id: "trade.journal.trade.tag",
        title: "Tag a closed trade",
        reach: "the Trades tab's tag strip for the selected trade, # over the ledger",
        keys: &[(
            Source::Authored,
            "the Trades tab tag strip and # over the ledger",
        )],
        mapping: capability!("session.journal.set"),
    },
    UiBehaviour {
        id: "trade.lock.day.read",
        title: "See the day against the trading lock: loss used, size allowed, pause, why locked",
        reach: "the toolbar's day signal and the day card it opens, the entry buttons' padlock",
        keys: &[(
            Source::Authored,
            "the toolbar day signal and its card, painted from the read",
        )],
        mapping: capability!("trade.lock.read"),
    },
    UiBehaviour {
        id: "trade.lock.rules.edit",
        title: "Choose the trading lock's rules, from the next session",
        reach: "window menu, Panels; the day card's button; the price axis menu's day-lock \
                section; the Discipline window's Save; the unreadable rules banner's Open \
                lock settings",
        keys: &[
            (Source::ToolbarAction, "OpenDiscipline"),
            (Source::MenuEntry, "Discipline rules…"),
        ],
        mapping: capability!("trade.lock.set"),
    },
    UiBehaviour {
        id: "trade.lock.rules.restore",
        title: "Put back the trading lock's last rules while its rules file does not read",
        reach: "the banner that stands while the rules file does not read: Restore last rules",
        keys: &[(
            Source::Authored,
            "the unreadable rules banner's Restore last rules",
        )],
        mapping: capability!("trade.lock.restore_last_good"),
    },
    UiBehaviour {
        id: "trade.market.buy",
        title: "Buy at market, simulated",
        reach: "toolbar trade group, Trading panel, Shift+B",
        keys: &[
            (Source::ToolbarAction, "PaperBuy"),
            (Source::Hotkey, "PAPER_BUY_SHORTCUT"),
        ],
        mapping: capability!("trade.order.place"),
    },
    UiBehaviour {
        id: "trade.market.sell",
        title: "Sell at market, simulated",
        reach: "toolbar trade group, Trading panel, Shift+S",
        keys: &[
            (Source::ToolbarAction, "PaperSell"),
            (Source::Hotkey, "PAPER_SELL_SHORTCUT"),
        ],
        mapping: capability!("trade.order.place"),
    },
    UiBehaviour {
        id: "trade.order.place_at_price",
        title: "Rest an order at the price under the pointer",
        reach: "the canvas right-click menu's trade section",
        keys: &[(
            Source::Authored,
            "the canvas right-click menu trade section, resolved per click",
        )],
        mapping: capability!("trade.order.place"),
    },
    UiBehaviour {
        id: "trade.orders.cancel_all",
        title: "Cancel every working order without trading",
        reach: "Trading panel, Shift+X",
        keys: &[(Source::Hotkey, "PAPER_CANCEL_SHORTCUT")],
        mapping: capability!("trade.order.cancel_all"),
    },
    UiBehaviour {
        id: "trade.position.breakeven",
        title: "Move the position's stop to its entry while in profit",
        reach: "the Trading panel's position card",
        keys: &[(Source::Authored, "the position card Breakeven button")],
        mapping: capability!("trade.position.protect"),
    },
    UiBehaviour {
        id: "trade.position.bracket",
        title: "Set or remove the open position's stop and target",
        reach: "the Trading panel's position card SL and TP rows",
        keys: &[(
            Source::Authored,
            "the position card SL and TP rows, their Set and clear buttons",
        )],
        mapping: capability!("trade.position.protect"),
    },
    UiBehaviour {
        id: "trade.position.close",
        title: "Exit the open position at the next print",
        reach: "toolbar trade group, Trading panel",
        keys: &[(Source::ToolbarAction, "PaperClose")],
        mapping: capability!("trade.position.close"),
    },
    UiBehaviour {
        id: "trade.position.close_half",
        title: "Close half the open position at the next print",
        reach: "the Trading panel's position card",
        keys: &[(Source::Authored, "the position card Close 50% button")],
        mapping: capability!("trade.position.close"),
    },
    UiBehaviour {
        id: "trade.position.flatten",
        title: "Close the position and cancel every working order",
        reach: "Trading panel, Shift+F",
        keys: &[(Source::Hotkey, "PAPER_FLATTEN_SHORTCUT")],
        mapping: capability!("trade.position.flatten"),
    },
    UiBehaviour {
        id: "trade.position.reverse",
        title: "Reverse the simulated position",
        reach: "toolbar trade group, Trading panel, Shift+R",
        keys: &[
            (Source::Hotkey, "PAPER_REVERSE_SHORTCUT"),
            (Source::ToolbarAction, "PaperReverse"),
        ],
        mapping: capability!("trade.position.reverse"),
    },
    UiBehaviour {
        id: "trade.ticket.risk.set",
        title: "Say what one trade may lose",
        reach: "the Trading panel's risk section",
        keys: &[(Source::Authored, "the Trading panel risk field")],
        mapping: capability!("trade.risk.set"),
    },
    UiBehaviour {
        id: "trade.ticket.ruler.set",
        title: "Walk the projected stop and target out from the aim",
        reach: "the ruler wheel on the chart's aim",
        keys: &[(Source::Authored, "the ruler wheel on the chart aim")],
        mapping: capability!("trade.ruler.set"),
    },
    UiBehaviour {
        id: "trade.ticket.strategy.select",
        title: "Choose the ticket's exit ladder",
        reach: "the Trading panel's strategy selector",
        keys: &[(Source::Authored, "the Trading panel strategy selector")],
        mapping: capability!("trade.strategy.select"),
    },
];
