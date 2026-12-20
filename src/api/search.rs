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
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Hit {
            library_item: Item,
        }
        #[derive(Deserialize)]
        struct Item {
            id: String,
        }
        let mut url = self.url(&["api", "libraries", library_id, "search"]);
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("limit", "100");
        let response: Response = self.json("GET", url, None).await?;
        Ok(response
            .book
            .into_iter()
            .map(|hit| hit.library_item.id)
            .collect())
    }
}
