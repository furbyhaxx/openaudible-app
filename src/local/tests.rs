use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hobel::{FileHandle, FolderHandle};

use super::{
    mp4_chapters, probe, probe_book_on_demand, read_cover_bytes, scan_directory,
    scan_directory_progressive, scan_folder_handle, GroupingMode, LocalSourceConfig, ScanProgress,
    ScannedBook,
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "oa-local-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(error) => panic!("could not make fixture: {error}"),
            }
        }
    }

    fn put(&self, name: &str, data: impl AsRef<[u8]>) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    fn scan(&self, grouping: GroupingMode) -> Vec<ScannedBook> {
        scan(&self.0, grouping)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn scan(path: &Path, grouping: GroupingMode) -> Vec<ScannedBook> {
    scan_directory(&LocalSourceConfig {
        id: "test".into(),
        name: "Test Library".into(),
        path: path.to_str().unwrap().into(),
        grouping,
        enabled: true,
    })
    .unwrap()
}

fn titled<'a>(books: &'a [ScannedBook], title: &str) -> &'a ScannedBook {
    books
        .iter()
        .find(|book| book.title == title)
        .unwrap_or_else(|| {
            panic!(
                "no {title:?} among {:?}",
                books.iter().map(|book| &book.title).collect::<Vec<_>>()
            )
        })
}

#[test]
fn loose_books_skip_hidden_entries_and_keep_stable_ids() {
    let root = Fixture::new();
    root.put("Book.m4b", []);
    for path in [
        ".narrators/Noise.mp3",
        ".metadata-backups/Lost.opus",
        ".leecherr-trash/Trash.M4B",
        ".Hidden.wav",
        "NotAudio.txt",
    ] {
        root.put(path, []);
    }
    let books = root.scan(GroupingMode::Auto);
    assert_eq!(books.len(), 1);
    assert_eq!(books[0].title, "Book");
    assert_eq!(books[0].source_id, "test");
    assert_eq!(books[0].author, "");
    assert_eq!(
        books[0].tracks[0].file_handle().path(),
        Some(root.0.join("Book.m4b").as_path())
    );
    let moved = Fixture::new();
    moved.put("Book.m4b", []);
    assert_eq!(books[0].id, moved.scan(GroupingMode::Auto)[0].id);
    let via_handle = scan_folder_handle(
        "other",
        &FolderHandle::from_path(&root.0),
        GroupingMode::Auto,
    )
    .unwrap();
    assert_eq!(via_handle[0].title, books[0].title);
    assert_ne!(via_handle[0].id, books[0].id);
}

#[test]
fn distinct_episodes_keep_series_number_suffixes_and_specials() {
    let root = Fixture::new();
    for name in [
        "001-First.m4b",
        "002-Second.M4B",
        "000-Special.m4b",
        "099a - Bonus.opus",
        "Folge 98.mp3",
    ] {
        root.put(&format!("Series/{name}"), []);
    }
    let books = root.scan(GroupingMode::Auto);
    assert_eq!(books.len(), 5);
    for (title, series) in [
        ("First", "Series #1"),
        ("Second", "Series #2"),
        ("Special", "Series"),
        ("Bonus", "Series #99a"),
        ("Folge 98", "Series #98"),
    ] {
        assert_eq!(titled(&books, title).series, series);
    }
    let worded = Fixture::new();
    worded.put("Series/Folge 1.mp3", []);
    worded.put("Series/Folge 2.mp3", []);
    assert_eq!(worded.scan(GroupingMode::Auto).len(), 2);
}

#[test]
fn exact_stem_sibling_metadata_and_cover_are_used() {
    let root = Fixture::new();
    root.put("Writer/Series/01 - Book.m4b", []);
    root.put("Writer/Series/01 - Book/metadata.json", r#"{
        "title":"JSON title", "subtitle":"Subtitle", "release_date":"2021-02-03",
        "summary":"<p>One &amp; two</p><p>Three</p>", "runtime_minutes":2,
        "audnexus":{"genres":[{"name":"Fantasy"}],"seriesPrimary":{"name":"Other series","position":4}},
        "chapters":[{"title":"Opening","startOffsetMs":0},{"title":"Ending","start":60,"end":120}]
    }"#);
    root.put("Writer/Series/01 - Book/audiobook.nfo", "<audiobook><title>NFO title</title><narrator>One</narrator><narrator>Two</narrator><year>1999</year></audiobook>");
    root.put("Writer/Series/01 - Book/CoVeR.JPG", b"preferred");
    root.put("Writer/Series/01 - Book/cover.jpeg", b"alternate");
    root.put("Writer/Series/folder.png", b"folder");
    root.put(
        "Writer/Series/series.nfo",
        "<series><title>NFO series</title></series>",
    );
    root.put(
        "Writer/author.nfo",
        "<author><name>NFO writer</name></author>",
    );
    let books = root.scan(GroupingMode::Auto);
    assert_eq!(books.len(), 1);
    let book = &books[0];
    assert_eq!(
        (
            &*book.title,
            book.subtitle(),
            &*book.author,
            &*book.narrator
        ),
        ("JSON title", Some("Subtitle"), "NFO writer", "One, Two")
    );
    assert_eq!(
        (&*book.series, &*book.year, &*book.description),
        ("Other series #4", "2021", "One & two Three")
    );
    assert_eq!(book.genres, ["Fantasy"]);
    assert_eq!(
        (book.duration, book.chapters[0].end, book.chapters[1].start),
        (120.0, 60.0, 60.0)
    );
    assert_eq!(book.chapters[1].title, "Ending");
    assert!(book.cover_path.as_ref().unwrap().ends_with("CoVeR.JPG"));
    assert_eq!(
        read_cover_bytes(book).as_deref(),
        Some(b"preferred".as_slice())
    );
}

#[test]
fn owned_absync_folders_and_series_ancestors_and_localized_sidecars() {
    let root = Fixture::new();
    root.put("Writer/Collection/01 - Volume/Recording.m4b", []);
    root.put("Writer/Collection/01 - Volume/audiobook.de.nfo", "<audiobook><author>Writer One</author><author>Writer Two</author><genre>Story</genre><genre>Drama</genre><plot>&lt;i&gt;The story&lt;/i&gt;</plot></audiobook>");
    root.put(
        "Writer/Collection/series.nfo",
        "<series><name>Series from NFO</name></series>",
    );
    root.put("Writer/Collection/02 - Next/Next.m4b", []);
    root.put("Known Series/Third/Third.m4b", []);
    root.put(
        "Known Series/series.nfo",
        "<series><title>Declared series</title></series>",
    );
    root.put("Writer/Plain/Plain.m4b", []);
    root.put("Writer/Plain/metadata.json", b"not JSON");
    root.put("Writer/Plain/metadata.en.json", r#"{"media":{"metadata":{"title":"Localized", "authors":[{"name":"JSON writer"}],"series":[{"name":"Other","position":"2.5"}],"publishedYear":2018}}}"#);
    root.put("Writer/Owned/Audio.m4b", []);
    let books = root.scan(GroupingMode::Auto);
    assert_eq!(books.len(), 5);
    let owned = titled(&books, "Owned");
    assert_eq!((&*owned.author, &*owned.series), ("Writer", ""));
    let volume = titled(&books, "Volume");
    assert_eq!(
        (&*volume.author, &*volume.series, &*volume.description),
        ("Writer One, Writer Two", "Series from NFO #1", "The story")
    );
    assert_eq!(volume.genres, ["Story", "Drama"]);
    let next = titled(&books, "Next");
    assert_eq!(
        (&*next.author, &*next.series),
        ("Writer", "Series from NFO #2")
    );
    let third = titled(&books, "Third");
    assert_eq!((&*third.series, &*third.author), ("Declared series", ""));
    let localized = titled(&books, "Localized");
    assert_eq!(
        (&*localized.author, &*localized.series, &*localized.year),
        ("JSON writer", "Other #2.5", "2018")
    );
}

#[test]
fn multipart_and_disc_books_order_tracks_and_generate_chapters() {
    let root = Fixture::new();
    root.put("Writer/Parts/02.mp3", mp3(70, &[]));
    root.put("Writer/Parts/01.mp3", mp3(40, &[]));
    root.put("Writer/Discs/CD2/01.mp3", mp3(50, &[]));
    root.put("Writer/Discs/CD 01/02.mp3", mp3(60, &[]));
    root.put("Writer/Discs/CD 01/01.mp3", mp3(80, &[]));
    root.put("Writer/Discs/notes/readme.txt", []);
    root.put("Writer/Container/audio/02.mp3", mp3(30, &[]));
    root.put("Writer/Container/audio/01.mp3", mp3(90, &[]));
    let books = root.scan(GroupingMode::Auto);
    assert_eq!(books.len(), 3);
    for (title, paths) in [
        ("Parts", &["Parts/01.mp3", "Parts/02.mp3"][..]),
        (
            "Discs",
            &[
                "Discs/CD 01/01.mp3",
                "Discs/CD 01/02.mp3",
                "Discs/CD2/01.mp3",
            ],
        ),
        (
            "Container",
            &["Container/audio/01.mp3", "Container/audio/02.mp3"],
        ),
    ] {
        let book = titled(&books, title);
        assert_eq!(book.author, "Writer");
        assert_eq!(book.tracks.len(), paths.len());
        assert_eq!(book.chapters.len(), paths.len());
        let mut offset = 0.0;
        for ((track, chapter), path) in book.tracks.iter().zip(&book.chapters).zip(paths) {
            assert!(Path::new(&track.path).ends_with(path));
            assert!(track.duration > 0.0);
            assert_eq!(track.start_offset, offset);
            assert_eq!(chapter.start, offset);
            offset += track.duration;
            assert_eq!(chapter.end, offset);
        }
        assert_eq!(book.duration, offset);
    }
}

#[test]
fn shared_title_and_worded_parts_and_book_sidecars_group() {
    let root = Fixture::new();
    for (dir, names) in [
        ("Prefix", ["02 - Shared.mp3", "10 - Shared.mp3"]),
        ("Suffix", ["Shared - 02.mp3", "Shared - 10.mp3"]),
        ("Brackets", ["Shared (02).mp3", "Shared (10).mp3"]),
        ("Parts", ["Teil 02.mp3", "Kapitel 10.mp3"]),
        ("DiscTrack", ["1-02 - Different.mp3", "2_10 - Others.mp3"]),
        ("Sidecar", ["01 - Different.mp3", "02 - Others.mp3"]),
    ] {
        for name in names {
            root.put(&format!("Writer/{dir}/{name}"), []);
        }
    }
    root.put(
        "Writer/Sidecar/audiobook.fr.nfo",
        "<audiobook><title>Explicit book</title></audiobook>",
    );
    let books = root.scan(GroupingMode::Auto);
    assert_eq!(books.len(), 6);
    for book in books {
        assert_eq!(book.tracks.len(), 2, "{}", book.title);
    }
}

#[test]
fn grouping_overrides_auto_but_root_files_stay_loose() {
    let root = Fixture::new();
    root.put("Book.m4b", []);
    root.put("Series/001 - First.m4b", []);
    root.put("Series/002 - Second.m4b", []);
    root.put("Author/Parts/01.mp3", []);
    root.put("Author/Parts/02.mp3", []);
    assert_eq!(root.scan(GroupingMode::Auto).len(), 4);
    assert_eq!(root.scan(GroupingMode::PerFile).len(), 5);
    let per_directory = root.scan(GroupingMode::PerDirectory);
    assert_eq!(per_directory.len(), 3);
    assert_eq!(titled(&per_directory, "Book").tracks.len(), 1);
    assert_eq!(titled(&per_directory, "Series").tracks.len(), 2);
}

#[test]
fn audio_tags_and_embedded_cover_are_read_with_sidecar_precedence() {
    let root = Fixture::new();
    let mut apic = b"\0image/jpeg\0\x03\0".to_vec();
    let cover = b"\xff\xd8\xff\xd9";
    apic.extend(cover);
    let audio = mp3(
        80,
        &[
            (b"TIT2", b"\0Tagged track"),
            (b"TALB", b"\0Tagged album"),
            (b"TPE1", b"\0Tagged artist"),
            (b"TPE2", b"\0Tagged album artist"),
            (b"TXXX", b"\0narrator\0Named reader"),
            (b"TXXX", b"\0series\0Tagged series"),
            (b"TXXX", b"\0series-part\03"),
            (b"TCON", b"\0Science Fiction"),
            (b"TYER", b"\01984"),
            (b"APIC", &apic),
        ],
    );
    root.put("Path author/Volume/Volume.mp3", &audio);
    root.put(
        "Path author/Volume/audiobook.nfo",
        "<audiobook><title>Sidecar title</title></audiobook>",
    );
    root.put(
        "Path author/author.nfo",
        "<author><name>Fallback author</name></author>",
    );
    let books = root.scan(GroupingMode::Auto);
    let book = titled(&books, "Sidecar title");
    assert_eq!(
        (&*book.author, &*book.narrator, &*book.series, &*book.year),
        (
            "Tagged album artist",
            "Named reader",
            "Tagged series #3",
            "1984"
        )
    );
    assert_eq!(book.genres, ["Science Fiction"]);
    assert_eq!(book.tracks[0].title, "Tagged track");
    assert!(book.duration > 0.0 && book.has_embedded_cover);
    assert_eq!(read_cover_bytes(book).as_deref(), Some(cover.as_slice()));

    let provider = FileHandle::from_bytes("Provider.mp3", audio);
    assert!(probe::track(&provider).metadata.duration > 0.0);
    assert_eq!(
        probe::embedded_cover(&provider).as_deref(),
        Some(cover.as_slice())
    );
}

fn mp3(frames: usize, tags: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    if !tags.is_empty() {
        let mut body = Vec::new();
        for (name, value) in tags {
            body.extend_from_slice(*name);
            body.extend_from_slice(&(value.len() as u32).to_be_bytes());
            body.extend_from_slice(&[0, 0]);
            body.extend_from_slice(value);
        }
        bytes.extend_from_slice(b"ID3\x03\0\0");
        bytes.extend([21, 14, 7, 0].map(|shift| ((body.len() >> shift) & 127) as u8));
        bytes.extend(body);
    }
    let mut frame = [0; 417];
    frame[..4].copy_from_slice(b"\xff\xfb\x90\0");
    for _ in 0..frames {
        bytes.extend(frame);
    }
    bytes
}

#[test]
fn wma_asf_header_supplies_duration_tags_and_cover() {
    fn object(guid: [u8; 16], payload: &[u8]) -> Vec<u8> {
        [
            guid.as_slice(),
            &(24 + payload.len() as u64).to_le_bytes(),
            payload,
        ]
        .concat()
    }
    fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    }
    fn descriptor(name: &str, kind: u16, value: &[u8]) -> Vec<u8> {
        let name = wide(name);
        [
            &(name.len() as u16).to_le_bytes(),
            name.as_slice(),
            &kind.to_le_bytes(),
            &(value.len() as u16).to_le_bytes(),
            value,
        ]
        .concat()
    }
    let mut properties = [0; 80];
    properties[40..48].copy_from_slice(&45_000_000_u64.to_le_bytes());
    properties[56..64].copy_from_slice(&500_u64.to_le_bytes());
    let title = wide("Windows title");
    let author = wide("Fallback author");
    let description = wide("<p>A story</p>");
    let lengths = [
        title.len() as u16,
        author.len() as u16,
        0,
        description.len() as u16,
        0,
    ];
    let content: Vec<_> = lengths
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .chain(title)
        .chain(author)
        .chain(description)
        .collect();
    let jpeg = b"\xff\xd8\xff\xd9";
    let picture = [
        &[3],
        4_u32.to_le_bytes().as_slice(),
        &wide("image/jpeg"),
        &wide(""),
        jpeg,
    ]
    .concat();
    let extended = [
        4_u16.to_le_bytes().to_vec(),
        descriptor("WM/AlbumArtist", 0, &wide("Windows author")),
        descriptor("WM/Composer", 0, &wide("Windows reader")),
        descriptor("WM/TrackNumber", 3, &1_u32.to_le_bytes()),
        descriptor("WM/Picture", 1, &picture),
    ]
    .concat();
    let payload = [
        vec![3, 0, 0, 0, 1, 2],
        object(
            *b"\xa1\xdc\xab\x8c\x47\xa9\xcf\x11\x8e\xe4\x00\xc0\x0c\x20\x53\x65",
            &properties,
        ),
        object(
            *b"\x33\x26\xb2\x75\x8e\x66\xcf\x11\xa6\xd9\x00\xaa\x00\x62\xce\x6c",
            &content,
        ),
        object(
            *b"\x40\xa4\xd0\xd2\x07\xe3\xd2\x11\x97\xf0\x00\xa0\xc9\x5e\xa8\x50",
            &extended,
        ),
    ]
    .concat();
    let wma = object(
        *b"\x30\x26\xb2\x75\x8e\x66\xcf\x11\xa6\xd9\x00\xaa\x00\x62\xce\x6c",
        &payload,
    );
    let root = Fixture::new();
    root.put("local.WMA", wma);
    let books = root.scan(GroupingMode::Auto);
    let book = titled(&books, "Windows title");
    assert_eq!(
        (
            &*book.author,
            &*book.narrator,
            &*book.description,
            book.duration
        ),
        ("Windows author", "Windows reader", "A story", 4.0)
    );
    assert_eq!(read_cover_bytes(book).as_deref(), Some(jpeg.as_slice()));
}

#[test]
fn chapter_atoms_work_independently_and_reject_truncated_input() {
    let mut nero = words(&[0x0100_0000, 0]);
    nero.push(2);
    for (time, title) in [(0_u64, "One"), (15_000_000, "Two")] {
        nero.extend(time.to_be_bytes());
        nero.push(title.len() as u8);
        nero.extend(title.as_bytes());
    }
    let movie = atom(b"moov", atom(b"udta", atom(b"chpl", nero)));
    let info = mp4_chapters::read(&mut Cursor::new(&movie), Some(movie.len() as u64));
    assert_eq!(info.chapters.len(), 2);
    assert_eq!(
        (info.chapters[1].start, info.chapters[1].title.as_str()),
        (1.5, "Two")
    );

    for wide in [false, true] {
        let bytes = qt_chapters(wide);
        let info = mp4_chapters::read(&mut Cursor::new(&bytes), Some(bytes.len() as u64));
        assert_eq!(
            info.chapters
                .iter()
                .map(|c| (c.start, c.end, c.title.as_str()))
                .collect::<Vec<_>>(),
            [(0.0, 2.5, "First"), (2.5, 5.0, "É")]
        );
        let truncated = mp4_chapters::read(&mut Cursor::new(&bytes[..20]), Some(20));
        assert!(truncated.chapters.is_empty());
    }
}

fn qt_chapters(wide: bool) -> Vec<u8> {
    let sample1 = b"\0\x05First";
    let sample2 = b"\0\x04\xfe\xff\0\xc9";
    let data = atom(b"mdat", [sample1.as_slice(), sample2.as_slice()].concat());
    let words64 = if wide {
        words(&[0, 2, 0, 8, 0, 8 + sample1.len() as u32])
    } else {
        words(&[0, 2, 8, 8 + sample1.len() as u32])
    };
    let table = atom(
        b"stbl",
        [
            atom(b"stts", words(&[0, 1, 2, 2500])),
            atom(b"stsc", words(&[0, 1, 1, 1, 1])),
            atom(
                b"stsz",
                words(&[0, 0, 2, sample1.len() as u32, sample2.len() as u32]),
            ),
            atom(if wide { b"co64" } else { b"stco" }, words64),
        ]
        .concat(),
    );
    let media = atom(
        b"mdia",
        [
            atom(b"mdhd", words(&[0, 0, 0, 1000, 5000])),
            atom(b"minf", table),
        ]
        .concat(),
    );
    let audio = atom(b"trak", atom(b"tref", atom(b"chap", words(&[2]))));
    let text = atom(
        b"trak",
        [atom(b"tkhd", words(&[0, 0, 0, 2])), media].concat(),
    );
    [data, atom(b"moov", [audio, text].concat())].concat()
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|word| word.to_be_bytes()).collect()
}

fn atom(kind: &[u8; 4], payload: Vec<u8>) -> Vec<u8> {
    let mut bytes = words(&[8 + payload.len() as u32]);
    bytes.extend(kind);
    bytes.extend(payload);
    bytes
}

fn wav_pcm(seconds: f64, sample_rate: u32) -> Vec<u8> {
    let samples = (f64::from(sample_rate) * seconds).round() as u32;
    let data_bytes = samples * 2;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    out.resize(44 + data_bytes as usize, 0);
    out
}

#[test]
fn progressive_scan_indexes_fast_then_enriches_with_progress() {
    let dir = Fixture::new();
    dir.put("Author One/Saga/01 - Opening/01.wav", wav_pcm(2.0, 8_000));
    dir.put("Author One/Saga/01 - Opening/02.wav", wav_pcm(3.0, 8_000));
    dir.put("Author One/Saga/02 - Sequel/01.wav", wav_pcm(4.0, 8_000));
    let cfg = LocalSourceConfig {
        id: "local-prog".into(),
        name: "Prog".into(),
        path: dir.0.to_string_lossy().into_owned(),
        grouping: GroupingMode::Auto,
        enabled: true,
    };
    let mut saw_listing = false;
    let mut indexed_count = 0usize;
    let mut quick_incomplete = 0usize;
    let mut enriched_updates = Vec::new();
    let final_books = scan_directory_progressive(&cfg, |event| match event {
        ScanProgress::Listing { folders, .. } => {
            if folders > 0 {
                saw_listing = true;
            }
        }
        ScanProgress::Indexed { books } => {
            indexed_count = books.len();
            quick_incomplete = books.iter().filter(|b| !b.metadata_complete).count();
        }
        ScanProgress::Enriched {
            completed,
            total,
            batch,
        } => {
            assert!(batch
                .iter()
                .all(|b| b.metadata_complete && b.duration > 0.0));
            enriched_updates.push((completed, total));
        }
    })
    .unwrap();
    assert!(saw_listing);
    assert_eq!(indexed_count, 2);
    assert_eq!(quick_incomplete, 2);
    assert_eq!(final_books.len(), 2);
    assert_eq!(enriched_updates.last(), Some(&(2, 2)));
    assert!(final_books
        .iter()
        .all(|b| b.metadata_complete && b.duration > 0.0));

    // On-demand probing fills duration/chapters for a quick-indexed book before Pass 2 reaches it.
    let mut quick = Vec::new();
    let _ = scan_directory_progressive(&cfg, |event| {
        if let ScanProgress::Indexed { books } = event {
            quick = books;
        }
    })
    .unwrap();
    let opening = quick.iter().find(|b| b.title == "Opening").unwrap();
    assert!(!opening.metadata_complete);
    let probed = probe_book_on_demand(opening);
    assert!(probed.metadata_complete);
    assert!((probed.duration - 5.0).abs() < 0.1);
}

#[test]
fn incremental_scan_skips_unchanged_books_and_matches_stem_covers() {
    let dir = Fixture::new();
    dir.put("Bibi/001-Hexen.wav", wav_pcm(3.0, 8_000));
    dir.put("Bibi/001-Hexen.jpg", b"jpeg-one");
    dir.put("Bibi/002-Schule.wav", wav_pcm(4.0, 8_000));
    dir.put("Bibi/002-Schule.jpg", b"jpeg-two");

    let cfg = LocalSourceConfig {
        id: "local-inc".into(),
        name: "Kids".into(),
        path: dir.0.to_string_lossy().into_owned(),
        grouping: GroupingMode::Auto,
        enabled: true,
    };

    let first = scan_directory_progressive(&cfg, |_| {}).unwrap();
    assert_eq!(first.len(), 2);
    let b1 = first.iter().find(|b| b.title == "Hexen").unwrap();
    let b2 = first.iter().find(|b| b.title == "Schule").unwrap();
    assert_eq!(
        read_cover_bytes(b1).as_deref(),
        Some(b"jpeg-one".as_slice())
    );
    assert_eq!(
        read_cover_bytes(b2).as_deref(),
        Some(b"jpeg-two".as_slice())
    );
    assert_ne!(b1.fingerprint, 0);

    // Second scan with the persisted map must emit zero Enrichment batches because nothing changed.
    let existing: std::collections::HashMap<String, _> =
        first.into_iter().map(|b| (b.id.clone(), b)).collect();
    let mut enriched_batches = 0usize;
    let second = crate::local::scan_directory_incremental(&cfg, &existing, |ev| {
        if let ScanProgress::Enriched { .. } = ev {
            enriched_batches += 1;
        }
    })
    .unwrap();
    assert_eq!(second.len(), 2);
    assert_eq!(enriched_batches, 0);
    assert!(second
        .iter()
        .all(|b| b.metadata_complete && b.duration > 0.0));

    // Adding a third book only probes the 1 new book.
    dir.put("Bibi/003-Limonade.wav", wav_pcm(2.0, 8_000));
    let mut newly_probed = 0usize;
    let third = crate::local::scan_directory_incremental(&cfg, &existing, |ev| {
        if let ScanProgress::Enriched { batch, .. } = ev {
            newly_probed += batch.len();
        }
    })
    .unwrap();
    assert_eq!(third.len(), 3);
    assert_eq!(newly_probed, 1);
}

#[test]
fn mounted_library_smoke() {
    let Ok(root) = std::env::var("OPENAUDIBLE_TEST_LIBRARY") else {
        return;
    };
    let library = Path::new(&root);
    if !library.is_dir() {
        return;
    }
    let books = scan(library, GroupingMode::Auto);
    assert!(
        !books.is_empty(),
        "expected at least one audiobook under {}",
        library.display()
    );
}
