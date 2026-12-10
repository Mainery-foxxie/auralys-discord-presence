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

#[test]
fn catalog_metadata_extracts_video_channel_and_duration() -> Result<(), String> {
    let row = serde_json::json!({
        "musicResponsiveListItemRenderer": {
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                    {"text": "Track"}
                ]}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                    {"text": "Artist", "navigationEndpoint": {"browseEndpoint": {"browseId": "UC1234567890123456789012"}}},
                    {"text": " • Album • 1:02:03"}
                ]}}}
            ],
            "playlistItemData": {"videoId": "RY5kJCCUX5k"},
            "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [
                {"url": "https://i.ytimg.com/small.jpg", "width": 120, "height": 120},
                {"url": "https://i.ytimg.com/large.jpg", "width": 544, "height": 544}
            ]}}}
        }
    });
    let metadata = catalog_metadata(
        serde_json::json!({"$tuple":["Track", "Artist"]}),
        serde_json::json!({"contents":[row]}),
    )?;
    assert_eq!(metadata["cover"], "https://i.ytimg.com/large.jpg");
    assert_eq!(metadata["video_id"], "RY5kJCCUX5k");
    assert_eq!(metadata["channel_id"], "UC1234567890123456789012");
    assert_eq!(metadata["duration_seconds"], 3723);
    Ok(())
}

#[test]
fn catalog_metadata_omits_invalid_optional_fields() -> Result<(), String> {
    let row = serde_json::json!({
        "musicResponsiveListItemRenderer": {
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text":"Track"}]}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text":"Artist • Album • unknown"}]}}}
            ],
            "playlistItemData": {"videoId": ""},
            "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [
                {"url": "https://example.com/not-allowed.jpg", "width": 544, "height": 544}
            ]}}}
        }
    });
    let metadata = catalog_metadata(
        serde_json::json!({"$tuple":["Track", "Artist"]}),
        serde_json::json!({"contents":[row]}),
    )?;
    assert!(metadata.is_null() || metadata.get("duration_seconds").is_none());
    assert!(metadata.get("video_id").is_none());
    assert!(metadata.get("channel_id").is_none());
    assert!(metadata.get("cover").is_none());
    Ok(())
}

#[test]
fn catalog_metadata_omits_invalid_duration_and_ids() -> Result<(), String> {
    let row = serde_json::json!({
        "musicResponsiveListItemRenderer": {
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text":"Track"}]}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                    {"text":"Artist","navigationEndpoint":{"browseEndpoint":{"browseId":"bad id"}}},
                    {"text":" • Album • 1:99"}
                ]}}}
            ],
            "playlistItemData": {"videoId": "video id"}
        }
    });
    let metadata = catalog_metadata(
        serde_json::json!({"$tuple":["Track", "Artist"]}),
        serde_json::json!({"contents":[row]}),
    )?;
    assert!(metadata.is_null() || metadata.get("duration_seconds").is_none());
    assert!(metadata.get("video_id").is_none());
    assert!(metadata.get("channel_id").is_none());
    Ok(())
}

#[test]
fn catalog_metadata_rejects_malformed_video_and_channel_ids() -> Result<(), String> {
    for (video_id, channel_id) in [
        ("x", "MPREb_album"),
        ("RY5kJCCUX5kk", "UCshort"),
        ("RY5kJCCUX5", "MP1234567890123456789012"),
    ] {
        let metadata = catalog_metadata(
            json!({"$tuple":["Track", "Artist"]}),
            json!({"musicResponsiveListItemRenderer": {
                "flexColumns": [
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text":"Track"}]}}},
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                        {"text":"Artist","navigationEndpoint":{"browseEndpoint":{"browseId":channel_id}}},
                        {"text":" • Album • 2:30"}
                    ]}}}
                ],
                "playlistItemData": {"videoId": video_id}
            }}),
        )?;
        assert!(metadata.get("video_id").is_none(), "{video_id}");
        assert!(metadata.get("channel_id").is_none(), "{channel_id}");
        assert_eq!(metadata["duration_seconds"], 150);
    }
    Ok(())
}

#[test]
fn catalog_metadata_keeps_valid_thumbnail_fallbacks() -> Result<(), String> {
    let mut covers = Vec::new();
    for thumbnails in [
        json!([
            {"url":"https://i.ytimg.com/safe.jpg","width":120,"height":120},
            {"url":"https://example.com/large.jpg","width":544,"height":544}
        ]),
        json!([{"url":"https://i.ytimg.com/safe.jpg"}]),
    ] {
        let metadata = catalog_metadata(
            json!({"$tuple":["Track", "Artist"]}),
            json!({"musicResponsiveListItemRenderer": {
                "flexColumns": [
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text":"Track"}]}}},
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text":"Artist • 2:30"}]}}}
                ],
                "thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":thumbnails}}}
            }}),
        )?;
        covers.push(metadata["cover"].clone());
    }
    assert_eq!(covers, vec![json!("https://i.ytimg.com/safe.jpg"); 2]);
    Ok(())
}
