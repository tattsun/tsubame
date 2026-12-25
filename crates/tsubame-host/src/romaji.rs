//! The romaji table connections type with: the user's (`romaji.table`,
//! kept with the other settings) or the built-in one.
//!
//! A table is written with the keys as they are pressed (`t'i`); frontends
//! send some of them in their full-width forms (`t’i`,
//! [`tsubame_ipc::proto::input_symbol`]), so the host reads every table it
//! types with through the same rule.
//!
//! The user's table is untrusted input: it is read with the bounds of
//! [`RomajiTable::from_user_tsv`] when it is set and again when it is
//! loaded, and a table that cannot be used leaves the built-in one in
//! place. A connection takes a new table at the next key typed with
//! nothing composed: never in the middle of a word.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tsubame_core::RomajiTable;
use tsubame_ipc::proto::input_symbol;
use tsubame_ipc::settings::{Kind, ROMAJI_TABLE};

use crate::lock;
use crate::settings::Settings;

/// The table every connection types with unless it has one of its own.
pub(crate) struct Tables {
    builtin: Arc<RomajiTable>,
    current: Mutex<Current>,
    /// Counts changes of the current table; readable without the lock, so
    /// that a key typed costs a load of it.
    generation: AtomicU64,
}

struct Current {
    table: Arc<RomajiTable>,
    /// The setting's value it was made from; empty for the built-in table.
    text: String,
}

/// Why the user's table is not the one typed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unusable;

impl Tables {
    pub(crate) fn new() -> Tables {
        let builtin = Arc::new(for_input(&RomajiTable::default_table()));
        Tables {
            current: Mutex::new(Current {
                table: Arc::clone(&builtin),
                text: String::new(),
            }),
            builtin,
            generation: AtomicU64::new(0),
        }
    }

    /// The number of changes so far.
    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// The current table and its generation.
    pub(crate) fn current(&self) -> (u64, Arc<RomajiTable>) {
        let current = lock(&self.current);
        (self.generation(), Arc::clone(&current.table))
    }

    /// Makes the table the settings have now the current one: the user's,
    /// or the built-in one if they have none or one that cannot be used.
    pub(crate) fn follow(&self, settings: &Settings) -> Result<(), Unusable> {
        // Under the lock: two changes at once end with the table of the
        // later one, as the settings do.
        let mut current = lock(&self.current);
        let text = settings
            .get(ROMAJI_TABLE)
            .filter(|(_, user_set, _)| *user_set)
            .map(|(text, _, _)| text)
            .unwrap_or_default();
        if text == current.text {
            return Ok(());
        }
        let (table, result) = if text.is_empty() {
            (Arc::clone(&self.builtin), Ok(()))
        } else {
            match user_table(&text) {
                Ok(table) => (Arc::new(table), Ok(())),
                Err(Unusable) => (Arc::clone(&self.builtin), Err(Unusable)),
            }
        };
        *current = Current { table, text };
        self.generation.fetch_add(1, Ordering::AcqRel);
        result
    }
}

/// The file the user's table is kept in.
pub(crate) fn file() -> &'static str {
    match tsubame_ipc::settings::spec(ROMAJI_TABLE).map(|spec| spec.kind) {
        Some(Kind::Table { file, .. }) => file,
        _ => "romaji.tsv",
    }
}

/// The user's table as connections type with it.
pub(crate) fn user_table(text: &str) -> Result<RomajiTable, Unusable> {
    RomajiTable::from_user_tsv(text)
        .map(|(table, _)| for_input(&table))
        .map_err(|_| Unusable)
}

/// `table` with its keys as frontends send them.
fn for_input(table: &RomajiTable) -> RomajiTable {
    table.map_keys(|key| input_symbol(key).unwrap_or(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsubame_core::Composer;
    use tsubame_ipc::store::PrivateDir;

    fn typed(table: Arc<RomajiTable>, keys: &str) -> String {
        let mut composer = Composer::with_table(table);
        composer.push_str(keys);
        composer.preedit()
    }

    #[test]
    fn the_tables_read_keys_as_frontends_send_them() {
        let tables = Tables::new();
        let (generation, builtin) = tables.current();
        assert_eq!(generation, 0);
        // `n'` is in the built-in table; the apostrophe arrives as `’`.
        assert_eq!(typed(Arc::clone(&builtin), "kon’ya"), "こんや");
        assert_eq!(typed(builtin, "-,."), "ー、。");
        let table = Arc::new(user_table("t'i\tてぃ\n;\tっ\n").unwrap());
        assert_eq!(typed(table, "t’i；"), "てぃっ");
        assert!(user_table("ka\tか\tka\n").is_err());
        assert!(user_table("").is_err());
        assert_eq!(file(), "romaji.tsv");
    }

    #[test]
    fn the_current_table_follows_the_settings() {
        let (_temp, dir) = tempdir();
        let settings = Settings::load(&dir, |_| {});
        let tables = Tables::new();
        assert_eq!(tables.follow(&settings), Ok(()));
        assert_eq!(tables.generation(), 0, "nothing set: nothing changes");

        settings.set(ROMAJI_TABLE, "ka\tカ\n").unwrap();
        assert_eq!(tables.follow(&settings), Ok(()));
        let (generation, table) = tables.current();
        assert_eq!(generation, 1);
        assert_eq!(typed(table, "kaki"), "カki");
        // The same value again changes nothing.
        assert_eq!(tables.follow(&settings), Ok(()));
        assert_eq!(tables.generation(), 1);

        // A table that cannot be used (a hand-edited file, say) leaves the
        // built-in one in place, and says so.
        settings.set(ROMAJI_TABLE, "a\tx\ta\n").unwrap();
        assert_eq!(tables.follow(&settings), Err(Unusable));
        let (generation, table) = tables.current();
        assert_eq!(generation, 2);
        assert_eq!(typed(table, "ka"), "か");

        settings.set(ROMAJI_TABLE, "").unwrap();
        assert_eq!(tables.follow(&settings), Ok(()));
        assert_eq!(typed(tables.current().1, "ka"), "か");
    }

    /// A directory under the system's temporary directory, removed at the
    /// end of the test.
    struct Temp(std::path::PathBuf);

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tempdir() -> (Temp, PrivateDir) {
        let path = std::env::temp_dir().join(format!("tsubame-romaji-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        let dir = PrivateDir::open(path.join("data")).expect("a private directory");
        (Temp(path), dir)
    }
}
