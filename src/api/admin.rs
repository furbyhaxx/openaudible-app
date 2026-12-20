//! Server administration endpoints: permissions, metadata editing, uploads and library management.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Client, Error, Item, JSON_LIMIT, Result, status_error, transport};
use crate::model::Book;

/// Account role and permission flags reported by Audiobookshelf at login / authorize.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct AdminPermissions {
    pub user_type: String,
    pub update: bool,
    pub upload: bool,
    pub delete: bool,
    pub download: bool,
    pub access_all_libraries: bool,
}

impl AdminPermissions {
    pub fn is_admin(&self) -> bool {
        matches!(self.user_type.as_str(), "root" | "admin")
    }

    pub fn can_manage_collections(&self) -> bool {
        self.is_admin() || self.update
    }
    pub fn can_delete_collections(&self) -> bool {
        self.is_admin() || self.delete
    }
    pub fn can_download(&self) -> bool {
        self.is_admin() || self.download
    }

    pub fn can_edit_metadata(&self) -> bool {
        self.is_admin() || self.update
    }

    pub fn can_upload(&self) -> bool {
        self.is_admin() || self.upload
    }

    pub fn can_delete(&self) -> bool {
        self.is_admin() || self.delete
    }

    pub fn can_manage_libraries(&self) -> bool {
        self.is_admin()
    }

    pub fn can_manage_any(&self) -> bool {
        self.can_edit_metadata()
            || self.can_upload()
            || self.can_manage_libraries()
            || self.can_delete()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AdminLibraryFolder {
    pub id: String,
    pub full_path: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AdminLibrary {
    pub id: String,
    pub name: String,
    pub media_type: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub folders: Vec<AdminLibraryFolder>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MetadataSnapshot {
    pub item_id: String,
    pub updated_at: u64,
    pub title: String,
    pub subtitle: String,
    pub authors: String,
    pub narrators: String,
    pub series: String,
    pub genres: String,
    pub published_year: String,
    pub language: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetadataDiff {
    pub field_key: &'static str,
    pub before: String,
    pub after: String,
}

impl MetadataSnapshot {
    pub fn diff(&self, draft: &Self) -> Vec<MetadataDiff> {
        let pairs: [(&'static str, &str, &str); 9] = [
            ("admin.field_title", &self.title, &draft.title),
            ("admin.field_subtitle", &self.subtitle, &draft.subtitle),
            ("admin.field_authors", &self.authors, &draft.authors),
            ("admin.field_narrators", &self.narrators, &draft.narrators),
            ("admin.field_series", &self.series, &draft.series),
            ("admin.field_genres", &self.genres, &draft.genres),
            (
                "admin.field_year",
                &self.published_year,
                &draft.published_year,
            ),
            ("admin.field_language", &self.language, &draft.language),
            (
                "admin.field_description",
                &self.description,
                &draft.description,
            ),
        ];
        pairs
            .into_iter()
            .filter_map(|(field_key, old, new)| {
                let before = old.trim();
                let after = new.trim();
                (before != after).then(|| MetadataDiff {
                    field_key,
                    before: before.to_owned(),
                    after: after.to_owned(),
                })
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
pub enum MetadataPatchOutcome {
    Updated {
        book: Book,
        snapshot: MetadataSnapshot,
    },
    Conflict(MetadataSnapshot),
}

#[derive(Clone, Debug)]
pub struct UploadFilePart {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct UploadPayload {
    pub library_id: String,
    pub folder_id: String,
    pub title: String,
    pub author: String,
    pub series: String,
    pub files: Vec<UploadFilePart>,
}

pub fn is_denied_error(error: &Error) -> bool {
    *error == status_error(401) || *error == status_error(403)
}

pub fn is_cancelled_error(error: &Error) -> bool {
    error.to_string() == "Request cancelled."
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExpandedAdminItem {
    id: String,
    #[serde(default)]
    updated_at: u64,
    media: ExpandedAdminMedia,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExpandedAdminMedia {
    metadata: ExpandedAdminMetadata,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExpandedAdminMetadata {
    title: Option<String>,
    subtitle: Option<String>,
    #[serde(default)]
    authors: Vec<NamedEntry>,
    #[serde(default)]
    narrators: Vec<String>,
    #[serde(default)]
    series: Vec<SeriesEntry>,
    #[serde(default)]
    genres: Vec<String>,
    published_year: Option<String>,
    language: Option<String>,
    description: Option<String>,
    author_name: Option<String>,
    narrator_name: Option<String>,
    series_name: Option<String>,
}

#[derive(Deserialize)]
struct NamedEntry {
    name: String,
}

#[derive(Deserialize)]
struct SeriesEntry {
    name: String,
    sequence: Option<String>,
}

impl ExpandedAdminItem {
    fn into_snapshot(self) -> MetadataSnapshot {
        let m = self.media.metadata;
        let authors = if !m.authors.is_empty() {
            m.authors
                .into_iter()
                .map(|a| a.name)
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            m.author_name.unwrap_or_default()
        };
        let narrators = if !m.narrators.is_empty() {
            m.narrators.join(", ")
        } else {
            m.narrator_name.unwrap_or_default()
        };
        let series = if !m.series.is_empty() {
            m.series
                .into_iter()
                .map(|s| match s.sequence.as_deref().map(str::trim) {
                    Some(seq) if !seq.is_empty() => format!("{} #{seq}", s.name),
                    _ => s.name,
                })
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            m.series_name.unwrap_or_default()
        };
        MetadataSnapshot {
            item_id: self.id,
            updated_at: self.updated_at,
            title: m.title.unwrap_or_default(),
            subtitle: m.subtitle.unwrap_or_default(),
            authors,
            narrators,
            series,
            genres: m.genres.join(", "),
            published_year: m.published_year.unwrap_or_default(),
            language: m.language.unwrap_or_default(),
            description: super::plain_description(m.description.unwrap_or_default()),
        }
    }
}

fn split_csv(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn opt_trimmed(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn series_entries(raw: &str) -> Vec<serde_json::Value> {
    split_csv(raw)
        .into_iter()
        .map(|entry| {
            if let Some((name, seq)) = entry.rsplit_once('#') {
                let name = name.trim();
                let seq = seq.trim();
                if !name.is_empty() {
                    return json!({
                        "name": name,
                        "sequence": (!seq.is_empty()).then_some(seq),
                    });
                }
            }
            json!({ "name": entry, "sequence": serde_json::Value::Null })
        })
        .collect()
}

fn metadata_patch_body(draft: &MetadataSnapshot) -> serde_json::Value {
    let title = draft.title.trim();
    let authors: Vec<serde_json::Value> = split_csv(&draft.authors)
        .into_iter()
        .map(|name| json!({ "name": name }))
        .collect();
    let narrators = split_csv(&draft.narrators);
    let series = series_entries(&draft.series);
    let genres = split_csv(&draft.genres);
    json!({
        "metadata": {
            "title": if title.is_empty() { serde_json::Value::Null } else { json!(title) },
            "subtitle": opt_trimmed(&draft.subtitle),
            "authors": authors,
            "narrators": narrators,
            "series": series,
            "genres": genres,
            "publishedYear": opt_trimmed(&draft.published_year),
            "language": opt_trimmed(&draft.language),
            "description": opt_trimmed(&draft.description),
        }
    })
}

fn sanitize_header_value(value: &str) -> String {
    value
        .chars()
        .filter(|c| !matches!(c, '\r' | '\n' | '"'))
        .collect()
}

pub fn build_multipart_upload(boundary: &str, payload: &UploadPayload) -> Vec<u8> {
    let mut out = Vec::new();
    let mut push_field = |name: &str, val: &str| {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{}\"\r\n\r\n",
                sanitize_header_value(name)
            )
            .as_bytes(),
        );
        out.extend_from_slice(val.as_bytes());
        out.extend_from_slice(b"\r\n");
    };
    push_field("title", payload.title.trim());
    if !payload.author.trim().is_empty() {
        push_field("author", payload.author.trim());
    }
    if !payload.series.trim().is_empty() {
        push_field("series", payload.series.trim());
    }
    push_field("library", &payload.library_id);
    push_field("folder", &payload.folder_id);

    for (idx, part) in payload.files.iter().enumerate() {
        let filename = sanitize_header_value(&part.name);
        let mime = if part.mime.trim().is_empty() {
            "application/octet-stream"
        } else {
            part.mime.trim()
        };
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{idx}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
            )
            .as_bytes(),
        );
        out.extend_from_slice(&part.bytes);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

impl Client {
    pub async fn fetch_permissions(&self) -> Result<AdminPermissions> {
        Ok(self.authorize().await?.permissions)
    }

    pub async fn fetch_item_metadata_snapshot(&self, id: &str) -> Result<MetadataSnapshot> {
        let mut url = self.url(&["api", "items", id]);
        url.query_pairs_mut().append_pair("expanded", "1");
        let item: ExpandedAdminItem = self.json("GET", url, None).await?;
        Ok(item.into_snapshot())
    }

    pub async fn patch_item_metadata(
        &self,
        id: &str,
        expected_updated_at: Option<u64>,
        draft: &MetadataSnapshot,
    ) -> Result<MetadataPatchOutcome> {
        if draft.title.trim().is_empty() {
            return Err(Error("Title cannot be empty.".into()));
        }
        if let Some(expected) = expected_updated_at {
            let current = self.fetch_item_metadata_snapshot(id).await?;
            if current.updated_at != expected {
                return Ok(MetadataPatchOutcome::Conflict(current));
            }
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct PatchResponse {
            library_item: Item,
        }
        let url = self.url(&["api", "items", id, "media"]);
        let raw_bytes = self
            .bytes("PATCH", url, Some(metadata_patch_body(draft)), JSON_LIMIT)
            .await?;
        let response: PatchResponse = serde_json::from_slice(&raw_bytes)
            .map_err(|error| Error(format!("Unexpected Audiobookshelf response: {error}")))?;
        let snapshot_item: ExpandedAdminItem = serde_json::from_slice(&raw_bytes)
            .ok()
            .and_then(|v: serde_json::Value| {
                serde_json::from_value(v.get("libraryItem")?.clone()).ok()
            })
            .ok_or_else(|| Error("Unexpected Audiobookshelf response: missing item".into()))?;
        Ok(MetadataPatchOutcome::Updated {
            book: response.library_item.into_book(),
            snapshot: snapshot_item.into_snapshot(),
        })
    }

    pub async fn fetch_admin_libraries(&self) -> Result<Vec<AdminLibrary>> {
        #[derive(Deserialize)]
        struct Response {
            libraries: Vec<AdminLibrary>,
        }
        let response: Response = self
            .json("GET", self.url(&["api", "libraries"]), None)
            .await?;
        Ok(response.libraries)
    }

    pub async fn fetch_server_directories(&self, path: &str) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct Dir {
            path: String,
        }
        #[derive(Deserialize)]
        struct Response {
            #[serde(default)]
            directories: Vec<Dir>,
        }
        let mut url = self.url(&["api", "filesystem"]);
        if !path.trim().is_empty() {
            url.query_pairs_mut().append_pair("path", path.trim());
        }
        let response: Response = self.json("GET", url, None).await?;
        Ok(response.directories.into_iter().map(|d| d.path).collect())
    }

    pub async fn create_library(
        &self,
        name: &str,
        folder_path: &str,
        provider: &str,
    ) -> Result<AdminLibrary> {
        let name = name.trim();
        let folder_path = folder_path.trim();
        if name.is_empty() || folder_path.is_empty() {
            return Err(Error(
                "Library name and server folder path are required.".into(),
            ));
        }
        let provider = if provider.trim().is_empty() {
            "audible"
        } else {
            provider.trim()
        };
        self.json(
            "POST",
            self.url(&["api", "libraries"]),
            Some(json!({
                "name": name,
                "mediaType": "book",
                "icon": "audiobookshelf",
                "folders": [{ "fullPath": folder_path }],
                "provider": provider,
            })),
        )
        .await
    }

    pub async fn rename_library(&self, library_id: &str, name: &str) -> Result<AdminLibrary> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error("Library name cannot be empty.".into()));
        }
        self.json(
            "PATCH",
            self.url(&["api", "libraries", library_id]),
            Some(json!({ "name": name })),
        )
        .await
    }

    pub async fn scan_server_library(&self, library_id: &str) -> Result<()> {
        self.bytes(
            "POST",
            self.url(&["api", "libraries", library_id, "scan"]),
            None,
            JSON_LIMIT,
        )
        .await?;
        Ok(())
    }

    pub async fn delete_library(&self, library_id: &str) -> Result<()> {
        self.bytes(
            "DELETE",
            self.url(&["api", "libraries", library_id]),
            None,
            JSON_LIMIT,
        )
        .await?;
        Ok(())
    }

    pub async fn delete_library_item(&self, item_id: &str, hard: bool) -> Result<()> {
        let mut url = self.url(&["api", "items", item_id]);
        if hard {
            url.query_pairs_mut().append_pair("hard", "1");
        }
        self.bytes("DELETE", url, None, JSON_LIMIT).await?;
        Ok(())
    }

    pub async fn upload_item(
        &self,
        payload: &UploadPayload,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<()> {
        if payload.title.trim().is_empty() {
            return Err(Error("Title is required before uploading.".into()));
        }
        if payload.files.is_empty() {
            return Err(Error("Choose at least one audio file to upload.".into()));
        }
        let boundary = format!("----OpenAudibleUpload{}", uuid::Uuid::new_v4().simple());
        let body = build_multipart_upload(&boundary, payload);
        let ct = format!("multipart/form-data; boundary={boundary}");
        transport::request_raw(
            "POST",
            self.url(&["api", "upload"]),
            self.token.as_deref(),
            None,
            Some(&ct),
            body,
            JSON_LIMIT,
            120,
            cancel,
        )
        .await?
        .checked()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_diff_only_reports_changed_trimmed_fields() {
        let base = MetadataSnapshot {
            item_id: "1".into(),
            updated_at: 100,
            title: "Original".into(),
            subtitle: "Sub".into(),
            authors: "Author A".into(),
            narrators: "".into(),
            series: "".into(),
            genres: "".into(),
            published_year: "2020".into(),
            language: "en".into(),
            description: "Desc".into(),
        };
        let mut draft = base.clone();
        draft.title = "  Original  ".into();
        draft.authors = "Author A, Author B".into();
        draft.published_year = "2021".into();
        let diffs = base.diff(&draft);
        assert_eq!(diffs.len(), 2);
        assert_eq!(diffs[0].field_key, "admin.field_authors");
        assert_eq!(diffs[1].field_key, "admin.field_year");
    }

    #[test]
    fn permissions_gate_admin_and_scoped_capabilities() {
        let listener = AdminPermissions {
            user_type: "user".into(),
            download: true,
            ..Default::default()
        };
        assert!(!listener.is_admin());
        assert!(!listener.can_manage_any());

        let editor = AdminPermissions {
            user_type: "user".into(),
            update: true,
            ..Default::default()
        };
        assert!(!editor.is_admin());
        assert!(editor.can_edit_metadata());
        assert!(!editor.can_upload());
        assert!(!editor.can_manage_libraries());
        assert!(editor.can_manage_any());

        let root = AdminPermissions {
            user_type: "root".into(),
            ..Default::default()
        };
        assert!(root.is_admin());
        assert!(root.can_edit_metadata());
        assert!(root.can_upload());
        assert!(root.can_delete());
        assert!(root.can_manage_libraries());
    }

    #[test]
    fn multipart_payload_contains_fields_and_files() {
        let body = build_multipart_upload(
            "BOUND",
            &UploadPayload {
                library_id: "lib1".into(),
                folder_id: "fol1".into(),
                title: "My Book".into(),
                author: "Jane Doe".into(),
                series: "Saga #1".into(),
                files: vec![UploadFilePart {
                    name: "01.mp3".into(),
                    mime: "audio/mpeg".into(),
                    bytes: b"DATA".to_vec(),
                }],
            },
        );
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"title\"\r\n\r\nMy Book"));
        assert!(text.contains("name=\"library\"\r\n\r\nlib1"));
        assert!(text.contains("name=\"0\"; filename=\"01.mp3\""));
        assert!(text.contains("--BOUND--\r\n"));
    }
}
