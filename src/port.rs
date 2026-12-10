//! Portable behavior shared by the migration checks and the standalone worker.
#![forbid(unsafe_code)]

use serde_json::{Value, json};
use unicode_casefold::UnicodeCaseFold;

pub const AURALYS_LOGO: &str = concat!(
    "https://images.weserv.nl/?url=image.winudf.com%2Fv2%2Fuser%2Fadmin%2F",
    "YWRtaW5fYXUtaWNvbi01MTIuanBnXzE3OTU1NzYwNzA3MjA%2Ficon.png%3Fw%3D360%26fakeurl%3D1",
    "&w=256&output=png"
);

fn kind(value: &Value) -> &str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) => {
            if n.is_f64() {
                "float"
            } else {
                "int"
            }
        }
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(v) if v.contains_key("$tuple") => "tuple",
        Value::Object(v) if v.contains_key("$utf16") => "str",
        Value::Object(v) if v.contains_key("$int") => "int",
        Value::Object(v) if v.contains_key("$num") => "float",
        Value::Object(v) if v.contains_key("$set") => "set",
        Value::Object(_) => "dict",
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64() != Some(0.0),
        Value::String(v) => !v.is_empty(),
        Value::Array(v) => !v.is_empty(),
        Value::Object(v) => {
            if let Some(items) = v
                .get("$tuple")
                .or_else(|| v.get("$set"))
                .or_else(|| v.get("$utf16"))
            {
                return items.as_array().is_some_and(|a| !a.is_empty());
            }
            !v.is_empty()
        }
    }
}

fn points(value: &Value, method: &str) -> Result<Vec<u32>, String> {
    if let Some(text) = value.as_str() {
        return Ok(text.chars().map(u32::from).collect());
    }
    if let Some(units) = value.get("$utf16").and_then(Value::as_array) {
        let units = units
            .iter()
            .map(|u| u.as_u64().and_then(|n| u16::try_from(n).ok()))
            .collect::<Option<Vec<_>>>()
            .ok_or("TypeError: invalid UTF-16 string")?;
        return Ok(char::decode_utf16(units)
            .map(|r| match r {
                Ok(c) => u32::from(c),
                Err(e) => u32::from(e.unpaired_surrogate()),
            })
            .collect());
    }
    Err(format!(
        "AttributeError: '{}' object has no attribute '{method}'",
        kind(value)
    ))
}

fn string_value(chars: &[u32]) -> Value {
    let mut text = String::new();
    let mut units = Vec::new();
    let mut surrogate = false;
    for &code in chars {
        if let Some(c) = char::from_u32(code) {
            text.push(c);
            let mut pair = [0; 2];
            units.extend_from_slice(c.encode_utf16(&mut pair));
        } else if let Ok(unit) = u16::try_from(code) {
            surrogate = true;
            units.push(unit);
        }
    }
    if surrogate {
        json!({"$utf16":units})
    } else {
        json!(text)
    }
}

fn whitespace(code: u32) -> bool {
    (0x1c..=0x1f).contains(&code) || char::from_u32(code).is_some_and(char::is_whitespace)
}

fn cleaned(value: &Value) -> Result<Vec<u32>, String> {
    let chars = points(value, "split")?;
    let mut out = Vec::new();
    let mut gap = false;
    for code in chars {
        if whitespace(code) {
            gap = !out.is_empty();
        } else {
            if gap {
                out.push(32);
            }
            gap = false;
            out.push(code);
        }
    }
    Ok(out)
}

fn sequence(value: &Value) -> Result<Vec<Value>, String> {
    if let Some(items) = value
        .as_array()
        .or_else(|| value.get("$tuple").and_then(Value::as_array))
    {
        return Ok(items.clone());
    }
    if kind(value) == "str" {
        return Ok(points(value, "__iter__")?
            .iter()
            .map(|&c| string_value(&[c]))
            .collect());
    }
    if let Some(map) = value.as_object().filter(|_| kind(value) == "dict") {
        return Ok(map.keys().map(|key| json!(key)).collect());
    }
    Err(format!(
        "TypeError: '{}' object is not reversible",
        kind(value)
    ))
}

fn records(value: &Value) -> Result<Vec<Value>, String> {
    let mut items = sequence(value)?;
    items.reverse();
    Ok(items)
}

fn python_equal(a: &Value, b: &Value) -> bool {
    fn number(v: &Value) -> Option<f64> {
        match v {
            Value::Bool(v) => Some(if *v { 1.0 } else { 0.0 }),
            _ => v.as_f64(),
        }
    }
    if let (Some(x), Some(y)) = (number(a), number(b)) {
        return x == y;
    }
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| python_equal(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|b| python_equal(v, b)))
        }
        _ => a == b,
    }
}

pub fn clean(text: Value) -> Result<Value, String> {
    Ok(string_value(&cleaned(&text)?))
}

pub fn parse_title(title: Value, records_arg: Option<Value>) -> Result<Value, String> {
    if !truthy(&title) {
        return Ok(Value::Null);
    }
    if matches!(kind(&title), "list" | "dict" | "set") {
        return Err("TypeError: unhashable title".into());
    }
    if ["Auralys", "Auralys island", "PopupMessageWindow"]
        .iter()
        .any(|s| title.as_str() == Some(s))
    {
        return Ok(Value::Null);
    }
    let title = cleaned(&title)?;
    let input = records_arg.unwrap_or_else(|| json!([]));
    for record in records(&input)? {
        if kind(&record) != "dict" {
            continue;
        }
        let song = &record["title"];
        let artist = record.get("artist").cloned().unwrap_or_else(|| json!(""));
        if kind(song) != "str" || kind(&artist) != "str" {
            continue;
        }
        let song = cleaned(song)?;
        let artist = cleaned(&artist)?;
        let mut label = song.clone();
        if !artist.is_empty() {
            label.extend([32, 45, 32]);
            label.extend(&artist);
        }
        if label == title
            || (title.len() >= 75
                && title.last() == Some(&0x2026)
                && label.starts_with(&title[..title.len() - 1]))
        {
            return Ok(json!({"$tuple":[string_value(&song),string_value(&artist)]}));
        }
    }
    let split = title.windows(3).rposition(|part| part == [32, 45, 32]);
    Ok(match split {
        Some(at) => json!({"$tuple":[string_value(&title[..at]),string_value(&title[at+3..])]}),
        None => json!({"$tuple":[string_value(&title),""]}),
    })
}

pub fn cover_for(track: Value, records_arg: Value) -> Result<Value, String> {
    if track.is_null() {
        return Ok(Value::Null);
    }
    for record in records(&records_arg)? {
        if kind(&record) != "dict" {
            continue;
        }
        let title = &record["title"];
        let artist = record.get("artist").cloned().unwrap_or_else(|| json!(""));
        if kind(title) != "str" || kind(&artist) != "str" {
            continue;
        }
        let matched = json!({"$tuple":[clean(title.clone())?,clean(artist)?]});
        if !python_equal(&matched, &track) {
            continue;
        }
        let Some(cover) = record.get("thumb").and_then(Value::as_str) else {
            continue;
        };
        if cover.chars().count() > 1024 {
            continue;
        }
        if let Ok(url) = url::Url::parse(cover)
            && url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none_or(str::is_empty)
            && url.port().is_none_or(|port| port == 443)
            && url.host_str().is_some_and(|host| {
                [
                    "i.ytimg.com",
                    "img.youtube.com",
                    "yt3.ggpht.com",
                    "lh3.googleusercontent.com",
                    "yt3.googleusercontent.com",
                ]
                .contains(&host)
            })
        {
            return Ok(json!(cover));
        }
    }
    Ok(Value::Null)
}

fn normalized(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    let mut out = String::new();
    let mut space = false;
    for c in text.case_fold() {
        if c.is_alphanumeric() {
            if space {
                out.push(' ');
            }
            out.push(c);
            space = false;
        } else {
            space = !out.is_empty();
        }
    }
    Some(out)
}

fn run_text(column: &Value) -> Option<String> {
    let runs = column
        .get("musicResponsiveListItemFlexColumnRenderer")?
        .get("text")?
        .get("runs")?
        .as_array()?;
    runs.iter()
        .map(|run| run.get("text")?.as_str())
        .collect::<Option<String>>()
}

fn duration_seconds(text: &str) -> Option<u64> {
    let values = text
        .split(':')
        .map(|part| part.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    match values.as_slice() {
        [minutes, seconds] if *seconds < 60 => minutes.checked_mul(60)?.checked_add(*seconds),
        [hours, minutes, seconds] if *minutes < 60 && *seconds < 60 => hours
            .checked_mul(3600)?
            .checked_add(minutes.checked_mul(60)?)?
            .checked_add(*seconds),
        _ => None,
    }
}

fn valid_id(value: Option<&Value>, length: usize) -> Option<&str> {
    let value = value?.as_str()?;
    (value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')))
    .then_some(value)
}

fn catalog_metadata_row(track: &Value, row: &serde_json::Map<String, Value>) -> Option<Value> {
    let columns = row.get("flexColumns")?.as_array()?;
    let title = run_text(columns.first()?)?;
    let info = run_text(columns.get(1)?)?;
    let artist = info.split(" • ").next()?;
    let items = sequence(track).ok()?;
    let wanted_title = items.first()?;
    let wanted_artist = items.get(1)?;
    if normalized(&json!(title))? != normalized(wanted_title)?
        || normalized(&json!(artist))? != normalized(wanted_artist)?
    {
        return None;
    }

    let mut metadata = serde_json::Map::new();
    if let Some(cover) = row
        .get("thumbnail")
        .and_then(|value| value.get("musicThumbnailRenderer"))
        .and_then(|value| value.get("thumbnail"))
        .and_then(|value| value.get("thumbnails"))
        .and_then(Value::as_array)
        .and_then(|thumbnails| {
            thumbnails
                .iter()
                .filter_map(|thumbnail| {
                    let cover = cover_for(
                        json!({"$tuple":[wanted_title, wanted_artist]}),
                        json!([{"title":wanted_title,"artist":wanted_artist,"thumb":thumbnail.get("url")?}]),
                    )
                    .ok()
                    .filter(|cover| !cover.is_null())?;
                    let width = thumbnail.get("width").and_then(Value::as_u64).unwrap_or(0);
                    let height = thumbnail.get("height").and_then(Value::as_u64).unwrap_or(0);
                    Some((width.saturating_mul(height), cover))
                })
                .max_by_key(|(area, _)| *area)
                .map(|(_, cover)| cover)
        })
    {
        metadata.insert("cover".into(), cover);
    }

    if let Some(video_id) = valid_id(
        row.get("playlistItemData")
            .and_then(|value| value.get("videoId")),
        11,
    ) {
        metadata.insert("video_id".into(), json!(video_id));
    }

    if let Some(channel_id) = valid_id(
        columns
            .get(1)
            .and_then(|column| column.get("musicResponsiveListItemFlexColumnRenderer"))
            .and_then(|column| column.get("text"))
            .and_then(|text| text.get("runs"))
            .and_then(Value::as_array)
            .and_then(|runs| runs.first())
            .and_then(|run| run.get("navigationEndpoint"))
            .and_then(|endpoint| endpoint.get("browseEndpoint"))
            .and_then(|browse| browse.get("browseId")),
        24,
    )
    .filter(|id| id.starts_with("UC"))
    {
        metadata.insert("channel_id".into(), json!(channel_id));
    }

    if let Some(duration) = info
        .split(" • ")
        .last()
        .and_then(duration_seconds)
        .filter(|seconds| *seconds > 0)
    {
        metadata.insert("duration_seconds".into(), json!(duration));
    }

    (!metadata.is_empty()).then_some(Value::Object(metadata))
}

pub fn catalog_metadata(track: Value, data: Value) -> Result<Value, String> {
    let mut pending = vec![&data];
    while let Some(node) = pending.pop() {
        match node {
            Value::Array(items) => pending.extend(items.iter().rev()),
            Value::Object(object) => {
                if let Some(row) = object
                    .get("musicResponsiveListItemRenderer")
                    .and_then(Value::as_object)
                    && let Some(metadata) = catalog_metadata_row(&track, row)
                {
                    return Ok(metadata);
                }
                pending.extend(object.values().rev());
            }
            _ => {}
        }
    }
    Ok(Value::Null)
}

pub fn catalog_cover(track: Value, data: Value) -> Result<Value, String> {
    let mut pending = vec![&data];
    while let Some(node) = pending.pop() {
        match node {
            Value::Array(items) => pending.extend(items.iter().rev()),
            Value::Object(object) => {
                if let Some(row) = object
                    .get("musicResponsiveListItemRenderer")
                    .and_then(Value::as_object)
                {
                    let found = (|| {
                        let columns = row.get("flexColumns")?.as_array()?;
                        let title = run_text(columns.first()?)?;
                        let info = run_text(columns.get(1)?)?;
                        let artist = info.split(" • ").next()?;
                        let items = sequence(&track).ok()?;
                        let a = items.first()?;
                        let b = items.get(1)?;
                        if normalized(&json!(title))? != normalized(a)?
                            || normalized(&json!(artist))? != normalized(b)?
                        {
                            return None;
                        }
                        let cover = row
                            .get("thumbnail")?
                            .get("musicThumbnailRenderer")?
                            .get("thumbnail")?
                            .get("thumbnails")?
                            .as_array()?
                            .last()?
                            .get("url")?;
                        let synthetic = json!({"$tuple":[a,b]});
                        cover_for(synthetic, json!([{"title":a,"artist":b,"thumb":cover}]))
                            .ok()
                            .filter(|v| !v.is_null())
                    })();
                    if let Some(cover) = found {
                        return Ok(cover);
                    }
                }
                pending.extend(object.values().rev());
            }
            _ => {}
        }
    }
    Ok(Value::Null)
}

fn field(value: &Value) -> Result<Value, String> {
    let chars = points(value, "encode")?;
    let mut text = String::new();
    for code in chars {
        let c = char::from_u32(code).ok_or("UnicodeEncodeError: surrogates not allowed")?;
        if text.len() + c.len_utf8() <= 128 {
            text.push(c);
        } else {
            break;
        }
    }
    if text.chars().count() == 1 {
        text.push(' ');
    }
    Ok(json!(text))
}

pub fn make_activity(track: Value, artwork: Option<Value>) -> Result<Value, String> {
    if track.is_null() {
        return Ok(Value::Null);
    }
    let items = sequence(&track)?;
    if items.len() != 2 {
        return Err("ValueError: expected two track fields".into());
    }
    let details = field(&items[0])?;
    let mut activity =
        json!({"name":"Auralys", "type":2, "status_display_type":2, "details":details});
    if truthy(&items[1]) {
        activity["state"] = field(&items[1])?;
    }
    let artwork = artwork.unwrap_or(Value::Null);
    activity["assets"] = json!({"large_image":if truthy(&artwork) { artwork.clone() } else { json!(AURALYS_LOGO) }, "large_text":details});
    if truthy(&artwork) {
        activity["assets"]["small_image"] = json!(AURALYS_LOGO);
        activity["assets"]["small_text"] = json!("Auralys");
    }
    Ok(activity)
}

pub fn update_due(
    activity: Value,
    published: Value,
    now: f64,
    last_update: f64,
) -> Result<Value, String> {
    Ok(json!(
        !python_equal(&activity, &published) && now - last_update >= 15.0
    ))
}

#[cfg(test)]
#[path = "port/tests.rs"]
mod tests;
