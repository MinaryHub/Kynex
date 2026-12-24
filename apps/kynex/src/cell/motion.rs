//! How a vehicle gets up to speed and stops: at one pull away and one
//! braking, its speed between them its own. Worked out in closed form, so
//! that where it is at a time and when it is at a place are exact, whatever
//! the step — and worked out again from anywhere on the way, the same.

/// On the way to a place where it must stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// Its speed now, and at most, metres a second.
    pub v: f64,
    pub top: f64,
    /// What it pulls away and brakes at, metres a second each second (0: at
    /// once).
    pub accel: f64,
    /// How far it is to where it must stand.
    pub to: f64,
}

/// The three stretches of the way: speeding up, at speed, braking — how
/// long each takes, and the speed between.
struct Stretches {
    up: f64,
    level: f64,
    down: f64,
    peak: f64,
    /// Its braking: its own, or harder where it would run past.
    brake: f64,
}

impl Motion {
    fn stretches(&self) -> Stretches {
        let (v, a, to) = (self.v.min(self.top), self.accel, self.to.max(0.0));
        // Already where it must brake, or past it.
        if v * v / 2.0 >= a * to {
            let brake = if to > 0.0 {
                v * v / 2.0 / to
            } else {
                f64::INFINITY
            };
            return Stretches {
                up: 0.0,
                level: 0.0,
                down: if v > 0.0 && to > 0.0 { v / brake } else { 0.0 },
                peak: v,
                brake,
            };
        }
        let peak = (a * to + v * v / 2.0).sqrt().min(self.top);
        let up = (peak - v) / a;
        let level = (to - (peak * peak - v * v / 2.0) / a).max(0.0) / peak;
        Stretches {
            up,
            level,
            down: peak / a,
            peak,
            brake: a,
        }
    }

    /// Seconds until it must begin to brake.
    pub fn brakes_in(&self) -> f64 {
        if self.accel <= 0.0 {
            return self.to / self.top;
        }
        let s = self.stretches();
        s.up + s.level
    }

    /// How far on it is after `t` seconds, and how fast it goes then.
    pub fn after(&self, t: f64) -> (f64, f64) {
        if self.accel <= 0.0 {
            let far = self.top * t;
            return if far >= self.to {
                (self.to, 0.0)
            } else {
                (far, self.top)
            };
        }
        let v = self.v.min(self.top);
        let s = self.stretches();
        if t < s.up {
            return (v * t + self.accel * t * t / 2.0, v + self.accel * t);
        }
        let climbed = (v + s.peak) / 2.0 * s.up;
        let t = t - s.up;
        if t < s.level {
            return (climbed + s.peak * t, s.peak);
        }
        let t = t - s.level;
        if t < s.down {
            let left = s.down - t;
            return (self.to - s.brake * left * left / 2.0, s.brake * left);
        }
        (self.to, 0.0)
    }

    /// Seconds until it is `far` on, no further than where it stands.
    pub fn reaches(&self, far: f64) -> f64 {
        let far = far.min(self.to);
        if far <= 0.0 {
            return 0.0;
        }
        if self.accel <= 0.0 {
            return far / self.top;
        }
        let v = self.v.min(self.top);
        let s = self.stretches();
        let climbed = (v + s.peak) / 2.0 * s.up;
        if far < climbed {
            return ((v * v + 2.0 * self.accel * far).sqrt() - v) / self.accel;
        }
        let level = climbed + s.peak * s.level;
        if far < level {
            return s.up + (far - climbed) / s.peak;
        }
        // Braking: as long before its stand as it is short of it.
        let short = (2.0 * (self.to - far) / s.brake).max(0.0).sqrt();
        s.up + s.level + s.down - short.min(s.down)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn way(v: f64, accel: f64, to: f64) -> Motion {
        Motion {
            v,
            top: 1.5,
            accel,
            to,
        }
    }

    #[test]
    fn it_gets_up_to_speed_goes_on_and_stands_where_it_must() {
        // 1.5 m/s at 0.5 m/s²: 3 s and 2.25 m to speed, as much to stand;
        // 5.5 m between at speed.
        let m = way(0.0, 0.5, 10.0);
        let whole = 3.0 + 5.5 / 1.5 + 3.0;
        assert!((m.reaches(10.0) - whole).abs() < 1e-9);
        assert_eq!(m.after(whole + 1.0), (10.0, 0.0));
        let (far, v) = m.after(3.0);
        assert!((far - 2.25).abs() < 1e-9 && (v - 1.5).abs() < 1e-9);
        assert!((m.brakes_in() - (3.0 + 5.5 / 1.5)).abs() < 1e-9);
        // Too short to get to speed: up and straight down again.
        let short = way(0.0, 0.5, 2.0);
        assert!((short.reaches(2.0) - 4.0).abs() < 1e-9);
        assert!((short.after(2.0).1 - 1.0).abs() < 1e-9);
        // With no pull of its own to mind, at speed at once.
        let at_once = way(0.0, 0.0, 3.0);
        assert_eq!(at_once.reaches(3.0), 2.0);
        assert_eq!(at_once.after(1.0), (1.5, 1.5));
    }

    #[test]
    fn looked_at_again_on_its_way_it_is_where_it_would_have_been() {
        for m in [way(0.0, 0.5, 10.0), way(0.7, 0.8, 3.0), way(1.5, 0.4, 2.9)] {
            let whole = m.reaches(m.to);
            for part in [0.1, 0.37, 0.5, 0.8, 0.95] {
                let (far, v) = m.after(whole * part);
                assert!((m.reaches(far) - whole * part).abs() < 1e-6, "{m:?} {part}");
                let rest = Motion {
                    v,
                    to: m.to - far,
                    ..m
                };
                let left = rest.reaches(rest.to);
                assert!((left - whole * (1.0 - part)).abs() < 1e-6, "{m:?} {part}");
            }
        }
    }

    #[test]
    fn what_cannot_stop_in_time_brakes_harder() {
        // At 1.5 m/s with a metre to go, 0.5 m/s² would take 2.25 m.
        let m = way(1.5, 0.5, 1.0);
        assert_eq!(m.brakes_in(), 0.0);
        assert!((m.reaches(1.0) - 2.0 / 1.5).abs() < 1e-9);
        assert_eq!(m.after(5.0), (1.0, 0.0));
        assert_eq!(way(0.0, 0.5, 0.0).reaches(0.0), 0.0);
    }
}
