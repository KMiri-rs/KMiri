//! The allocations that have a physical address, sorted by that address.
//!
//! It is used like a sorted `Vec<(u64, AllocId)>`, by position, but keeps its
//! entries in chunks, so that inserting or removing an entry moves at most one
//! chunk of entries instead of all entries after it. A kernel's allocations
//! (its stack variables, the objects of its allocators, the slots of its
//! pages) do not get their addresses in increasing order, and tens of
//! thousands of them are live at a time; with a plain `Vec`, most of the time
//! of making or freeing one went into moving the entries behind it.

use std::ops::{Index, Range};

use rustc_middle::mir::interpret::AllocId;

/// A chunk is split in two when it grows past twice this many entries.
const CHUNK: usize = 512;

#[derive(Debug, Default)]
pub struct AddrMap {
    /// Non-empty chunks; all entries of a chunk come before those of the next.
    chunks: Vec<Vec<(u64, AllocId)>>,
    len: usize,
}

impl AddrMap {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn last(&self) -> Option<&(u64, AllocId)> {
        self.chunks.last().and_then(|c| c.last())
    }

    /// The chunk holding position `pos` and the position in it; for
    /// `pos == len`, the end of the last chunk.
    fn locate(&self, mut pos: usize) -> (usize, usize) {
        for (i, chunk) in self.chunks.iter().enumerate() {
            if pos < chunk.len() {
                return (i, pos);
            }
            pos -= chunk.len();
        }
        assert_eq!(pos, 0, "position out of bounds");
        let i = self.chunks.len().saturating_sub(1);
        (i, self.chunks.get(i).map_or(0, Vec::len))
    }

    /// Like `slice::partition_point`: the number of leading entries for which
    /// `pred` holds, `pred` holding for a prefix of the entries.
    pub fn partition_point(&self, mut pred: impl FnMut(&(u64, AllocId)) -> bool) -> usize {
        let i = self.chunks.partition_point(|c| pred(c.last().unwrap()));
        let before: usize = self.chunks[..i].iter().map(Vec::len).sum();
        before + self.chunks.get(i).map_or(0, |c| c.partition_point(pred))
    }

    /// Like `slice::binary_search_by_key`; with several entries for `key`,
    /// returns the first.
    pub fn binary_search_by_key<B: Ord>(
        &self,
        key: &B,
        mut f: impl FnMut(&(u64, AllocId)) -> B,
    ) -> Result<usize, usize> {
        let pos = self.partition_point(|e| f(e) < *key);
        match self.get(pos) {
            Some(e) if f(e) == *key => Ok(pos),
            _ => Err(pos),
        }
    }

    pub fn get(&self, pos: usize) -> Option<&(u64, AllocId)> {
        if pos >= self.len {
            return None;
        }
        let (i, j) = self.locate(pos);
        Some(&self.chunks[i][j])
    }

    pub fn insert(&mut self, pos: usize, entry: (u64, AllocId)) {
        assert!(pos <= self.len, "insertion position out of bounds");
        if self.chunks.is_empty() {
            self.chunks.push(Vec::new());
        }
        let (i, j) = self.locate(pos);
        self.chunks[i].insert(j, entry);
        if self.chunks[i].len() > 2 * CHUNK {
            let tail = self.chunks[i].split_off(CHUNK);
            self.chunks.insert(i + 1, tail);
        }
        self.len += 1;
    }

    pub fn remove(&mut self, pos: usize) -> (u64, AllocId) {
        assert!(pos < self.len, "removal position out of bounds");
        let (i, j) = self.locate(pos);
        let entry = self.chunks[i].remove(j);
        if self.chunks[i].is_empty() {
            self.chunks.remove(i);
        }
        self.len -= 1;
        entry
    }

    pub fn iter(&self) -> impl Iterator<Item = &(u64, AllocId)> {
        self.chunks.iter().flatten()
    }

    /// The entries from position `pos` on.
    pub fn iter_from(&self, pos: usize) -> impl Iterator<Item = &(u64, AllocId)> {
        let (i, j) = if pos >= self.len { (self.chunks.len(), 0) } else { self.locate(pos) };
        self.chunks
            .get(i)
            .map_or(&[][..], |c| &c[j..])
            .iter()
            .chain(self.chunks.get(i + 1..).unwrap_or(&[]).iter().flatten())
    }

    /// The entries in `range`, like `slice[range].to_vec()`.
    pub fn range_to_vec(&self, range: Range<usize>) -> Vec<(u64, AllocId)> {
        assert!(range.start <= range.end && range.end <= self.len, "range out of bounds");
        self.iter_from(range.start).take(range.end - range.start).copied().collect()
    }
}

impl Index<usize> for AddrMap {
    type Output = (u64, AllocId);

    fn index(&self, pos: usize) -> &(u64, AllocId) {
        self.get(pos).expect("position out of bounds")
    }
}
