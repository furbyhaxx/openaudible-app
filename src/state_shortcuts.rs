//! Android launcher shortcuts that resume recent books, and the `openaudible://play` links
//! they open.

use hobel::Tx;
use hobel::app_shortcuts::{self, Action};

use super::State;
use crate::sources::SourceKind;

/// The app's link scheme; `Hobel.toml` registers it with Android.
pub const SCHEME: &str = "openaudible";
const MAX_SHORTCUTS: usize = 3;
/// A link that arrives before its book is in the library (a cold start while the server
/// catalog loads) waits this long, then is dropped rather than starting playback much later.
const LINK_PATIENCE_SECS: f64 = 30.0;

pub(super) struct PendingLink {
    book_id: String,
    until: f64,
    started: bool,
}

/// `openaudible://play?book=<id>`. The id goes in the query so any id survives encoding.
pub fn play_link(book_id: &str) -> String {
    let mut url = url::Url::parse("openaudible://play").expect("static link");
    url.query_pairs_mut().append_pair("book", book_id);
    url.into()
}

/// The book a play link names. Anything else, including other schemes and extra parts, is
/// refused: the link comes from outside the app.
pub fn parse_play_link(link: &str) -> Option<String> {
    let url = url::Url::parse(link).ok()?;
    if url.scheme() != SCHEME
        || url.host_str() != Some("play")
        || !matches!(url.path(), "" | "/")
        || url.fragment().is_some()
    {
        return None;
    }
    let mut pairs = url.query_pairs();
    let (key, id) = pairs.next()?;
    (key == "book" && !id.is_empty() && pairs.next().is_none()).then(|| id.into_owned())
}

/// A launcher id that stays with its book, so a pinned shortcut keeps resuming that book.
fn shortcut_id(book_id: &str) -> String {
    let hash = book_id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("book-{hash:016x}")
}

impl State {
    pub fn open_link(&mut self, link: &str, tx: &mut Tx) {
        let Some(book_id) = parse_play_link(link) else {
            return;
        };
        self.pending_link = Some(PendingLink {
            book_id,
            until: tx.clock() + LINK_PATIENCE_SECS,
            started: false,
        });
        self.poll_pending_link(tx);
    }

    /// Starts the linked book once it is in the library, then opens the player once the
    /// book is loaded. Returns whether the view changed.
    pub(super) fn poll_pending_link(&mut self, tx: &mut Tx) -> bool {
        let Some(link) = &self.pending_link else {
            return false;
        };
        if tx.clock() > link.until {
            self.pending_link = None;
            return false;
        }
        if link.started {
            if self.is_loaded(&link.book_id) {
                self.pending_link = None;
                self.open_player();
                return true;
            }
            return false;
        }
        if !self.is_library_ready() || self.book(&link.book_id).is_none() {
            return false;
        }
        let id = link.book_id.clone();
        if let Some(link) = &mut self.pending_link {
            link.started = true;
        }
        app_shortcuts::report_used(&shortcut_id(&id), |_| {});
        self.play_book(&id, None, tx);
        self.poll_pending_link(tx);
        true
    }

    /// Publishes the player's book and the next books in progress as launcher shortcuts,
    /// only when that list changed: Android rate-limits updates.
    pub(super) fn sync_shortcuts(&mut self) {
        if !cfg!(target_os = "android") || !std::mem::take(&mut self.shortcuts_dirty) {
            return;
        }
        let playing = self
            .player
            .book()
            .and_then(|book| self.book(self.library_id(&book.id)));
        let books = playing.into_iter().chain(
            self.books
                .iter()
                .filter(|book| book.in_progress() && !self.is_loaded(&book.id)),
        );
        let wanted: Vec<(String, String)> = books
            .filter(|book| book.source_kind != SourceKind::Demo && !book.title.trim().is_empty())
            .take(MAX_SHORTCUTS)
            .map(|book| (book.id.clone(), book.title.clone()))
            .collect();
        if wanted == self.published_shortcuts {
            return;
        }
        let actions = wanted
            .iter()
            .map(|(id, title)| {
                Action::new(shortcut_id(id), title.clone(), play_link(id))
                    .long_label(crate::tf!("shortcut.resume", "title" => title))
            })
            .collect();
        self.published_shortcuts = wanted;
        app_shortcuts::publish(actions, |result| {
            if let Err(error) = result {
                eprintln!("open-audible: launcher shortcuts: {error}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_play_link, play_link, shortcut_id};

    #[test]
    fn play_links_round_trip_any_book_id_and_refuse_other_links() {
        for id in ["local-00ff12ab34cd56ef", "src-1:li_9f8 é/?&=#x"] {
            assert_eq!(parse_play_link(&play_link(id)).as_deref(), Some(id));
        }
        for link in [
            "https://play?book=x",
            "openaudible://book?book=x",
            "openaudible://play/extra?book=x",
            "openaudible://play?book=",
            "openaudible://play?book=x&book=y",
            "openaudible://play?book=x#frag",
            "openaudible://play",
            "not a link",
        ] {
            assert_eq!(parse_play_link(link), None, "{link}");
        }
    }

    #[test]
    fn shortcut_ids_are_stable_launcher_safe_and_distinct() {
        let a = shortcut_id("src-1:li_9f8 é");
        assert_eq!(a, shortcut_id("src-1:li_9f8 é"));
        assert_ne!(a, shortcut_id("src-1:li_9f9 é"));
        assert!(a.len() <= 128);
        assert!(a.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'));
    }
}
