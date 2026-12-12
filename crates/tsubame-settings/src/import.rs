//! Bringing a dictionary over: open a file another input method exported,
//! show what is in it, then add it entry by entry through the host.
//!
//! Adding is done in steps ([`Import::step`]) so that a window can show
//! progress and offer to stop: the protocol adds one entry per request, and
//! a dictionary can have a hundred thousand.

use std::io::{self, Read};
use std::path::Path;

use tsubame_core::user::dictionary::MAX_FILE_BYTES;
use tsubame_core::user::import::{self, ImportFile, ReadError};

use crate::host::{HostError, UserDataHost};

/// Why a file could not be opened for import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    /// The file could not be read at all.
    Io(io::ErrorKind),
    /// It was read and is not a dictionary tsubame reads.
    Read(ReadError),
}

/// What adding the entries came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Outcome {
    pub added: usize,
    /// Already in the dictionary (same reading, word and part of speech).
    pub already_there: usize,
    /// Refused by the host (an entry it does not accept; not expected,
    /// since the file's entries were checked as the host checks them).
    pub refused: usize,
    /// Refused at one of the dictionary's limits (in all, under one
    /// reading, or characters of readings: the host says `DictionaryFull`
    /// for each). The import goes on with the next entry, which may be
    /// under another reading; when the whole dictionary is full, each of
    /// the rest is refused the same way, one round trip each.
    pub over_limit: usize,
    /// The host failed in another way; the rest were not added.
    pub failed: Option<HostError>,
    /// The user stopped the import.
    pub stopped: bool,
}

/// An import in progress.
#[derive(Debug)]
pub struct Import {
    file: ImportFile,
    next: usize,
    outcome: Outcome,
}

impl Import {
    /// Reads a file, refusing one larger than a user dictionary can be
    /// without reading all of it.
    pub fn open(path: &Path) -> Result<Import, OpenError> {
        let file = std::fs::File::open(path).map_err(|e| OpenError::Io(e.kind()))?;
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| OpenError::Io(e.kind()))?;
        Import::from_bytes(&bytes).map_err(OpenError::Read)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Import, ReadError> {
        Ok(Import {
            file: import::read(bytes)?,
            next: 0,
            outcome: Outcome::default(),
        })
    }

    /// What the file contains.
    pub fn file(&self) -> &ImportFile {
        &self.file
    }

    /// Entries to add.
    pub fn total(&self) -> usize {
        self.file.entries.len()
    }

    /// Entries handled so far.
    pub fn done(&self) -> usize {
        self.next
    }

    pub fn finished(&self) -> bool {
        self.next >= self.total() || self.outcome.failed.is_some() || self.outcome.stopped
    }

    pub fn outcome(&self) -> &Outcome {
        &self.outcome
    }

    /// Stops before the next entry.
    pub fn stop(&mut self) {
        if !self.finished() {
            self.outcome.stopped = true;
        }
    }

    /// Adds up to `max` more entries. Returns whether the import is
    /// finished.
    pub fn step(&mut self, host: &dyn UserDataHost, max: usize) -> bool {
        let mut budget = max;
        while budget > 0 && !self.finished() {
            budget -= 1;
            match host.add(&self.file.entries[self.next]) {
                Ok(true) => self.outcome.added += 1,
                Ok(false) => self.outcome.already_there += 1,
                Err(HostError::Full) => self.outcome.over_limit += 1,
                Err(HostError::Refused) => self.outcome.refused += 1,
                Err(error) => {
                    self.outcome.failed = Some(error);
                    break;
                }
            }
            self.next += 1;
        }
        self.finished()
    }

    /// Adds everything (or until the host fails).
    pub fn run(&mut self, host: &dyn UserDataHost) -> &Outcome {
        while !self.step(host, 1000) {}
        &self.outcome
    }

    /// Entries that were not handled because the import ended early.
    pub fn left(&self) -> usize {
        self.total() - self.next
    }
}
