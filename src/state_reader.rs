use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use hobel::{Image, Pixels, TextEdit, Tx};

use super::State;
use super::storage::background;
#[cfg(not(target_arch = "wasm32"))]
use crate::model::Book;
use crate::model::Route;
use crate::reader::comic::{ComicDocument, ComicKind};
use crate::reader::epub::{EpubBlock, EpubChapter, EpubDocument};
use crate::reader::pdf::PdfDocument;
use crate::reader::{
    EbookFormat, MAX_EBOOK_BYTES, MAX_PAGE_CACHE_BYTES, MAX_PAGE_CACHE_ENTRIES,
    READER_IMAGE_LIMITS, ReaderError, ReaderTheme, TocEntry, TocTarget, format_epub_cfi,
    page_progress, parse_epub_cfi, resolve_page_index,
};
use crate::sources::SourceKind;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReaderPanel {
    #[default]
    None,
    Toc,
    Appearance,
    GoToPage,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ReaderLoadStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Error(ReaderError),
}

#[derive(Clone)]
pub enum ReaderDoc {
    Epub(Arc<EpubDocument>),
    Pdf(Arc<PdfDocument>),
    Comic(Arc<ComicDocument>),
}

#[derive(Clone)]
pub enum CachedPageImage {
    Decoded(Image),
    Raster {
        pixels: Pixels,
        size: [u32; 2],
        bytes: usize,
    },
}

impl CachedPageImage {
    pub fn pixels(&self) -> &Pixels {
        match self {
            Self::Decoded(img) => img.pixels(),
            Self::Raster { pixels, .. } => pixels,
        }
    }

    pub fn size(&self) -> Option<[u32; 2]> {
        match self {
            Self::Decoded(img) => img.size(),
            Self::Raster { size, .. } => Some(*size),
        }
    }

    pub fn byte_size(&self) -> usize {
        match self {
            Self::Decoded(img) => img
                .size()
                .map_or(256 * 1024, |[w, h]| (w as usize) * (h as usize) * 4),
            Self::Raster { bytes, .. } => *bytes,
        }
    }
}

#[derive(Clone)]
pub struct CachedPage {
    pub page_index: usize,
    pub scale_key: u32,
    pub image: CachedPageImage,
}

pub struct ReaderState {
    pub book_id: Option<String>,
    pub request_seq: u64,
    pub status: ReaderLoadStatus,
    pub format: Option<EbookFormat>,
    pub doc: Option<ReaderDoc>,
    pub toc: Vec<TocEntry>,
    pub spine_index: usize,
    pub epub_block_index: usize,
    pub epub_chapter_loading: bool,
    pub current_chapter: Option<EpubChapter>,
    pub epub_inline_images: HashMap<String, Image>,
    pub page_index: usize,
    pub total_pages: usize,
    pub zoom_scale: f32,
    pub page_cache: VecDeque<CachedPage>,
    pub pages_inflight: HashSet<(usize, u32)>,
    pub page_error: Option<String>,
    pub controls_visible: bool,
    pub panel: ReaderPanel,
    pub page_jump_input: TextEdit,
    last_saved_at: f64,
    last_saved_location: Option<String>,
    last_saved_progress: f64,
}

impl Default for ReaderState {
    fn default() -> Self {
        Self {
            book_id: None,
            request_seq: 0,
            status: ReaderLoadStatus::Idle,
            format: None,
            doc: None,
            toc: Vec::new(),
            spine_index: 0,
            epub_block_index: 0,
            epub_chapter_loading: false,
            current_chapter: None,
            epub_inline_images: HashMap::new(),
            page_index: 0,
            total_pages: 0,
            zoom_scale: 1.0,
            page_cache: VecDeque::new(),
            pages_inflight: HashSet::new(),
            page_error: None,
            controls_visible: true,
            panel: ReaderPanel::None,
            page_jump_input: TextEdit::new(""),
            last_saved_at: 0.0,
            last_saved_location: None,
            last_saved_progress: -1.0,
        }
    }
}

impl ReaderState {
    pub fn reset(&mut self) {
        self.request_seq = self.request_seq.wrapping_add(1);
        self.book_id = None;
        self.status = ReaderLoadStatus::Idle;
        self.format = None;
        self.doc = None;
        self.toc.clear();
        self.spine_index = 0;
        self.epub_block_index = 0;
        self.epub_chapter_loading = false;
        self.current_chapter = None;
        self.epub_inline_images.clear();
        self.page_index = 0;
        self.total_pages = 0;
        self.zoom_scale = 1.0;
        self.page_cache.clear();
        self.pages_inflight.clear();
        self.page_error = None;
        self.controls_visible = true;
        self.panel = ReaderPanel::None;
        self.page_jump_input = TextEdit::new("");
        self.last_saved_at = 0.0;
        self.last_saved_location = None;
        self.last_saved_progress = -1.0;
    }

    pub fn scale_key(&self) -> u32 {
        match self.format {
            Some(EbookFormat::Pdf) => {
                ((self.zoom_scale.clamp(0.75, 2.5) * 1.5) * 100.0).round() as u32
            }
            _ => 100,
        }
    }

    pub fn cached_page(&self, page_index: usize) -> Option<&CachedPageImage> {
        let key = self.scale_key();
        self.page_cache
            .iter()
            .rev()
            .find(|entry| entry.page_index == page_index && entry.scale_key == key)
            .or_else(|| {
                self.page_cache
                    .iter()
                    .rev()
                    .find(|entry| entry.page_index == page_index)
            })
            .map(|entry| &entry.image)
    }

    pub fn insert_cached_page(
        &mut self,
        page_index: usize,
        scale_key: u32,
        image: CachedPageImage,
    ) {
        self.page_cache
            .retain(|entry| !(entry.page_index == page_index && entry.scale_key == scale_key));
        self.page_cache.push_back(CachedPage {
            page_index,
            scale_key,
            image,
        });
        while self.page_cache.len() > MAX_PAGE_CACHE_ENTRIES
            || self.total_cache_bytes() > MAX_PAGE_CACHE_BYTES
        {
            let current = self.page_index;
            let evict_pos = self
                .page_cache
                .iter()
                .position(|entry| entry.page_index != current)
                .unwrap_or(0);
            if self.page_cache.len() <= 1 {
                break;
            }
            self.page_cache.remove(evict_pos);
        }
    }

    fn total_cache_bytes(&self) -> usize {
        self.page_cache.iter().map(|p| p.image.byte_size()).sum()
    }

    pub fn current_location_and_progress(&self) -> (Option<String>, f64) {
        match &self.doc {
            Some(ReaderDoc::Epub(doc)) => {
                let spine_len = doc.spine_len();
                if spine_len == 0 {
                    return (None, 0.0);
                }
                let loc = format_epub_cfi(self.spine_index, self.epub_block_index);
                let blocks_len = self
                    .current_chapter
                    .as_ref()
                    .map_or(1, |ch| ch.blocks.len().max(1));
                let within = if blocks_len <= 1 || self.epub_block_index + 1 >= blocks_len {
                    if self.spine_index + 1 >= spine_len {
                        1.0
                    } else {
                        self.epub_block_index as f64 / blocks_len as f64
                    }
                } else {
                    self.epub_block_index as f64 / blocks_len as f64
                };
                let prog = ((self.spine_index as f64 + within) / spine_len as f64).clamp(0.0, 1.0);
                (Some(loc), prog)
            }
            Some(ReaderDoc::Pdf(_)) | Some(ReaderDoc::Comic(_)) => {
                if self.total_pages == 0 {
                    return (None, 0.0);
                }
                let loc = (self.page_index + 1).to_string();
                let prog = page_progress(self.page_index, self.total_pages);
                (Some(loc), prog)
            }
            None => (None, 0.0),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn ebook_cache_revision(book: &Book, format: &EbookFormat) -> String {
    match &book.ebook_file {
        Some(ef) => format!(
            "{}:{}:{}",
            ef.ino.as_deref().unwrap_or(""),
            ef.size,
            format.extension()
        ),
        None => format!("none:0:{}", format.extension()),
    }
}

impl State {
    pub fn set_reader_theme(&mut self, theme: ReaderTheme) {
        self.reader_prefs.theme = theme;
        self.save_preferences();
    }

    pub fn set_reader_font_scale(&mut self, scale: f32) {
        let clamped = if scale.is_finite() {
            (scale.clamp(0.8, 1.8) * 20.0).round() / 20.0
        } else {
            1.0
        };
        self.reader_prefs.font_scale = clamped;
        self.save_preferences();
    }

    pub fn toggle_reader_panel(&mut self, panel: ReaderPanel) {
        if self.reader.panel == panel {
            self.reader.panel = ReaderPanel::None;
        } else {
            if panel == ReaderPanel::GoToPage {
                self.reader.page_jump_input =
                    TextEdit::new(&(self.reader.page_index + 1).to_string());
            }
            self.reader.panel = panel;
            self.reader.controls_visible = true;
        }
    }

    pub fn toggle_reader_controls(&mut self) {
        if self.reader.panel != ReaderPanel::None {
            self.reader.panel = ReaderPanel::None;
        } else {
            self.reader.controls_visible = !self.reader.controls_visible;
        }
    }

    pub fn close_reader(&mut self, tx: &mut Tx) {
        self.save_reader_progress_if_due(tx.clock(), true);
        self.reader.panel = ReaderPanel::None;
        if matches!(self.nav.active_stack().current(), Route::Reader(_)) {
            self.nav.active_stack_mut().pop();
        }
    }

    pub fn open_reader(&mut self, id: String, tx: &mut Tx) {
        self.active_dialog = None;
        let Some(book) = self.book(&id).cloned() else {
            return;
        };
        let Some(format) = book.ebook_format_parsed() else {
            self.toast(crate::t!("reader.err_no_ebook"), tx);
            return;
        };
        if !matches!(self.nav.active_stack().current(), Route::Reader(cur) if cur == &id) {
            self.nav.push(Route::Reader(id.clone()));
        }
        if self.reader.book_id.as_deref() == Some(id.as_str())
            && matches!(
                self.reader.status,
                ReaderLoadStatus::Loading | ReaderLoadStatus::Ready
            )
        {
            return;
        }

        self.reader.reset();
        self.reader.book_id = Some(id.clone());
        self.reader.format = Some(format.clone());
        if !format.is_supported() {
            self.reader.status =
                ReaderLoadStatus::Error(ReaderError::UnsupportedFormat(format.label()));
            return;
        }
        if book
            .ebook_file
            .as_ref()
            .is_some_and(|ef| ef.size > MAX_EBOOK_BYTES as u64)
        {
            self.reader.status = ReaderLoadStatus::Error(ReaderError::TooLarge {
                limit: MAX_EBOOK_BYTES,
            });
            return;
        }

        self.reader.status = ReaderLoadStatus::Loading;
        let seq = self.reader.request_seq;
        let Some(handle) = self.handle.clone() else {
            return;
        };

        let local_ebook = self.scanned_books.get(&id).and_then(|sb| sb.ebook.clone());
        let server_book = if book.source_kind == SourceKind::Server {
            Some(book.clone())
        } else {
            self.server_copies.get(&id).cloned()
        };
        let server_client = server_book
            .as_ref()
            .and_then(|b| self.client_for(&b.source_id));
        let online = self.network_status.online();
        let sync_enabled = self.progress_sync_enabled()
            && server_book
                .as_ref()
                .is_some_and(|b| self.source_allows_sync(&b.source_id));
        let has_unsent_ebook = server_book
            .as_ref()
            .is_some_and(|b| self.has_pending_ebook_sync(&b.id));
        let saved_location = book.ebook_location.clone();
        let saved_progress = book.ebook_progress;

        background("reader-open", async move {
            let mut remote_state: Option<(Option<String>, f64, bool, u64)> = None;
            let loaded_bytes: Result<Vec<u8>, ReaderError> = if let Some(local_eb) = local_ebook {
                crate::local::read_ebook_bytes(&local_eb)
            } else if let Some(srv) = server_book.as_ref() {
                #[cfg(not(target_arch = "wasm32"))]
                let rev = ebook_cache_revision(srv, &format);
                #[cfg(not(target_arch = "wasm32"))]
                let cached =
                    crate::reader::cache::read_cached_ebook(&srv.id, &rev, MAX_EBOOK_BYTES);
                #[cfg(target_arch = "wasm32")]
                let cached: Option<Vec<u8>> = None;

                if sync_enabled
                    && online
                    && !has_unsent_ebook
                    && let Some(client) = &server_client
                {
                    let remote_id = srv.remote_id.as_deref().unwrap_or(&srv.id);
                    if let Ok(progress) = client.read_ebook_progress(remote_id).await {
                        remote_state = Some(progress);
                    }
                }

                if let Some(bytes) = cached {
                    Ok(bytes)
                } else if !online {
                    Err(ReaderError::NotAvailableOffline)
                } else if let Some(client) = server_client {
                    let remote_id = srv.remote_id.as_deref().unwrap_or(&srv.id);
                    let ino = srv.ebook_file.as_ref().and_then(|ef| ef.ino.as_deref());
                    match client.fetch_ebook_bytes(remote_id, ino).await {
                        Ok(bytes) => {
                            if bytes.len() > MAX_EBOOK_BYTES {
                                Err(ReaderError::TooLarge {
                                    limit: MAX_EBOOK_BYTES,
                                })
                            } else {
                                #[cfg(not(target_arch = "wasm32"))]
                                crate::reader::cache::write_cached_ebook(&srv.id, &rev, &bytes);
                                Ok(bytes)
                            }
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            if msg.contains("rejected") || msg.contains("expired") {
                                Err(ReaderError::PermissionDenied)
                            } else {
                                Err(ReaderError::Io(msg))
                            }
                        }
                    }
                } else {
                    Err(ReaderError::SignInRequired)
                }
            } else {
                Err(ReaderError::Io(crate::t!("reader.err_no_ebook").into()))
            };

            let (eff_location, eff_progress, eff_finished) = match remote_state {
                Some((loc, prog, fin, _)) if loc.is_some() || prog > 0.0 => (loc, prog, Some(fin)),
                _ => (saved_location, saved_progress, None),
            };

            enum OpenedPayload {
                Epub {
                    doc: Arc<EpubDocument>,
                    chapter: EpubChapter,
                    spine_index: usize,
                    block_index: usize,
                },
                Pdf {
                    doc: Arc<PdfDocument>,
                    page_index: usize,
                },
                Comic {
                    doc: Arc<ComicDocument>,
                    page_index: usize,
                },
            }

            let parsed: Result<OpenedPayload, ReaderError> =
                loaded_bytes.and_then(|bytes| match format {
                    EbookFormat::Epub => {
                        let doc = Arc::new(EpubDocument::open(Arc::from(bytes))?);
                        let (mut spine_index, mut block_index) = eff_location
                            .as_deref()
                            .and_then(parse_epub_cfi)
                            .unwrap_or_else(|| {
                                if eff_progress > 0.0 && doc.spine_len() > 0 {
                                    let idx = ((eff_progress.clamp(0.0, 1.0)
                                        * doc.spine_len() as f64)
                                        .floor()
                                        as usize)
                                        .min(doc.spine_len() - 1);
                                    (idx, 0)
                                } else {
                                    (0, 0)
                                }
                            });
                        if spine_index >= doc.spine_len() {
                            spine_index = 0;
                            block_index = 0;
                        }
                        let chapter = doc.load_chapter(spine_index)?;
                        if !chapter.blocks.is_empty() {
                            block_index = block_index.min(chapter.blocks.len() - 1);
                        } else {
                            block_index = 0;
                        }
                        Ok(OpenedPayload::Epub {
                            doc,
                            chapter,
                            spine_index,
                            block_index,
                        })
                    }
                    EbookFormat::Pdf => {
                        let doc = Arc::new(PdfDocument::open(bytes)?);
                        let page_index = resolve_page_index(
                            eff_location.as_deref(),
                            eff_progress,
                            doc.page_count(),
                        );
                        Ok(OpenedPayload::Pdf { doc, page_index })
                    }
                    EbookFormat::Cbz => {
                        let doc = Arc::new(ComicDocument::open(ComicKind::Cbz, Arc::from(bytes))?);
                        let page_index = resolve_page_index(
                            eff_location.as_deref(),
                            eff_progress,
                            doc.page_count(),
                        );
                        Ok(OpenedPayload::Comic { doc, page_index })
                    }
                    EbookFormat::Cbr => {
                        let doc = Arc::new(ComicDocument::open(ComicKind::Cbr, Arc::from(bytes))?);
                        let page_index = resolve_page_index(
                            eff_location.as_deref(),
                            eff_progress,
                            doc.page_count(),
                        );
                        Ok(OpenedPayload::Comic { doc, page_index })
                    }
                    EbookFormat::Unsupported(ext) => Err(ReaderError::UnsupportedFormat(ext)),
                });

            handle.update_if(move |state, _tx| {
                if state.reader.request_seq != seq || state.reader.book_id.as_deref() != Some(&id) {
                    return false;
                }
                match parsed {
                    Ok(OpenedPayload::Epub {
                        doc,
                        chapter,
                        spine_index,
                        block_index,
                    }) => {
                        state.reader.toc = doc.toc().to_vec();
                        state.reader.spine_index = spine_index;
                        state.reader.epub_block_index = block_index;
                        state.reader.doc = Some(ReaderDoc::Epub(doc));
                        state.install_epub_chapter(chapter);
                        state.reader.status = ReaderLoadStatus::Ready;
                        if let Some(fin) = eff_finished
                            && state.book(&id).is_some_and(|b| b.ebook_only)
                        {
                            state.apply_ebook_book_fields(
                                &id,
                                Some(format_epub_cfi(spine_index, block_index)),
                                eff_progress,
                                Some(fin),
                                false,
                            );
                        }
                    }
                    Ok(OpenedPayload::Pdf { doc, page_index }) => {
                        state.reader.total_pages = doc.page_count();
                        state.reader.page_index = page_index;
                        state.reader.toc = (0..doc.page_count())
                            .step_by(10)
                            .map(|p| TocEntry {
                                title: crate::tf!("reader.page_n", "page" => p + 1),
                                target: TocTarget::Page(p),
                                depth: 0,
                            })
                            .collect();
                        state.reader.doc = Some(ReaderDoc::Pdf(doc));
                        state.reader.status = ReaderLoadStatus::Ready;
                        state.ensure_page_with_prefetch(page_index);
                        if let Some(fin) = eff_finished
                            && state.book(&id).is_some_and(|b| b.ebook_only)
                        {
                            state.apply_ebook_book_fields(
                                &id,
                                Some((page_index + 1).to_string()),
                                eff_progress,
                                Some(fin),
                                false,
                            );
                        }
                    }
                    Ok(OpenedPayload::Comic { doc, page_index }) => {
                        state.reader.total_pages = doc.page_count();
                        state.reader.page_index = page_index;
                        state.reader.toc = Vec::new();
                        state.reader.doc = Some(ReaderDoc::Comic(doc));
                        state.reader.status = ReaderLoadStatus::Ready;
                        state.ensure_page_with_prefetch(page_index);
                        if let Some(fin) = eff_finished
                            && state.book(&id).is_some_and(|b| b.ebook_only)
                        {
                            state.apply_ebook_book_fields(
                                &id,
                                Some((page_index + 1).to_string()),
                                eff_progress,
                                Some(fin),
                                false,
                            );
                        }
                    }
                    Err(err) => {
                        state.reader.status = ReaderLoadStatus::Error(err);
                    }
                }
                true
            });
        });
    }

    pub(crate) fn install_epub_chapter(&mut self, chapter: EpubChapter) {
        self.reader.epub_inline_images.clear();
        for block in &chapter.blocks {
            if let EpubBlock::Image {
                archive_path,
                bytes,
                ..
            } = block
                && !self.reader.epub_inline_images.contains_key(archive_path)
            {
                let img = self
                    .images
                    .load_with_limits(bytes.clone(), READER_IMAGE_LIMITS);
                self.reader
                    .epub_inline_images
                    .insert(archive_path.clone(), img);
            }
        }
        self.reader.epub_chapter_loading = false;
        self.reader.current_chapter = Some(chapter);
    }

    pub fn open_epub_chapter(
        &mut self,
        spine_index: usize,
        block_index: usize,
        anchor: Option<String>,
        tx: &mut Tx,
    ) {
        let Some(ReaderDoc::Epub(doc)) = self.reader.doc.clone() else {
            return;
        };
        if spine_index >= doc.spine_len() {
            return;
        }
        if spine_index == self.reader.spine_index
            && let Some(ch) = &self.reader.current_chapter
        {
            let target_block = anchor
                .as_deref()
                .and_then(|a| ch.anchors.get(a).copied())
                .unwrap_or(block_index)
                .min(ch.blocks.len().saturating_sub(1));
            self.reader.epub_block_index = target_block;
            self.reader.panel = ReaderPanel::None;
            self.save_reader_progress_if_due(tx.clock(), true);
            return;
        }

        let seq = self.reader.request_seq;
        self.reader.spine_index = spine_index;
        self.reader.epub_block_index = block_index;
        self.reader.epub_chapter_loading = true;
        self.reader.panel = ReaderPanel::None;

        let Some(handle) = self.handle.clone() else {
            if let Ok(ch) = doc.load_chapter(spine_index) {
                let target_block = anchor
                    .as_deref()
                    .and_then(|a| ch.anchors.get(a).copied())
                    .unwrap_or(block_index)
                    .min(ch.blocks.len().saturating_sub(1));
                self.reader.epub_block_index = target_block;
                self.install_epub_chapter(ch);
                self.save_reader_progress_if_due(tx.clock(), true);
            }
            return;
        };

        background("reader-chapter", async move {
            let loaded = doc.load_chapter(spine_index);
            handle.update_if(move |state, tx| {
                if state.reader.request_seq != seq || state.reader.spine_index != spine_index {
                    return false;
                }
                match loaded {
                    Ok(ch) => {
                        let target_block = anchor
                            .as_deref()
                            .and_then(|a| ch.anchors.get(a).copied())
                            .unwrap_or(block_index)
                            .min(ch.blocks.len().saturating_sub(1));
                        state.reader.epub_block_index = target_block;
                        state.install_epub_chapter(ch);
                        state.save_reader_progress_if_due(tx.clock(), true);
                    }
                    Err(err) => {
                        state.reader.epub_chapter_loading = false;
                        state.toast(err.user_message(), tx);
                    }
                }
                true
            });
        });
    }

    pub fn next_epub_chapter(&mut self, tx: &mut Tx) {
        if let Some(ReaderDoc::Epub(doc)) = &self.reader.doc
            && self.reader.spine_index + 1 < doc.spine_len()
        {
            self.open_epub_chapter(self.reader.spine_index + 1, 0, None, tx);
        }
    }

    pub fn prev_epub_chapter(&mut self, tx: &mut Tx) {
        if self.reader.spine_index > 0 {
            self.open_epub_chapter(self.reader.spine_index - 1, 0, None, tx);
        }
    }

    pub fn set_epub_block(&mut self, block_index: usize, tx: &mut Tx) {
        let max_idx = self
            .reader
            .current_chapter
            .as_ref()
            .map_or(0, |c| c.blocks.len().saturating_sub(1));
        let clamped = block_index.min(max_idx);
        if self.reader.epub_block_index != clamped {
            self.reader.epub_block_index = clamped;
            self.save_reader_progress_if_due(tx.clock(), false);
        }
    }

    pub fn go_to_toc_target(&mut self, target: &TocTarget, tx: &mut Tx) {
        match target {
            TocTarget::Epub {
                spine_index,
                anchor,
            } => {
                self.open_epub_chapter(*spine_index, 0, anchor.clone(), tx);
            }
            TocTarget::Page(page) => {
                self.go_to_page(*page, tx);
            }
        }
    }

    pub fn go_to_page(&mut self, page_index: usize, tx: &mut Tx) {
        if self.reader.total_pages == 0 {
            return;
        }
        let clamped = page_index.min(self.reader.total_pages - 1);
        self.reader.page_index = clamped;
        self.reader.page_error = None;
        self.reader.panel = ReaderPanel::None;
        self.ensure_page_with_prefetch(clamped);
        self.save_reader_progress_if_due(tx.clock(), true);
    }

    pub fn next_page(&mut self, tx: &mut Tx) {
        if self.reader.page_index + 1 < self.reader.total_pages {
            self.go_to_page(self.reader.page_index + 1, tx);
        }
    }

    pub fn prev_page(&mut self, tx: &mut Tx) {
        if self.reader.page_index > 0 {
            self.go_to_page(self.reader.page_index - 1, tx);
        }
    }

    pub fn jump_to_page_input(&mut self, tx: &mut Tx) {
        let trimmed = self.reader.page_jump_input.text.trim();
        let Ok(one_based) = trimmed.parse::<usize>() else {
            self.toast(crate::t!("reader.invalid_page"), tx);
            return;
        };
        if one_based == 0 || one_based > self.reader.total_pages {
            self.toast(
                crate::tf!("reader.page_range_hint", "total" => self.reader.total_pages),
                tx,
            );
            return;
        }
        self.go_to_page(one_based - 1, tx);
    }

    pub fn reader_zoom_in(&mut self) {
        let next = (self.reader.zoom_scale + 0.25).min(2.5);
        self.set_reader_zoom(next);
    }

    pub fn reader_zoom_out(&mut self) {
        let next = (self.reader.zoom_scale - 0.25).max(0.75);
        self.set_reader_zoom(next);
    }

    pub fn reader_zoom_reset(&mut self) {
        self.set_reader_zoom(1.0);
    }

    fn set_reader_zoom(&mut self, zoom: f32) {
        let snapped = (zoom * 4.0).round() / 4.0;
        if (self.reader.zoom_scale - snapped).abs() < 0.01 {
            return;
        }
        self.reader.zoom_scale = snapped;
        let current = self.reader.page_index;
        self.ensure_page_with_prefetch(current);
    }

    fn ensure_page_with_prefetch(&mut self, page_index: usize) {
        self.ensure_page_loaded(page_index);
        if page_index + 1 < self.reader.total_pages {
            self.ensure_page_loaded(page_index + 1);
        }
        if page_index > 0 {
            self.ensure_page_loaded(page_index - 1);
        }
    }

    fn ensure_page_loaded(&mut self, page_index: usize) {
        if page_index >= self.reader.total_pages {
            return;
        }
        let scale_key = self.reader.scale_key();
        if self
            .reader
            .page_cache
            .iter()
            .any(|p| p.page_index == page_index && p.scale_key == scale_key)
            || self
                .reader
                .pages_inflight
                .contains(&(page_index, scale_key))
        {
            return;
        }
        let Some(doc) = self.reader.doc.clone() else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let seq = self.reader.request_seq;
        self.reader.pages_inflight.insert((page_index, scale_key));
        let requested_scale = scale_key as f32 / 100.0;

        enum PagePayload {
            Pdf(u32, u32, Vec<u8>),
            Comic(Arc<[u8]>),
        }

        background("reader-page", async move {
            let rendered: Result<PagePayload, ReaderError> = match doc {
                ReaderDoc::Pdf(pdf) => pdf
                    .render_page_rgba(page_index, requested_scale)
                    .map(|(w, h, rgba)| PagePayload::Pdf(w, h, rgba)),
                ReaderDoc::Comic(comic) => comic
                    .read_page_bytes(page_index)
                    .map(|bytes| PagePayload::Comic(Arc::from(bytes))),
                ReaderDoc::Epub(_) => return,
            };

            handle.update_if(move |state, _| {
                if state.reader.request_seq != seq {
                    return false;
                }
                state.reader.pages_inflight.remove(&(page_index, scale_key));
                match rendered {
                    Ok(PagePayload::Pdf(w, h, rgba)) => {
                        let byte_len = rgba.len();
                        let pixels = Pixels::from_rgba(w, h, rgba);
                        state.reader.insert_cached_page(
                            page_index,
                            scale_key,
                            CachedPageImage::Raster {
                                pixels,
                                size: [w, h],
                                bytes: byte_len,
                            },
                        );
                        if state.reader.page_index == page_index {
                            state.reader.page_error = None;
                        }
                    }
                    Ok(PagePayload::Comic(bytes)) => {
                        let img = state.images.load_with_limits(bytes, READER_IMAGE_LIMITS);
                        state.reader.insert_cached_page(
                            page_index,
                            scale_key,
                            CachedPageImage::Decoded(img),
                        );
                        if state.reader.page_index == page_index {
                            state.reader.page_error = None;
                        }
                    }
                    Err(err) => {
                        if state.reader.page_index == page_index {
                            state.reader.page_error = Some(err.user_message());
                        }
                    }
                }
                true
            });
        });
    }

    pub fn save_reader_progress_if_due(&mut self, now: f64, force: bool) {
        let Some(book_id) = self.reader.book_id.clone() else {
            return;
        };
        if !matches!(self.reader.status, ReaderLoadStatus::Ready) {
            return;
        }
        let (location, progress) = self.reader.current_location_and_progress();
        if location.is_none() {
            return;
        }
        let unchanged = location == self.reader.last_saved_location
            && (progress - self.reader.last_saved_progress).abs() < 0.001;
        if unchanged {
            return;
        }
        if !force && now.is_finite() && now - self.reader.last_saved_at < 10.0 {
            return;
        }
        if now.is_finite() {
            self.reader.last_saved_at = now;
        }
        self.reader.last_saved_location.clone_from(&location);
        self.reader.last_saved_progress = progress;

        let finished_override = if self.book(&book_id).is_some_and(|b| {
            b.ebook_only && b.ebook_format_parsed().is_some_and(|f| f.is_paginated())
        }) && self.reader.total_pages > 1
            && self.reader.page_index + 1 >= self.reader.total_pages
        {
            Some(true)
        } else {
            None
        };
        self.record_ebook_progress(&book_id, location, progress, finished_override);
    }

    pub fn reader_on_key(&mut self, event: &hobel::KeyEvent, tx: &mut Tx) -> bool {
        if !matches!(self.nav.active_stack().current(), Route::Reader(_)) {
            return false;
        }
        let mods = event.mods;
        if mods.shift || mods.ctrl || mods.alt || mods.cmd || mods.logo {
            return false;
        }
        if self.reader.panel != ReaderPanel::None {
            if matches!(event.key, hobel::Key::Escape) {
                self.reader.panel = ReaderPanel::None;
                return true;
            }
            return false;
        }
        match &event.key {
            hobel::Key::Left | hobel::Key::PageUp => {
                if self
                    .reader
                    .format
                    .as_ref()
                    .is_some_and(EbookFormat::is_paginated)
                {
                    self.prev_page(tx);
                } else {
                    self.prev_epub_chapter(tx);
                }
                true
            }
            hobel::Key::Right | hobel::Key::PageDown => {
                if self
                    .reader
                    .format
                    .as_ref()
                    .is_some_and(EbookFormat::is_paginated)
                {
                    self.next_page(tx);
                } else {
                    self.next_epub_chapter(tx);
                }
                true
            }
            hobel::Key::Text(t) if t == " " => {
                if self
                    .reader
                    .format
                    .as_ref()
                    .is_some_and(EbookFormat::is_paginated)
                {
                    self.next_page(tx);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}
