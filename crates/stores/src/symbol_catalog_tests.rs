//! The catalogue's add and remove rules: a refused edit changes nothing in
//! memory or on disk; an accepted one reaches both.

use super::*;
use crate::config::{ConfigSource, EMBEDDED_DEFAULT, FeedConfig, ProviderKind};
use crate::scratch::ScratchFile;

/// Two MetaTrader feeds, each offering its own symbol, with `US500` mapped
/// to a port: valid as written, and one cross-feed duplicate away from not.
fn two_metatrader_feeds() -> AppConfig {
    let mut ports = std::collections::BTreeMap::new();
    ports.insert("US500".to_string(), 9102_u16);
    let mut config = AppConfig::with_feeds(
        "tickmill",
        "US500",
        vec![
            FeedConfig::new(
                "tickmill",
                "MetaTrader 5 — Tickmill",
                ProviderKind::MetaTrader,
                &["US500"],
            ),
            FeedConfig::new(
                "b3",
                "MetaTrader 5 — B3",
                ProviderKind::MetaTrader,
                &["WIN$N"],
            ),
        ],
    );
    config.metatrader.ports = ports;
    config
}

/// The catalogue's three borrows, owned by the test.
struct Fixture {
    config: AppConfig,
    added: symbols_file::AddedSymbols,
    file: ScratchFile,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let config = two_metatrader_feeds();
        config.validate().expect("the fixture is valid as written");
        Self {
            config,
            added: symbols_file::AddedSymbols::default(),
            file: ScratchFile::new("symbol-catalog", name),
        }
    }

    /// The shipped config loaded the way a launch loads it, over a sidecar
    /// that records `records`.
    fn loaded(name: &str, records: &[(&str, &str)]) -> Self {
        let file = ScratchFile::new("symbol-catalog", name);
        let mut added = symbols_file::AddedSymbols::default();
        for (feed_id, symbol) in records {
            added.add(feed_id, symbol);
        }
        symbols_file::save(&file, &added).expect("the sidecar is written");
        let config =
            crate::config::parse_config_source(EMBEDDED_DEFAULT, &ConfigSource::Embedded, &file)
                .expect("the shipped config loads with its sidecar");
        Self {
            config,
            added: symbols_file::load(&file),
            file,
        }
    }

    fn catalog(&mut self) -> SymbolCatalog<'_> {
        SymbolCatalog {
            config: &mut self.config,
            added: &mut self.added,
            path: &self.file,
        }
    }
}

/// The catalog's rule refusing an edit, in the trader's words.
fn rule(reason: &str) -> Result<(), CatalogRefusal> {
    Err(CatalogRefusal::Rule(reason.to_owned()))
}

fn offers(config: &AppConfig, feed_id: &str, symbol: &str) -> bool {
    config
        .feed(feed_id)
        .expect("the feed")
        .symbols
        .iter()
        .any(|offered| offered == symbol)
}

/// Typing `US500` into the B3 feed would make two MetaTrader feeds offer one
/// mapped symbol, a config the app refuses to load. Persisting it used to
/// kill the next launch with an error naming the config file, which was not
/// the file that broke.
#[test]
fn an_addition_the_whole_config_rejects_is_refused_and_writes_nothing() {
    let mut fx = Fixture::new("refused.toml");
    let reason = fx
        .catalog()
        .add("b3", "US500")
        .expect_err("two metatrader feeds cannot offer one mapped symbol");

    let reason = reason.to_string();
    assert!(reason.contains("US500"), "the reason names it: {reason}");
    assert!(
        !offers(&fx.config, "b3", "US500"),
        "the catalog is untouched"
    );
    assert!(!fx.added.contains("b3", "US500"), "nothing is remembered");
    assert!(!fx.file.exists(), "and nothing is persisted");
}

#[test]
fn an_accepted_addition_joins_the_catalog_and_the_sidecar() {
    let mut fx = Fixture::new("accepted.toml");

    fx.catalog()
        .add("tickmill", "WINQ26")
        .expect("a symbol no other feed maps is accepted");

    assert!(offers(&fx.config, "tickmill", "WINQ26"));
    assert!(fx.added.contains("tickmill", "WINQ26"));
    let written = std::fs::read_to_string(&fx.file).expect("the sidecar was written");
    assert!(
        written.contains("WINQ26"),
        "it records the symbol: {written}"
    );
    assert!(
        written.contains("quantick.toml is never modified"),
        "and says the config file is left alone: {written}"
    );
    assert!(
        symbols_file::load(&fx.file).contains("tickmill", "WINQ26"),
        "the next launch reads it back"
    );
}

#[test]
fn a_symbol_the_feed_already_offers_is_refused_by_name() {
    let mut fx = Fixture::new("duplicate.toml");

    assert_eq!(
        fx.catalog().add("b3", "WIN$N"),
        rule("MetaTrader 5 — B3 already offers WIN$N")
    );
    assert!(!fx.added.contains("b3", "WIN$N"));
    assert!(!fx.file.exists(), "a refusal writes nothing");
}

/// The catalogue refuses a symbol the feed does not list and the feed's last
/// symbol, since a feed with none fails validation. The B3 feed here is one
/// the file ships empty, its one symbol added by the trader, so its config
/// origin does not decide first.
#[test]
fn a_removal_the_feed_cannot_take_is_refused_and_writes_nothing() {
    let mut fx = Fixture::new("removal.toml");
    fx.config.feeds[1].shipped_symbols.clear();
    fx.added.add("b3", "WIN$N");

    assert_eq!(
        fx.catalog().remove("b3", "NOPE"),
        rule("MetaTrader 5 — B3 does not list NOPE")
    );
    assert_eq!(
        fx.catalog().remove("b3", "WIN$N"),
        rule("WIN$N is the last symbol MetaTrader 5 — B3 offers; a feed keeps at least one"),
        "the last symbol stays, refused for being the last"
    );
    assert!(offers(&fx.config, "b3", "WIN$N"));
    assert!(!fx.file.exists(), "a refusal writes nothing");
}

/// The file may name a symbol only the sidecar offers. Taking that symbol out
/// would leave a file the next launch refuses, so the removal is refused.
#[test]
fn a_removal_the_config_file_depends_on_is_refused_and_changes_nothing() {
    type Name = fn(&mut AppConfig);
    let rows: [(&str, Name, &str); 4] = [
        (
            "port",
            |config| {
                config.metatrader.ports.insert("WINQ26".to_owned(), 9103);
            },
            "[metatrader.ports]",
        ),
        (
            "alias",
            |config| {
                let aliases = &mut config.feeds[0].asset_aliases;
                aliases.insert("WINQ26".to_owned(), vec!["index".to_owned()]);
            },
            "names aliases",
        ),
        (
            "default",
            |config| config.default_symbol = "WINQ26".to_owned(),
            "default_symbol",
        ),
        (
            "default behind another opening",
            |config| {
                config.default_symbol = "WINQ26".to_owned();
                config.open_on("b3".to_owned(), "WIN$N".to_owned());
            },
            "default_symbol",
        ),
    ];
    for (row, name, said) in rows {
        let mut fx = Fixture::new(&format!("needed-{}.toml", row.replace(' ', "-")));
        fx.catalog().add("tickmill", "WINQ26").expect(row);
        name(&mut fx.config);
        fx.config.validate().expect(row);
        let (config, added) = (fx.config.clone(), fx.added.clone());
        let sidecar = std::fs::read(&fx.file).expect(row);

        let refusal = fx.catalog().check_remove("tickmill", "WINQ26");
        let reason = refusal.expect_err(row).to_string();
        assert!(reason.contains(said), "{row}: {reason}");
        assert!(reason.contains("WINQ26"), "{row}: {reason}");
        assert_eq!(
            fx.catalog().remove("tickmill", "WINQ26"),
            Err(CatalogRefusal::Rule(reason)),
            "{row}"
        );
        assert_eq!(fx.config, config, "{row}: the catalog is untouched");
        assert_eq!(fx.added, added, "{row}: so is the record");
        assert_eq!(std::fs::read(&fx.file).expect(row), sidecar, "{row}");
    }
}

/// The market this launch opened on is not one the file names: it can go, and
/// the catalog still takes edits after it.
#[test]
fn the_added_market_a_launch_opened_on_can_be_removed() {
    let mut fx = Fixture::new("opened-on.toml");
    fx.catalog().add("tickmill", "WINQ26").expect("added");
    fx.config
        .open_on("tickmill".to_owned(), "WINQ26".to_owned());

    assert_eq!(fx.catalog().remove("tickmill", "WINQ26"), Ok(()));
    assert_eq!(fx.config, two_metatrader_feeds());
    assert_eq!(fx.catalog().add("tickmill", "WDOZ25"), Ok(()));
}

/// The sidecar records only additions, so a symbol the config file ships
/// that was taken out came back at the next launch. It is refused instead,
/// in the palette's words, and nothing changes in memory or on disk.
#[test]
fn a_symbol_the_config_ships_is_refused_and_nothing_changes() {
    let mut fx = Fixture::new("shipped.toml");
    fx.catalog()
        .add("tickmill", "WINQ26")
        .expect("a second symbol, so US500 is not the feed's last");
    let config = fx.config.clone();
    let sidecar = std::fs::read_to_string(&fx.file).expect("the addition was written");

    let refusal = Err(StoreError::Refused(
        "US500 comes from the config file; only a market you added can be removed".to_owned(),
    ));

    assert_eq!(
        fx.catalog().check_remove("tickmill", "US500"),
        refusal,
        "asked first, it says why"
    );
    assert_eq!(
        fx.catalog().remove("tickmill", "US500"),
        refusal.map_err(|error| CatalogRefusal::Rule(error.to_string()))
    );
    assert_eq!(fx.config, config, "the catalog is untouched");
    assert_eq!(
        std::fs::read_to_string(&fx.file).expect("the sidecar stays"),
        sidecar,
        "and so is the sidecar"
    );
}

/// The trader added a symbol before a release shipped it: the sidecar
/// records it and the file lists it. It still comes from the config file,
/// since the load keeps the file's own list apart from the sidecar's.
#[test]
fn a_shipped_symbol_the_sidecar_also_records_is_refused_and_nothing_changes() {
    let mut fx = Fixture::loaded("shipped-and-added.toml", &[("binance", "ETHUSDT")]);
    let config = fx.config.clone();
    let sidecar = std::fs::read_to_string(&fx.file).expect("the sidecar was written");
    let refusal = Err(StoreError::Refused(
        "ETHUSDT comes from the config file; only a market you added can be removed".to_owned(),
    ));

    assert_eq!(fx.catalog().check_remove("binance", "ETHUSDT"), refusal);
    assert_eq!(
        fx.catalog().remove("binance", "ETHUSDT"),
        refusal.map_err(|error| CatalogRefusal::Rule(error.to_string()))
    );
    assert_eq!(fx.config, config, "the catalog is untouched");
    assert!(
        fx.added.contains("binance", "ETHUSDT"),
        "the sidecar keeps its record"
    );
    assert_eq!(
        std::fs::read_to_string(&fx.file).expect("the sidecar stays"),
        sidecar,
        "and so does its file"
    );
}

#[test]
fn a_removed_addition_leaves_the_catalog_and_stays_gone_after_a_reload() {
    let mut fx = Fixture::new("removed.toml");
    fx.catalog()
        .add("tickmill", "WINQ26")
        .expect("a symbol no other feed maps is accepted");

    assert_eq!(fx.catalog().check_remove("tickmill", "WINQ26"), Ok(()));
    fx.catalog()
        .remove("tickmill", "WINQ26")
        .expect("a symbol the trader added can go");

    assert!(!offers(&fx.config, "tickmill", "WINQ26"));
    assert!(!fx.added.contains("tickmill", "WINQ26"));
    let mut relaunched = two_metatrader_feeds();
    relaunched.merge_added_symbols(&symbols_file::load(&fx.file));
    assert!(
        !offers(&relaunched, "tickmill", "WINQ26"),
        "the next launch does not bring it back"
    );
}

/// An addition taken straight back, as a refused add-and-switch takes its
/// own, leaves the catalog, the record and the sidecar as they were: the
/// same bytes over an earlier addition, still no file on a fresh install.
/// The removal alone keeps the emptied file, which an export carries.
#[test]
fn an_addition_taken_back_leaves_catalog_and_sidecar_as_they_were() {
    for earlier in [Some("WINQ26"), None] {
        let mut fx = Fixture::new(&format!("taken-back-{}.toml", earlier.is_some()));
        if let Some(symbol) = earlier {
            fx.catalog()
                .add("tickmill", symbol)
                .expect("an earlier addition writes the sidecar");
        }
        let (config, added) = (fx.config.clone(), fx.added.clone());
        let sidecar = std::fs::read(&fx.file).ok();
        let existed = fx.catalog().sidecar_exists();

        fx.catalog()
            .add("tickmill", "WDOZ25")
            .expect("a new symbol is accepted");
        fx.catalog()
            .remove("tickmill", "WDOZ25")
            .expect("a symbol the trader just added can go");
        assert!(fx.file.exists(), "{earlier:?}: the removal writes the file");
        if !existed {
            fx.catalog().restore_absent_sidecar();
        }

        assert_eq!(fx.config, config, "{earlier:?}: the catalog is as it was");
        assert_eq!(fx.added, added, "{earlier:?}: so is the record");
        assert_eq!(
            std::fs::read(&fx.file).ok(),
            sidecar,
            "{earlier:?}: and the sidecar, byte for byte or still absent"
        );
    }
}

/// A feed the config does not have is named as unknown on both edits, not
/// as one that already offers or does not list the symbol.
#[test]
fn an_edit_to_an_unknown_feed_is_refused_as_an_unknown_feed() {
    let mut fx = Fixture::new("unknown-feed.toml");

    assert_eq!(
        fx.catalog().add("nyse", "WIN$N"),
        rule("nyse is not a configured feed")
    );
    assert_eq!(
        fx.catalog().remove("nyse", "WIN$N"),
        rule("nyse is not a configured feed")
    );
    assert!(!fx.added.contains("nyse", "WIN$N"));
    assert!(!fx.file.exists(), "a refusal writes nothing");
}

/// Durable edits: a sidecar write that does not land refuses the edit and
/// changes nothing, in memory or on disk, so the market is never listed for
/// this session only; a session that writes no store is told so apart from a
/// failed write. The same edit lands once saving works again.
#[test]
fn an_edit_whose_sidecar_write_fails_is_refused_and_changes_nothing() {
    use quantick_workspace::write_refusal::refuse_test_writes;
    type Edit = fn(&mut SymbolCatalog<'_>) -> Result<(), CatalogRefusal>;
    let add: Edit = |catalog| catalog.add("tickmill", "WINQ26");
    let remove: Edit = |catalog| catalog.remove("tickmill", "WINQ26");
    let rows: [(&str, bool, Edit, bool); 4] = [
        ("add refused", false, add, true),
        ("remove refused", true, remove, true),
        ("add failed", false, add, false),
        ("remove failed", true, remove, false),
    ];
    for (row, listed, edit, refused) in rows {
        let mut fx = Fixture::new(&format!("write-failed-{}.toml", row.replace(' ', "-")));
        if listed {
            fx.catalog()
                .add("tickmill", "WINQ26")
                .expect("a symbol no other feed maps is accepted");
        }
        let (config, added) = (fx.config.clone(), fx.added.clone());
        let sidecar = std::fs::read(&fx.file).ok();
        // A folder where the write stages its temp file fails the write.
        let blocker = fx.file.with_extension("toml.tmp");

        let gate = refused.then(refuse_test_writes);
        if !refused {
            std::fs::create_dir(&blocker).expect("the blocker is created");
        }
        let outcome = edit(&mut fx.catalog());
        drop(gate);
        let _ = std::fs::remove_dir(&blocker);

        let reason = match (refused, outcome) {
            (true, Err(CatalogRefusal::WritesRefused(reason)))
            | (false, Err(CatalogRefusal::WriteFailed(reason))) => reason,
            (_, outcome) => panic!("{row}: refused as its cause: {outcome:?}"),
        };
        assert!(
            reason.contains("added-symbols file") && reason.contains("WINQ26"),
            "{row}: the reason names the file and the symbol: {reason}"
        );
        assert_eq!(fx.config, config, "{row}: the catalog is untouched");
        assert_eq!(fx.added, added, "{row}: so is the record");
        assert_eq!(std::fs::read(&fx.file).ok(), sidecar, "{row}: and the file");
        edit(&mut fx.catalog()).unwrap_or_else(|error| panic!("{row}: a retry lands: {error}"));
        assert_eq!(
            offers(&fx.config, "tickmill", "WINQ26"),
            !listed,
            "{row}: the retry made the edit"
        );
    }
}
