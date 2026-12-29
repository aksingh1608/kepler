//! Spoken German vocabulary reviews. Scheduling is independent of the language model.
use serde::{Deserialize, Serialize};

const CARDS: &[(&str, &str)] = &[
    ("the key", "der Schlüssel"),
    ("the kitchen", "die Küche"),
    ("the printer", "der Drucker"),
    ("the room", "das Zimmer"),
    ("the bottle", "die Flasche"),
    ("the cup", "die Tasse"),
    ("the tool", "das Werkzeug"),
    ("the reminder", "die Erinnerung"),
    ("the screen", "der Bildschirm"),
    ("the project", "das Projekt"),
    ("the camera", "die Kamera"),
    ("the cable", "das Kabel"),
];

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Progress {
    reviews: std::collections::BTreeMap<String, Review>,
    pub paused: bool,
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Review {
    streak: u8,
    due: u64,
    attempts: u32,
    correct: u32,
}

impl Progress {
    pub fn next(&self, now: u64) -> Option<&'static str> {
        CARDS
            .iter()
            .find(|(key, _)| self.reviews.get(*key).is_none_or(|r| r.due <= now))
            .map(|c| c.0)
    }

    pub fn grade(&mut self, card: &str, answer: &str, now: u64) -> Option<(bool, &'static str)> {
        let (_, expected) = CARDS.iter().find(|(key, _)| *key == card)?;
        let correct = answer
            .trim_matches(|c: char| !c.is_alphabetic())
            .to_lowercase()
            == expected.to_lowercase();
        let review = self.reviews.entry(card.into()).or_default();
        review.attempts = review.attempts.saturating_add(1);
        let delay = if correct {
            review.correct = review.correct.saturating_add(1);
            review.streak = (review.streak.saturating_add(1)).min(6);
            86_400_000 << (review.streak - 1)
        } else {
            review.streak = 0;
            60_000
        };
        review.due = now.saturating_add(delay);
        Some((correct, expected))
    }

    pub fn score(&self) -> (u64, u64) {
        self.reviews.values().fold((0, 0), |(c, n), r| {
            (c + u64::from(r.correct), n + u64::from(r.attempts))
        })
    }
}

#[test]
fn mistakes_return_before_correct_answers() {
    let mut study = Progress::default();
    let first = study.next(0).unwrap();
    assert_eq!(
        study.grade(first, "DER SCHLÜSSEL.", 0),
        Some((true, "der Schlüssel"))
    );
    let second = study.next(0).unwrap();
    assert!(!study.grade(second, "der Küche", 0).unwrap().0);
    assert_ne!(study.next(59_999), Some(second));
    assert_eq!(study.next(60_000), Some(second));
    assert_eq!(study.score(), (1, 2));
    assert_eq!(study.next(86_400_000), Some(first));
}
