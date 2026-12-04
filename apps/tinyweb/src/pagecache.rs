//! A tiny back-forward cache: the URL, HTML and encoded image bytes of the pages this window has
//! visited. Real browsers keep the decoded document; we keep the source and rebuild in a few
//! milliseconds, which is still far cheaper than a network round trip, and it avoids re-running a
//! page's loader scripts when the user goes Back.

pub struct Snapshot {
    pub address: String,
    pub html: String,
    pub images: Vec<(String, Vec<u8>)>,
    pub scroll: i32,
}

pub struct PageCache {
    entries: std::collections::BTreeMap<String, Snapshot>,
    bytes: usize,
    limit: usize,
    max_entries: usize,
}

impl PageCache {
    pub fn new() -> PageCache {
        PageCache { entries: std::collections::BTreeMap::new(), bytes: 0, limit: 48 * 1024 * 1024, max_entries: 8 }
    }

    fn size_of(snapshot: &Snapshot) -> usize {
        snapshot.html.len() + snapshot.images.iter().map(|(_, b)| b.len()).sum::<usize>()
    }

    pub fn insert(&mut self, snapshot: Snapshot) {
        let size = Self::size_of(&snapshot);
        if size > self.limit / 2 {
            return;
        }
        if let Some(old) = self.entries.remove(&snapshot.address) {
            self.bytes = self.bytes.saturating_sub(Self::size_of(&old));
        }
        while self.bytes + size > self.limit || self.entries.len() >= self.max_entries {
            let Some(oldest) = self.entries.keys().next().cloned() else { break };
            if let Some(old) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(Self::size_of(&old));
            }
        }
        self.bytes += size;
        self.entries.insert(snapshot.address.clone(), snapshot);
    }

    /// Takes the snapshot back out; it is re-inserted when the page is left again.
    pub fn take(&mut self, address: &str) -> Option<Snapshot> {
        let snapshot = self.entries.remove(address)?;
        self.bytes = self.bytes.saturating_sub(Self::size_of(&snapshot));
        Some(snapshot)
    }

    pub fn contains(&self, address: &str) -> bool {
        self.entries.contains_key(address)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}
