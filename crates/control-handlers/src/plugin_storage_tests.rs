//! The calls over a made-up plugin. What is kept, and what is refused, are
//! `quantick_stores::plugin_records`' tests.

use quantick_paper::plugin_api::storage::Storage;

use super::*;
use crate::scratch::ScratchDir;
use crate::test_support::{FakeAccess, FakeWindow};

const PLUGINS: &[Plugin] = &[
    Plugin::new("remarks", "Remarks", "1").storage(Storage {
        one: "remark",
        chars: 20,
        refuses: |_, _| None,
    }),
    Plugin::new("keeps-none", "Keeps none", "1"),
];

struct Home(ScratchDir);

impl Lend<PluginStorage> for Home {
    fn lend(&mut self) -> PluginFiles<'_> {
        PluginFiles {
            plugins: PLUGINS,
            path: Box::new(|file| self.0.path().join(file)),
        }
    }
}

type Answer = Result<Value, ControlError>;

fn call(home: &mut Home, access: &mut FakeAccess, id: &str, input: &Value) -> Answer {
    let mut registry = ActionRegistry::<Home, FakeAccess>::new();
    register(&mut registry).expect("docks");
    let call = registry.lookup(id, 1).expect(id);
    (call.handler)(home, access, &FakeWindow::assistant(), input)
}

#[test]
fn an_agent_writes_reads_changes_and_deletes_and_the_journal_has_no_words() {
    let (mut home, mut access) = (
        Home(ScratchDir::new("plugin-storage")),
        FakeAccess::default(),
    );
    let text = |text| json!({ "plugin": "remarks", "key": "a", "text": text });
    let one = json!({ "plugin": "remarks", "key": "a" });
    for (id, input, answer) in [
        (READ_CAPABILITY_ID, one.clone(), json!({ "keys": [] })),
        (WRITE_CAPABILITY_ID, text("first"), one.clone()),
        (
            READ_CAPABILITY_ID,
            one.clone(),
            json!({ "keys": ["a"], "text": "first" }),
        ),
        (
            READ_CAPABILITY_ID,
            json!({ "plugin": "remarks" }),
            json!({ "keys": ["a"] }),
        ),
        (
            CHANGE_CAPABILITY_ID,
            text("second"),
            json!({ "plugin": "remarks", "key": "a", "was": "first" }),
        ),
        (
            DELETE_CAPABILITY_ID,
            one.clone(),
            json!({ "plugin": "remarks", "key": "a", "was": "second" }),
        ),
        (READ_CAPABILITY_ID, one.clone(), json!({ "keys": [] })),
    ] {
        let answered = call(&mut home, &mut access, id, &input).expect(id);
        assert_eq!(answered, answer, "{id}");
    }
    let journaled: Vec<_> = (access.events.iter())
        .map(|event| (event.kind.to_string(), event.payload.clone()))
        .collect();
    let kinds = [WRITTEN_EVENT_KIND, CHANGED_EVENT_KIND, DELETED_EVENT_KIND];
    assert_eq!(
        journaled,
        kinds.map(|kind| (kind.to_owned(), one.clone())).to_vec()
    );
}

#[test]
fn a_refusal_says_whose_it_is_to_correct_and_journals_nothing() {
    let (mut home, mut access) = (
        Home(ScratchDir::new("plugin-storage-refused")),
        FakeAccess::default(),
    );
    let text = |plugin| json!({ "plugin": plugin, "key": "a", "text": "x" });
    for plugin in ["keeps-none", "unknown"] {
        let refused = call(&mut home, &mut access, WRITE_CAPABILITY_ID, &text(plugin))
            .expect_err("it has no storage");
        assert!(!refused.retryable && refused.message.contains("plugin.list"));
    }
    let gone = json!({ "plugin": "remarks", "key": "a" });
    let refused = call(&mut home, &mut access, DELETE_CAPABILITY_ID, &gone);
    assert!(!refused.expect_err("nothing there").retryable);

    // The disk refuses: it may be tried again.
    let in_the_way = home.0.path().join("plugin-remarks.toml.tmp");
    std::fs::create_dir(&in_the_way).expect("in the way");
    let refused = call(
        &mut home,
        &mut access,
        WRITE_CAPABILITY_ID,
        &text("remarks"),
    )
    .expect_err("the disk refuses");
    assert!(refused.retryable, "{refused:?}");

    // A newer quantick's file: it may not, and the read says so.
    let file = home.0.path().join("plugin-remarks.toml");
    std::fs::write(&file, "version = 2\n").expect("writes");
    let refused = call(
        &mut home,
        &mut access,
        WRITE_CAPABILITY_ID,
        &text("remarks"),
    )
    .expect_err("not over it");
    assert!(!refused.retryable, "{refused:?}");
    let read = call(&mut home, &mut access, READ_CAPABILITY_ID, &gone).expect("reads");
    assert_eq!(read["problem"], json!(refused.message));
    assert!(access.events.is_empty());
}
