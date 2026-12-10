#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use auralys_discord_presence::cli;
#[cfg(windows)]
use auralys_discord_presence::port;
#[cfg(windows)]
mod native;

#[cfg(windows)]
mod worker {
    use super::{native, port};
    use serde_json::{Value, json};
    use std::{
        collections::VecDeque,
        env, fs,
        io::Write,
        path::Path,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    type CoverCache = VecDeque<(Value, Value)>;

    fn now_seconds() -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }

    fn now_millis() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| {
                duration.as_millis().min(i64::MAX as u128) as i64
            })
    }

    fn track_start(
        previous_title: Option<&str>,
        title: Option<&str>,
        track: &Value,
        previous_start: i64,
        now: i64,
    ) -> i64 {
        if track.is_null() {
            0
        } else if previous_title == title && previous_start > 0 {
            previous_start
        } else {
            now
        }
    }

    fn write_status(root: &Path, state: &str, activity: &Value, error: Option<&str>) {
        let mut data = json!({"state":state, "pid":std::process::id(), "updated":now_seconds()});
        if activity.is_object() {
            data["activity"] = activity.clone();
            if let Some(fields) = data["activity"].as_object_mut() {
                fields.remove("status_display_type");
            }
        }
        if let Some(error) = error {
            data["error"] = json!(error);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&data) {
            let temporary = root.join("status.tmp");
            if fs::write(&temporary, bytes).is_ok() {
                let _ = native::replace_file(&temporary, &root.join("status.json"));
            }
        }
    }

    fn diagnostic(root: &Path, message: &str) {
        let path = root.join("helper.log");
        if fs::metadata(&path).is_ok_and(|m| m.len() >= 32768) {
            let _ = fs::rename(&path, root.join("helper.log.1"));
        }
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{:.3} {message}", now_seconds());
        }
    }

    fn history(path: &Path) -> Option<Value> {
        if fs::metadata(path).ok()?.len() > 16 * 1024 * 1024 {
            return Some(json!([]));
        }
        let bytes = fs::read(path).ok()?;
        let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        serde_json::from_slice(bytes).ok().map(|data| match data {
            Value::Array(mut items) => {
                items.reverse();
                Value::Array(items)
            }
            _ => json!([]),
        })
    }

    fn enrich_activity(mut activity: Value, metadata: &Value, start_ms: i64) -> Value {
        if activity.is_null() {
            return activity;
        }
        if let Some(duration) = metadata.get("duration_seconds").and_then(Value::as_u64)
            && start_ms > 0
            && let Some(end_ms) = duration
                .checked_mul(1000)
                .and_then(|duration_ms| u64::try_from(start_ms).ok()?.checked_add(duration_ms))
                .and_then(|end| i64::try_from(end).ok())
        {
            activity["timestamps"] = json!({"start": start_ms, "end": end_ms});
        }
        let mut buttons = Vec::new();
        if let Some(video_id) = metadata.get("video_id").and_then(Value::as_str) {
            buttons.push(json!({"label":"Watch Video","url":format!("https://www.youtube.com/watch?v={video_id}")}));
        }
        if let Some(channel_id) = metadata.get("channel_id").and_then(Value::as_str) {
            buttons.push(json!({"label":"View Channel","url":format!("https://www.youtube.com/channel/{channel_id}")}));
        }
        if !buttons.is_empty() {
            activity["buttons"] = Value::Array(buttons);
        }
        activity
    }

    fn activity_for_with_metadata(
        track: Value,
        records: &Value,
        cache: &mut CoverCache,
        fetch: impl FnOnce(&Value) -> Result<Value, String>,
        start_ms: i64,
    ) -> Result<(Value, Value), String> {
        if track.is_null() {
            return Ok((Value::Null, Value::Null));
        }
        let local_cover = port::cover_for(track.clone(), records.clone())?;
        let mut metadata = if let Some(index) = cache.iter().position(|(key, _)| *key == track) {
            let entry = cache.remove(index).ok_or("cover cache entry disappeared")?;
            let metadata = entry.1.clone();
            cache.push_back(entry);
            metadata
        } else {
            let fields = track.get("$tuple").and_then(Value::as_array);
            let query = fields
                .map(|fields| {
                    fields
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            let body = json!({
                "context":{"client":{"clientName":"WEB_REMIX","clientVersion":"1.20261206.14.00","hl":"en","gl":"US"}},
                "query":query, "params":"EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D",
            });
            let metadata = fetch(&body)
                .ok()
                .and_then(|data| port::catalog_metadata(track.clone(), data).ok())
                .filter(|metadata| !metadata.is_null())
                .unwrap_or_else(|| json!({}));
            if cache.len() == 128 {
                cache.pop_front();
            }
            cache.push_back((track.clone(), metadata.clone()));
            metadata
        };
        if !local_cover.is_null() {
            if !metadata.is_object() {
                metadata = json!({});
            }
            metadata["cover"] = local_cover;
        }
        let artwork = metadata.get("cover").cloned().unwrap_or(Value::Null);
        if !metadata.is_object() {
            metadata = json!({});
        }
        let activity = port::make_activity(track, Some(artwork))?;
        Ok((enrich_activity(activity, &metadata, start_ms), metadata))
    }

    #[cfg(test)]
    fn activity_for(
        track: Value,
        records: &Value,
        cache: &mut CoverCache,
        fetch: impl FnOnce(&Value) -> Result<Value, String>,
    ) -> Result<Value, String> {
        activity_for_with_metadata(track, records, cache, fetch, 0).map(|(activity, _)| activity)
    }

    pub fn run() -> Result<(), String> {
        let local = env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unset")?;
        let appdata = env::var_os("APPDATA").ok_or("APPDATA is unset")?;
        let root = Path::new(&local).join("AuralysDiscordPresence");
        let auralys = Path::new(&local).join("Auralys/Auralys.exe");
        let discord = Path::new(&local).join("DiscordPhoenix/app/Discord.exe");
        let history_path = Path::new(&appdata).join("Auralys/events.json");
        let Some(stop) = native::StopEvent::acquire()? else {
            return Ok(());
        };
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        write_status(&root, "starting", &Value::Null, None);
        let clock = Instant::now();
        let mut rpc: Option<native::DiscordIPC> = None;
        let mut published = Value::Null;
        let mut last_update = f64::NEG_INFINITY;
        let mut next_connect = Instant::now();
        let mut last_source = None;
        let mut activity = Value::Null;
        let mut cache = CoverCache::new();
        let mut active_title: Option<String> = None;
        let mut track_started_ms = 0;
        let mut last_error = None;
        while !stop.wait(1000) {
            let result = (|| -> Result<(), String> {
                let title = native::current_title(&auralys);
                let stamp = if title.is_some() {
                    fs::metadata(&history_path).and_then(|m| m.modified()).ok()
                } else {
                    None
                };
                let source = (title.clone(), stamp);
                if last_source.as_ref() != Some(&source) {
                    let records = if title.is_some() {
                        history(&history_path)
                            .ok_or("Auralys history is temporarily unavailable")?
                    } else {
                        json!([])
                    };
                    let track = port::parse_title(
                        title.clone().map(Value::String).unwrap_or(Value::Null),
                        Some(records.clone()),
                    )?;
                    let detected_at = track_start(
                        active_title.as_deref(),
                        title.as_deref(),
                        &track,
                        track_started_ms,
                        now_millis(),
                    );
                    let updated = activity_for_with_metadata(
                        track,
                        &records,
                        &mut cache,
                        native::catalog_request,
                        detected_at,
                    )?
                    .0;
                    if native::current_title(&auralys) != title {
                        return Ok(());
                    }
                    activity = updated;
                    active_title = title;
                    track_started_ms = detected_at;
                    last_source = Some(source);
                }
                if rpc.is_none() {
                    if Instant::now() < next_connect {
                        return Ok(());
                    }
                    rpc = Some(native::DiscordIPC::connect(&discord)?);
                    published = Value::Null;
                    last_update = f64::NEG_INFINITY;
                    last_error = None;
                    write_status(&root, "connected", &Value::Null, None);
                    diagnostic(&root, "Connected to Discord Phoenix");
                }
                if let Some(connection) = rpc.as_mut() {
                    connection.poll()?;
                    if port::update_due(
                        activity.clone(),
                        published.clone(),
                        clock.elapsed().as_secs_f64(),
                        last_update,
                    )? == Value::Bool(true)
                    {
                        connection.publish(&activity)?;
                        published = activity.clone();
                        last_update = clock.elapsed().as_secs_f64();
                        write_status(
                            &root,
                            if activity.is_null() { "idle" } else { "active" },
                            &activity,
                            None,
                        );
                    }
                }
                Ok(())
            })();
            if let Err(error) = result {
                rpc = None;
                next_connect = Instant::now() + Duration::from_secs(5);
                if last_error.as_deref() != Some(error.as_str()) {
                    diagnostic(&root, &error);
                    write_status(&root, "waiting", &Value::Null, Some(&error));
                    last_error = Some(error);
                }
            }
        }
        if let Some(mut connection) = rpc {
            let _ = connection.publish(&Value::Null);
        }
        write_status(&root, "stopped", &Value::Null, None);
        Ok(())
    }

    pub fn stdin_rpc() -> Result<(), String> {
        use std::{io::BufRead, sync::mpsc};
        let Some(stop) = native::StopEvent::acquire()? else {
            return Err("The helper is already running; use --stop before rpc-stdin".into());
        };
        let local = env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unset")?;
        let discord = Path::new(&local).join("DiscordPhoenix/app/Discord.exe");
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let parsed = line.map_err(|e| e.to_string()).and_then(|line| {
                    if line.len() > 65536 {
                        Err("activity input exceeds 64 KiB".into())
                    } else {
                        super::cli::read_activity(&line)
                    }
                });
                if sender.send(parsed).is_err() {
                    break;
                }
            }
        });
        let clock = Instant::now();
        let mut pending = Value::Null;
        let mut published = Value::Null;
        let mut last_update = f64::NEG_INFINITY;
        let mut rpc: Option<native::DiscordIPC> = None;
        let mut next_connect = Instant::now();
        while !stop.wait(250) {
            while let Ok(input) = receiver.try_recv() {
                pending = input?;
            }
            if rpc.is_none() && Instant::now() >= next_connect {
                match native::DiscordIPC::connect(&discord) {
                    Ok(connection) => {
                        rpc = Some(connection);
                        published = Value::Null;
                        last_update = f64::NEG_INFINITY;
                    }
                    Err(error) => {
                        eprintln!("{error}");
                        next_connect = Instant::now() + Duration::from_secs(5);
                    }
                }
            }
            if let Some(connection) = rpc.as_mut() {
                let result = (|| -> Result<(), String> {
                    connection.poll()?;
                    if port::update_due(
                        pending.clone(),
                        published.clone(),
                        clock.elapsed().as_secs_f64(),
                        last_update,
                    )? == json!(true)
                    {
                        connection.publish(&pending)?;
                        published = pending.clone();
                        last_update = clock.elapsed().as_secs_f64();
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    eprintln!("{error}");
                    rpc = None;
                    next_connect = Instant::now() + Duration::from_secs(5);
                }
            }
        }
        if let Some(mut connection) = rpc {
            let _ = connection.publish(&Value::Null);
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn temp_dir() -> Result<std::path::PathBuf, String> {
            let path = env::temp_dir().join(format!(
                "auralys-rust-test-{}-{}",
                std::process::id(),
                now_seconds()
            ));
            fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            Ok(path)
        }

        #[test]
        fn history_recovers_after_bad_json_and_reads_utf8_bom() -> Result<(), String> {
            let dir = temp_dir()?;
            let path = dir.join("events.json");
            fs::write(&path, "{").map_err(|e| e.to_string())?;
            assert!(history(&path).is_none());
            fs::write(&path, "\u{feff}[{\"title\":\"New\"},{\"title\":\"Old\"}]")
                .map_err(|e| e.to_string())?;
            assert_eq!(
                history(&path),
                Some(json!([{"title":"Old"},{"title":"New"}]))
            );
            fs::remove_dir_all(dir).map_err(|e| e.to_string())
        }

        #[test]
        fn status_replacement_and_failure_are_best_effort() -> Result<(), String> {
            let dir = temp_dir()?;
            write_status(
                &dir,
                "active",
                &json!({"state":"Artist","details":"Song"}),
                None,
            );
            write_status(&dir, "stopped", &Value::Null, None);
            let data: Value = serde_json::from_slice(
                &fs::read(dir.join("status.json")).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            assert_eq!(data["state"], "stopped");
            fs::remove_file(dir.join("status.json")).map_err(|e| e.to_string())?;
            fs::create_dir(dir.join("status.json")).map_err(|e| e.to_string())?;
            write_status(&dir, "active", &json!({"details":"Song"}), None);
            fs::remove_dir_all(dir).map_err(|e| e.to_string())
        }

        #[test]
        fn cover_lookup_is_cached_and_pause_clears() -> Result<(), String> {
            let track = json!({"$tuple":["Track","Artist"]});
            let mut cache = CoverCache::new();
            let mut calls = 0;
            for _ in 0..2 {
                let activity = activity_for(track.clone(), &json!([]), &mut cache, |body| {
                    calls += 1;
                    assert_eq!(body["query"], "Track Artist");
                    Err("offline".into())
                })?;
                assert_eq!(activity["assets"]["large_image"], port::AURALYS_LOGO);
            }
            assert_eq!(calls, 1);
            assert_eq!(
                activity_for(
                    Value::Null,
                    &json!([]),
                    &mut cache,
                    |_| Err("unused".into())
                )?,
                Value::Null
            );
            Ok(())
        }

        #[test]
        fn saved_artwork_survives_catalog_failure_and_retains_badge() -> Result<(), String> {
            let track = json!({"$tuple":["Track","Artist"]});
            let data = json!([{"title":"Track","artist":"Artist","thumb":"https://i.ytimg.com/cover.jpg"}]);
            let mut cache = CoverCache::new();
            let activity = activity_for(track, &data, &mut cache, |_| Err("offline".into()))?;
            assert_eq!(
                activity["assets"]["large_image"],
                "https://i.ytimg.com/cover.jpg"
            );
            assert_eq!(activity["assets"]["small_text"], "Auralys");
            assert!(activity.get("timestamps").is_none());
            assert!(activity.get("buttons").is_none());
            Ok(())
        }

        #[test]
        fn saved_artwork_keeps_cover_and_adds_catalog_metadata() -> Result<(), String> {
            let track = json!({"$tuple":["Track","Artist"]});
            let records = json!([{
                "title":"Track",
                "artist":"Artist",
                "thumb":"https://i.ytimg.com/local-cover.jpg"
            }]);
            let mut cache = CoverCache::new();
            let mut calls = 0;
            let (activity, _) = activity_for_with_metadata(
                track,
                &records,
                &mut cache,
                |body| {
                    calls += 1;
                    assert_eq!(body["query"], "Track Artist");
                    Ok(complete_catalog_response())
                },
                1_700_000_000_000,
            )?;
            assert_eq!(calls, 1);
            assert_eq!(
                activity["assets"]["large_image"],
                "https://i.ytimg.com/local-cover.jpg"
            );
            assert!(activity["timestamps"].is_object());
            assert_eq!(activity["buttons"].as_array().map(Vec::len), Some(2));
            Ok(())
        }

        #[test]
        fn refreshed_saved_artwork_replaces_cached_cover() -> Result<(), String> {
            let track = json!({"$tuple":["Track","Artist"]});
            let mut cache = CoverCache::new();
            let first =
                json!([{"title":"Track","artist":"Artist","thumb":"https://i.ytimg.com/old.jpg"}]);
            let second =
                json!([{"title":"Track","artist":"Artist","thumb":"https://i.ytimg.com/new.jpg"}]);
            let (first_activity, _) = activity_for_with_metadata(
                track.clone(),
                &first,
                &mut cache,
                |_| Ok(complete_catalog_response()),
                1_700_000_000_000,
            )?;
            let (second_activity, _) = activity_for_with_metadata(
                track,
                &second,
                &mut cache,
                |_| Err("catalog should not be needed".into()),
                1_700_000_001_000,
            )?;
            assert_eq!(
                first_activity["assets"]["large_image"],
                "https://i.ytimg.com/old.jpg"
            );
            assert_eq!(
                second_activity["assets"]["large_image"],
                "https://i.ytimg.com/new.jpg"
            );
            Ok(())
        }

        #[test]
        fn track_start_survives_metadata_refresh_and_resets_on_pause() {
            let track = json!({"$tuple":["Track","Artist"]});
            let title = Some("Track - Artist");
            assert_eq!(track_start(None, title, &track, 0, 1000), 1000);
            assert_eq!(track_start(title, title, &track, 1000, 2000), 1000);
            assert_eq!(track_start(title, None, &Value::Null, 1000, 3000), 0);
            assert_eq!(track_start(None, title, &track, 0, 4000), 4000);
            assert_eq!(
                track_start(title, Some("Next - Artist"), &track, 4000, 5000),
                5000
            );
        }

        #[test]
        fn truncated_title_recovery_keeps_progress_start() -> Result<(), String> {
            let title = format!("{}…", "A".repeat(74));
            let detected = port::parse_title(json!(title), Some(json!([])))?;
            let recovered = port::parse_title(
                json!(title),
                Some(json!([{"title":"A".repeat(90),"artist":"Artist"}])),
            )?;
            assert_ne!(detected, recovered);
            assert_eq!(
                track_start(Some(&title), Some(&title), &recovered, 1000, 2000),
                1000
            );
            Ok(())
        }

        fn complete_catalog_response() -> Value {
            json!({"contents":[{"musicResponsiveListItemRenderer":{
                "flexColumns":[
                    {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Track"}]}}},
                    {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[
                        {"text":"Artist","navigationEndpoint":{"browseEndpoint":{"browseId":"UC1234567890123456789012"}}},
                        {"text":" • Album • 3:48"}
                    ]}}}
                ],
                "playlistItemData":{"videoId":"RY5kJCCUX5k"},
                "thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[
                    {"url":"https://i.ytimg.com/cover.jpg","width":544,"height":544}
                ]}}}
            }}]})
        }

        #[test]
        fn complete_metadata_adds_timestamps_and_youtube_buttons() -> Result<(), String> {
            let track = json!({"$tuple":["Track","Artist"]});
            let mut cache = CoverCache::new();
            let (activity, _) = activity_for_with_metadata(
                track,
                &json!([]),
                &mut cache,
                |_| Ok(complete_catalog_response()),
                1_700_000_000_000,
            )?;
            assert_eq!(activity["timestamps"]["start"], 1_700_000_000_000i64);
            assert_eq!(activity["timestamps"]["end"], 1_700_000_228_000i64);
            assert_eq!(activity["buttons"][0]["label"], "Watch Video");
            assert_eq!(
                activity["buttons"][0]["url"],
                "https://www.youtube.com/watch?v=RY5kJCCUX5k"
            );
            assert_eq!(activity["buttons"][1]["label"], "View Channel");
            assert_eq!(
                activity["buttons"][1]["url"],
                "https://www.youtube.com/channel/UC1234567890123456789012"
            );
            Ok(())
        }

        #[test]
        fn incomplete_catalog_metadata_omits_progress_and_buttons() -> Result<(), String> {
            let track = json!({"$tuple":["Track","Artist"]});
            let mut cache = CoverCache::new();
            let (activity, _) = activity_for_with_metadata(
                track,
                &json!([]),
                &mut cache,
                |_| {
                    Ok(json!({"contents":[{"musicResponsiveListItemRenderer":{
                        "flexColumns":[
                            {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Track"}]}}},
                            {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Artist • Album • unknown"}]}}}
                        ],
                        "thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[
                            {"url":"https://i.ytimg.com/cover.jpg","width":544,"height":544}
                        ]}}}
                    }}]}))
                },
                1_700_000_000_000,
            )?;
            assert!(activity.get("timestamps").is_none());
            assert!(activity.get("buttons").is_none());
            assert_eq!(
                activity["assets"]["large_image"],
                "https://i.ytimg.com/cover.jpg"
            );
            Ok(())
        }
    }
}

#[cfg(windows)]
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !args.is_empty() && args[0] != "--stop" {
        native::attach_console();
    }
    if cli::handle(&args) {
        return;
    }
    let result = if args.is_empty() {
        worker::run()
    } else if args.len() == 1 && args[0] == "rpc-stdin" {
        worker::stdin_rpc()
    } else if args.len() == 1 && args[0] == "--stop" {
        native::request_stop()
    } else {
        Err("Usage: presence.py [--stop]".into())
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !cli::handle(&args) {
        eprintln!(
            "On Termux use `activity` to produce activity JSON. Discord connections run on Windows. See --help."
        );
        std::process::exit(1);
    }
}
