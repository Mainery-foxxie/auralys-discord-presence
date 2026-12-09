//! Activity generation runs on Windows, Linux, and Termux without a Discord login.
use crate::port;
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    io::{self, BufRead, Write},
};

const HELP: &str = "Auralys Discord Presence\n\
Usage:\n\
  auralys-discord-presence                     Run the Windows background helper\n\
  auralys-discord-presence --stop              Stop the Windows helper\n\
  auralys-discord-presence rpc-stdin           Publish JSON lines through Windows Discord\n\
  auralys-discord-presence activity TITLE ARTIST [COVER_URL]\n\
  auralys-discord-presence activity --stdin    Convert JSON lines to activity JSON\n\
  auralys-discord-presence --help\n\
  auralys-discord-presence --version\n\n\
Termux supports the activity commands. Send the JSON to the Windows rpc-stdin command\n\
to publish through regular Discord or Discord Phoenix. No Discord token is needed.\n\
Input JSON: {\"title\":\"Song\",\"artist\":\"Artist\",\"cover\":\"https://i.ytimg.com/...\"}\n\
Use null to clear the activity.\n";

pub fn activity(input: Value) -> Result<Value, String> {
    if input.is_null() {
        return Ok(Value::Null);
    }
    let title = input
        .get("title")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or("title must be a nonempty string")?;
    let artist = match input.get("artist") {
        None => "",
        Some(value) => value.as_str().ok_or("artist must be a string")?,
    };
    let title = port::clean(json!(title))?;
    let artist = port::clean(json!(artist))?;
    let track = json!({"$tuple":[title,artist]});
    let cover = match input.get("cover") {
        None | Some(Value::Null) => Value::Null,
        Some(value) => {
            let url = value.as_str().ok_or("cover must be an HTTPS image URL")?;
            let found = port::cover_for(
                track.clone(),
                json!([{"title":title,"artist":artist,"thumb":url}]),
            )?;
            if found.is_null() {
                return Err("cover must use a supported HTTPS YouTube or Google image host".into());
            }
            found
        }
    };
    port::make_activity(track, Some(cover))
}

pub fn read_activity(line: &str) -> Result<Value, String> {
    let input: Value =
        serde_json::from_str(line).map_err(|e| format!("Invalid activity JSON: {e}"))?;
    // rpc-stdin accepts both the portable producer's payload and simple track metadata.
    if input.is_null() || input.get("title").is_some() {
        return activity(input);
    }
    if input.get("name").and_then(Value::as_str) != Some("Auralys")
        || input.get("type").and_then(Value::as_u64) != Some(2)
    {
        return Err("Only Auralys listening activities are accepted".into());
    }
    let metadata =
        json!({"title":input["details"],"artist":input.get("state").cloned().unwrap_or(json!(""))});
    let mut validated = activity(metadata)?;
    if let Some(cover) = input
        .pointer("/assets/large_image")
        .filter(|v| v.as_str() != Some(port::AURALYS_LOGO))
    {
        validated = activity(
            json!({"title":input["details"],"artist":input.get("state").cloned().unwrap_or(json!("")),"cover":cover}),
        )?;
    }
    Ok(validated)
}

fn execute(args: &[OsString]) -> Result<(), String> {
    let text = args
        .iter()
        .map(|s| s.to_str().ok_or("arguments must be UTF-8"))
        .collect::<Result<Vec<_>, _>>()?;
    match text.as_slice() {
        ["--help"] | ["-h"] => print!("{HELP}"),
        ["--version"] => println!("auralys-discord-presence {}", env!("CARGO_PKG_VERSION")),
        ["activity", "--stdin"] => {
            let stdout = io::stdout();
            let mut out = stdout.lock();
            for line in io::stdin().lock().lines() {
                let line = line.map_err(|e| e.to_string())?;
                if line.len() > 65536 {
                    return Err("activity input exceeds 64 KiB".into());
                }
                let result = activity(serde_json::from_str(&line).map_err(|e| e.to_string())?)?;
                writeln!(out, "{result}").map_err(|e| e.to_string())?;
            }
        }
        ["activity", title, artist] | ["activity", title, artist, _] => {
            let cover = text.get(3).copied();
            let result = activity(json!({"title":title,"artist":artist,"cover":cover}))?;
            println!("{result}");
        }
        _ => return Err(HELP.into()),
    }
    Ok(())
}

pub fn handle(args: &[OsString]) -> bool {
    if !matches!(
        args.first().and_then(|a| a.to_str()),
        Some("activity" | "--help" | "-h" | "--version")
    ) {
        return false;
    }
    if let Err(error) = execute(args) {
        eprintln!("{error}");
        std::process::exit(1);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn termux_payload_and_clear_round_trip() -> Result<(), String> {
        let payload = activity(
            json!({"title":"Track","artist":"Artist","cover":"https://i.ytimg.com/cover.jpg"}),
        )?;
        assert_eq!(payload["assets"]["small_text"], "Auralys");
        assert_eq!(read_activity(&payload.to_string())?, payload);
        assert_eq!(read_activity("null")?, Value::Null);
        Ok(())
    }

    #[test]
    fn short_titles_and_artists_with_artwork_round_trip() -> Result<(), String> {
        for (title, artist) in [("7", "Artist"), ("Track", "V"), ("7", "X")] {
            let payload = activity(
                json!({"title":title,"artist":artist,"cover":"https://i.ytimg.com/cover.jpg"}),
            )?;
            assert_eq!(read_activity(&payload.to_string())?, payload);
        }
        Ok(())
    }
    #[test]
    fn rejects_invalid_or_unrelated_activity() {
        for input in [
            json!({"title":""}),
            json!({"title":"Song","cover":"http://localhost/private"}),
            json!({"title":"Song","artist":1}),
        ] {
            assert!(activity(input).is_err());
        }
        assert!(read_activity(r#"{"name":"Other","type":0}"#).is_err());
    }
}
