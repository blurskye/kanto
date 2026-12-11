use kanto_contracts::browser::BrowserVideoPart;
use kanto_live::stream::MAX_BACKLOG;
use std::collections::VecDeque;

/// Units not yet submitted to WebCodecs. The stream reader never waits for a slot.
pub(super) struct Backlog<T> {
    config: Option<T>,
    pictures: VecDeque<(BrowserVideoPart, T)>,
    waiting_for_key: bool,
    restart: bool,
    needs_key: bool,
}

impl<T> Default for Backlog<T> {
    fn default() -> Self {
        Self {
            config: None,
            pictures: VecDeque::new(),
            waiting_for_key: true,
            restart: false,
            needs_key: false,
        }
    }
}

impl<T> Backlog<T> {
    pub(super) fn push(&mut self, part: BrowserVideoPart, value: T) {
        match part {
            BrowserVideoPart::Config => {
                self.pictures.clear();
                self.waiting_for_key = true;
                self.config = Some(value);
            }
            BrowserVideoPart::Key => {
                self.restart |= !self.pictures.is_empty();
                self.pictures.clear();
                self.waiting_for_key = false;
                self.needs_key = false;
                self.pictures.push_back((part, value));
            }
            BrowserVideoPart::Delta if self.waiting_for_key => {}
            BrowserVideoPart::Delta if self.pictures.len() >= MAX_BACKLOG => self.lose(),
            BrowserVideoPart::Delta => self.pictures.push_back((part, value)),
        }
    }

    /// Keep the latest configuration even if none of the pictures using it survived.
    pub(super) fn reset(&mut self) {
        self.pictures.clear();
        self.waiting_for_key = true;
        self.restart = true;
        self.needs_key = false;
    }

    /// A decoder failure or overflow needs a new key even if the first request is
    /// throttled. Subsequent stream parts can retry it without submitting deltas.
    pub(super) fn lose(&mut self) {
        self.reset();
        self.needs_key = true;
    }

    /// Closing WebCodecs also drops the pictures submitted to it before the new key.
    pub(super) fn take_restart(&mut self) -> bool {
        std::mem::take(&mut self.restart)
    }

    pub(super) fn needs_key(&self) -> bool {
        self.needs_key
    }

    pub(super) fn is_empty(&self) -> bool {
        self.config.is_none() && self.pictures.is_empty()
    }

    pub(super) fn first_picture(&self) -> Option<(BrowserVideoPart, &T)> {
        self.pictures.front().map(|(part, value)| (*part, value))
    }

    pub(super) fn pop(&mut self) -> Option<(BrowserVideoPart, T)> {
        self.config
            .take()
            .map(|value| (BrowserVideoPart::Config, value))
            .or_else(|| self.pictures.pop_front())
    }
}

/// No frame is taken until the canvas is about to draw it synchronously.
pub(super) struct Latest<T> {
    ready: Option<T>,
    replaced: u32,
}

impl<T> Default for Latest<T> {
    fn default() -> Self {
        Self {
            ready: None,
            replaced: 0,
        }
    }
}

impl<T> Latest<T> {
    pub(super) fn offer(&mut self, frame: T) {
        if self.ready.replace(frame).is_some() {
            self.replaced += 1;
        }
    }

    pub(super) fn take(&mut self) -> Option<(T, u32)> {
        Some((self.ready.take()?, std::mem::take(&mut self.replaced)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_live::stream::KeyArrival;
    use BrowserVideoPart::{Config, Delta, Key};

    #[test]
    fn each_ready_picture_can_be_painted_even_with_pictures_waiting_to_decode() {
        let mut queue = Backlog::default();
        queue.push(Key, 0);
        for frame in 1..=10 {
            queue.push(Delta, frame);
        }
        let mut display = Latest::default();
        for frame in 0..=10 {
            let (_, decoded) = queue.pop().unwrap();
            display.offer(decoded);
            assert_eq!(display.take(), Some((frame, 0)));
        }
    }

    #[test]
    fn later_output_replaces_only_the_untaken_picture() {
        let mut display = Latest::default();
        display.offer(1);
        let taken_for_paint = display.take();
        display.offer(2);
        display.offer(3);
        assert_eq!(taken_for_paint, Some((1, 0)));
        assert_eq!(display.take(), Some((3, 1)));
    }

    #[test]
    fn parts_before_a_queued_key_are_dropped_without_decoding() {
        let mut queue = Backlog::default();
        queue.push(Config, 0);
        queue.push(Key, 1);
        queue.push(Delta, 2);
        queue.push(Key, 3);
        queue.push(Delta, 4);
        assert!(queue.take_restart());
        assert!(!queue.needs_key());
        assert_eq!(queue.pop(), Some((Config, 0)));
        assert_eq!(queue.pop(), Some((Key, 3)));
        assert_eq!(queue.pop(), Some((Delta, 4)));
        assert!(queue.first_picture().is_none());
    }

    #[test]
    fn overflow_discards_the_backlog_until_a_new_key_without_blocking() {
        let mut queue = Backlog::default();
        queue.push(Config, 0);
        queue.push(Key, 1);
        for i in 0..MAX_BACKLOG + 5 {
            queue.push(Delta, i + 2);
        }
        assert!(queue.take_restart());
        assert!(queue.needs_key());
        assert_eq!(queue.pop(), Some((Config, 0)));
        assert!(queue.is_empty());
        assert_eq!(queue.pop(), None);
        assert!(!queue.take_restart());
        assert!(queue.needs_key());
        queue.push(Delta, 99);
        assert!(queue.is_empty());
        assert!(queue.needs_key());
        queue.push(Key, 100);
        assert_eq!(queue.pop(), Some((Key, 100)));
        assert!(!queue.needs_key());
    }

    #[test]
    fn waiting_longer_than_a_new_key_takes_makes_a_request_worthwhile() {
        let mut keys = KeyArrival::default();
        assert!(!keys.worth_it(100_000));
        keys.asked(1_000);
        keys.keyed(51_000);
        let mut queue = Backlog::default();
        queue.push(Key, 60_000);
        let (_, received) = queue.first_picture().unwrap();
        assert!(!keys.worth_it(110_000u64 - received));
        assert!(keys.worth_it(110_001u64 - received));
    }
}
