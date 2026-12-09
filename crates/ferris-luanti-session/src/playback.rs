//! How far the objects' animations have played.

use std::collections::HashMap;
use std::time::Duration;

use ferris_luanti_proto::object::{ObjectCommand, TrackId};

/// For each object and track: the frames gone by when its speed last
/// changed, the speed since, and when that was.
#[derive(Debug, Default)]
pub(crate) struct Playback {
    tracks: HashMap<u16, HashMap<TrackId, (f64, f32, Duration)>>,
}

impl Playback {
    pub(crate) fn follow(&mut self, id: u16, command: &ObjectCommand, now: Duration) {
        match command {
            ObjectCommand::SetAnimation { track, animation } => {
                let tracks = self.tracks.entry(id).or_default();
                tracks.insert(track.clone(), (0.0, animation.fps, now));
            }
            ObjectCommand::SetAnimationSpeed { track, fps } => {
                if let Some(playing) = self.tracks.get_mut(&id).and_then(|t| t.get_mut(track)) {
                    *playing = (gone(*playing, now), *fps, now);
                }
            }
            ObjectCommand::StopAnimation { track } => {
                if let Some(tracks) = self.tracks.get_mut(&id) {
                    tracks.remove(track);
                }
            }
            _ => {}
        }
    }

    /// Forgets an object that is gone, or whose id is used anew.
    pub(crate) fn forget(&mut self, id: u16) {
        self.tracks.remove(&id);
    }

    pub(crate) fn gone(&self, id: u16, track: &TrackId, now: Duration) -> Option<f32> {
        let playing = self.tracks.get(&id)?.get(track)?;
        Some(gone(*playing, now) as f32)
    }
}

fn gone((before, fps, since): (f64, f32, Duration), now: Duration) -> f64 {
    before + f64::from(fps) * now.saturating_sub(since).as_secs_f64()
}
