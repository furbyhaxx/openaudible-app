#![forbid(unsafe_code)]

//! Pure-Rust EPUB 2/3 parser with bounded extraction, XHTML-to-blocks rendering, and TOC/CFI
//! navigation.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use roxmltree::{Document, Node};
use zip::ZipArchive;

use super::comic::read_zip_entry_limited;
use super::{
    MAX_ARCHIVE_ENTRIES, MAX_ENTRY_BYTES, MAX_EPUB_BLOCKS_PER_CHAPTER,
    MAX_EPUB_CHAPTER_IMAGE_BYTES, MAX_EPUB_SPINE_ITEMS, MAX_EPUB_XHTML_BYTES, MAX_EPUB_XML_DEPTH,
    ReaderError, TocEntry, TocTarget, check_ratio, resolve_relative_path, sanitize_archive_path,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextStyleKind {
    Bold,
    Italic,
    Mono,
    Link {
        spine_index: Option<usize>,
        anchor: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextRun {
    pub start: usize,
    pub end: usize,
    pub kind: TextStyleKind,
}

#[derive(Clone, Debug)]
pub enum EpubBlock {
    Heading {
        level: u8,
        text: String,
        runs: Vec<TextRun>,
    },
    Paragraph {
        text: String,
        runs: Vec<TextRun>,
        quote: bool,
        code: bool,
        list_prefix: Option<String>,
    },
    Rule,
    Image {
        archive_path: String,
        alt: String,
        bytes: Arc<[u8]>,
    },
}

#[derive(Clone, Debug)]
pub struct EpubChapter {
    pub spine_index: usize,
    pub href: String,
    pub title: String,
    pub blocks: Vec<EpubBlock>,
    pub anchors: HashMap<String, usize>,
}

#[derive(Clone, Debug)]
struct ManifestItem {
    href: String,
    media_type: String,
    properties: String,
}

#[derive(Clone, Debug)]
struct SpineItem {
    href: String,
    title: String,
}

/// Parsed EPUB package metadata, spine, and table of contents.
pub struct EpubDocument {
    bytes: Arc<[u8]>,
    entry_index: HashMap<String, usize>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub cover_path: Option<String>,
    spine: Vec<SpineItem>,
    toc: Vec<TocEntry>,
    href_to_spine: HashMap<String, usize>,
}

impl EpubDocument {
    pub fn open(bytes: Arc<[u8]>) -> Result<Self, ReaderError> {
        let mut archive = ZipArchive::new(Cursor::new(bytes.as_ref()))
            .map_err(|e| ReaderError::Corrupt(e.to_string()))?;
        if archive.len() > MAX_ARCHIVE_ENTRIES {
            return Err(ReaderError::ResourceLimit("too many EPUB entries"));
        }

        let mut entry_index = HashMap::with_capacity(archive.len());
        let mut fallback_opf = None;
        for idx in 0..archive.len() {
            let entry = archive
                .by_index_raw(idx)
                .map_err(|e| ReaderError::Corrupt(e.to_string()))?;
            if entry.is_dir() {
                continue;
            }
            check_ratio(entry.compressed_size(), entry.size())?;
            if let Ok(raw_name) = entry.name()
                && let Some(clean) = sanitize_archive_path(&raw_name)
            {
                if fallback_opf.is_none() && clean.to_ascii_lowercase().ends_with(".opf") {
                    fallback_opf = Some(clean.clone());
                }
                entry_index.insert(clean, idx);
            }
        }

        let opf_path = find_opf_path(&mut archive, &entry_index)
            .or(fallback_opf)
            .ok_or_else(|| ReaderError::Corrupt("missing EPUB package file (.opf)".into()))?;

        let opf_idx = *entry_index
            .get(&opf_path)
            .ok_or_else(|| ReaderError::Corrupt("missing OPF entry in EPUB".into()))?;
        let opf_bytes = read_zip_entry_limited(&mut archive, opf_idx, 4 * 1024 * 1024)?;
        let opf_text = std::str::from_utf8(&opf_bytes)
            .map_err(|_| ReaderError::Corrupt("OPF package is not valid UTF-8".into()))?;
        let opf_doc = Document::parse(opf_text)
            .map_err(|e| ReaderError::Corrupt(format!("invalid EPUB OPF: {e}")))?;

        let mut title = None;
        let mut author = None;
        let mut cover_id = None;
        let mut manifest: HashMap<String, ManifestItem> = HashMap::new();
        let mut spine_ids: Vec<String> = Vec::new();
        let mut spine_toc_id: Option<String> = None;

        for node in opf_doc.root_element().children().filter(Node::is_element) {
            match local_name(node) {
                "metadata" => {
                    for meta in node.children().filter(Node::is_element) {
                        match local_name(meta) {
                            "title" if title.is_none() => {
                                title = non_empty_text(meta);
                            }
                            "creator" if author.is_none() => {
                                author = non_empty_text(meta);
                            }
                            "meta" if meta.attribute("name") == Some("cover") => {
                                if let Some(c) = meta.attribute("content") {
                                    cover_id = Some(c.to_owned());
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "manifest" => {
                    for item in node.children().filter(Node::is_element) {
                        if local_name(item) != "item" {
                            continue;
                        }
                        let Some(id) = item.attribute("id") else {
                            continue;
                        };
                        let Some(href) = item.attribute("href") else {
                            continue;
                        };
                        let Some(resolved) = resolve_relative_path(&opf_path, href) else {
                            continue;
                        };
                        manifest.insert(
                            id.to_owned(),
                            ManifestItem {
                                href: resolved,
                                media_type: item.attribute("media-type").unwrap_or("").to_owned(),
                                properties: item.attribute("properties").unwrap_or("").to_owned(),
                            },
                        );
                    }
                }
                "spine" => {
                    spine_toc_id = node.attribute("toc").map(str::to_owned);
                    for itemref in node.children().filter(Node::is_element) {
                        if local_name(itemref) != "itemref" {
                            continue;
                        }
                        if itemref.attribute("linear") == Some("no") {
                            continue;
                        }
                        if let Some(idref) = itemref.attribute("idref") {
                            spine_ids.push(idref.to_owned());
                        }
                        if spine_ids.len() >= MAX_EPUB_SPINE_ITEMS {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }

        // If every itemref was marked linear="no", fall back to including all itemrefs.
        if spine_ids.is_empty() {
            for node in opf_doc.root_element().children().filter(Node::is_element) {
                if local_name(node) == "spine" {
                    for itemref in node.children().filter(Node::is_element) {
                        if local_name(itemref) == "itemref"
                            && let Some(idref) = itemref.attribute("idref")
                        {
                            spine_ids.push(idref.to_owned());
                            if spine_ids.len() >= MAX_EPUB_SPINE_ITEMS {
                                break;
                            }
                        }
                    }
                }
            }
        }

        let cover_path = manifest
            .values()
            .find(|item| has_token(&item.properties, "cover-image"))
            .or_else(|| cover_id.as_deref().and_then(|id| manifest.get(id)))
            .or_else(|| {
                manifest.iter().find_map(|(id, item)| {
                    (id.eq_ignore_ascii_case("cover-image") || id.eq_ignore_ascii_case("cover"))
                        .then_some(item)
                })
            })
            .filter(|item| item.media_type.starts_with("image/"))
            .map(|item| item.href.clone());

        let mut spine = Vec::new();
        let mut href_to_spine = HashMap::new();
        for idref in spine_ids {
            let Some(item) = manifest.get(&idref) else {
                continue;
            };
            if !entry_index.contains_key(&item.href) {
                continue;
            }
            let idx = spine.len();
            href_to_spine.entry(item.href.clone()).or_insert(idx);
            let default_title = format!("Section {}", idx + 1);
            spine.push(SpineItem {
                href: item.href.clone(),
                title: default_title,
            });
        }

        if spine.is_empty() {
            return Err(ReaderError::Empty("EPUB"));
        }

        let mut toc = parse_nav_toc(&mut archive, &entry_index, &manifest, &href_to_spine)
            .or_else(|| {
                parse_ncx_toc(
                    &mut archive,
                    &entry_index,
                    &manifest,
                    spine_toc_id.as_deref(),
                    &href_to_spine,
                )
            })
            .unwrap_or_default();

        // Populate spine titles from TOC where available.
        for entry in &toc {
            if let TocTarget::Epub { spine_index, .. } = entry.target
                && let Some(slot) = spine.get_mut(spine_index)
                && slot.title.starts_with("Section ")
            {
                slot.title.clone_from(&entry.title);
            }
        }
        if toc.is_empty() {
            toc = spine
                .iter()
                .enumerate()
                .map(|(i, s)| TocEntry {
                    title: s.title.clone(),
                    target: TocTarget::Epub {
                        spine_index: i,
                        anchor: None,
                    },
                    depth: 0,
                })
                .collect();
        }

        Ok(Self {
            bytes,
            entry_index,
            title,
            author,
            cover_path,
            spine,
            toc,
            href_to_spine,
        })
    }

    pub fn spine_len(&self) -> usize {
        self.spine.len()
    }

    pub fn toc(&self) -> &[TocEntry] {
        &self.toc
    }

    pub fn chapter_title(&self, spine_index: usize) -> &str {
        self.spine
            .get(spine_index)
            .map_or("", |item| item.title.as_str())
    }

    /// Reads the EPUB's cover image bytes, if declared and within limits.
    pub fn read_cover_bytes(&self, limit: usize) -> Option<Vec<u8>> {
        let path = self.cover_path.as_deref()?;
        let &idx = self.entry_index.get(path)?;
        let mut archive = ZipArchive::new(Cursor::new(self.bytes.as_ref())).ok()?;
        read_zip_entry_limited(&mut archive, idx, limit).ok()
    }

    /// Parses one spine chapter into structured blocks, anchors, and bounded inline images.
    pub fn load_chapter(&self, spine_index: usize) -> Result<EpubChapter, ReaderError> {
        let spine_item = self
            .spine
            .get(spine_index)
            .ok_or_else(|| ReaderError::Corrupt("EPUB chapter out of range".into()))?;
        let &zip_idx = self
            .entry_index
            .get(&spine_item.href)
            .ok_or_else(|| ReaderError::Corrupt("missing EPUB chapter file".into()))?;

        let mut archive = ZipArchive::new(Cursor::new(self.bytes.as_ref()))
            .map_err(|e| ReaderError::Corrupt(e.to_string()))?;
        let raw_bytes = read_zip_entry_limited(&mut archive, zip_idx, MAX_EPUB_XHTML_BYTES)?;
        let raw_text = String::from_utf8_lossy(&raw_bytes);

        let mut parser = ChapterParser {
            archive: &mut archive,
            entry_index: &self.entry_index,
            href_to_spine: &self.href_to_spine,
            base_href: &spine_item.href,
            current_spine: spine_index,
            blocks: Vec::new(),
            anchors: HashMap::new(),
            image_bytes_used: 0,
            doc_title: None,
        };

        let normalized = normalize_xhtml_for_xml(&raw_text);
        let parsed = match Document::parse(&normalized) {
            Ok(doc) => {
                parser.walk_document(&doc);
                true
            }
            Err(_) => {
                // Fallback for malformed HTML inside older EPUBs.
                parser.parse_fallback_html(&raw_text);
                false
            }
        };
        let _ = parsed;

        let title = parser
            .doc_title
            .filter(|t| !t.is_empty() && spine_item.title.starts_with("Section "))
            .unwrap_or_else(|| spine_item.title.clone());

        if parser.blocks.is_empty() {
            parser.blocks.push(EpubBlock::Paragraph {
                text: String::new(),
                runs: Vec::new(),
                quote: false,
                code: false,
                list_prefix: None,
            });
        }

        Ok(EpubChapter {
            spine_index,
            href: spine_item.href.clone(),
            title,
            blocks: parser.blocks,
            anchors: parser.anchors,
        })
    }
}

fn find_opf_path(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    entry_index: &HashMap<String, usize>,
) -> Option<String> {
    let &idx = entry_index.get("META-INF/container.xml")?;
    let bytes = read_zip_entry_limited(archive, idx, 512 * 1024).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let doc = Document::parse(text).ok()?;
    for node in doc.descendants().filter(Node::is_element) {
        if local_name(node) == "rootfile"
            && let Some(path) = node.attribute("full-path")
            && let Some(clean) = sanitize_archive_path(path)
        {
            return Some(clean);
        }
    }
    None
}

fn parse_nav_toc(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    entry_index: &HashMap<String, usize>,
    manifest: &HashMap<String, ManifestItem>,
    href_to_spine: &HashMap<String, usize>,
) -> Option<Vec<TocEntry>> {
    let nav_item = manifest
        .values()
        .find(|item| has_token(&item.properties, "nav"))?;
    let &idx = entry_index.get(&nav_item.href)?;
    let bytes = read_zip_entry_limited(archive, idx, 2 * 1024 * 1024).ok()?;
    let raw = String::from_utf8_lossy(&bytes);
    let norm = normalize_xhtml_for_xml(&raw);
    let doc = Document::parse(&norm).ok()?;

    let nav_node = doc
        .descendants()
        .filter(Node::is_element)
        .find(|n| {
            local_name(*n) == "nav"
                && n.attributes().any(|a| {
                    a.name().ends_with("type") && a.value().split_whitespace().any(|w| w == "toc")
                })
        })
        .or_else(|| {
            doc.descendants()
                .filter(Node::is_element)
                .find(|n| local_name(*n) == "nav")
        })?;

    let ol = nav_node
        .children()
        .find(|n| n.is_element() && local_name(*n) == "ol")?;
    let mut out = Vec::new();
    collect_nav_ol(ol, &nav_item.href, href_to_spine, 0, &mut out);
    (!out.is_empty()).then_some(out)
}

fn collect_nav_ol(
    ol: Node<'_, '_>,
    nav_href: &str,
    href_to_spine: &HashMap<String, usize>,
    depth: usize,
    out: &mut Vec<TocEntry>,
) {
    if depth > 8 || out.len() >= MAX_EPUB_SPINE_ITEMS {
        return;
    }
    for li in ol
        .children()
        .filter(|n| n.is_element() && local_name(*n) == "li")
    {
        if let Some(link) = li
            .children()
            .find(|n| n.is_element() && matches!(local_name(*n), "a" | "span"))
        {
            let title = collect_plain_text(link);
            if !title.is_empty()
                && let Some(href) = link.attribute("href")
                && let Some((spine_index, anchor)) = resolve_link(nav_href, href, 0, href_to_spine)
            {
                out.push(TocEntry {
                    title,
                    target: TocTarget::Epub {
                        spine_index,
                        anchor,
                    },
                    depth,
                });
            }
        }
        for child_ol in li
            .children()
            .filter(|n| n.is_element() && local_name(*n) == "ol")
        {
            collect_nav_ol(child_ol, nav_href, href_to_spine, depth + 1, out);
        }
    }
}

fn parse_ncx_toc(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    entry_index: &HashMap<String, usize>,
    manifest: &HashMap<String, ManifestItem>,
    spine_toc_id: Option<&str>,
    href_to_spine: &HashMap<String, usize>,
) -> Option<Vec<TocEntry>> {
    let ncx = spine_toc_id.and_then(|id| manifest.get(id)).or_else(|| {
        manifest
            .values()
            .find(|item| item.media_type == "application/x-dtbncx+xml")
    })?;
    let &idx = entry_index.get(&ncx.href)?;
    let bytes = read_zip_entry_limited(archive, idx, 2 * 1024 * 1024).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let doc = Document::parse(text).ok()?;
    let nav_map = doc
        .descendants()
        .find(|n| n.is_element() && local_name(*n) == "navMap")?;
    let mut out = Vec::new();
    collect_ncx_points(nav_map, &ncx.href, href_to_spine, 0, &mut out);
    (!out.is_empty()).then_some(out)
}

fn collect_ncx_points(
    parent: Node<'_, '_>,
    ncx_href: &str,
    href_to_spine: &HashMap<String, usize>,
    depth: usize,
    out: &mut Vec<TocEntry>,
) {
    if depth > 8 || out.len() >= MAX_EPUB_SPINE_ITEMS {
        return;
    }
    for point in parent
        .children()
        .filter(|n| n.is_element() && local_name(*n) == "navPoint")
    {
        let label = point
            .children()
            .find(|n| n.is_element() && local_name(*n) == "navLabel")
            .map(collect_plain_text)
            .unwrap_or_default();
        let src = point
            .children()
            .find(|n| n.is_element() && local_name(*n) == "content")
            .and_then(|c| c.attribute("src"));
        if !label.is_empty()
            && let Some(href) = src
            && let Some((spine_index, anchor)) = resolve_link(ncx_href, href, 0, href_to_spine)
        {
            out.push(TocEntry {
                title: label,
                target: TocTarget::Epub {
                    spine_index,
                    anchor,
                },
                depth,
            });
        }
        collect_ncx_points(point, ncx_href, href_to_spine, depth + 1, out);
    }
}

struct ChapterParser<'a> {
    archive: &'a mut ZipArchive<Cursor<&'a [u8]>>,
    entry_index: &'a HashMap<String, usize>,
    href_to_spine: &'a HashMap<String, usize>,
    base_href: &'a str,
    current_spine: usize,
    blocks: Vec<EpubBlock>,
    anchors: HashMap<String, usize>,
    image_bytes_used: usize,
    doc_title: Option<String>,
}

#[derive(Clone, Copy)]
struct InlineCtx {
    bold: bool,
    italic: bool,
    mono: bool,
    preserve_ws: bool,
    link_spine: Option<usize>,
    link_anchor: Option<usize>,
}

impl ChapterParser<'_> {
    fn walk_document(&mut self, doc: &Document<'_>) {
        if let Some(title_node) = doc
            .descendants()
            .find(|n| n.is_element() && local_name(*n).eq_ignore_ascii_case("title"))
        {
            let t = collect_plain_text(title_node);
            if !t.is_empty() {
                self.doc_title = Some(t);
            }
        }
        let root = doc
            .descendants()
            .find(|n| n.is_element() && local_name(*n).eq_ignore_ascii_case("body"))
            .unwrap_or_else(|| doc.root_element());
        self.walk_block_children(root, 0, false, None);
    }

    fn record_anchor(&mut self, node: Node<'_, '_>, block_idx: usize) {
        if let Some(id) = node.attribute("id").or_else(|| node.attribute("name")) {
            let trimmed = id.trim();
            if !trimmed.is_empty() {
                self.anchors.entry(trimmed.to_owned()).or_insert(block_idx);
            }
        }
    }

    fn walk_block_children(
        &mut self,
        parent: Node<'_, '_>,
        depth: usize,
        in_quote: bool,
        list_kind: Option<ListKind>,
    ) {
        if depth > MAX_EPUB_XML_DEPTH || self.blocks.len() >= MAX_EPUB_BLOCKS_PER_CHAPTER {
            return;
        }
        let mut item_counter = 1usize;
        for child in parent.children() {
            if self.blocks.len() >= MAX_EPUB_BLOCKS_PER_CHAPTER {
                break;
            }
            if child.is_text() {
                let text = collapse_ws(child.text().unwrap_or(""));
                if !text.is_empty() {
                    self.blocks.push(EpubBlock::Paragraph {
                        text,
                        runs: Vec::new(),
                        quote: in_quote,
                        code: false,
                        list_prefix: None,
                    });
                }
                continue;
            }
            if !child.is_element() {
                continue;
            }
            let tag = local_name(child).to_ascii_lowercase();
            let block_anchor_idx = self.blocks.len();
            self.record_anchor(child, block_anchor_idx);

            match tag.as_str() {
                "head" | "script" | "style" | "noscript" | "title" => continue,
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    let level = tag.as_bytes()[1] - b'0';
                    let (text, runs) = self.collect_inline(child, depth + 1, false);
                    if !text.is_empty() {
                        self.blocks.push(EpubBlock::Heading { level, text, runs });
                    }
                }
                "hr" => {
                    self.blocks.push(EpubBlock::Rule);
                }
                "img" | "image" => {
                    self.push_image(child);
                }
                "pre" => {
                    let (text, runs) = self.collect_inline(child, depth + 1, true);
                    if !text.trim().is_empty() {
                        self.blocks.push(EpubBlock::Paragraph {
                            text,
                            runs,
                            quote: in_quote,
                            code: true,
                            list_prefix: None,
                        });
                    }
                }
                "blockquote" => {
                    if has_block_descendant(child) {
                        self.walk_block_children(child, depth + 1, true, None);
                    } else {
                        let (text, runs) = self.collect_inline(child, depth + 1, false);
                        if !text.is_empty() {
                            self.blocks.push(EpubBlock::Paragraph {
                                text,
                                runs,
                                quote: true,
                                code: false,
                                list_prefix: None,
                            });
                        }
                    }
                }
                "ul" => {
                    self.walk_block_children(child, depth + 1, in_quote, Some(ListKind::Unordered));
                }
                "ol" => {
                    self.walk_block_children(child, depth + 1, in_quote, Some(ListKind::Ordered));
                }
                "li" => {
                    let prefix = match list_kind {
                        Some(ListKind::Ordered) => {
                            let p = format!("{item_counter}.");
                            item_counter += 1;
                            Some(p)
                        }
                        _ => Some("•".into()),
                    };
                    if has_block_descendant(child) {
                        self.walk_block_children(child, depth + 1, in_quote, None);
                    } else {
                        let (text, runs) = self.collect_inline(child, depth + 1, false);
                        if !text.is_empty() {
                            self.blocks.push(EpubBlock::Paragraph {
                                text,
                                runs,
                                quote: in_quote,
                                code: false,
                                list_prefix: prefix,
                            });
                        }
                    }
                }
                "p" | "figcaption" | "dt" | "dd" => {
                    // Emit any nested images separately and text around them cleanly.
                    self.emit_mixed_block(child, depth + 1, in_quote, None);
                }
                "div" | "section" | "article" | "main" | "header" | "footer" | "aside"
                | "figure" | "table" | "tbody" | "thead" | "tr" | "td" | "th" | "svg" | "body" => {
                    if has_block_descendant(child) || contains_image(child) {
                        self.walk_block_children(child, depth + 1, in_quote, None);
                    } else {
                        let (text, runs) = self.collect_inline(child, depth + 1, false);
                        if !text.is_empty() {
                            self.blocks.push(EpubBlock::Paragraph {
                                text,
                                runs,
                                quote: in_quote,
                                code: false,
                                list_prefix: None,
                            });
                        }
                    }
                }
                _ => {
                    let (text, runs) = self.collect_inline(child, depth + 1, false);
                    if !text.is_empty() {
                        self.blocks.push(EpubBlock::Paragraph {
                            text,
                            runs,
                            quote: in_quote,
                            code: false,
                            list_prefix: None,
                        });
                    }
                }
            }
        }
    }

    fn emit_mixed_block(
        &mut self,
        node: Node<'_, '_>,
        depth: usize,
        in_quote: bool,
        list_prefix: Option<String>,
    ) {
        if contains_image(node) {
            for child in node.children() {
                if child.is_element()
                    && matches!(
                        local_name(child).to_ascii_lowercase().as_str(),
                        "img" | "image"
                    )
                {
                    self.push_image(child);
                } else {
                    let (text, runs) = self.collect_inline(child, depth + 1, false);
                    if !text.is_empty() {
                        self.blocks.push(EpubBlock::Paragraph {
                            text,
                            runs,
                            quote: in_quote,
                            code: false,
                            list_prefix: list_prefix.clone(),
                        });
                    }
                }
            }
        } else {
            let (text, runs) = self.collect_inline(node, depth, false);
            if !text.is_empty() {
                self.blocks.push(EpubBlock::Paragraph {
                    text,
                    runs,
                    quote: in_quote,
                    code: false,
                    list_prefix,
                });
            }
        }
    }

    fn push_image(&mut self, node: Node<'_, '_>) {
        if self.blocks.len() >= MAX_EPUB_BLOCKS_PER_CHAPTER {
            return;
        }
        let src = node
            .attribute("src")
            .or_else(|| node.attribute("href"))
            .or_else(|| {
                node.attributes()
                    .find(|a| a.name().ends_with("href"))
                    .map(|a| a.value())
            });
        let Some(src) = src else { return };
        let Some(resolved) = resolve_relative_path(self.base_href, src) else {
            return;
        };
        let Some(&idx) = self.entry_index.get(&resolved) else {
            return;
        };
        let remaining = MAX_EPUB_CHAPTER_IMAGE_BYTES.saturating_sub(self.image_bytes_used);
        if remaining == 0 {
            return;
        }
        let limit = remaining.min(MAX_ENTRY_BYTES);
        let Ok(bytes) = read_zip_entry_limited(self.archive, idx, limit) else {
            return;
        };
        self.image_bytes_used = self.image_bytes_used.saturating_add(bytes.len());
        let alt = node.attribute("alt").unwrap_or("").trim().to_owned();
        self.blocks.push(EpubBlock::Image {
            archive_path: resolved,
            alt,
            bytes: Arc::from(bytes),
        });
    }

    fn collect_inline(
        &mut self,
        node: Node<'_, '_>,
        depth: usize,
        preserve_ws: bool,
    ) -> (String, Vec<TextRun>) {
        let mut out = String::new();
        let mut runs = Vec::new();
        let ctx = InlineCtx {
            bold: false,
            italic: false,
            mono: preserve_ws,
            preserve_ws,
            link_spine: None,
            link_anchor: None,
        };
        let mut anchor_table: Vec<Option<String>> = Vec::new();
        self.append_inline(node, depth, ctx, &mut out, &mut runs, &mut anchor_table);
        let trimmed = if preserve_ws {
            out.trim_matches(['\n', '\r']).to_owned()
        } else {
            let trimmed_start = out.trim_start();
            let lead = out.len() - trimmed_start.len();
            let trimmed_both = trimmed_start.trim_end().to_owned();
            if lead > 0 {
                for run in &mut runs {
                    run.start = run.start.saturating_sub(lead).min(trimmed_both.len());
                    run.end = run.end.saturating_sub(lead).min(trimmed_both.len());
                }
            } else {
                for run in &mut runs {
                    run.start = run.start.min(trimmed_both.len());
                    run.end = run.end.min(trimmed_both.len());
                }
            }
            runs.retain(|r| r.start < r.end);
            trimmed_both
        };
        (trimmed, runs)
    }

    fn append_inline(
        &mut self,
        node: Node<'_, '_>,
        depth: usize,
        ctx: InlineCtx,
        out: &mut String,
        runs: &mut Vec<TextRun>,
        anchor_table: &mut Vec<Option<String>>,
    ) {
        if depth > MAX_EPUB_XML_DEPTH {
            return;
        }
        if node.is_text() {
            let raw = node.text().unwrap_or("");
            if ctx.preserve_ws {
                out.push_str(raw);
            } else {
                push_collapsed_ws(out, raw);
            }
            return;
        }
        if !node.is_element() {
            return;
        }
        self.record_anchor(node, self.blocks.len());
        let tag = local_name(node).to_ascii_lowercase();
        match tag.as_str() {
            "script" | "style" | "head" => return,
            "br" => {
                out.push('\n');
                return;
            }
            "img" | "image" => {
                if let Some(alt) = node
                    .attribute("alt")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                    out.push('[');
                    out.push_str(alt);
                    out.push(']');
                }
                return;
            }
            _ => {}
        }

        let mut next_ctx = ctx;
        let mut link_target = None;
        match tag.as_str() {
            "b" | "strong" => next_ctx.bold = true,
            "i" | "em" | "cite" | "dfn" => next_ctx.italic = true,
            "code" | "tt" | "kbd" | "samp" => next_ctx.mono = true,
            "a" => {
                if let Some(href) = node.attribute("href")
                    && let Some((sp, anch)) =
                        resolve_link(self.base_href, href, self.current_spine, self.href_to_spine)
                {
                    let slot = anchor_table.len();
                    anchor_table.push(anch);
                    next_ctx.link_spine = Some(sp);
                    next_ctx.link_anchor = Some(slot);
                    link_target = Some((sp, anchor_table[slot].clone()));
                }
            }
            _ => {}
        }

        let start = out.len();
        for child in node.children() {
            self.append_inline(child, depth + 1, next_ctx, out, runs, anchor_table);
        }
        let end = out.len();
        if end > start {
            if !ctx.bold && next_ctx.bold {
                runs.push(TextRun {
                    start,
                    end,
                    kind: TextStyleKind::Bold,
                });
            }
            if !ctx.italic && next_ctx.italic {
                runs.push(TextRun {
                    start,
                    end,
                    kind: TextStyleKind::Italic,
                });
            }
            if !ctx.mono && next_ctx.mono {
                runs.push(TextRun {
                    start,
                    end,
                    kind: TextStyleKind::Mono,
                });
            }
            if let Some((sp, anch)) = link_target {
                runs.push(TextRun {
                    start,
                    end,
                    kind: TextStyleKind::Link {
                        spine_index: Some(sp),
                        anchor: anch,
                    },
                });
            }
        }
    }

    fn parse_fallback_html(&mut self, raw: &str) {
        let mut in_tag = false;
        let mut tag_buf = String::new();
        let mut text_buf = String::new();
        let mut skip_depth = 0usize;
        for ch in raw.chars() {
            if self.blocks.len() >= MAX_EPUB_BLOCKS_PER_CHAPTER {
                break;
            }
            if ch == '<' {
                in_tag = true;
                tag_buf.clear();
                continue;
            }
            if ch == '>' && in_tag {
                in_tag = false;
                let tag_lower = tag_buf
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(tag_lower.as_str(), "script" | "style" | "head") {
                    skip_depth += 1;
                } else if matches!(tag_lower.as_str(), "/script" | "/style" | "/head") {
                    skip_depth = skip_depth.saturating_sub(1);
                } else if matches!(
                    tag_lower.as_str(),
                    "/p" | "/div"
                        | "/h1"
                        | "/h2"
                        | "/h3"
                        | "/h4"
                        | "/h5"
                        | "/h6"
                        | "/li"
                        | "br"
                        | "br/"
                        | "hr"
                        | "hr/"
                ) {
                    let cleaned = collapse_ws(&decode_html_entities(&text_buf));
                    if !cleaned.is_empty() {
                        self.blocks.push(EpubBlock::Paragraph {
                            text: cleaned,
                            runs: Vec::new(),
                            quote: false,
                            code: false,
                            list_prefix: None,
                        });
                    }
                    text_buf.clear();
                }
                continue;
            }
            if in_tag {
                tag_buf.push(ch);
            } else if skip_depth == 0 {
                text_buf.push(ch);
            }
        }
        let cleaned = collapse_ws(&decode_html_entities(&text_buf));
        if !cleaned.is_empty() && self.blocks.len() < MAX_EPUB_BLOCKS_PER_CHAPTER {
            self.blocks.push(EpubBlock::Paragraph {
                text: cleaned,
                runs: Vec::new(),
                quote: false,
                code: false,
                list_prefix: None,
            });
        }
    }
}

#[derive(Clone, Copy)]
enum ListKind {
    Unordered,
    Ordered,
}

fn resolve_link(
    base_href: &str,
    href: &str,
    current_spine: usize,
    href_to_spine: &HashMap<String, usize>,
) -> Option<(usize, Option<String>)> {
    let href = href.trim();
    if href.is_empty() || href.contains("://") || href.starts_with("mailto:") {
        return None;
    }
    if let Some(frag) = href.strip_prefix('#') {
        return Some((current_spine, (!frag.is_empty()).then(|| frag.to_owned())));
    }
    let (path_part, frag) = href.split_once('#').unwrap_or((href, ""));
    let resolved = resolve_relative_path(base_href, path_part)?;
    let spine = *href_to_spine.get(&resolved)?;
    Some((spine, (!frag.is_empty()).then(|| frag.to_owned())))
}

fn local_name<'a>(node: Node<'a, '_>) -> &'a str {
    node.tag_name().name()
}

fn non_empty_text(node: Node<'_, '_>) -> Option<String> {
    let text = collect_plain_text(node);
    (!text.is_empty()).then_some(text)
}

fn has_token(attr: &str, token: &str) -> bool {
    attr.split_whitespace().any(|word| word == token)
}

fn has_block_descendant(node: Node<'_, '_>) -> bool {
    node.children().any(|c| {
        c.is_element()
            && matches!(
                local_name(c).to_ascii_lowercase().as_str(),
                "p" | "div"
                    | "section"
                    | "article"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "ul"
                    | "ol"
                    | "blockquote"
                    | "pre"
                    | "hr"
                    | "figure"
                    | "table"
            )
    })
}

fn contains_image(node: Node<'_, '_>) -> bool {
    node.descendants().any(|n| {
        n.is_element() && matches!(local_name(n).to_ascii_lowercase().as_str(), "img" | "image")
    })
}

fn collect_plain_text(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    for desc in node.descendants() {
        if desc.is_text()
            && let Some(t) = desc.text()
        {
            push_collapsed_ws(&mut out, t);
        }
    }
    out.trim().to_owned()
}

fn push_collapsed_ws(out: &mut String, input: &str) {
    let mut prev_ws = out.ends_with(char::is_whitespace);
    for ch in input.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
}

fn collapse_ws(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    push_collapsed_ws(&mut out, input);
    out.trim().to_owned()
}

/// Normalizes HTML5 void tags and common named entities so `roxmltree` parses real-world EPUB
/// XHTML chapters cleanly.
fn normalize_xhtml_for_xml(raw: &str) -> String {
    let stripped = raw.trim_start_matches('\u{feff}');
    let decoded = replace_named_html_entities(stripped);
    self_close_void_tags(&decoded)
}

fn self_close_void_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 64);
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            // Leave comments, CDATA, PI, and doctype declarations untouched.
            if bytes[i..].starts_with(b"<!--")
                || bytes[i..].starts_with(b"<![")
                || bytes[i..].starts_with(b"<?")
                || bytes[i..].starts_with(b"<!DOCTYPE")
                || bytes[i..].starts_with(b"<!doctype")
            {
                if bytes[i..].starts_with(b"<!DOCTYPE") || bytes[i..].starts_with(b"<!doctype") {
                    if let Some(end) = input[i..].find('>') {
                        i += end + 1;
                        continue;
                    }
                }
                out.push('<');
                i += 1;
                continue;
            }
            // Scan tag until '>' respecting quotes.
            let start = i;
            i += 1;
            let mut quote: Option<u8> = None;
            while i < bytes.len() {
                let b = bytes[i];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    break;
                }
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'>' {
                let tag_body = &input[start + 1..i];
                let trimmed = tag_body.trim_end();
                let name = trimmed
                    .trim_start()
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let is_void = matches!(
                    name.as_str(),
                    "area"
                        | "base"
                        | "br"
                        | "col"
                        | "embed"
                        | "hr"
                        | "img"
                        | "input"
                        | "link"
                        | "meta"
                        | "param"
                        | "source"
                        | "track"
                        | "wbr"
                );
                if is_void && !trimmed.ends_with('/') {
                    out.push('<');
                    out.push_str(trimmed);
                    out.push_str("/>");
                } else {
                    out.push_str(&input[start..=i]);
                }
                i += 1;
                continue;
            }
            out.push_str(&input[start..]);
            break;
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn replace_named_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some((head, tail)) = rest.split_once('&') {
        out.push_str(head);
        if let Some((entity, after)) = tail.split_once(';')
            && entity.len() <= 16
            && !entity.contains(char::is_whitespace)
            && !entity.contains('<')
        {
            if matches!(entity, "amp" | "lt" | "gt" | "quot" | "apos") || entity.starts_with('#') {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            } else if let Some(ch) = html_entity_char(entity) {
                out.push(ch);
            } else {
                out.push_str("&amp;");
                out.push_str(entity);
                out.push(';');
            }
            rest = after;
        } else {
            out.push_str("&amp;");
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

fn decode_html_entities(input: &str) -> String {
    replace_named_html_entities(input)
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn html_entity_char(name: &str) -> Option<char> {
    Some(match name {
        "nbsp" => '\u{00A0}',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "sbquo" => '‚',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "laquo" => '«',
        "raquo" => '»',
        "lsaquo" => '‹',
        "rsaquo" => '›',
        "hellip" => '…',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "sect" => '§',
        "para" => '¶',
        "deg" => '°',
        "times" => '×',
        "divide" => '÷',
        "plusmn" => '±',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "auml" => 'ä',
        "ouml" => 'ö',
        "uuml" => 'ü',
        "Auml" => 'Ä',
        "Ouml" => 'Ö',
        "Uuml" => 'Ü',
        "szlig" => 'ß',
        "eacute" => 'é',
        "egrave" => 'è',
        "ecirc" => 'ê',
        "aacute" => 'á',
        "agrave" => 'à',
        "acirc" => 'â',
        "oacute" => 'ó',
        "ograve" => 'ò',
        "uacute" => 'ú',
        "ugrave" => 'ù',
        "ntilde" => 'ñ',
        "ccedil" => 'ç',
        "ensp" => ' ',
        "emsp" => ' ',
        "thinsp" => ' ',
        "shy" => '\u{00AD}',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;

    use super::*;

    fn sample_epub() -> Arc<[u8]> {
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = SimpleFileOptions::default();
            w.start_file("META-INF/container.xml", opts).unwrap();
            w.write_all(
                br#"<?xml version="1.0"?>
                <container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
                  <rootfiles>
                    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
                  </rootfiles>
                </container>"#,
            )
            .unwrap();

            w.start_file("OEBPS/content.opf", opts).unwrap();
            w.write_all(
                br#"<?xml version="1.0"?>
                <package xmlns="http://www.idpf.org/2007/opf" version="3.0">
                  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
                    <dc:title>Test Ebook</dc:title>
                    <dc:creator>Ada Author</dc:creator>
                  </metadata>
                  <manifest>
                    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
                    <item id="ch1" href="Text/ch1.xhtml" media-type="application/xhtml+xml"/>
                    <item id="ch2" href="Text/ch2.xhtml" media-type="application/xhtml+xml"/>
                  </manifest>
                  <spine>
                    <itemref idref="ch1"/>
                    <itemref idref="ch2"/>
                  </spine>
                </package>"#,
            )
            .unwrap();

            w.start_file("OEBPS/nav.xhtml", opts).unwrap();
            w.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
                <body>
                  <nav epub:type="toc"><ol>
                    <li><a href="Text/ch1.xhtml">Chapter One</a></li>
                    <li><a href="Text/ch2.xhtml#sec2">Chapter Two</a></li>
                  </ol></nav>
                </body></html>"#,
            )
            .unwrap();

            w.start_file("OEBPS/Text/ch1.xhtml", opts).unwrap();
            w.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><body>
                  <h1>Chapter One</h1>
                  <p>Hello <b>world</b> &mdash; read <a href="ch2.xhtml#sec2">next</a>.<br>Line 2.</p>
                </body></html>"#,
            )
            .unwrap();

            w.start_file("OEBPS/Text/ch2.xhtml", opts).unwrap();
            w.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><body>
                  <h2 id="sec2">Second Section</h2>
                  <blockquote>Quoted wisdom</blockquote>
                </body></html>"#,
            )
            .unwrap();
            w.finish().unwrap();
        }
        Arc::from(buf)
    }

    #[test]
    fn parses_epub_toc_blocks_links_and_anchors() {
        let epub = EpubDocument::open(sample_epub()).unwrap();
        assert_eq!(epub.title.as_deref(), Some("Test Ebook"));
        assert_eq!(epub.author.as_deref(), Some("Ada Author"));
        assert_eq!(epub.spine_len(), 2);
        assert_eq!(epub.toc().len(), 2);
        assert_eq!(epub.toc()[0].title, "Chapter One");
        assert_eq!(
            epub.toc()[1].target,
            TocTarget::Epub {
                spine_index: 1,
                anchor: Some("sec2".into())
            }
        );

        let ch1 = epub.load_chapter(0).unwrap();
        assert_eq!(ch1.blocks.len(), 2);
        match &ch1.blocks[1] {
            EpubBlock::Paragraph { text, runs, .. } => {
                assert!(text.contains("Hello world — read next."));
                assert!(text.contains("Line 2."));
                assert!(runs.iter().any(|r| r.kind == TextStyleKind::Bold));
                assert!(runs.iter().any(|r| matches!(
                    &r.kind,
                    TextStyleKind::Link { spine_index: Some(1), anchor: Some(a) } if a == "sec2"
                )));
            }
            other => panic!("expected paragraph, got {other:?}"),
        }

        let ch2 = epub.load_chapter(1).unwrap();
        assert_eq!(ch2.anchors.get("sec2"), Some(&0));
    }
}
