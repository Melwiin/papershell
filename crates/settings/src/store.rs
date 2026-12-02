//! The config as the settings app sees it, kept in step with the file.

use std::cell::RefCell;

use papershell_core::config::{self, Change, Config};

pub struct Store {
    config: RefCell<Config>,
    /// Why the file can't be read, if it can't. Nothing is written until it's fixed.
    error: RefCell<Option<String>>,
}

impl Store {
    pub fn load() -> Self {
        let (config, error) = match config::load() {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(e)),
        };
        Store { config: RefCell::new(config), error: RefCell::new(error) }
    }

    pub fn get(&self) -> Config {
        self.config.borrow().clone()
    }

    pub fn error(&self) -> Option<String> {
        self.error.borrow().clone()
    }

    /// Write `changes` to the file.
    pub fn set(&self, changes: &[Change]) -> Result<(), String> {
        config::edit(changes)?;
        self.reread();
        Ok(())
    }

    /// Read the file again. True if anything is different.
    pub fn reread(&self) -> bool {
        let (changed, error) = match config::load() {
            Ok(c) => {
                let changed = *self.config.borrow() != c;
                *self.config.borrow_mut() = c;
                (changed, None)
            }
            Err(e) => (false, Some(e)),
        };
        let error_changed = *self.error.borrow() != error;
        *self.error.borrow_mut() = error;
        changed || error_changed
    }
}
