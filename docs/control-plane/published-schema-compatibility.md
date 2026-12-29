# Published schema compatibility

The ordinary snapshot tests detect generated schemas that differ from their
current fixtures. The published compatibility tests additionally compare the
actual generated documents against a separately retained release. Regenerating
the current snapshots therefore cannot hide a same-version breaking change.

## Released source and integrity

[`schemas/control/released/v0.1.0/schemas.jsonl`](../../schemas/control/released/v0.1.0/schemas.jsonl)
holds all 413 JSON Schema documents the `v0.1.0` tag published, at commit
`cf686b020e9b6d8c8897ef1e72dc7d866fde3b5c`: 10 core schemas and 403
application schemas, call schemas and version 2 documents included. A document
is core when the tag's `public_schema_documents()` names it, application
otherwise; the test helper lists the core ones. The tag's CI ran the snapshot
tests, which hold every committed file equal to its generator.

Each line is one document: its original filename, whose suffix is its version,
and its schema. Rendering a schema as two-space pretty JSON with a trailing
newline gives back the file `schemas/control/<filename>` at the tag, byte for
byte.

The shared test helper pins the SHA-256 of the whole pack file and verifies it
before compatibility is evaluated, so editing, adding or losing any document
fails; `git diff` names the changed line's document. It also checks the count
per owner and that the directory holds nothing else. Recompute the pin with
`sha256sum schemas/control/released/v0.1.0/schemas.jsonl`.
Repository LF normalization keeps raw-byte checks portable across Windows and CI.

Treat the directory as immutable release evidence. The existing
`regenerate_public_contracts` and `regenerate_observer_schemas` regeneration
tests (ignored; run by name) write directly under `schemas/control`, where git ignores every file not already committed; neither writes
the release directory. A future release needs its own explicitly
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
removing a retained v1 route. This gate protects the retained set; new release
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
registry, codec and runtime tests remain necessary. The existing conservative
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
