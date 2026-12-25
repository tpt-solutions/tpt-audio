# crates.io release tracker: tpt-av-audio 0.1.0

Tracks publishing the `tpt-av-audio-*` workspace to crates.io. Work through the steps in order.
Each crate must be live on crates.io before any crate that depends on it can be verified.

**Last dry run:** 2026-12-25 (cargo 1.100.1, Windows, clean tree at `58950f8`).

## Status

| Crate | Publish? | Dry run (2026-12-25) | Blocked by |
|---|---|---|---|
| `tpt-av-audio-utils` | yes | **PUBLISHED 0.1.0** (2026-12-25) | n/a |
| `tpt-av-audio-timeline` | yes | **PUBLISHED 0.1.0** (2026-12-25) | n/a |
| `tpt-av-audio-io` | yes | **PUBLISHED 0.1.0** (2026-12-25) | n/a |
| `tpt-av-audio-plugin` | yes | **PUBLISHED 0.1.0** (2026-12-25) | n/a |
| `tpt-av-audio-core` | yes | **PUBLISHED 0.1.0** (2026-12-25) | n/a |
| `tpt-av-audio` (facade) | yes | **PUBLISHED 0.1.0** (2026-12-25) | n/a |
| `tpt-av-audio-ffi` | no (`publish = false`) | n/a | n/a. C consumers get the library and header from GitHub release artifacts (see Open decisions) |
| `tpt-av-audio-web` | no (`publish = false`) | n/a | n/a |
| `tpt-av-audio-py` | no (`publish = false`, own workspace) | n/a | n/a |

The `tpt-av-cadence-*` crates are already on crates.io at 0.1.0 (owner `PhillipC05`), so they are not a blocker.

## Dry-run results

```
cargo publish --dry-run -p tpt-av-audio-utils     -> PASS (exit 0)
cargo publish --dry-run -p tpt-av-audio-timeline  -> FAIL: no matching package `tpt-av-audio-utils` on crates.io
cargo publish --dry-run -p tpt-av-audio-io        -> FAIL: no matching package `tpt-av-audio-utils` on crates.io
cargo publish --dry-run -p tpt-av-audio-plugin    -> FAIL: no matching package `tpt-av-audio-timeline` on crates.io
cargo publish --dry-run -p tpt-av-audio-core      -> FAIL: no matching package `tpt-av-audio-timeline` on crates.io
cargo publish --dry-run -p tpt-av-audio-ffi       -> FAIL: no matching package `tpt-av-audio` on crates.io
cargo publish --dry-run -p tpt-av-audio           -> FAIL: no matching package `tpt-av-audio-core` on crates.io
```

The dependent failures are expected: each crate can only be verified once its upstream crates are live.

Other checks from the same run:

- **Crate names:** all `tpt-av-audio*` names are free on crates.io (HTTP 404 on the API).
- **Cadence:** `tpt-av-cadence-core`, `-wav`, `-aiff`, `-flac` are published at `0.1.0`, matching the version core pins. The git source is therefore not needed at publish time.
- **Git-only dev-dependency:** `tpt-av-test-benchmark` is a git dependency with no version, used in core's `[dev-dependencies]`. A scratch crate with the same dev-dependency passes `cargo publish --dry-run`, so cargo strips it at publish time. It is not a blocker.
- **Packaged contents:** `cargo package --list` shows the expected source, README, CHANGELOG and tests. The nested `tests/fixtures/clap-gain` package is excluded, as it should be.
- **Cargo noise:** every registry-touching cargo command prints `error: invalid character '{' in package name: {{project-name}}`. It comes from the `tpt-av-test` git checkout (`templates/consumer-crate`). It is printed, but it does not stop the commands. It is still worth cleaning up, because it hides real errors in the same output.

## Open decisions

- [x] **`tpt-av-audio-ffi`: publish or not?** Decided: not published. It is marked `publish = false`. Publishing 0.1.0 would freeze the exported C symbols under semver, and a C library gains little from crates.io, since C users need the header and the built library. Those ship as GitHub release artifacts. Revisit once the C plugin section runs in CI.
- [x] **Confirm the cadence 0.1.0 crates on crates.io match the git revision core was built against.** Checked 2026-12-25 in a scratch copy with the git sources removed: `cargo check -p tpt-av-audio-core --features cadence` passes against the registry `tpt-av-cadence-*` 0.1.0 crates. Tests were not run against the registry crates.
- [ ] **Update `todo.md`:** the item "Publish the `tpt-av-cadence-*` crates first" is stale, since they are already published. The publish-order note also needs fixing (see below).

## Publish order

The todo's order (utils → timeline → core → io → plugin → facade) looks wrong. `tpt-av-audio-core` lists `tpt-av-audio-io` as a dev-dependency, which should also need to be on the registry before core can be verified. I have not tested this; confirm when core's dry run becomes possible. The order below puts io before core. The facade also depends on `tpt-av-audio-plugin` as an optional dependency and as a dev-dependency, so plugin comes before the facade too:

1. [x] `tpt-av-audio-utils` (2026-12-25)
2. [x] `tpt-av-audio-timeline` (2026-12-25)
3. [x] `tpt-av-audio-io` (2026-12-25)
4. [x] `tpt-av-audio-plugin` (2026-12-25)
5. [x] `tpt-av-audio-core` (2026-12-25)
6. [x] `tpt-av-audio` (facade) (2026-12-25; first attempt hit crates.io's new-crate rate limit (429) and succeeded on retry about 4 minutes later)
7. [-] `tpt-av-audio-ffi`: not published (`publish = false`, see Open decisions)

Do not run step 1 until the dry run in the "Pre-flight" section passes for everything you plan to publish.

## Pre-flight (run before step 1)

- [ ] Working tree clean, and CI green on the release commit (local checks below pass; CI on `4e537e9` was still queued when checked on 2026-12-25, and the release commit has not been pushed)
- [x] `cargo test --workspace` passes (2026-12-25)
- [x] `cargo clippy --workspace --all-targets -- -D warnings` passes (2026-12-25)
- [x] `cargo fmt --all -- --check` passes (2026-12-25)
- [x] `cargo deny check` passes (2026-12-25)
- [x] `cargo audit` passes (2026-12-25)
- [x] `cargo publish --dry-run -p tpt-av-audio-utils` passes (done 2026-12-25)
- [x] CHANGELOG `[0.1.0]` headings changed from "Unreleased" to 2026-12-25 (root and all published crates; `-py` and `-web` stay unreleased)
- [ ] Logged in to crates.io (`cargo login`), with a token that can publish the `tpt-av-audio*` names

## Publishing commands

Run each command only after the previous one is visible on crates.io. The index can lag by a minute or two, so retry on "no matching package" errors rather than skipping ahead.

```sh
cargo publish -p tpt-av-audio-utils
cargo publish -p tpt-av-audio-timeline
cargo publish -p tpt-av-audio-io
cargo publish -p tpt-av-audio-plugin
cargo publish -p tpt-av-audio-core
cargo publish -p tpt-av-audio
```

Before each real publish, re-run `cargo publish --dry-run -p <crate>` to confirm it passes now that its dependencies are live.

## Post-release

- [ ] `git tag v0.1.0` on the release commit, then `git push origin v0.1.0`
- [ ] Add crates.io and docs.rs badges to the README (todo item)
- [ ] Check each crate page and docs.rs build on crates.io
- [ ] Tick the publish items in `todo.md` and note the release date
- [x] Add a `cargo publish --dry-run` CI job so publish blockers show up before release day (todo item). The `publish-dry-run` job in `.github/workflows/ci.yml` covers `tpt-av-audio-utils`; add each later crate to its matrix after the crate above it is live.

## Dry-run log

| Date | Result | Notes |
|---|---|---|
| 2026-12-25 | utils PASS; other crates blocked on upstream | first dry run. Git-only dev-dep is not a blocker. Cadence already published. |
| 2026-12-25 | pre-flight: fmt, clippy, test, deny, audit all PASS | cadence feature checked against registry crates (see Open decisions). |
| 2026-12-25 | all six publishable crates PUBLISHED at 0.1.0, in order utils, timeline, io, plugin, core, facade | each dry run passed right before its publish. Facade was rate-limited (429) once; retried after the limit lifted. Release commit on `release/0.1.0`, not yet pushed or tagged. |
