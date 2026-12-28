use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::plugins::IndexedCommand;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub visited_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QuickItem {
    pub kind: String,
    pub id: String,
    pub title: String,
    pub subtitle: String,
}

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let conn = Connection::open(path).map_err(|e| format!("browser.db を開けません: {e}"))?;
        let db = Self { conn };
        db.init()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
        let db = Self { conn };
        db.init()?;
        Ok(db)
    }

    fn init(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS history (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    url TEXT NOT NULL,
                    title TEXT NOT NULL DEFAULT '',
                    visited_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_history_url ON history(url);
                CREATE INDEX IF NOT EXISTS idx_history_visited ON history(visited_at DESC);
                CREATE TABLE IF NOT EXISTS bookmarks (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    url TEXT NOT NULL UNIQUE,
                    title TEXT NOT NULL DEFAULT '',
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS command_index (
                    kind TEXT NOT NULL,
                    ref_id TEXT NOT NULL,
                    title TEXT NOT NULL,
                    subtitle TEXT NOT NULL,
                    keywords TEXT NOT NULL,
                    updated_at INTEGER NOT NULL,
                    PRIMARY KEY (kind, ref_id)
                );
                CREATE INDEX IF NOT EXISTS idx_command_updated ON command_index(updated_at DESC);",
            )
            .map_err(|e| format!("browser.db の初期化に失敗しました: {e}"))
    }

    pub fn record_visit(&self, url: &str, title: &str, now: i64) -> Result<(), String> {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Ok(());
        }
        let title = title.trim();
        self.conn
            .execute(
                "INSERT INTO history(url, title, visited_at) VALUES (?1, ?2, ?3)",
                params![url, title, now],
            )
            .map_err(|e| e.to_string())?;
        let display_title = if title.is_empty() { url } else { title };
        let keywords = format!("{display_title} {url}");
        self.conn
            .execute(
                "INSERT INTO command_index(kind, ref_id, title, subtitle, keywords, updated_at)
                 VALUES ('history', ?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(kind, ref_id) DO UPDATE SET
                   title = excluded.title,
                   subtitle = excluded.subtitle,
                   keywords = excluded.keywords,
                   updated_at = excluded.updated_at",
                params![url, display_title, url, keywords, now],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_history_title(&self, url: &str, title: &str, now: i64) -> Result<(), String> {
        let title = title.trim();
        if title.is_empty() {
            return Ok(());
        }
        self.conn
            .execute(
                "UPDATE history SET title = ?1 WHERE id = (
                    SELECT id FROM history WHERE url = ?2 ORDER BY id DESC LIMIT 1
                 )",
                params![title, url],
            )
            .map_err(|e| e.to_string())?;
        let keywords = format!("{title} {url}");
        self.conn
            .execute(
                "UPDATE command_index SET title = ?1, keywords = ?2, updated_at = ?3
                 WHERE kind = 'history' AND ref_id = ?4",
                params![title, keywords, now, url],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn history(&self, limit: u32) -> Result<Vec<HistoryEntry>, String> {
        let limit = limit.clamp(1, 500);
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, url, title, visited_at FROM history
                 ORDER BY visited_at DESC, id DESC LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![limit], |row| {
                Ok(HistoryEntry {
                    id: row.get(0)?,
                    url: row.get(1)?,
                    title: row.get(2)?,
                    visited_at: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn bookmarks(&self) -> Result<Vec<Bookmark>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, url, title, created_at FROM bookmarks ORDER BY created_at DESC, id DESC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok(Bookmark {
                    id: row.get(0)?,
                    url: row.get(1)?,
                    title: row.get(2)?,
                    created_at: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    /// Adds a bookmark when absent; removes it when present. Returns true if now bookmarked.
    pub fn toggle_bookmark(&self, url: &str, title: &str, now: i64) -> Result<bool, String> {
        let existing: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM bookmarks WHERE url = ?1",
                params![url],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(id) = existing {
            self.conn
                .execute("DELETE FROM bookmarks WHERE id = ?1", params![id])
                .map_err(|e| e.to_string())?;
            self.conn
                .execute(
                    "DELETE FROM command_index WHERE kind = 'bookmark' AND ref_id = ?1",
                    params![url],
                )
                .map_err(|e| e.to_string())?;
            return Ok(false);
        }
        let title = title.trim();
        let stored_title = if title.is_empty() { url } else { title };
        self.conn
            .execute(
                "INSERT INTO bookmarks(url, title, created_at) VALUES (?1, ?2, ?3)",
                params![url, stored_title, now],
            )
            .map_err(|e| e.to_string())?;
        let keywords = format!("{stored_title} {url}");
        self.conn
            .execute(
                "INSERT INTO command_index(kind, ref_id, title, subtitle, keywords, updated_at)
                 VALUES ('bookmark', ?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(kind, ref_id) DO UPDATE SET
                   title = excluded.title,
                   subtitle = excluded.subtitle,
                   keywords = excluded.keywords,
                   updated_at = excluded.updated_at",
                params![url, stored_title, url, keywords, now],
            )
            .map_err(|e| e.to_string())?;
        Ok(true)
    }

    pub fn remove_bookmark(&self, id: i64) -> Result<bool, String> {
        let url: Option<String> = self
            .conn
            .query_row(
                "SELECT url FROM bookmarks WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(url) = url else {
            return Ok(false);
        };
        self.conn
            .execute("DELETE FROM bookmarks WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "DELETE FROM command_index WHERE kind = 'bookmark' AND ref_id = ?1",
                params![url],
            )
            .map_err(|e| e.to_string())?;
        Ok(true)
    }

    pub fn sync_plugin_commands(
        &self,
        commands: &[IndexedCommand],
        now: i64,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "DELETE FROM command_index WHERE kind = 'plugin_command'",
                [],
            )
            .map_err(|e| e.to_string())?;
        for command in commands {
            let ref_id = format!("{}:{}", command.plugin_id, command.command_id);
            let keywords = format!(
                "{} {} {} {}",
                command.title, command.plugin_name, command.plugin_id, command.command_id
            );
            self.conn
                .execute(
                    "INSERT INTO command_index(kind, ref_id, title, subtitle, keywords, updated_at)
                     VALUES ('plugin_command', ?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(kind, ref_id) DO UPDATE SET
                       title = excluded.title,
                       subtitle = excluded.subtitle,
                       keywords = excluded.keywords,
                       updated_at = excluded.updated_at",
                    params![ref_id, command.title, command.plugin_name, keywords, now],
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn quick_search(&self, query: &str, limit: u32) -> Result<Vec<QuickItem>, String> {
        let limit = limit.clamp(1, 100);
        let query = query.trim();
        let like = format!("%{}%", query.replace('%', "\\%").replace('_', "\\_"));
        let mut stmt = self
            .conn
            .prepare(
                "SELECT kind, ref_id, title, subtitle FROM command_index
                 WHERE (?1 = '' OR title LIKE ?2 ESCAPE '\\' OR subtitle LIKE ?2 ESCAPE '\\' OR keywords LIKE ?2 ESCAPE '\\')
                 ORDER BY CASE kind WHEN 'bookmark' THEN 0 WHEN 'plugin_command' THEN 1 ELSE 2 END,
                          updated_at DESC
                 LIMIT ?3",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![query, like, limit], |row| {
                Ok(QuickItem {
                    kind: row.get(0)?,
                    id: row.get(1)?,
                    title: row.get(2)?,
                    subtitle: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_bookmarks_and_quick_search() {
        let db = Database::open_in_memory().unwrap();
        db.record_visit("https://example.com/", "Example", 100)
            .unwrap();
        db.record_visit("https://rust-lang.org/", "Rust", 101)
            .unwrap();
        assert_eq!(db.history(10).unwrap().len(), 2);
        db.update_history_title("https://example.com/", "Example Domain", 102)
            .unwrap();
        assert_eq!(db.history(1).unwrap()[0].title, "Rust");

        assert!(db
            .toggle_bookmark("https://example.com/", "Example Domain", 103)
            .unwrap());
        let bookmarks = db.bookmarks().unwrap();
        assert_eq!(bookmarks.len(), 1);
        let found = db.quick_search("example", 10).unwrap();
        assert!(found.iter().any(|q| q.kind == "bookmark"));
        assert!(found
            .iter()
            .any(|q| q.kind == "history" && q.title == "Example Domain"));

        let id = bookmarks[0].id;
        assert!(db.remove_bookmark(id).unwrap());
        assert!(db.bookmarks().unwrap().is_empty());
        assert!(db.toggle_bookmark("https://example.com/", "", 104).unwrap());
        assert!(!db.toggle_bookmark("https://example.com/", "", 105).unwrap());
        assert!(db.bookmarks().unwrap().is_empty());

        let commands = vec![IndexedCommand {
            plugin_id: "p1".into(),
            plugin_name: "Plugin One".into(),
            command_id: "cmd".into(),
            title: "Do Thing".into(),
            matches: vec!["https://*/*".into()],
        }];
        db.sync_plugin_commands(&commands, 105).unwrap();
        let found = db.quick_search("thing", 10).unwrap();
        assert_eq!(found[0].kind, "plugin_command");
        assert_eq!(found[0].id, "p1:cmd");
    }

    #[test]
    fn wildcard_escaped_in_search() {
        let db = Database::open_in_memory().unwrap();
        db.record_visit("https://example.com/a_b", "a_b", 1)
            .unwrap();
        assert!(db.quick_search("%", 10).unwrap().is_empty());
        assert_eq!(db.quick_search("_", 10).unwrap().len(), 1);
    }
}
