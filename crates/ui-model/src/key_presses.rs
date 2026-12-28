//! Which presses of the watched keys are new, for keys where a repeat costs money.
//!
//! egui marks repeats too, but it forgets the keys held down when the window
//! loses the focus or a prompt takes the keyboard, so the next repeat reads as a
//! new press. Contract: the host hands one [`KeyPresses`] per window every key
//! event of every pass, in order, before anything takes one away.

/// What a window heard about the watched keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyHeard<K, M> {
    /// A press or a repeat, with the modifiers held.
    Down(K, M),
    Up(K),
    FocusGained,
    FocusLost,
}

/// The watched keys down in one window, and the new presses of its last pass.
#[derive(Clone, Debug)]
pub struct KeyPresses<K, M> {
    down: Vec<K>,
    fresh: Vec<(K, M)>,
    acting: Vec<(K, M)>,
    /// Keys set aside: while one stays down, its repeats do nothing. Only a
    /// new press takes one off: a window that loses the focus hears a release
    /// of a key still held.
    aside: Vec<K>,
}

impl<K: Copy + PartialEq, M: Copy> KeyPresses<K, M> {
    /// A window first heard from now, with the `watched` keys that `held` says
    /// are down already.
    #[must_use]
    pub fn new(watched: &[K], held: impl Fn(K) -> bool) -> Self {
        let down = watched.iter().copied().filter(|key| held(*key)).collect();
        Self {
            down,
            fresh: Vec::new(),
            acting: Vec::new(),
            aside: Vec::new(),
        }
    }

    /// Read one pass. A key counts as down until its release is heard. When the
    /// focus arrives, a key pressed in the same pass may have been down before
    /// it, so it is not new until it is released; `held` answers for the rest.
    pub fn hear(
        &mut self,
        heard: impl IntoIterator<Item = KeyHeard<K, M>>,
        watched: &[K],
        held: impl Fn(K) -> bool,
    ) {
        self.fresh.clear();
        self.acting.clear();
        // The keys assumed down since the focus arrived, with no event yet.
        let mut assumed: Vec<K> = Vec::new();
        for heard in heard {
            match heard {
                KeyHeard::Down(key, modifiers) if self.down.contains(&key) => {
                    assumed.retain(|other| *other != key);
                    if !self.aside.contains(&key) {
                        self.acting.push((key, modifiers));
                    }
                }
                KeyHeard::Down(key, modifiers) => {
                    self.aside.retain(|other| *other != key);
                    self.down.push(key);
                    self.fresh.push((key, modifiers));
                    self.acting.push((key, modifiers));
                }
                KeyHeard::Up(key) => {
                    self.down.retain(|other| *other != key);
                    assumed.retain(|other| *other != key);
                }
                KeyHeard::FocusGained => {
                    self.down = watched.to_vec();
                    assumed = watched.to_vec();
                }
                KeyHeard::FocusLost => {
                    self.down.clear();
                    assumed.clear();
                }
            }
        }
        self.down.retain(|key| !assumed.contains(key) || held(*key));
    }

    /// The presses of the last pass that were new, in order.
    pub fn fresh(&self) -> impl Iterator<Item = (K, M)> + '_ {
        self.fresh.iter().copied()
    }

    /// Whether a press of `key` the host heard in the last pass is a new one:
    /// never of a key down before it or set aside.
    #[must_use]
    pub fn is_new(&self, key: K) -> bool {
        let heard = |presses: &[(K, M)]| presses.iter().any(|(of, _)| *of == key);
        let known = self.down.contains(&key) || self.aside.contains(&key);
        heard(&self.fresh) || !(known || heard(&self.acting))
    }

    /// The presses and repeats of the last pass, in order, but for the repeats
    /// of a key set aside.
    pub fn acting(&self) -> impl Iterator<Item = (K, M)> + '_ {
        self.acting.iter().copied()
    }

    /// The keys down now.
    #[must_use]
    pub fn down(&self) -> &[K] {
        &self.down
    }

    /// Drop what the last pass heard and set aside the `down` keys, held in
    /// this window or another: each acts again only once it is pressed again.
    pub fn set_aside(&mut self, down: &[K]) {
        self.fresh.clear();
        self.acting.clear();
        for key in down {
            if !self.aside.contains(key) {
                self.aside.push(*key);
            }
        }
    }
}

#[cfg(test)]
#[path = "key_presses_tests.rs"]
mod key_presses_tests;
