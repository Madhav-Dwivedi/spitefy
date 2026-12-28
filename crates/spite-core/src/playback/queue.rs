//! Spitefy-managed Virtual Queue for Soloist and Local sessions.
//!
//! Enables **Play Next**, drag-to-reorder, removal, clearing, and mixed
//! Local + Spotify track queueing while cleanly yielding to remote Spotify
//! Connect devices and Jam sessions.

use std::collections::VecDeque;

use crate::model::TrackRef;

#[derive(Clone, Debug)]
pub struct VirtualQueue {
    user_up_next: VecDeque<TrackRef>,
    active: bool,
}

impl Default for VirtualQueue {
    fn default() -> Self {
        Self {
            user_up_next: VecDeque::new(),
            active: true,
        }
    }
}

impl VirtualQueue {
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn len(&self) -> usize {
        self.user_up_next.len()
    }

    pub fn is_empty(&self) -> bool {
        self.user_up_next.is_empty()
    }

    pub fn items(&self) -> Vec<TrackRef> {
        if !self.active {
            return Vec::new();
        }
        self.user_up_next.iter().cloned().collect()
    }

    /// Inserts a track at the very front of the editable Up Next queue.
    pub fn play_next(&mut self, track: TrackRef) {
        if track.uri.trim().is_empty() {
            return;
        }
        self.active = true;
        self.user_up_next.push_front(track);
    }

    /// Appends a track to the end of the editable Up Next queue.
    pub fn append(&mut self, track: TrackRef) {
        if track.uri.trim().is_empty() {
            return;
        }
        self.active = true;
        self.user_up_next.push_back(track);
    }

    /// Moves an item within Up Next from `from` to `to`.
    pub fn reorder(&mut self, from: usize, to: usize) -> bool {
        let len = self.user_up_next.len();
        if from >= len || to >= len || from == to {
            return false;
        }
        if let Some(item) = self.user_up_next.remove(from) {
            self.user_up_next.insert(to, item);
            return true;
        }
        false
    }

    /// Removes the item at `index` from Up Next.
    pub fn remove(&mut self, index: usize) -> Option<TrackRef> {
        self.user_up_next.remove(index)
    }

    /// Clears all user-queued Up Next items.
    pub fn clear(&mut self) {
        self.user_up_next.clear();
    }

    /// Pops the next track to play when `VirtualQueue` owns playback transitions.
    pub fn pop_next(&mut self) -> Option<TrackRef> {
        if !self.active {
            return None;
        }
        self.user_up_next.pop_front()
    }

    /// Yields queue ownership when a remote Spotify Connect device or Jam session takes over.
    pub fn yield_to_remote(&mut self) {
        self.active = false;
    }

    /// Resumes local/Soloist VirtualQueue ownership.
    pub fn resume_local_control(&mut self) {
        self.active = true;
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::model::TrackSource;

    fn spotify_track(id: &str) -> TrackRef {
        TrackRef {
            id: id.to_owned(),
            uri: format!("spotify:track:{id}"),
            name: format!("Track {id}"),
            artists: vec!["Artist".to_owned()],
            source: TrackSource::Spotify,
            ..TrackRef::default()
        }
    }

    fn local_track(name: &str) -> TrackRef {
        TrackRef {
            id: name.to_owned(),
            uri: format!("spite:local:C:/Music/{name}.flac"),
            name: name.to_owned(),
            artists: vec!["Local Artist".to_owned()],
            source: TrackSource::Local(PathBuf::from(format!("C:/Music/{name}.flac"))),
            ..TrackRef::default()
        }
    }

    #[test]
    fn play_next_reorder_remove_and_mixed_alternation_work() {
        let mut q = VirtualQueue::default();
        q.append(spotify_track("s1"));
        q.append(local_track("l1"));
        q.play_next(local_track("l0"));
        assert_eq!(q.len(), 3);
        assert_eq!(q.items()[0].id, "l0");
        assert_eq!(q.items()[1].id, "s1");
        assert_eq!(q.items()[2].id, "l1");

        assert!(q.reorder(2, 0));
        assert_eq!(q.items()[0].id, "l1");
        assert_eq!(q.remove(1).unwrap().id, "l0");
        assert_eq!(q.pop_next().unwrap().id, "l1");
        assert_eq!(q.pop_next().unwrap().id, "s1");
        assert!(q.is_empty());
    }

    #[test]
    fn yield_to_remote_pauses_pop_until_resumed() {
        let mut q = VirtualQueue::default();
        q.append(spotify_track("s1"));
        q.yield_to_remote();
        assert!(!q.is_active());
        assert!(q.items().is_empty());
        assert!(q.pop_next().is_none());

        q.resume_local_control();
        assert!(q.is_active());
        assert_eq!(q.pop_next().unwrap().id, "s1");
    }
}
