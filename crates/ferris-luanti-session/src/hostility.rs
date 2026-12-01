//! Learning by observation which entities attack the player.
//!
//! The server says what the player's health is, not what lowered it. So when
//! health drops and nothing the client knows of explains it (a fall it
//! reported, a node that damages or drowns), everything near is suspected, and
//! the blame is shared between them. The score of what is behind it builds up
//! over repeated hits. This is inference and can be wrong: something that is
//! always near when the player is hurt gathers blame too, and so does whatever
//! is near for damage with a cause the client cannot see (a mod's poison or
//! hunger). A program that knows better says so with [`Hostility::mark`].

use std::collections::{BTreeMap, BTreeSet};

/// The distance, in nodes, within which an entity is suspected of a hit.
pub const DEFAULT_RANGE: f32 = 5.0;

/// The suspicion from which a subject is taken to be hostile: two hits for a
/// lone suspect.
pub const DEFAULT_THRESHOLD: f32 = 2.0;

/// What knowledge is about: every entity of a registered name together, or
/// one player.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Subject {
    /// Entities of this registered name, such as `mobs:zombie`.
    Entity(String),
    /// The player of this name.
    Player(String),
}

/// What the program says about a subject, whatever was observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It attacks.
    Hostile,
    /// It does not: it is never blamed.
    Safe,
}

/// What is known about a subject.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Record {
    /// The share of the blame for hits, added up.
    pub suspicion: f32,
    /// How many hits it was near for.
    pub hits: u32,
    /// What the program said, if it did.
    pub verdict: Option<Verdict>,
}

/// What has been learned. It is kept in memory: save [`records`](Self::records)
/// and [`restore`](Self::restore) them to keep it longer.
#[derive(Debug, Clone, PartialEq)]
pub struct Hostility {
    records: BTreeMap<Subject, Record>,
    range: f32,
    threshold: f32,
}

impl Default for Hostility {
    fn default() -> Self {
        Self {
            records: BTreeMap::new(),
            range: DEFAULT_RANGE,
            threshold: DEFAULT_THRESHOLD,
        }
    }
}

impl Hostility {
    /// The distance, in nodes, within which entities are suspected.
    pub fn range(&self) -> f32 {
        self.range
    }

    /// Sets [`range`](Self::range).
    pub fn set_range(&mut self, nodes: f32) {
        self.range = nodes;
    }

    /// Sets the suspicion from which a subject counts as hostile.
    pub fn set_threshold(&mut self, suspicion: f32) {
        self.threshold = suspicion;
    }

    /// Notes an unexplained hit with these near. Each subject counts once, and
    /// those marked [`Verdict::Safe`] take no share.
    pub fn observe_hit(&mut self, near: &[Subject]) {
        let blamed: BTreeSet<&Subject> = near
            .iter()
            .filter(|s| self.verdict(s) != Some(Verdict::Safe))
            .collect();
        let share = 1.0 / blamed.len().max(1) as f32;
        for subject in blamed {
            let record = self.records.entry(subject.clone()).or_default();
            record.suspicion += share;
            record.hits = record.hits.saturating_add(1);
        }
    }

    /// Whether the subject is taken to be hostile: as marked, or by its
    /// suspicion.
    pub fn is_hostile(&self, subject: &Subject) -> bool {
        self.records.get(subject).is_some_and(|r| match r.verdict {
            Some(verdict) => verdict == Verdict::Hostile,
            None => r.suspicion >= self.threshold,
        })
    }

    /// Says what a subject is, which counts over what was observed.
    pub fn mark(&mut self, subject: Subject, verdict: Verdict) {
        self.records.entry(subject).or_default().verdict = Some(verdict);
    }

    /// Drops everything known about a subject.
    pub fn forget(&mut self, subject: &Subject) {
        self.records.remove(subject);
    }

    /// What is known about a subject, if anything.
    pub fn record(&self, subject: &Subject) -> Option<&Record> {
        self.records.get(subject)
    }

    /// Everything known, for saving.
    pub fn records(&self) -> impl Iterator<Item = (&Subject, &Record)> {
        self.records.iter()
    }

    /// Puts back a saved record, replacing what is known of its subject.
    pub fn restore(&mut self, subject: Subject, record: Record) {
        self.records.insert(subject, record);
    }

    fn verdict(&self, subject: &Subject) -> Option<Verdict> {
        self.records.get(subject)?.verdict
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zombie() -> Subject {
        Subject::Entity("mobs:zombie".into())
    }

    fn sheep() -> Subject {
        Subject::Entity("mobs:sheep".into())
    }

    #[test]
    fn a_lone_suspect_is_hostile_after_two_hits() {
        let mut seen = Hostility::default();
        assert!(!seen.is_hostile(&zombie()));
        seen.observe_hit(&[zombie()]);
        assert!(!seen.is_hostile(&zombie()), "one hit may be chance");
        seen.observe_hit(&[zombie()]);
        assert!(seen.is_hostile(&zombie()));
        assert_eq!(seen.record(&zombie()).unwrap().hits, 2);
    }

    #[test]
    fn suspects_share_the_blame_and_one_of_a_kind_counts_once() {
        let mut seen = Hostility::default();
        seen.observe_hit(&[zombie(), zombie(), sheep()]);
        assert_eq!(seen.record(&zombie()).unwrap().suspicion, 0.5);
        assert_eq!(seen.record(&sheep()).unwrap().suspicion, 0.5);
        seen.observe_hit(&[zombie()]);
        seen.observe_hit(&[zombie()]);
        assert!(seen.is_hostile(&zombie()));
        assert!(!seen.is_hostile(&sheep()));
    }

    #[test]
    fn what_the_program_says_overrides_what_was_seen() {
        let mut seen = Hostility::default();
        seen.mark(zombie(), Verdict::Hostile);
        assert!(seen.is_hostile(&zombie()));
        seen.mark(sheep(), Verdict::Safe);
        // a safe one takes no share of the blame
        for _ in 0..5 {
            seen.observe_hit(&[sheep(), Subject::Player("bob".into())]);
        }
        assert!(!seen.is_hostile(&sheep()));
        assert_eq!(
            seen.record(&Subject::Player("bob".into()))
                .unwrap()
                .suspicion,
            5.0
        );
        seen.forget(&zombie());
        assert!(!seen.is_hostile(&zombie()));
    }

    #[test]
    fn records_can_be_saved_and_restored() {
        let mut seen = Hostility::default();
        seen.observe_hit(&[zombie()]);
        seen.mark(sheep(), Verdict::Safe);
        let mut again = Hostility::default();
        for (subject, record) in seen.records() {
            again.restore(subject.clone(), *record);
        }
        assert!(again.records().eq(seen.records()));
    }
}
