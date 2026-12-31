//! ⌘Y (Ctrl+Y elsewhere): held down, the Meters can be arranged until it's
//! let go; tapped, they can until the next tap.

use std::time::Duration;

/// Held this long, the key is let go of rather than tapped.
const HOLD: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct ArrangeKey {
    /// When it went down, and whether that switched arranging on.
    down: Option<(Duration, bool)>,
}

impl ArrangeKey {
    /// The key went down, or repeats while it's held. What arranging
    /// switches to, if it does.
    pub fn press(&mut self, arranging: bool, now: Duration) -> Option<bool> {
        if self.down.is_some() {
            return None;
        }
        self.down = Some((now, !arranging));
        Some(!arranging)
    }

    pub fn is_down(&self) -> bool {
        self.down.is_some()
    }

    /// The key, or its ⌘, went up. What arranging switches to, if it does.
    pub fn release(&mut self, now: Duration) -> Option<bool> {
        let (at, switched_on) = self.down.take()?;
        (switched_on && now.saturating_sub(at) >= HOLD).then_some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn held_it_arranges_until_let_go() {
        let mut key = ArrangeKey::default();
        assert_eq!(key.press(false, ms(0)), Some(true));
        // The keyboard repeats it.
        assert_eq!(key.press(true, ms(500)), None);
        assert_eq!(key.press(true, ms(530)), None);
        assert_eq!(key.release(ms(2_000)), Some(false));
        assert_eq!(key.release(ms(2_010)), None);
    }

    #[test]
    fn tapped_it_stays_on_until_the_next_tap() {
        let mut key = ArrangeKey::default();
        assert_eq!(key.press(false, ms(0)), Some(true));
        assert_eq!(key.release(ms(120)), None);
        assert_eq!(key.press(true, ms(5_000)), Some(false));
        // Off already: held on, letting go changes nothing.
        assert_eq!(key.release(ms(9_000)), None);
    }
}
