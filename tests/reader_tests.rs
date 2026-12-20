use std::io::{Cursor, Write};
use std::sync::Arc;

use hobel::test::TestApp;
use hobel::{App, Key};
use open_audible::model::{Book, EbookFile, Route};
use open_audible::reader::ReaderTheme;
use open_audible::reader::comic::{ComicDocument, ComicKind};
use open_audible::reader::epub::EpubDocument;
use open_audible::sources::{SourceKind, server_credential_key};
use open_audible::state::{ReaderDoc, ReaderLoadStatus, ReaderPanel};
use open_audible::{State, spec};
use zip::write::SimpleFileOptions;

fn sample_epub_bytes() -> Arc<[u8]> {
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
                <dc:title>Signal Tower</dc:title>
                <dc:creator>Mira Voss</dc:creator>
              </metadata>
              <manifest>
                <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
                <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
                <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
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
            <body><nav epub:type="toc"><ol>
              <li><a href="ch1.xhtml">Chapter One</a></li>
              <li><a href="ch2.xhtml">Chapter Two</a></li>
            </ol></nav></body></html>"#,
        )
        .unwrap();
        w.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        w.write_all(b"<html><body><h1>Chapter One</h1><p>Opening paragraph.</p></body></html>")
            .unwrap();
        w.start_file("OEBPS/ch2.xhtml", opts).unwrap();
        w.write_all(b"<html><body><h1>Chapter Two</h1><p>Second paragraph.</p></body></html>")
            .unwrap();
        w.finish().unwrap();
    }
    Arc::from(buf)
}

fn sample_cbz_bytes() -> Arc<[u8]> {
    let mut buf = Vec::new();
    {
        let mut w = zip::ZipWriter::new(Cursor::new(&mut buf));
        let opts = SimpleFileOptions::default();
        // Tiny 1x1 valid PNG.
        let png: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, b'I', b'D', b'A', b'T', 0x08,
            0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d,
            0xb0, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
        ];
        w.start_file("001.png", opts).unwrap();
        w.write_all(png).unwrap();
        w.start_file("002.png", opts).unwrap();
        w.write_all(png).unwrap();
        w.start_file("003.png", opts).unwrap();
        w.write_all(png).unwrap();
        w.finish().unwrap();
    }
    Arc::from(buf)
}

fn base_book(id: &str, title: &str, ebook_only: bool, fmt: &str) -> Book {
    let mut book = open_audible::model::demo_books().remove(0);
    book.id = id.into();
    book.source_id = "local-test".into();
    book.source_name = "Local".into();
    book.source_kind = SourceKind::Local;
    book.title = title.into();
    book.ebook_only = ebook_only;
    if ebook_only {
        book.duration = 0.0;
        book.chapters.clear();
        book.chapter_count = 0;
    }
    book.ebook_format = Some(fmt.into());
    book.ebook_file = Some(EbookFile {
        ino: None,
        format: fmt.into(),
        filename: format!("{id}.{fmt}"),
        size: 1024,
    });
    book
}

#[test]
fn detail_shows_read_for_ebook_only_both_for_companion_and_annotates_unsupported() {
    let ebook_only = base_book("eb-1", "Ebook Only Title", true, "epub");
    let companion = base_book("comp-1", "Companion Title", false, "epub");
    let unsupported = base_book("unsup-1", "Kindle Title", true, "mobi");
    let books = Arc::new(vec![ebook_only, companion, unsupported]);

    let mut s1 = State::default();
    s1.scene("home");
    s1.books = books.clone();
    s1.open_route(Route::BookDetail("eb-1".into()));
    let mut app1 = TestApp::phone(s1, spec().view);
    app1.settle();
    app1.key("detail-read");
    assert!(app1.find_key("detail-play").is_none());
    assert!(app1.find_key("detail-download").is_none());

    let mut s2 = State::default();
    s2.scene("home");
    s2.books = books.clone();
    s2.open_route(Route::BookDetail("comp-1".into()));
    let mut app2 = TestApp::phone(s2, spec().view);
    app2.settle();
    app2.key("detail-play");
    app2.key("detail-read");

    let mut s3 = State::default();
    s3.scene("home");
    s3.books = books;
    s3.open_route(Route::BookDetail("unsup-1".into()));
    let mut app3 = TestApp::phone(s3, spec().view);
    app3.settle();
    assert!(app3.find_key("detail-read").is_none());
    assert!(app3.find_key("detail-play").is_none());
    assert!(app3.find_text("Unsupported format").is_some());
}

#[test]
fn reader_epub_navigates_toc_appearance_chapters_and_persists_progress() {
    let mut state = State::default();
    state.scene("home");
    let mut book = base_book("eb-epub", "Signal Tower", true, "epub");
    book.ebook_location = None;
    book.ebook_progress = 0.0;
    state.books = Arc::new(vec![book]);

    let doc = Arc::new(EpubDocument::open(sample_epub_bytes()).unwrap());
    let ch0 = doc.load_chapter(0).unwrap();
    state.reader.book_id = Some("eb-epub".into());
    state.reader.format = Some(open_audible::reader::EbookFormat::Epub);
    state.reader.toc = doc.toc().to_vec();
    state.reader.spine_index = 0;
    state.reader.epub_block_index = 0;
    state.reader.doc = Some(ReaderDoc::Epub(doc));
    state.reader.current_chapter = Some(ch0);
    state.reader.status = ReaderLoadStatus::Ready;
    state.open_route(Route::Reader("eb-epub".into()));

    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    app.key("reader-epub-body");
    assert!(app.find_text("Opening paragraph.").is_some());

    // Open appearance panel and change theme + font scale.
    app.tap_key("reader-appearance");
    app.settle();
    app.tap_key("reader-theme-2");
    app.tap_key("reader-font-inc");
    app.settle();
    assert_eq!(app.state().reader_prefs.theme, ReaderTheme::Sepia);
    assert!(app.state().reader_prefs.font_scale > 1.0);
    app.tap_key("reader-panel-close");
    app.settle();

    // Open TOC and jump to Chapter Two.
    app.tap_key("reader-toc");
    app.settle();
    app.tap_key("reader-toc-1");
    app.settle();
    assert_eq!(app.state().reader.spine_index, 1);
    assert!(app.find_text("Second paragraph.").is_some());
    let saved = app.state().book("eb-epub").unwrap();
    assert_eq!(
        saved.ebook_location.as_deref(),
        Some("epubcfi(/6/4!/4/2/1:0)")
    );
    assert!(saved.ebook_progress > 0.0);

    // Close reader via back button.
    app.tap_key("reader-back");
    app.settle();
    assert!(!matches!(
        app.state().nav.active_stack().current(),
        Route::Reader(_)
    ));
}

#[test]
fn reader_comic_navigates_pages_and_jump_panel_and_keyboard() {
    let mut state = State::default();
    state.scene("home");
    let book = base_book("eb-cbz", "Issue One", true, "cbz");
    state.books = Arc::new(vec![book]);

    let doc = Arc::new(ComicDocument::open(ComicKind::Cbz, sample_cbz_bytes()).unwrap());
    state.reader.book_id = Some("eb-cbz".into());
    state.reader.format = Some(open_audible::reader::EbookFormat::Cbz);
    state.reader.total_pages = doc.page_count();
    state.reader.page_index = 0;
    state.reader.doc = Some(ReaderDoc::Comic(doc));
    state.reader.status = ReaderLoadStatus::Ready;
    state.open_route(Route::Reader("eb-cbz".into()));

    let mut app = TestApp::from_app(App::new(spec()).init(move || state));
    app.settle();
    app.key("reader-page-body");

    // Next page button.
    app.tap_key("reader-next-page");
    app.settle();
    assert_eq!(app.state().reader.page_index, 1);
    assert_eq!(
        app.state()
            .book("eb-cbz")
            .unwrap()
            .ebook_location
            .as_deref(),
        Some("2")
    );

    // Keyboard right arrow advances to page 3 (index 2).
    app.press_key(Key::Right);
    app.settle();
    assert_eq!(app.state().reader.page_index, 2);
    let b = app.state().book("eb-cbz").unwrap();
    assert_eq!(b.ebook_location.as_deref(), Some("3"));
    assert_eq!(b.ebook_progress, 1.0);
    assert!(b.finished);

    // Open Go-to-page panel and jump back to page 1.
    app.tap_key("reader-goto");
    app.settle();
    assert_eq!(app.state().reader.panel, ReaderPanel::GoToPage);
    app.state_mut().reader.page_jump_input.text = "1".into();
    app.tap_key("reader-goto-submit");
    app.settle();
    assert_eq!(app.state().reader.page_index, 0);
    assert_eq!(app.state().reader.panel, ReaderPanel::None);
    let _ = server_credential_key("unused");
}
