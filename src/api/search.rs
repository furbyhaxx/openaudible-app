//! The server's own search, which also matches fields the catalog list does not carry.

use serde::Deserialize;

use super::{Client, Result};

impl Client {
    /// The ids of the library items the server finds for `query` in one library.
    pub(crate) async fn search_library(
        &self,
        library_id: &str,
        query: &str,
    ) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct Response {
            #[serde(default)]
            book: Vec<Hit>,
            #[serde(default)]
            podcast: Vec<Hit>,
            #[serde(default)]
            episodes: Vec<EpisodeHit>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Hit {
            library_item: Item,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct EpisodeHit {
            library_item: EpisodeItem,
        }
        #[derive(Deserialize)]
        struct Item {
            id: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct EpisodeItem {
            id: String,
            recent_episode: Option<Item>,
        }
        let mut url = self.url(&["api", "libraries", library_id, "search"]);
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("limit", "100");
        let response: Response = self.json("GET", url, None).await?;
        let mut ids: Vec<String> = response
            .book
            .into_iter()
            .chain(response.podcast)
            .map(|hit| hit.library_item.id)
            .collect();
        for hit in response.episodes {
            if let Some(ep) = hit.library_item.recent_episode {
                ids.push(format!("{}:{}", hit.library_item.id, ep.id));
            } else {
                ids.push(hit.library_item.id);
            }
        }
        Ok(ids)
    }
}
