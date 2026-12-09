#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(line) = std::str::from_utf8(data) else {
        return;
    };

    let _ = quantick_feed_mt5::report_for_line(line);

    if let Ok(msg) = quantick_feed_mt5::parse_line(line) {
        match msg {
            quantick_feed_mt5::BridgeMsg::Tick(tick) => {
                let mut mapper =
                    quantick_feed_mt5::TickMapper::new(quantick_feed_mt5::SideMode::TickRule, 0);
                let _ = mapper.map(&tick);
            }
            quantick_feed_mt5::BridgeMsg::Book(book) => {
                let mut mapper = quantick_feed_mt5::BookMapper::new("WIN$N", 1, None, None, 0);
                let _ = mapper.map(&book);
            }
            quantick_feed_mt5::BridgeMsg::Rate(chunk) => {
                let mut mapper = quantick_feed_mt5::RateMapper::new(60_000, 0);
                for row in &chunk.bars {
                    let _ = mapper.map(row);
                }
            }
            _ => {}
        }
    }
});
