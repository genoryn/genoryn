//! The News page: the release news of `website/updates.py`, written to `news.json` by
//! `python website/news_json.py` and embedded when the wallet is built, so the page reads it
//! without asking anybody.

use crate::{S, check};
use axum::Json;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

const NEWS: &str = include_str!("news.json");
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The releases of `news.json` up to `running`, newest first: a release this wallet is older
/// than is announced by the update bar, not as news.
fn releases(all: &Value, running: &str) -> Vec<Value> {
    all["releases"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|r| {
                    r["version"].as_str().is_some_and(|v| {
                        let parts: Vec<&str> = v.split('.').collect();
                        parts.len() == 3
                            && parts.iter().all(|p| p.parse::<u32>().is_ok())
                            && !crate::update::newer(v, running)
                    })
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn shown() -> &'static Value {
    static V: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        let all: Value = serde_json::from_str(NEWS).unwrap_or(Value::Null);
        json!({"version": VERSION, "releases": releases(&all, VERSION)})
    })
}

/// `GET /api/news`: `{"version": this wallet's, "releases": [{"version", "date", "title",
/// "tags": [...], "items": [{"tag", "text"}]}]}`, newest first.
pub async fn news(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    Json(shown()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Value {
        serde_json::from_str(NEWS).expect("news.json is JSON")
    }

    #[test]
    fn the_embedded_news_is_well_formed_and_newest_first() {
        let list = all()["releases"].as_array().cloned().expect("a list");
        assert!((1..=30).contains(&list.len()), "{} releases", list.len());
        let kinds = [
            "",
            "Added",
            "Changed",
            "Fixed",
            "Security",
            "Performance",
            "Documentation",
        ];
        let mut prev: Option<String> = None;
        for r in &list {
            let v = r["version"].as_str().expect("a version");
            let parts: Vec<&str> = v.split('.').collect();
            assert!(
                parts.len() == 3 && parts.iter().all(|p| p.parse::<u32>().is_ok()),
                "{v}"
            );
            let d = r["date"].as_str().expect("a date");
            assert!(
                d.len() == 10 && d.as_bytes()[4] == b'-' && d.as_bytes()[7] == b'-',
                "{d}"
            );
            assert!(
                !r["title"].as_str().unwrap_or("").is_empty(),
                "{v} has a title"
            );
            assert!(r["tags"].as_array().is_some(), "{v} has tags");
            let items = r["items"].as_array().expect("items");
            assert!(!items.is_empty(), "{v} has items");
            for i in items {
                assert!(
                    kinds.contains(&i["tag"].as_str().expect("a tag")),
                    "{v}: {i}"
                );
                assert!(!i["text"].as_str().unwrap_or("").is_empty(), "{v}: {i}");
            }
            if let Some(p) = &prev {
                assert!(crate::update::newer(p, v), "{p} comes before {v}");
            }
            prev = Some(v.to_string());
        }
    }

    #[test]
    fn a_release_newer_than_this_wallet_is_not_news() {
        let all = json!({"releases": [
            {"version": "1.0.70", "items": []},
            {"version": "1.0.69", "items": []},
            {"version": "1.0.68", "items": []},
            {"version": "garbage", "items": []},
            {"items": []},
        ]});
        let v = |list: Vec<Value>| -> Vec<String> {
            list.iter()
                .map(|r| r["version"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(v(releases(&all, "1.0.69")), ["1.0.69", "1.0.68"]);
        assert_eq!(v(releases(&all, "1.0.68")), ["1.0.68"]);
        assert!(releases(&json!({}), "1.0.69").is_empty());
        assert!(releases(&Value::Null, "1.0.69").is_empty());
    }

    #[test]
    fn the_page_gets_the_news_of_this_version() {
        let s = shown();
        assert_eq!(s["version"], VERSION);
        let list = s["releases"].as_array().expect("a list");
        assert!(!list.is_empty(), "news.json has releases up to {VERSION}");
        assert!(
            list.iter()
                .all(|r| { !crate::update::newer(r["version"].as_str().unwrap_or(""), VERSION) })
        );
        assert_eq!(list.len(), releases(&all(), VERSION).len());
    }
}
