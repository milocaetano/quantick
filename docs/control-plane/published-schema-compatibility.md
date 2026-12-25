# Published schema compatibility

The ordinary snapshot tests detect generated schemas that differ from their
current fixtures. The published compatibility tests additionally compare the
actual generated documents against a separately retained release. Regenerating
the current snapshots therefore cannot hide a same-version breaking change.

## Released source and integrity

[`schemas/control/released/v1/manifest.json`](../../schemas/control/released/v1/manifest.json)
records all 56 JSON Schema documents published at original main commit
`a808b2d87b36d73041027e4d20c053544b454a96` in
<https://github.com/milocaetano/quantick>: 10 core schemas and 46 application
schemas. Each record identifies its filename, original repository path,
generator owner, version and SHA-256 over the original Git blob bytes.

The files were copied with `git show SOURCE_COMMIT:SOURCE_PATH`, without parsing
or rendering them. The source core and application schema catalogs were checked
against the complete `*.schema.json` inventory at that commit. This is a
historical main baseline, not a claim that the campaign candidate is on main.

Each release directory holds its manifest and `schemas.jsonl`, one line per
document with its original filename and schema. Rendering a line as two-space
pretty JSON with a trailing newline gives back the published file byte for
byte, which the manifest's SHA-256 per file proves on every test run.

The manifest itself has the pinned raw-byte SHA-256
`fff12d5cc40eb0219ae336693b7aaea2e3f52695964d5da3a99b71c04ee87079`.
The shared test helper verifies that digest, source identity, each unpacked
document's digest, and that the pack and directory hold nothing else. Removing a
manifest entry, losing a packed schema or editing it fails before compatibility
is evaluated.
Repository LF normalization keeps raw-byte checks portable across Windows and CI.

[`schemas/control/released/v0.1.0/manifest.json`](../../schemas/control/released/v0.1.0/manifest.json)
records all 413 JSON Schema documents the `v0.1.0` tag published, at commit
`cf686b020e9b6d8c8897ef1e72dc7d866fde3b5c`: 10 core schemas and 403
application schemas, call schemas and version 2 documents included. It was
built the same way, `git show v0.1.0:SOURCE_PATH` per file, so each unpacked
document is the tag's Git blob byte for byte; the tag's CI ran the snapshot
tests, which hold every committed file equal to its generator. A document is
core when the tag's `public_schema_documents()` names it, application otherwise.
Its manifest also records `source_tag` and has the pinned raw-byte SHA-256
`5945559131f00a735e13683c91226659304a7b8f37ced6ef1e99d7019fbd124d`.

Treat both directories as immutable release evidence. The existing
`regenerate_public_contracts` and `regenerate_observer_schemas` regeneration
tests (ignored; run by name) write directly under `schemas/control`, where git ignores every file not already committed; neither writes
the release directory or manifest. A future release needs its own explicitly
reviewed baseline and provenance. Updating current snapshots is not permission
to replace this baseline. Hash pins detect accidental drift; repository review
is still required to prevent a deliberate edit to both fixtures and pins.

## Enforcement and coverage

The [core suite](../../crates/control/tests/published_schema_compatibility.rs)
calls `public_schema_documents()`. The
[application suite](../../crates/control-handlers/src/published_schema_compatibility_tests.rs)
calls the same folded catalog the observer snapshot test writes: the
handlers' `schema_documents::documents()` plus every call schema none of them
carries. Neither uses current snapshot JSON as the candidate schema. Both
suites check every retained release.

Both compile the same
[test-only support](../../crates/control/tests/support/published_schema.rs).
It first requires every released identity for that owner to be present in the
generated set, then calls the existing production `require_compatible_version`
for every pair. No comparison algorithm or runtime validator is duplicated.
Duplicate generated identities and unknown owners are rejected. Each suite
removes every retained published document in turn and checks for an error
naming that missing published schema; an empty generated set fails too. A
successor-document fixture proves that adding v2 can coexist with v1 while
replacing the v1 route fails coverage.

Identity includes the versioned filename. Adding a v2 document does not excuse
removing a retained v1 route. This gate protects the retained v1 set; new release
baselines require deliberate registration. The existing snapshot tests still
cover the full current generated set and retain their original regeneration
behavior.

Real-schema variants demonstrate the production version policy:

- Requiring the previously optional request-envelope `reason` fails at v1.
- Requiring the previously optional observer events-read `limit` fails at v1.
- Deleting `intake_lag`, which `observer-health-summary-v1` published at
  v0.1.0, fails at v1, although the field now carries the retired-field
  marker of the control contract, section 2.2.
- Adding an optional `client_note` property passes at v1.
- The request-envelope breaking variant is accepted at explicit v2 while still
  classified `Breaking`; zero and decreasing versions are rejected.

The breaking variants run through the same complete generated-document gate
as the normal tests, so they fail even if a current snapshot were regenerated
to match the incompatible candidate.

## Scope and limits

This change preserves all existing generated JSON fixtures and runtime
request/result/error/permission behavior. Rust additions compile only in tests. It adds no
runtime validation, per-request cost, dependency, product capability or policy
relaxation. Every touched path is test/CI-only or rare documentation tooling;
there is no per-trade, per-depth or per-frame performance claim to benchmark.

The ids in `chart.summary`'s `panes[].settings` map and the words of a choice are
data to a schema, so the comparison cannot see one removed or renamed, or an id
change between a switch and a word. The test
`published_setting_ids_keep_their_name_kind_and_words` in `quantick-stores` holds
them; a new release baseline adds that release's ids and words to it.

The capability catalogs and canonical JSON vectors are data documents, not
JSON Schemas, and are not release-comparison inputs. Schema compatibility does
not prove retry metadata, idempotency/retry behavior, consent behavior or every
runtime invariant. For example, request payload float rejection is enforced by
runtime validation, not fully expressed by the payload schema. Existing
registry, codec and runtime tests remain necessary; this change neither fixes
nor claims to verify unrelated retry metadata. The existing conservative
compatibility policy defines what this gate can detect.

## Reproduce the evidence

Run these standalone tests from the repository root without update flags:

```sh
cargo test -p quantick-control --test published_schema_compatibility
cargo test -p quantick-control-handlers published_schema_compatibility
cargo test -p quantick-control --test schema_snapshots --test schema_compatibility --test registry_contract
cargo test -p quantick-control-handlers --lib observer_schemas_are_versioned_valid_and_ui_framework_free
cargo test -p quantick-control-handlers --lib observer_capability_catalog_is_registry_derived_and_versioned
```

Both new suites are unignored and run in normal `cargo test --workspace` and CI.
Before every commit, run `cargo fmt --all -- --check`,
`cargo clippy --workspace --all-targets`, `cargo build --workspace`, then
`cargo test --workspace` in that order. Run `cargo test -p quantick-guards`
after each group of edits.

[Issue #333](https://github.com/milocaetano/quantick/issues/333) and
[PR #339](https://github.com/milocaetano/quantick/pull/339) retain the source
requests and acceptance results.
