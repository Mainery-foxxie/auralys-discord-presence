# Discord activity progress and buttons Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a YouTube-style progress bar and up to two useful links to the Auralys Discord activity.

**Architecture:** Preserve `port::catalog_cover` and its recorded behavior, then add a richer catalog metadata parser for video ID, artist channel ID, cover URL, and duration. The Windows worker will attach Discord `timestamps` and `buttons` only when validated metadata is available. The activity will keep the existing logo/cover fallback and clear behavior.

**Tech Stack:** Rust 2024, `serde_json`, existing Win32 Discord IPC, existing YouTube Music catalog request, Cargo tests and Clippy.

**Spec:** `docs/superpowers/specs/2026-12-10-discord-activity-progress-design.md`

## Global Constraints

- **Watch Video** opens the matched YouTube video.
- **View Channel** opens the matched artist channel.
- If duration is missing or invalid, omit timestamps rather than showing a false progress bar.
- If a video or channel ID is unavailable, omit that button.
- Preserve pause/close clearing, reconnects, duplicate prevention, the 15-second update limit, and the existing Rust/Python recovery copy.
- Do not add Discord tokens, account automation, a network listener, or new runtime dependencies.

## Review Focus

- A matched row with complete metadata creates valid timestamps and exactly the expected YouTube buttons; test this in the worker tests.
- A row with a cover but no duration, video ID, or channel ID keeps the cover and omits incomplete fields; test malformed catalog data.
- A duration string with hours and a duration string with invalid text must parse safely; test both.
- A paused/closed track must still publish `null` and never retain old timestamps or buttons; retain the existing clear test and add an activity-shape assertion.
- Existing saved-cover behavior must not require a catalog cover; test that the catalog metadata can enrich a saved cover without replacing it.

---

### Task 1: Catalog metadata and activity payload

**Files:**
- Modify: `src/port.rs`
- Modify: `src/port/tests.rs`
- Test: existing portable parity fixture through `cargo test`

**Interfaces:**
- Consumes: existing YouTube Music response JSON and `(title, artist)` track tuple.
- Produces: `pub fn catalog_metadata(track: Value, data: Value) -> Result<Value, String>` returning either `null` or an object with optional `cover`, `video_id`, `channel_id`, and `duration_seconds`; `catalog_cover` continues returning the same cover-only result.

- [x] **Step 1: Write failing unit tests** for complete metadata, hour-long durations, invalid durations, missing IDs, and `catalog_cover` compatibility.
- [x] **Step 2: Run `cargo test --locked catalog_metadata`** and confirm the new tests fail because the function is absent.
- [x] **Step 3: Implement `catalog_metadata`** by reusing the current row traversal and title/artist matching. Extract `playlistItemData.videoId`, the artist run's `browseEndpoint.browseId`, the largest validated thumbnail, and `m:ss`/`h:mm:ss` duration text. Keep malformed rows as non-matches.
- [x] **Step 4: Preserve `catalog_cover` as the compatibility parser.** See the implementation decision below.
- [x] **Step 5: Run `cargo test --locked` and confirm the complete Rust suite passes.**

### Task 2: Worker timestamps and buttons

**Files:**
- Modify: `src/main.rs`
- Test: worker unit tests in `src/main.rs`

**Interfaces:**
- Consumes: Task 1 `catalog_metadata`, existing `native::catalog_request`, and the track detection time.
- Produces: activity JSON with optional `timestamps: {start, end}` and `buttons: [{label, url}]`.

- [x] **Step 1: Write failing worker tests** asserting a complete catalog row yields a timestamp range and `Watch Video`/`View Channel` URLs, while incomplete metadata omits those fields.
- [x] **Step 2: Run the focused tests and confirm failure** because the current activity contains neither timestamps nor buttons.
- [x] **Step 3: Change the worker cache** to retain the richer catalog metadata, while preserving a saved local cover when catalog lookup is unavailable or returns no cover.
- [x] **Step 4: Add activity enrichment** using the current Unix start time and validated IDs. Attach timestamps only when `duration_seconds > 0`; attach buttons only for validated IDs.
- [x] **Step 5: Run `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`.**

### Task 3: Humanized documentation and release wording

**Files:**
- Modify: `README.md`
- Modify: `RELEASE_NOTES.md`

**Interfaces:**
- Consumes: shipped activity behavior from Tasks 1 and 2.
- Produces: concise user-facing documentation describing the progress bar and two buttons without changing existing commands, paths, or download URLs.

- [x] **Step 1: Rewrite only the relevant prose** in a direct, human style: mention that the progress bar starts when the helper detects a track, buttons use matched YouTube metadata, and incomplete matches omit those fields.
- [x] **Step 2: Verify all existing code blocks, inline commands, paths, and links are unchanged.**
- [x] **Step 3: Run `git diff --check` and review the final prose for repeated closers, inflated claims, decorative formatting, and em/en dashes.**

### Task 4: Final verification

**Files:**
- No source changes expected.

- [x] **Step 1: Run `cargo fmt --check`, `cargo test --locked`, and `cargo clippy --locked --all-targets -- -D warnings`.**
- [x] **Step 2: Build the release executable with `cargo build --release --locked`.**
- [x] **Step 3: Verify the working tree and report any untested live behavior, especially Discord rendering on a fresh install.**

## Implementation decision

Ruling: keep `catalog_cover` unchanged alongside `catalog_metadata` to preserve the 752 recorded Python observations. The richer parser can match rows without artwork and selects the largest valid image, so delegating would change the compatibility result. Future matching changes may require updates in both parsers.

## Verification record

- Final Cargo checks passed: formatting, 13 library tests and 23 Windows binary tests (36 total), strict Clippy, and the optimized release build. The parity test includes all 752 recorded Python observations.
- The independent review found four Important issues and no Critical issues. The malformed-ID and thumbnail fallback regressions failed before their fixes and passed afterward. Truncated-title recovery initially reset the start from 1000 to 2000; start tracking now uses the observed window title, and the revised regression passes. The privacy paragraph now identifies the title and artist search query, including when artwork is saved.
- Saved artwork retains priority when catalog metadata is available or lookup fails. Current artwork also overrides cached catalog artwork after a history refresh. The refresh test passed before any additional fix, so it is a characterization test.
- Humanizer review covered all six README sections, the introduction, and release notes. All four existing README command blocks, ten inline code spans, and five links were preserved. All seven release-note inline code spans were preserved.
- The verified Windows executable was installed locally with the previous binary retained for recovery. One installed worker was running, and Discord acknowledged an activity containing millisecond timestamps and both HTTPS buttons. The local apps were returned to their prior minimized state after inspection.
- Visual Discord rendering, a fresh installation, and live pause/resume or Discord restart timing were not verified. Auralys exposed no accessible playback controls, and the Discord profile control did not expose the activity for inspection. Physical Android/Termux execution and Windows sign-in after reboot were not tested.
