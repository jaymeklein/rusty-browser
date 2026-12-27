//! Bookmarks (BOOK-01…BOOK-05).

use serde::{Deserialize, Serialize};

pub const EMPTY_MESSAGE: &str = "No bookmarks yet - use the star in the toolbar";

/// One bookmarked page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
    /// Unix time in milliseconds.
    pub added: i64,
}

/// The file format of `bookmarks.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarksFile {
    pub version: u32,
    pub items: Vec<Bookmark>,
}

impl Default for BookmarksFile {
    fn default() -> Self {
        Self {
            version: 1,
            items: Vec::new(),
        }
    }
}

/// Bookmarks in memory, at most one per URL (BOOK-03).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Bookmarks {
    items: Vec<Bookmark>,
}

/// Whether a page can be bookmarked: web pages only.
pub fn bookmarkable(url: &str) -> bool {
    crate::history::recordable(url)
}

impl Bookmarks {
    pub fn from_file(file: BookmarksFile) -> Self {
        let mut bookmarks = Self::default();
        for item in file.items {
            if !bookmarks.contains(&item.url) {
                bookmarks.items.push(item);
            }
        }
        bookmarks
    }

    pub fn to_file(&self) -> BookmarksFile {
        BookmarksFile {
            version: 1,
            items: self.items.clone(),
        }
    }

    pub fn contains(&self, url: &str) -> bool {
        self.items.iter().any(|b| b.url == url)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Bookmark `url`, or remove its bookmark when it has one (BOOK-01, BOOK-02). Returns
    /// whether the page is bookmarked afterwards, or `None` when it cannot be bookmarked.
    pub fn toggle(&mut self, url: &str, title: &str, at: i64) -> Option<bool> {
        if !bookmarkable(url) {
            return None;
        }
        if self.remove(url) {
            return Some(false);
        }
        self.items.push(Bookmark {
            url: url.to_owned(),
            title: title.to_owned(),
            added: at,
        });
        Some(true)
    }

    /// Remove the bookmark for `url`. Returns whether there was one.
    pub fn remove(&mut self, url: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|b| b.url != url);
        self.items.len() != before
    }

    /// Newest first (BOOK-04).
    pub fn list(&self) -> Vec<&Bookmark> {
        let mut list: Vec<&Bookmark> = self.items.iter().collect();
        list.sort_by_key(|b| std::cmp::Reverse(b.added));
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn book_01_toggling_an_unbookmarked_page_bookmarks_it() {
        let mut b = Bookmarks::default();
        assert_eq!(b.toggle("https://a.example/", "A", 1), Some(true));
        assert!(b.contains("https://a.example/"));
        assert_eq!(b.list()[0].title, "A");
    }

    #[test]
    fn book_02_toggling_a_bookmarked_page_removes_it() {
        let mut b = Bookmarks::default();
        b.toggle("https://a.example/", "A", 1);
        assert_eq!(b.toggle("https://a.example/", "A", 2), Some(false));
        assert!(b.is_empty());
    }

    #[test]
    fn book_02_internal_and_non_web_pages_cannot_be_bookmarked() {
        let mut b = Bookmarks::default();
        assert_eq!(
            b.toggle("https://rusty-internal.localhost/bookmarks", "Bookmarks", 1),
            None
        );
        assert_eq!(b.toggle("about:blank", "", 1), None);
        assert!(b.is_empty());
    }

    #[test]
    fn book_03_one_bookmark_per_url_even_from_a_file_with_duplicates() {
        let item = |added| Bookmark {
            url: "https://a.example/".into(),
            title: "A".into(),
            added,
        };
        let b = Bookmarks::from_file(BookmarksFile {
            version: 1,
            items: vec![item(1), item(2)],
        });
        assert_eq!(b.len(), 1);
        let mut b = Bookmarks::default();
        b.toggle("https://a.example/", "A", 1);
        b.toggle("https://b.example/", "B", 2);
        b.toggle("https://a.example/", "A", 3);
        b.toggle("https://a.example/", "A", 4);
        assert_eq!(b.len(), 2);
    }

    #[test]
    fn book_04_lists_newest_first_and_removes_one() {
        let mut b = Bookmarks::default();
        b.toggle("https://old.example/", "Old", 1);
        b.toggle("https://new.example/", "New", 5);
        b.toggle("https://mid.example/", "Mid", 3);
        let titles: Vec<_> = b.list().iter().map(|x| x.title.as_str()).collect();
        assert_eq!(titles, vec!["New", "Mid", "Old"]);
        assert!(b.remove("https://mid.example/"));
        assert!(!b.remove("https://mid.example/"));
        assert_eq!(b.len(), 2);
    }
}
