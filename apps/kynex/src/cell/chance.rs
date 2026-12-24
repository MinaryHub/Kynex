//! Chance: the random numbers a process flow is worked out with, the times
//! drawn from them, and the distribution measured times best fit.
//!
//! Each thing that varies has a stream of its own — this station's times,
//! that one's breakdowns —, drawn from the run's seed. Change one station
//! and the others still have the times they had: two scenarios run with one
//! seed differ by what was changed, not by luck, and far fewer runs tell
//! them apart (common random numbers).

use std::f64::consts::TAU;

use serde_json::{json, Value};

/// A stream of random numbers (SplitMix64): the same for one seed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stream(u64);

/// What a stream is for, at one component.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum For {
    /// A source's waits between parts, and its products.
    Feed,
    Product,
    /// A station's times, breakdowns, repairs and scrap.
    Cycle,
    Fail,
    Repair,
    Scrap,
    /// Which way a part is sent, where it goes any way.
    Way,
}

const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;

fn mixed(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

impl Stream {
    /// The stream for `what` at component `object`, in a run from `seed`.
    pub fn new(seed: u64, object: u64, what: For) -> Self {
        let mut z = mixed(seed.wrapping_add(GOLDEN));
        for part in [object, what as u64 + 1] {
            z = mixed(z ^ part.wrapping_mul(GOLDEN));
        }
        Self(z)
    }

    /// The next number, uniform in (0, 1): never 0, never 1.
    pub fn uniform(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(GOLDEN);
        ((mixed(self.0) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    /// The next, normal about 0 with deviation 1 (Box–Muller).
    fn normal(&mut self) -> f64 {
        let (a, b) = (self.uniform(), self.uniform());
        (-2.0 * a.ln()).sqrt() * (TAU * b).cos()
    }

    /// The next, gamma with shape `k` and scale 1 (Marsaglia and Tsang).
    fn gamma(&mut self, k: f64) -> f64 {
        if k < 1.0 {
            let up = self.gamma(k + 1.0);
            return up * self.uniform().powf(1.0 / k);
        }
        let d = k - 1.0 / 3.0;
        let c = 1.0 / (9.0 * d).sqrt();
        loop {
            let x = self.normal();
            let v = (1.0 + c * x).powi(3);
            if v > 0.0 && self.uniform().ln() < 0.5 * x * x + d - d * v + d * v.ln() {
                return d * v;
            }
        }
    }
}

/// How a time varies about its mean, by number (`Props::dist`), and what
/// its spread is: nothing, half a width, or a standard deviation.
pub const FIXED: u32 = 0;
pub const UNIFORM: u32 = 1;
pub const TRIANGULAR: u32 = 2;
pub const NORMAL: u32 = 3;
pub const EXPONENTIAL: u32 = 4;
pub const LOGNORMAL: u32 = 5;
pub const GAMMA: u32 = 6;
pub const WEIBULL: u32 = 7;
/// The last of them.
pub const LAST: u32 = WEIBULL;

/// A time about `mean`, varying as `dist` says with `spread`; never below
/// zero.
pub fn draw(from: &mut Stream, mean: f64, dist: u32, spread: f64) -> f64 {
    // A mean of nothing, or — for those with a deviation of their own — no
    // spread: just the mean.
    if mean <= 0.0 || (dist > EXPONENTIAL && spread <= 0.0) {
        return mean.max(0.0);
    }
    let x = match dist {
        UNIFORM => mean + spread * (2.0 * from.uniform() - 1.0),
        TRIANGULAR => mean + spread * (from.uniform() - from.uniform()),
        NORMAL => mean + spread * from.normal(),
        EXPONENTIAL => -mean * from.uniform().ln(),
        LOGNORMAL => {
            let (mu, sigma) = lognormal(mean, spread);
            (mu + sigma * from.normal()).exp()
        }
        GAMMA => {
            let k = (mean / spread).powi(2);
            from.gamma(k) * mean / k
        }
        WEIBULL => weibull(from, mean, weibull_shape(spread / mean)),
        _ => mean,
    };
    x.max(0.0)
}

/// A Weibull time of mean `mean` and shape `shape`: under 1 it fails young,
/// 1 whenever (the exponential), over 1 as it wears out.
pub fn weibull(from: &mut Stream, mean: f64, shape: f64) -> f64 {
    mean / gamma(1.0 + 1.0 / shape) * (-from.uniform().ln()).powf(1.0 / shape)
}

/// The logarithm's mean and deviation of a lognormal of mean `mean` and
/// deviation `sd`.
fn lognormal(mean: f64, sd: f64) -> (f64, f64) {
    let s2 = (1.0 + (sd / mean).powi(2)).ln();
    (mean.ln() - s2 / 2.0, s2.sqrt())
}

/// The shape of the Weibull whose deviation is `cv` of its mean: found by
/// halving, the one falling as the other grows.
fn weibull_shape(cv: f64) -> f64 {
    let of = |k: f64| {
        // By logarithms: Γ(1 + 2/k) is past counting at a small shape.
        (ln_gamma(1.0 + 2.0 / k) - 2.0 * ln_gamma(1.0 + 1.0 / k)).exp() - 1.0
    };
    let (mut lo, mut hi) = (0.1f64, 200.0f64);
    for _ in 0..60 {
        let mid = (lo * hi).sqrt();
        if of(mid) > cv * cv {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo * hi).sqrt()
}

/// ln Γ(x), for x above 0 (Lanczos).
fn ln_gamma(x: f64) -> f64 {
    const C: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    if x < 0.5 {
        return (std::f64::consts::PI / (std::f64::consts::PI * x).sin()).ln() - ln_gamma(1.0 - x);
    }
    let x = x - 1.0;
    let a = C
        .iter()
        .enumerate()
        .skip(1)
        .fold(C[0], |a, (i, c)| a + c / (x + i as f64));
    let t = x + 7.5;
    0.5 * TAU.ln() + (x + 0.5) * t.ln() - t + a.ln()
}

fn gamma(x: f64) -> f64 {
    ln_gamma(x).exp()
}

/// The share of a gamma of shape `k` and scale 1 below `x`: the regularised
/// incomplete gamma function, by its series or its continued fraction,
/// whichever settles sooner there.
fn gamma_below(k: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let front = (k * x.ln() - x - ln_gamma(k)).exp();
    if x < k + 1.0 {
        let (mut term, mut sum, mut n) = (1.0 / k, 1.0 / k, k);
        for _ in 0..1000 {
            n += 1.0;
            term *= x / n;
            sum += term;
            if term < sum * 1e-14 {
                break;
            }
        }
        return (front * sum).min(1.0);
    }
    let tiny = 1e-300;
    let mut b = x + 1.0 - k;
    let mut c = 1.0 / tiny;
    let mut d = 1.0 / b;
    let mut h = d;
    for i in 1..1000 {
        let an = -(i as f64) * (i as f64 - k);
        b += 2.0;
        d = an * d + b;
        d = 1.0 / if d.abs() < tiny { tiny } else { d };
        c = b + an / c;
        c = if c.abs() < tiny { tiny } else { c };
        h *= d * c;
        if (d * c - 1.0).abs() < 1e-14 {
            break;
        }
    }
    (1.0 - front * h).clamp(0.0, 1.0)
}

/// The share of a normal of mean 0 and deviation 1 below `z`.
fn normal_below(z: f64) -> f64 {
    let half = gamma_below(0.5, z * z / 2.0) / 2.0;
    if z < 0.0 {
        0.5 - half
    } else {
        0.5 + half
    }
}

/// The share of times below `x`, varying about `mean` as `dist` says with
/// `spread`.
pub fn below(x: f64, mean: f64, dist: u32, spread: f64) -> f64 {
    let step = || if x >= mean { 1.0 } else { 0.0 };
    if mean <= 0.0 || (dist != EXPONENTIAL && spread <= 0.0) {
        return step();
    }
    match dist {
        UNIFORM => ((x - mean + spread) / (2.0 * spread)).clamp(0.0, 1.0),
        TRIANGULAR => {
            let u = ((x - mean) / spread).clamp(-1.0, 1.0);
            if u < 0.0 {
                (1.0 + u).powi(2) / 2.0
            } else {
                1.0 - (1.0 - u).powi(2) / 2.0
            }
        }
        NORMAL => normal_below((x - mean) / spread),
        EXPONENTIAL => 1.0 - (-x.max(0.0) / mean).exp(),
        LOGNORMAL if x <= 0.0 => 0.0,
        LOGNORMAL => {
            let (mu, sigma) = lognormal(mean, spread);
            normal_below((x.ln() - mu) / sigma)
        }
        GAMMA => {
            let k = (mean / spread).powi(2);
            gamma_below(k, x * k / mean)
        }
        WEIBULL => {
            let k = weibull_shape(spread / mean);
            1.0 - (-(x.max(0.0) * gamma(1.0 + 1.0 / k) / mean).powf(k)).exp()
        }
        _ => step(),
    }
}

/// How many measured times a fit needs, and takes, at most.
pub const FEWEST_TIMES: usize = 5;
pub const MOST_TIMES: usize = 100_000;

/// The mean and spread that make `xs`, all above 0, likeliest: for those
/// distributions where a few long times pull the mean and deviation of what
/// was measured away from what most of it says.
fn likeliest(xs: &[f64], dist: u32) -> Option<(f64, f64)> {
    let n = xs.len() as f64;
    let mean = xs.iter().sum::<f64>() / n;
    let logs = xs.iter().map(|x| x.ln()).sum::<f64>() / n;
    let found = match dist {
        LOGNORMAL => {
            let s2 = xs.iter().map(|x| (x.ln() - logs).powi(2)).sum::<f64>() / (n - 1.0);
            let mean = (logs + s2 / 2.0).exp();
            (mean, mean * (s2.exp() - 1.0).sqrt())
        }
        // Its shape by Minka's closed form, right to a hundredth or two.
        GAMMA => {
            let s = mean.ln() - logs;
            let k = (3.0 - s + ((s - 3.0).powi(2) + 24.0 * s).sqrt()) / (12.0 * s);
            (mean, mean / k.sqrt())
        }
        // Its shape by halving. Of the times over the longest, whose powers
        // never run away.
        WEIBULL => {
            let most = xs.iter().copied().fold(0.0, f64::max);
            let powers = |k: f64| {
                xs.iter().fold((0.0, 0.0), |(sum, by_log), x| {
                    let l = (x / most).ln();
                    let p = (k * l).exp();
                    (sum + p, by_log + p * l)
                })
            };
            let (mut lo, mut hi) = (0.1f64, 200.0f64);
            for _ in 0..40 {
                let mid = (lo * hi).sqrt();
                let (sum, by_log) = powers(mid);
                if by_log / sum - 1.0 / mid < logs - most.ln() {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let k = (lo * hi).sqrt();
            let mean = most * (powers(k).0 / n).powf(1.0 / k) * gamma(1.0 + 1.0 / k);
            let cv2 = (ln_gamma(1.0 + 2.0 / k) - 2.0 * ln_gamma(1.0 + 1.0 / k)).exp() - 1.0;
            (mean, mean * cv2.sqrt())
        }
        _ => return None,
    };
    (found.0.is_finite() && found.1.is_finite() && found.1 > 0.0).then_some(found)
}

/// Which distribution measured `times` best fit: each one tried, with its
/// mean and spread, the best first. Judged by how far the share of them
/// below any time is, at most, from what the distribution says it should
/// be (Kolmogorov and Smirnov's distance); `good` where that is no further
/// than chance would have it, one time in twenty — chance being less far
/// for one made to fit them (Lilliefors and Stephens' limits).
pub fn fit(times: &[f64]) -> Result<Value, String> {
    let mut xs: Vec<f64> = times.to_vec();
    if xs.len() < FEWEST_TIMES {
        return Err(format!("실측 시간이 {FEWEST_TIMES}개 이상 필요합니다"));
    }
    if xs.len() > MOST_TIMES {
        return Err(format!("실측 시간은 {MOST_TIMES}개까지입니다"));
    }
    if xs.iter().any(|x| !x.is_finite() || *x < 0.0) {
        return Err("실측 시간은 0 이상의 숫자여야 합니다".into());
    }
    xs.sort_by(f64::total_cmp);
    let n = xs.len() as f64;
    let mean = xs.iter().sum::<f64>() / n;
    let sd = (xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    if mean <= 0.0 {
        return Err("실측 시간이 모두 0입니다".into());
    }
    // All one time, to a thousandth: it does not vary.
    if sd / mean < 1e-3 {
        return Ok(json!({
            "n": xs.len(), "mean": mean, "sd": sd, "min": xs[0], "max": xs[xs.len() - 1],
            "fits": [{ "dist": FIXED, "mean": mean, "spread": 0.0, "distance": 0.0, "good": true }],
        }));
    }
    let distance = |dist: u32, mean: f64, spread: f64| {
        xs.iter()
            .enumerate()
            .map(|(i, x)| {
                let f = below(*x, mean, dist, spread);
                (f - i as f64 / n).abs().max(((i + 1) as f64 / n - f).abs())
            })
            .fold(0.0, f64::max)
    };
    // The spread that gives each its deviation: half a width of √3 (√6 for
    // the triangle) deviations.
    let mut fits: Vec<(u32, f64, f64, f64)> = [
        (NORMAL, sd),
        (LOGNORMAL, sd),
        (GAMMA, sd),
        (WEIBULL, sd),
        (UNIFORM, sd * 3f64.sqrt()),
        (TRIANGULAR, sd * 6f64.sqrt()),
        (EXPONENTIAL, 0.0),
    ]
    .into_iter()
    .map(|(dist, spread)| {
        let as_measured = (dist, mean, spread, distance(dist, mean, spread));
        let likeliest = (xs[0] > 0.0)
            .then(|| likeliest(&xs, dist))
            .flatten()
            .map(|(mean, spread)| (dist, mean, spread, distance(dist, mean, spread)));
        match likeliest {
            Some(l) if l.3 < as_measured.3 => l,
            _ => as_measured,
        }
    })
    .collect();
    let root = n.sqrt();
    let good = |dist: u32, d: f64| match dist {
        EXPONENTIAL => (d - 0.2 / n) * (root + 0.26 + 0.5 / root) <= 1.094,
        _ => d * (root - 0.01 + 0.85 / root) <= 0.895,
    };
    // The exponential is a gamma and a Weibull too, one whose spread is its
    // mean: they always come as near, their spread there to be fitted. As
    // good as they are, it is the one that says no more than was seen.
    let far = |(dist, _, _, d): &(u32, f64, f64, f64)| match *dist {
        EXPONENTIAL if good(EXPONENTIAL, *d) => d * 0.8,
        _ => *d,
    };
    fits.sort_by(|a, b| far(a).total_cmp(&far(b)));
    Ok(json!({
        "n": xs.len(), "mean": mean, "sd": sd, "min": xs[0], "max": xs[xs.len() - 1],
        "fits": fits.iter().map(|(dist, mean, spread, d)| json!({
            "dist": dist, "mean": mean, "spread": spread, "distance": d, "good": good(*dist, *d),
        })).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(mean: f64, dist: u32, spread: f64, n: usize) -> Vec<f64> {
        let mut s = Stream::new(7, 1, For::Cycle);
        (0..n).map(|_| draw(&mut s, mean, dist, spread)).collect()
    }

    fn mean_sd(xs: &[f64]) -> (f64, f64) {
        let n = xs.len() as f64;
        let m = xs.iter().sum::<f64>() / n;
        (
            m,
            (xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n).sqrt(),
        )
    }

    /// Each distribution has the mean and the deviation it is set to, and
    /// its times fall below any time as often as it says.
    #[test]
    fn times_have_the_mean_and_spread_they_are_set_to() {
        let n = 40_000;
        for (dist, spread, sd) in [
            (UNIFORM, 6.0, 6.0 / 3f64.sqrt()),
            (TRIANGULAR, 6.0, 6.0 / 6f64.sqrt()),
            (NORMAL, 4.0, 4.0),
            (EXPONENTIAL, 0.0, 20.0),
            (LOGNORMAL, 8.0, 8.0),
            (LOGNORMAL, 30.0, 30.0),
            (GAMMA, 5.0, 5.0),
            (GAMMA, 30.0, 30.0),
            (WEIBULL, 5.0, 5.0),
            (WEIBULL, 25.0, 25.0),
        ] {
            let xs = times(20.0, dist, spread, n);
            let (m, s) = mean_sd(&xs);
            assert!((m - 20.0).abs() < 0.6, "{dist} {spread}: mean {m}");
            assert!((s / sd - 1.0).abs() < 0.12, "{dist} {spread}: sd {s}, {sd}");
            for at in [5.0, 15.0, 20.0, 30.0] {
                let share = xs.iter().filter(|x| **x < at).count() as f64 / n as f64;
                let said = below(at, 20.0, dist, spread);
                assert!(
                    (share - said).abs() < 0.012,
                    "{dist} {spread} at {at}: {share}, {said}"
                );
            }
        }
        // No spread, no variation.
        assert!(times(20.0, LOGNORMAL, 0.0, 10).iter().all(|x| *x == 20.0));
        assert_eq!(times(0.0, WEIBULL, 1.0, 1), [0.0]);
    }

    #[test]
    fn the_functions_behind_them_are_right() {
        // Γ(5) = 24, Γ(½) = √π.
        assert!((gamma(5.0) - 24.0).abs() < 1e-9);
        assert!((gamma(0.5) - std::f64::consts::PI.sqrt()).abs() < 1e-9);
        assert!((normal_below(1.959_964) - 0.975).abs() < 1e-6);
        assert!((normal_below(-1.0) - 0.158_655_25).abs() < 1e-6);
        // A gamma of shape 1 is the exponential.
        assert!((gamma_below(1.0, 2.0) - (1.0 - (-2f64).exp())).abs() < 1e-12);
        // So is a Weibull whose deviation is its mean.
        assert!((weibull_shape(1.0) - 1.0).abs() < 1e-9);
        let mut s = Stream::new(1, 1, For::Fail);
        let xs: Vec<f64> = (0..20_000).map(|_| weibull(&mut s, 100.0, 3.0)).collect();
        let (m, sd) = mean_sd(&xs);
        // Shape 3: a deviation 0.363 of the mean.
        assert!(
            (m - 100.0).abs() < 1.0 && (sd - 36.3).abs() < 1.0,
            "{m} {sd}"
        );
    }

    #[test]
    fn measured_times_find_their_distribution() {
        for (dist, spread) in [
            (NORMAL, 3.0),
            (EXPONENTIAL, 0.0),
            (LOGNORMAL, 14.0),
            (GAMMA, 12.0),
            (WEIBULL, 6.0),
            (UNIFORM, 9.0),
        ] {
            let found = fit(&times(20.0, dist, spread, 4000)).unwrap();
            let best = &found["fits"][0];
            assert_eq!(best["dist"], dist, "{found}");
            assert!((best["mean"].as_f64().unwrap() - 20.0).abs() < 1.0);
        }
        // One time among forty far longer than the rest: the likeliest
        // lognormal is pulled by it less than the mean and deviation are.
        let mut odd = times(8.0, LOGNORMAL, 2.0, 40);
        odd.push(60.0);
        let found = fit(&odd).unwrap();
        let fits = found["fits"].as_array().unwrap();
        let log = fits.iter().find(|f| f["dist"] == LOGNORMAL).unwrap();
        let of = |v: &Value| v.as_f64().unwrap();
        assert!(of(&log["mean"]) < of(&found["mean"]), "{found}");
        assert!(of(&log["spread"]) < of(&found["sd"]) / 2.0, "{found}");
        let same = fit(&[12.0; 8]).unwrap();
        assert_eq!(same["fits"][0]["dist"], FIXED);
        assert!(fit(&[1.0, 2.0]).is_err());
        assert!(fit(&[1.0, 2.0, 3.0, 4.0, -5.0]).is_err());
        assert!(fit(&[0.0; 6]).is_err());
    }

    /// Times drawn from a distribution are said to fit it about nineteen
    /// times in twenty, few of them or many; and many normal ones are not
    /// said to be exponential.
    #[test]
    fn a_good_fit_is_one_chance_would_give() {
        for (dist, spread) in [
            (NORMAL, 3.0),
            (EXPONENTIAL, 0.0),
            (LOGNORMAL, 14.0),
            (GAMMA, 12.0),
            (WEIBULL, 6.0),
        ] {
            for n in [20, 400] {
                let runs = 200;
                let good = (0..runs)
                    .filter(|seed| {
                        let mut s = Stream::new(*seed, 1, For::Cycle);
                        let xs: Vec<f64> =
                            (0..n).map(|_| draw(&mut s, 20.0, dist, spread)).collect();
                        let found = fit(&xs).unwrap();
                        let fits = found["fits"].as_array().unwrap();
                        let of = |d: u32| fits.iter().any(|f| f["dist"] == d && f["good"] == true);
                        assert!(dist != NORMAL || n < 400 || !of(EXPONENTIAL));
                        of(dist)
                    })
                    .count() as f64
                    / runs as f64;
                assert!((0.9..=1.0).contains(&good), "{dist} of {n}: {good}");
            }
        }
    }

    #[test]
    fn each_thing_that_varies_has_a_stream_of_its_own() {
        let first = |seed, object, what| Stream::new(seed, object, what).uniform();
        let a = first(1, 10, For::Cycle);
        assert_eq!(a, first(1, 10, For::Cycle));
        for other in [
            first(2, 10, For::Cycle),
            first(1, 11, For::Cycle),
            first(1, 10, For::Fail),
        ] {
            assert!((a - other).abs() > 1e-6);
        }
    }
}
