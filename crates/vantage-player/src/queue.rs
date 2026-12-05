//! Play queue with shuffle and repeat. GUI-free and audio-free, so it's
//! fully unit-tested.
//!
//! `items` keeps the order the user added things in (what the queue panel
//! shows when shuffle is off); `order` is the play order, a permutation of
//! `items` indices. Turning shuffle on shuffles everything *after* the
//! current track; turning it off resumes in list order from the current one.

use std::path::PathBuf;

use vantage_core::bus::RepeatMode;

#[derive(Debug, Clone)]
pub struct Queue {
    items: Vec<PathBuf>,
    order: Vec<usize>,
    /// Index into `order` of the current track.
    pos: Option<usize>,
    shuffle: bool,
    pub repeat: RepeatMode,
    rng: u64,
}

impl Default for Queue {
    fn default() -> Self {
        Self::new(seed())
    }
}

fn seed() -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (t.as_nanos() as u64) | 1
}

impl Queue {
    pub fn new(seed: u64) -> Self {
        Self {
            items: Vec::new(),
            order: Vec::new(),
            pos: None,
            shuffle: false,
            repeat: RepeatMode::Off,
            rng: seed | 1,
        }
    }

    fn rand(&mut self, n: usize) -> usize {
        // xorshift64*: plenty for shuffling, no extra dependency.
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545F4914F6CDD1D) % n.max(1) as u64) as usize
    }

    /// Fisher-Yates over `order[from..]`.
    fn shuffle_from(&mut self, from: usize) {
        for i in (from + 1..self.order.len()).rev() {
            let j = from + self.rand(i - from + 1);
            self.order.swap(i, j);
        }
    }

    pub fn items(&self) -> &[PathBuf] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    /// Index into [`Queue::items`] of the current track.
    pub fn current_index(&self) -> Option<usize> {
        self.pos.map(|p| self.order[p])
    }

    pub fn current(&self) -> Option<&PathBuf> {
        self.current_index().map(|i| &self.items[i])
    }

    /// Item indices in play order, starting with the current track.
    pub fn play_order(&self) -> Vec<usize> {
        let start = self.pos.unwrap_or(0);
        self.order[start.min(self.order.len())..].to_vec()
    }

    /// Replaces the queue and makes `items[start]` current.
    pub fn replace(&mut self, items: Vec<PathBuf>, start: usize) {
        self.items = items;
        self.order = (0..self.items.len()).collect();
        if self.items.is_empty() {
            self.pos = None;
            return;
        }
        let start = start.min(self.items.len() - 1);
        if self.shuffle {
            self.order.swap(0, start);
            self.shuffle_from(1);
            self.pos = Some(0);
        } else {
            self.pos = Some(start);
        }
    }

    /// Appends to the end (in shuffle mode: at random upcoming positions).
    pub fn enqueue(&mut self, items: Vec<PathBuf>) {
        for item in items {
            self.items.push(item);
            let idx = self.items.len() - 1;
            if self.shuffle {
                let after = self.pos.map_or(0, |p| p + 1);
                let at = after + self.rand(self.order.len() - after.min(self.order.len()) + 1);
                self.order.insert(at.min(self.order.len()), idx);
            } else {
                self.order.push(idx);
            }
        }
    }

    /// Inserts right after the current track, in the given order.
    pub fn play_next(&mut self, items: Vec<PathBuf>) {
        let insert_at_item = self.current_index().map_or(self.items.len(), |i| i + 1);
        let n = items.len();
        // Shift item indices >= insert point.
        for o in &mut self.order {
            if *o >= insert_at_item {
                *o += n;
            }
        }
        for (k, item) in items.into_iter().enumerate() {
            self.items.insert(insert_at_item + k, item);
        }
        let at = self.pos.map_or(self.order.len(), |p| p + 1);
        for k in 0..n {
            self.order.insert(at + k, insert_at_item + k);
        }
    }

    /// Removes `items[idx]`. Returns true if it was the current track (the
    /// caller should then load whatever is current now).
    pub fn remove(&mut self, idx: usize) -> bool {
        if idx >= self.items.len() {
            return false;
        }
        let was_current = self.current_index() == Some(idx);
        let opos = self.order.iter().position(|&o| o == idx).unwrap();
        self.items.remove(idx);
        self.order.remove(opos);
        for o in &mut self.order {
            if *o > idx {
                *o -= 1;
            }
        }
        if let Some(p) = self.pos {
            if self.order.is_empty() {
                self.pos = None;
            } else if opos < p {
                self.pos = Some(p - 1);
            } else if opos == p && p >= self.order.len() {
                self.pos = if self.repeat == RepeatMode::All { Some(0) } else { None };
            }
        }
        was_current
    }

    /// Moves `items[from]` to position `to` (list order; play order follows
    /// when shuffle is off).
    pub fn move_item(&mut self, from: usize, to: usize) {
        if from >= self.items.len() || to >= self.items.len() || from == to {
            return;
        }
        let current = self.current_index();
        let item = self.items.remove(from);
        self.items.insert(to, item);
        let remap = |i: usize| {
            if i == from {
                to
            } else if from < to && i > from && i <= to {
                i - 1
            } else if to < from && i >= to && i < from {
                i + 1
            } else {
                i
            }
        };
        if self.shuffle {
            self.order.iter_mut().for_each(|o| *o = remap(*o));
        } else {
            self.order = (0..self.items.len()).collect();
            self.pos = current.map(remap);
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.order.clear();
        self.pos = None;
    }

    /// Makes `items[idx]` current.
    pub fn jump(&mut self, idx: usize) -> Option<&PathBuf> {
        let p = self.order.iter().position(|&o| o == idx)?;
        self.pos = Some(p);
        self.current()
    }

    /// Advances. `auto` is true when a track ended by itself (repeat-one
    /// then replays it; a manual "next" always moves on). Returns `None` at
    /// the end of the queue without repeat (position is then cleared).
    pub fn next(&mut self, auto: bool) -> Option<&PathBuf> {
        let p = self.pos?;
        if auto && self.repeat == RepeatMode::One {
            return self.current();
        }
        if p + 1 < self.order.len() {
            self.pos = Some(p + 1);
        } else if self.repeat != RepeatMode::Off {
            if self.shuffle {
                self.shuffle_from(0);
            }
            self.pos = Some(0);
        } else {
            self.pos = None;
            return None;
        }
        self.current()
    }

    /// After the queue ended (no current track), start again from the top.
    pub fn restart(&mut self) -> Option<&PathBuf> {
        if self.pos.is_none() && !self.order.is_empty() {
            self.pos = Some(0);
        }
        self.current()
    }

    /// Goes back one track (wrapping with repeat-all, else staying on the first).
    pub fn previous(&mut self) -> Option<&PathBuf> {
        let p = self.pos?;
        self.pos = Some(if p > 0 {
            p - 1
        } else if self.repeat == RepeatMode::All {
            self.order.len() - 1
        } else {
            0
        });
        self.current()
    }

    pub fn set_shuffle(&mut self, on: bool) {
        if on == self.shuffle {
            return;
        }
        self.shuffle = on;
        let current = self.current_index();
        self.order = (0..self.items.len()).collect();
        match current {
            Some(c) if on => {
                self.order.swap(0, c);
                self.shuffle_from(1);
                self.pos = Some(0);
            }
            Some(c) => self.pos = Some(c),
            None if on => self.shuffle_from(0),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(n: usize) -> Vec<PathBuf> {
        (0..n).map(|i| PathBuf::from(format!("/{i}"))).collect()
    }

    fn cur(q: &Queue) -> Option<usize> {
        q.current_index()
    }

    #[test]
    fn linear_playback_and_end() {
        let mut q = Queue::new(1);
        q.replace(paths(3), 1);
        assert_eq!(cur(&q), Some(1));
        assert_eq!(q.next(true), Some(&PathBuf::from("/2")));
        assert_eq!(q.next(true), None);
        assert_eq!(cur(&q), None);
    }

    #[test]
    fn repeat_modes() {
        let mut q = Queue::new(1);
        q.replace(paths(2), 1);
        q.repeat = RepeatMode::One;
        q.next(true);
        assert_eq!(cur(&q), Some(1), "repeat-one replays on auto advance");
        q.next(false);
        assert_eq!(cur(&q), Some(0), "manual next moves on");
        q.repeat = RepeatMode::All;
        q.next(true);
        q.next(true);
        assert_eq!(cur(&q), Some(0), "wraps around");
        q.previous();
        assert_eq!(cur(&q), Some(1), "previous wraps too");
    }

    #[test]
    fn previous_stops_at_start() {
        let mut q = Queue::new(1);
        q.replace(paths(3), 0);
        q.previous();
        assert_eq!(cur(&q), Some(0));
    }

    #[test]
    fn shuffle_is_a_permutation_starting_at_current() {
        let mut q = Queue::new(42);
        q.replace(paths(50), 7);
        q.set_shuffle(true);
        assert_eq!(cur(&q), Some(7));
        let mut order = q.play_order();
        assert_eq!(order[0], 7);
        assert_ne!(order, (0..50).collect::<Vec<_>>());
        order.sort();
        assert_eq!(order, (0..50).collect::<Vec<_>>());
        // Plays every track exactly once.
        let mut seen = vec![7];
        while q.next(true).is_some() {
            seen.push(cur(&q).unwrap());
        }
        seen.sort();
        assert_eq!(seen, (0..50).collect::<Vec<_>>());
    }

    #[test]
    fn unshuffle_keeps_current() {
        let mut q = Queue::new(3);
        q.replace(paths(10), 0);
        q.set_shuffle(true);
        q.next(false);
        let c = cur(&q).unwrap();
        q.set_shuffle(false);
        assert_eq!(cur(&q), Some(c));
        assert_eq!(q.play_order(), (c..10).collect::<Vec<_>>());
    }

    #[test]
    fn play_next_and_enqueue() {
        let mut q = Queue::new(1);
        q.replace(paths(3), 0);
        q.play_next(vec!["/a".into(), "/b".into()]);
        q.enqueue(vec!["/z".into()]);
        let names: Vec<_> = q.play_order().iter().map(|&i| q.items()[i].display().to_string()).collect();
        assert_eq!(names, ["/0", "/a", "/b", "/1", "/2", "/z"]);
        // Same under shuffle: play-next still comes next.
        let mut q = Queue::new(9);
        q.replace(paths(5), 2);
        q.set_shuffle(true);
        q.play_next(vec!["/next".into()]);
        q.next(false);
        assert_eq!(q.current().unwrap(), &PathBuf::from("/next"));
        q.enqueue(paths(3));
        let mut o = q.play_order();
        o.sort();
        o.dedup();
        assert_eq!(o.len(), 9 - 1, "play order covers remaining tracks once");
    }

    #[test]
    fn remove_and_move() {
        let mut q = Queue::new(1);
        q.replace(paths(4), 2);
        assert!(!q.remove(0));
        assert_eq!(q.current().unwrap(), &PathBuf::from("/2"));
        assert!(q.remove(1)); // "/2" is now index 1
        assert_eq!(q.current().unwrap(), &PathBuf::from("/3"));
        q.replace(paths(4), 0);
        q.move_item(0, 3);
        assert_eq!(q.items()[3], PathBuf::from("/0"));
        assert_eq!(cur(&q), Some(3), "current follows the moved item");
        q.move_item(3, 1);
        assert_eq!(q.items()[1], PathBuf::from("/0"));
        assert_eq!(cur(&q), Some(1));
        // Removing the last current track ends the queue.
        q.replace(paths(2), 1);
        assert!(q.remove(1));
        assert_eq!(cur(&q), None);
    }

    #[test]
    fn jump() {
        let mut q = Queue::new(1);
        q.replace(paths(5), 0);
        q.set_shuffle(true);
        q.jump(3);
        assert_eq!(cur(&q), Some(3));
        assert!(q.jump(99).is_none());
    }
}
