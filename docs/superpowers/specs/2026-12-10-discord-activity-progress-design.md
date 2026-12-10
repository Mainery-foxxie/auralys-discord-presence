# Discord activity progress and buttons

## Intent

Make the Auralys activity look more like a normal music activity by adding a
progress bar and two links:

- **Watch Video** opens the matched YouTube video.
- **View Channel** opens the matched artist channel.

## Current state

The Rust worker already sends the song title, artist, cover image, Auralys
badge, and Listening activity through Discord IPC. Its YouTube Music lookup
currently keeps only the matching cover URL, so it discards the video ID,
artist channel ID, and duration needed for this change. It also has no
timestamp or button fields in the activity payload.

## Approaches

1. **Use matched YouTube Music metadata (chosen).** Keep the video ID, artist
   channel ID, and duration from the existing title/artist match. Add Discord
   `timestamps` and `buttons` from that result. This gives useful links without
   asking for a Discord token or scraping a second service.
2. **Use search URLs only.** Build YouTube search links from the title and
   artist. This avoids storing IDs but gives weaker destinations and cannot
   provide a reliable duration.
3. **Read Auralys internals for playback position.** This could improve exact
   elapsed time, but it adds platform-specific coupling beyond the current
   title-based helper. It is out of scope for this change.

## Design

- Extend the catalog match result with optional `video_id`, `channel_id`, and
  `duration_seconds`, while retaining the existing cover-host validation.
- Add `timestamps.start` at the moment the worker detects a new track and
  `timestamps.end` from the matched duration. If duration is missing or
  invalid, omit timestamps rather than showing a false progress bar.
- Add at most two HTTPS buttons. Use the video URL when `video_id` is valid;
  use the channel URL when `channel_id` is valid. Omit a button when its
  matching ID is unavailable. Do not invent links from unverified text.
- Keep the current fallback logo behavior when no cover matches.
- Preserve pause/close clearing, reconnects, duplicate prevention, the
  15-second update limit, and the existing Rust/Python recovery copy.
- Add tests for metadata extraction, timestamps, buttons, missing metadata,
  and malformed catalog results.

## Non-goals and risks

- No exact playback-position integration with Auralys internals.
- No Discord account token, chat automation, or new network listener.
- The progress bar starts when this helper detects a new title, so it may lag
  the real playback position by the detection interval.
- YouTube Music result formats can change; malformed or incomplete results
  fall back to the existing activity without buttons or timestamps.

Status: approved by the user. Implementation proceeds in the isolated activity-progress-buttons worktree.
