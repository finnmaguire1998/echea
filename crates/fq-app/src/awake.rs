//! Which work keeps the Mac awake, and for how long.

/// Work that going to sleep would cut off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Export,
    Record,
    Download,
}

impl Work {
    /// What `pmset -g assertions` shows.
    #[cfg(not(test))]
    fn why(self) -> &'static str {
        match self {
            Self::Export => "Echea is exporting a song",
            Self::Record => "Echea is recording",
            Self::Download => "Echea is downloading a sound pack",
        }
    }
}

/// Makes the promises. Take one on the main thread and move it to where the work is, so
/// that a test sees what a thread does.
#[derive(Clone, Default)]
pub struct Keeper {
    /// In tests, what was promised (`true`) and given back, in place of the Mac.
    #[cfg(test)]
    pub log: std::sync::Arc<std::sync::Mutex<Vec<(Work, bool)>>>,
}

#[cfg(test)]
thread_local! {
    /// The one that a test gives to the code it runs.
    pub static KEEPER: Keeper = Keeper::default();
}

impl Keeper {
    pub fn current() -> Self {
        #[cfg(test)]
        return KEEPER.with(Clone::clone);
        #[cfg(not(test))]
        Self::default()
    }

    /// Keeps the Mac awake until the result is dropped. While recording, the screen stays
    /// on too, so that the meters can be seen.
    pub fn hold(&self, work: Work) -> Hold {
        #[cfg(test)]
        {
            self.log.lock().unwrap().push((work, true));
            Hold {
                work,
                keeper: self.clone(),
            }
        }
        #[cfg(not(test))]
        Hold {
            _awake: fq_platform::awake::Awake::new(work.why(), work == Work::Record),
        }
    }
}

/// A promise that lasts as long as this does.
pub struct Hold {
    #[cfg(not(test))]
    _awake: fq_platform::awake::Awake,
    #[cfg(test)]
    work: Work,
    #[cfg(test)]
    keeper: Keeper,
}

#[cfg(test)]
impl Drop for Hold {
    fn drop(&mut self) {
        self.keeper.log.lock().unwrap().push((self.work, false));
    }
}
