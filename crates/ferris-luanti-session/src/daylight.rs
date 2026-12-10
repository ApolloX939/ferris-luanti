//! The time of day and the light the server says there is.

use std::time::Duration;

use ferris_luanti_proto::message::{Lighting, ToClient};

/// Steps in a day (`/time` counts in these): 0 is midnight, 12000 noon.
const DAY: u16 = 24_000;

#[derive(Debug, Default)]
pub(crate) struct Daylight {
    /// The time last sent, how fast it runs and when it came.
    time: Option<(u16, f32, Duration)>,
    /// The sunlight a mod fixed, as a fraction of 65536.
    fixed: Option<u16>,
    pub(crate) lighting: Lighting,
}

impl Daylight {
    pub(crate) fn follow(&mut self, message: &ToClient, now: Duration) {
        match *message {
            ToClient::TimeOfDay { time, speed } => self.time = Some((time % DAY, speed, now)),
            ToClient::DayNightOverride { enabled, ratio } => {
                self.fixed = enabled.then_some(ratio);
            }
            ToClient::Lighting(lighting) => self.lighting = lighting,
            _ => {}
        }
    }

    /// The server sends the time every few seconds; in between it runs on at
    /// the server's speed, as in Luanti's client.
    pub(crate) fn time_of_day(&self, now: Duration) -> Option<u16> {
        self.time.map(|(time, speed, since)| {
            // `speed` game seconds a second, 86400 of them to a day
            let passed = now.saturating_sub(since).as_secs_f64() * f64::from(speed.max(0.0));
            let steps = passed * f64::from(DAY) / 86_400.0;
            ((f64::from(time) + steps) % f64::from(DAY)) as u16
        })
    }

    /// The time of day at `now` and how fast it runs, once the server has
    /// said.
    pub(crate) fn time(&self, now: Duration) -> Option<(u16, f32)> {
        let (_, speed, _) = self.time?;
        Some((self.time_of_day(now)?, speed))
    }

    /// The brightness a mod fixed, as it was sent.
    pub(crate) fn fixed(&self) -> Option<u16> {
        self.fixed
    }

    pub(crate) fn day_night_ratio(&self, now: Duration) -> u16 {
        if let Some(fixed) = self.fixed {
            return (u32::from(fixed) * 1000 / 65_536) as u16;
        }
        self.time_of_day(now).map_or(1000, ratio_at)
    }
}

/// How bright sunlight is at a time of day, from 0 to 1000
/// (`time_to_daynight_ratio`).
fn ratio_at(time: u16) -> u16 {
    /// Dawn: the time and the brightness. Dusk mirrors it.
    const DAWN: [(u16, u16); 9] = [
        (4375, 175),
        (4625, 175),
        (4875, 250),
        (5125, 350),
        (5375, 500),
        (5625, 675),
        (5875, 875),
        (6125, 1000),
        (6375, 1000),
    ];
    let time = if time > DAY / 2 { DAY - time } else { time };
    if time <= 4625 {
        return 175;
    }
    DAWN.windows(2)
        .find(|pair| time < pair[1].0)
        .map_or(1000, |pair| {
            let ((from, dim), (to, bright)) = (pair[0], pair[1]);
            let part = u32::from(time - from);
            let whole = u32::from(to - from);
            ((u32::from(bright) * part + u32::from(dim) * (whole - part)) / whole) as u16
        })
}
