//! Small deterministic tween used by the native Windows controls.
pub const FULL: u16 = 1024;

#[derive(Clone, Copy, Default)]
pub struct Tween {
    from: u16,
    to: u16,
    start: u64,
    duration: u64,
}
impl Tween {
    pub fn value(&self, now: u64) -> u16 {
        let elapsed = now.saturating_sub(self.start);
        if elapsed >= self.duration {
            return self.to;
        }
        let remaining = self.duration - elapsed;
        let weight = remaining * remaining;
        let divisor = self.duration * self.duration;
        ((u64::from(self.from) * weight + u64::from(self.to) * (divisor - weight)) / divisor) as u16
    }
    pub fn target(&mut self, to: u16, now: u64, duration: u64) -> bool {
        let to = to.min(FULL);
        if self.to == to && duration != 0 {
            return false;
        }
        let from = self.value(now);
        if self.to == to && from == to {
            return false;
        }
        *self = Self {
            from,
            to,
            start: now,
            duration: if from == to { 0 } else { duration.min(1000) },
        };
        true
    }
    pub fn active(&self, now: u64) -> bool {
        now.saturating_sub(self.start) < self.duration
    }
    pub fn finish(&mut self) {
        self.duration = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enter_and_leave_have_continuous_values() {
        let mut t = Tween::default();
        assert!(t.target(FULL, 10, 160));
        assert_eq!(t.value(10), 0);
        let v = t.value(70);
        assert!((1..FULL).contains(&v));
        assert!(!t.target(FULL, 70, 160)); // repeated mouse messages don't restart the animation
        t.target(0, 70, 160);
        assert_eq!(t.value(70), v);
        assert_eq!(t.value(230), 0);
        assert!(!t.active(230));
    }
    #[test]
    fn reduced_motion_snaps_including_running_animation() {
        let mut t = Tween::default();
        t.target(FULL, 30, 140);
        assert!(t.active(31));
        t.finish();
        assert_eq!(t.value(31), FULL);
        assert!(!t.active(31));
        t.target(42, 40, 0);
        assert_eq!(t.value(40), 42);
    }
    #[test]
    fn tween_is_monotonic_and_handles_clock_boundaries() {
        let mut t = Tween::default();
        t.target(FULL, 50, 120);
        assert_eq!(t.value(49), 0);
        assert!((50..170).all(|n| t.value(n) <= t.value(n + 1)));
        assert_eq!(t.value(u64::MAX), FULL);
    }
}
