use mrmanatee_core::Track;

/// The items to play, the position, and which items the player refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queue {
    tracks: Vec<Track>,
    index: usize,
    refused: Vec<usize>,
}

impl Queue {
    pub fn new(tracks: Vec<Track>) -> Queue {
        Queue {
            tracks,
            index: 0,
            refused: Vec::new(),
        }
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn current(&self) -> Option<&Track> {
        self.tracks.get(self.index)
    }

    /// The page reports where the player is.
    pub fn set_index(&mut self, index: usize) {
        if index < self.tracks.len() {
            self.index = index;
        }
    }

    /// The player cannot play item `index` embedded. Returns the index of the
    /// next item after it that has not been refused, or `None` at the end.
    pub fn refuse(&mut self, index: usize) -> Option<usize> {
        if index < self.tracks.len() && !self.refused.contains(&index) {
            self.refused.push(index);
        }
        (index + 1..self.tracks.len()).find(|i| !self.refused.contains(i))
    }

    pub fn all_refused(&self) -> bool {
        !self.tracks.is_empty() && self.refused.len() >= self.tracks.len()
    }

    pub fn refused_count(&self) -> usize {
        self.refused.len()
    }

    /// The next playable index after the current one, if any.
    pub fn next_index(&self) -> Option<usize> {
        (self.index + 1..self.tracks.len()).find(|i| !self.refused.contains(i))
    }

    /// The previous playable index before the current one, if any.
    pub fn previous_index(&self) -> Option<usize> {
        (0..self.index).rev().find(|i| !self.refused.contains(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(n: usize) -> Queue {
        Queue::new(
            (0..n)
                .map(|i| Track {
                    id: format!("id{i}"),
                    title: format!("Item {i}"),
                })
                .collect(),
        )
    }

    #[test]
    fn walks_forward_and_back() {
        let mut q = q(3);
        assert_eq!(q.current().unwrap().id, "id0");
        assert_eq!(q.previous_index(), None);
        assert_eq!(q.next_index(), Some(1));
        q.set_index(1);
        assert_eq!(q.previous_index(), Some(0));
        q.set_index(2);
        assert_eq!(q.next_index(), None);
        q.set_index(9);
        assert_eq!(q.index(), 2);
    }

    #[test]
    fn refused_items_are_skipped_and_music_keeps_going() {
        let mut q = q(4);
        assert_eq!(q.refuse(0), Some(1));
        q.set_index(1);
        assert_eq!(q.refuse(1), Some(2));
        q.set_index(2);
        assert_eq!(q.previous_index(), None);
        assert_eq!(q.next_index(), Some(3));
        assert_eq!(q.refuse(2), Some(3));
        assert!(!q.all_refused());
        assert_eq!(q.refuse(3), None);
        assert!(q.all_refused());
        assert_eq!(q.refused_count(), 4);
    }

    #[test]
    fn refusing_twice_counts_once() {
        let mut q = q(2);
        q.refuse(0);
        q.refuse(0);
        assert_eq!(q.refused_count(), 1);
    }

    #[test]
    fn an_empty_queue_is_never_all_refused() {
        assert!(!Queue::new(vec![]).all_refused());
    }
}
