//! Audiobookshelf bookmark endpoints: list, create, rename and delete user bookmarks.

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Client, Error, JSON_LIMIT, Result};

/// A bookmark stored on an Audiobookshelf account. Audiobookshelf keys bookmarks by
/// `(library_item_id, time)` and stores only `title` (no private note field).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerBookmark {
    pub library_item_id: String,
    pub time: f64,
    pub title: String,
    #[serde(default)]
    pub created_at: u64,
}

impl Client {
    /// Fetches all bookmarks stored for the signed-in account.
    pub async fn fetch_bookmarks(&self) -> Result<Vec<ServerBookmark>> {
        #[derive(Deserialize)]
        struct Me {
            #[serde(default)]
            bookmarks: Vec<ServerBookmark>,
        }
        let me: Me = self.json("GET", self.url(&["api", "me"]), None).await?;
        Ok(me.bookmarks)
    }

    /// Creates a bookmark on the server, or updates its title if `(item_id, time)` exists.
    pub async fn create_bookmark(
        &self,
        item_id: &str,
        time: f64,
        title: &str,
    ) -> Result<ServerBookmark> {
        let (time, title) = validate_bookmark_args(time, title)?;
        let url = self.url(&["api", "me", "item", item_id, "bookmark"]);
        self.json("POST", url, Some(json!({ "time": time, "title": title })))
            .await
    }

    /// Renames an existing server bookmark at `(item_id, time)`. Returns HTTP 404 when absent.
    pub async fn update_bookmark(
        &self,
        item_id: &str,
        time: f64,
        title: &str,
    ) -> Result<ServerBookmark> {
        let (time, title) = validate_bookmark_args(time, title)?;
        let url = self.url(&["api", "me", "item", item_id, "bookmark"]);
        self.json("PATCH", url, Some(json!({ "time": time, "title": title })))
            .await
    }

    /// Deletes the server bookmark at `(item_id, time)`. Returns HTTP 404 when absent.
    pub async fn delete_bookmark(&self, item_id: &str, time: f64) -> Result<()> {
        if !time.is_finite() || time < 0.0 {
            return Err(Error::Message(
                "Bookmark position must be a non-negative finite time.".into(),
            ));
        }
        let time_seg = format_bookmark_time(time);
        let url = self.url(&["api", "me", "item", item_id, "bookmark", &time_seg]);
        self.bytes("DELETE", url, None, JSON_LIMIT).await?;
        Ok(())
    }
}

fn validate_bookmark_args(time: f64, title: &str) -> Result<(f64, &str)> {
    if !time.is_finite() || time < 0.0 {
        return Err(Error::Message(
            "Bookmark position must be a non-negative finite time.".into(),
        ));
    }
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err(Error::Message("Bookmark title cannot be empty.".into()));
    }
    Ok((if time == 0.0 { 0.0 } else { time }, trimmed))
}

fn format_bookmark_time(time: f64) -> String {
    let normalized = if time == 0.0 { 0.0 } else { time };
    normalized.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_normalizes_bookmark_arguments() {
        assert_eq!(
            validate_bookmark_args(-0.0, "  Note  ").unwrap(),
            (0.0, "Note")
        );
        assert!(validate_bookmark_args(-1.0, "Note").is_err());
        assert!(validate_bookmark_args(f64::NAN, "Note").is_err());
        assert!(validate_bookmark_args(1.0, "   ").is_err());
        assert_eq!(format_bookmark_time(-0.0), "0");
        assert_eq!(format_bookmark_time(12.75), "12.75");
    }
}
