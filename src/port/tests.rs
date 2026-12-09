use super::*;
use serde_json::json;

#[test]
fn paused_and_ambiguous_titles_match_python() -> Result<(), String> {
    assert_eq!(parse_title(json!("Auralys"), None)?, json!(null));
    assert_eq!(
        parse_title(json!("Mati-Matian - Mahalini"), None)?,
        json!({"$tuple":["Mati-Matian", "Mahalini"]})
    );
    let records = json!([{"title":"Song - Live", "artist":"Artist - Band"}]);
    assert_eq!(
        parse_title(json!("Song - Live - Artist - Band"), Some(records))?,
        json!({"$tuple":["Song - Live", "Artist - Band"]})
    );
    Ok(())
}

#[test]
fn artwork_badge_fallback_and_unicode_limits_match_python() -> Result<(), String> {
    let track = json!({"$tuple":["愛".repeat(60), "X"]});
    let activity = make_activity(track, Some(json!("https://i.ytimg.com/cover.jpg")))?;
    assert_eq!(
        activity["assets"]["large_image"],
        "https://i.ytimg.com/cover.jpg"
    );
    assert_eq!(activity["assets"]["small_text"], "Auralys");
    assert_eq!(activity["state"], "X ");
    assert_eq!(activity["details"].as_str().map(str::len), Some(126));
    assert!(
        make_activity(json!(["Track", "Artist"]), None)?["assets"]
            .get("small_image")
            .is_none()
    );
    Ok(())
}

#[test]
fn covers_require_safe_host_and_exact_track() -> Result<(), String> {
    let track = json!({"$tuple":["Track", "Artist"]});
    for url in [
        "http://localhost/private",
        "https://user:password@yt3.googleusercontent.com/private",
        "https://example.com/private",
    ] {
        assert_eq!(
            cover_for(
                track.clone(),
                json!([{"title":"Track","artist":"Artist","thumb":url}])
            )?,
            json!(null)
        );
    }
    assert_eq!(
        cover_for(
            track,
            json!([{"title":"Track","artist":"Artist","thumb":"https://i.ytimg.com/cover.jpg"}])
        )?,
        json!("https://i.ytimg.com/cover.jpg")
    );
    Ok(())
}

#[test]
fn updates_preserve_fifteen_second_limit() -> Result<(), String> {
    assert_eq!(
        update_due(json!(null), json!({"details":"Song"}), 35., 30.)?,
        json!(false)
    );
    assert_eq!(
        update_due(json!(null), json!({"details":"Song"}), 45., 30.)?,
        json!(true)
    );
    Ok(())
}
