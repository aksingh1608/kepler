use crate::Assistant;
use anyhow::Result;
use memory::Reminder;

fn duration(word: &str, unit: &str) -> Option<u64> {
    let count: u64 = match word {
        "one" | "a" | "ein" | "einer" | "eine" => 1,
        "two" | "zwei" => 2,
        "three" | "drei" => 3,
        "four" | "vier" => 4,
        "five" | "fünf" => 5,
        "ten" | "zehn" => 10,
        "fifteen" | "fünfzehn" => 15,
        "thirty" | "dreißig" => 30,
        _ => word.parse().ok()?,
    };
    let ms = match unit.trim_end_matches([',', '.']) {
        "second" | "seconds" | "sekunde" | "sekunden" => 1000,
        "minute" | "minutes" | "minuten" => 60_000,
        "hour" | "hours" | "stunde" | "stunden" => 3_600_000,
        "day" | "days" | "tag" | "tagen" => 86_400_000,
        _ => return None,
    };
    count
        .checked_mul(ms)
        .filter(|n| (1000..=2_592_000_000).contains(n))
}

fn reminder(text: &str, now: u64, german: bool) -> Option<Reminder> {
    let mut parts = text.split_whitespace().skip(3);
    let delay = duration(parts.next()?, parts.next()?)?;
    let task = parts.collect::<Vec<_>>().join(" ");
    let task = task.trim_start_matches([',', ' ']);
    let task = task
        .strip_prefix("to ")
        .or_else(|| task.strip_prefix("an "))
        .unwrap_or(task);
    if task.is_empty() || task.chars().count() > 300 {
        return None;
    }
    let message = if german {
        format!("Erinnerung. {task}")
    } else {
        format!("Reminder. {task}")
    };
    Some(Reminder {
        due_ms: now.checked_add(delay)?,
        message,
    })
}

pub fn german(text: &str) -> bool {
    [
        "wo ",
        "was ",
        "wie ",
        "erinnere ",
        "merke ",
        "vergiss ",
        "zeige ",
        "zeig ",
        "sag ",
        "suche ",
        "finde ",
        "lerne ",
        "übe ",
        "korrigiere ",
        "sprich ",
        "scanne ",
        "räume ",
        "meine ",
        "lösche ",
        "beende ",
        "deutsch",
        "hör ",
        "auf deutsch",
        "bitte auf deutsch",
        "überprüfe ",
    ]
    .iter()
    .any(|p| text.starts_with(p))
}

#[derive(Default)]
pub struct Skills {
    quiz: Option<&'static str>,
    confirm_clear: bool,
}

impl Skills {
    pub fn handle(
        &mut self,
        a: &Assistant,
        input: &str,
        now: u64,
        de: bool,
    ) -> Result<Option<String>> {
        let store = &a.store;
        let clean = input.trim().trim_end_matches(['.', '!', '?']);
        let lower = clean.to_lowercase();
        let text = lower.as_str();
        let say = |en: &str, ger: &str| if de { ger.to_owned() } else { en.to_owned() };
        let confirm = std::mem::take(&mut self.confirm_clear);
        let response = match text {
            "forget everything" | "vergiss alles" => {
                self.confirm_clear = true;
                say(
                    "Say confirm deletion next to erase my notes, history, practice and reminders.",
                    "Sag als Nächstes Löschen bestätigen, um Notizen, Verlauf, Übungen und Erinnerungen zu löschen.",
                )
            }
            "confirm deletion" | "löschen bestätigen" if confirm => {
                store.update(|p| {
                    *p = Default::default();
                    Ok(())
                })?;
                *self = Self::default();
                a.clear();
                say("I cleared your profile.", "Dein Profil ist gelöscht.")
            }
            "forget our conversation" | "vergiss unser gespräch" => {
                store.update(|p| {
                    p.history.clear();
                    Ok(())
                })?;
                a.clear();
                say(
                    "I cleared our conversation.",
                    "Ich habe unser Gespräch gelöscht.",
                )
            }
            "what do you remember"
            | "what do you remember about me"
            | "was weißt du über mich"
            | "meine notizen" => {
                let facts = store.snapshot().facts;
                if facts.is_empty() {
                    say("No saved notes.", "Keine Notizen.")
                } else {
                    facts.join(". ")
                }
            }
            _ if text.starts_with("remember ") || text.starts_with("merke dir ") => {
                let offset = ["remember that ", "remember ", "merke dir "]
                    .iter()
                    .find(|p| text.starts_with(**p))
                    .unwrap()
                    .len();
                let fact = clean[offset..].trim().trim_start_matches([',', ' ']);
                if fact.is_empty()
                    || fact.chars().count() > 300
                    || store.snapshot().facts.len() >= 32
                {
                    say(
                        "I can keep 32 notes of up to 300 characters each.",
                        "Ich kann 32 Notizen mit je 300 Zeichen speichern.",
                    )
                } else {
                    store.update(|p| p.remember(fact.into()))?;
                    if store.persistent() {
                        say("Saved.", "Gespeichert.")
                    } else {
                        say(
                            "I'll remember for this visit.",
                            "Das merke ich mir für diesen Besuch.",
                        )
                    }
                }
            }
            _ if text.starts_with("remind me") || text.starts_with("erinnere mich") => {
                if !a.voice {
                    say(
                        "Spoken reminders require voice mode.",
                        "Für Erinnerungen brauche ich den Sprachmodus.",
                    )
                } else if let Some(item) = reminder(text, now, de).filter(|_| {
                    text.starts_with("remind me in ") || text.starts_with("erinnere mich in ")
                }) {
                    if store.snapshot().reminders.len() >= 32 {
                        say(
                            "The reminder list is full.",
                            "Die Erinnerungsliste ist voll.",
                        )
                    } else {
                        store.update(|p| p.schedule(item))?;
                        if store.persistent() {
                            say(
                                "Scheduled. I'll wait until I recognize you.",
                                "Gespeichert. Ich warte, bis ich dich erkenne.",
                            )
                        } else {
                            say(
                                "Scheduled for this visit only.",
                                "Nur für diesen Besuch gespeichert.",
                            )
                        }
                    }
                } else {
                    say(
                        "Try remind me in five minutes to check the printer.",
                        "Sag zum Beispiel, erinnere mich in fünf Minuten an den Drucker.",
                    )
                }
            }
            "list reminders" | "my reminders" | "meine erinnerungen" => {
                let items = store.snapshot().reminders;
                if items.is_empty() {
                    say("No reminders.", "Keine Erinnerungen.")
                } else {
                    items
                        .iter()
                        .map(|r| {
                            format!("{} ({} s)", r.message, r.due_ms.saturating_sub(now) / 1000)
                        })
                        .collect::<Vec<_>>()
                        .join(". ")
                }
            }
            "cancel reminders" | "lösche alle erinnerungen" => {
                store.update(|p| {
                    p.reminders.clear();
                    Ok(())
                })?;
                say("Reminders cancelled.", "Erinnerungen gelöscht.")
            }
            "stop correcting me"
            | "pause corrections"
            | "korrigiere mich nicht mehr"
            | "resume corrections"
            | "correct my german"
            | "korrigiere mich wieder" => {
                let paused = matches!(
                    text,
                    "stop correcting me" | "pause corrections" | "korrigiere mich nicht mehr"
                );
                store.update(|p| {
                    p.study.paused = paused;
                    Ok(())
                })?;
                if paused {
                    say("Corrections paused.", "Korrekturen pausiert.")
                } else {
                    say(
                        "I'll correct your German again.",
                        "Ich korrigiere dich wieder.",
                    )
                }
            }
            "practice german" | "quiz me" | "übe deutsch mit mir" | "deutsch üben" => {
                self.quiz = store.snapshot().study.next(now);
                if let Some(card) = self.quiz {
                    say(
                        &format!("How do you say {card} in German, including the article?"),
                        &format!("Wie heißt {card} auf Deutsch, mit Artikel?"),
                    )
                } else {
                    say("All caught up for now.", "Für heute ist alles erledigt.")
                }
            }
            "german progress" | "my german progress" | "wie ist mein deutsch" => {
                let (correct, total) = store.snapshot().study.score();
                say(
                    &format!("{correct} correct out of {total} answers."),
                    &format!("{correct} von {total} Antworten richtig."),
                )
            }
            "stop practice" | "beende die übung" => {
                self.quiz = None;
                say("Practice stopped.", "Übung beendet.")
            }
            "clear monitor" | "lösche den bildschirm" => {
                if let Some(display) = &a.monitor {
                    display.clear()
                }
                say("Okay.", "Okay.")
            }
            "stop watching" | "hör auf zu suchen" => {
                a.watch.lock().unwrap().take();
                say("Stopped looking.", "Suche beendet.")
            }
            _ if text
                .strip_prefix("tell ")
                .is_some_and(|rest| rest.starts_with("me when you see "))
                || text.starts_with("sag mir wenn du ")
                || text.starts_with("sag mir, wenn du ") =>
            {
                if a.voice && a.scene.is_some() {
                    *a.watch.lock().unwrap() = Some((lower, de, now.saturating_add(600_000)));
                    say(
                        "I'll watch for a known object for up to ten minutes this visit.",
                        "Ich achte bei diesem Besuch bis zu zehn Minuten auf ein bekanntes Objekt.",
                    )
                } else {
                    say("I need room mode.", "Dafür brauche ich den Raummodus.")
                }
            }
            _ if self.quiz.is_some() => {
                let card = self.quiz.take().unwrap();
                let (correct, expected) =
                    store.update(|p| Ok(p.study.grade(card, clean, now).unwrap()))?;
                if correct {
                    say("Exactly!", "Genau!")
                } else {
                    say(
                        &format!("It's {expected}. Try again in a minute."),
                        &format!("Es heißt {expected}. Versuch es in einer Minute wieder."),
                    )
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(response))
    }
}

#[test]
fn bilingual_reminders_are_bounded() {
    assert_eq!(
        reminder("erinnere mich in fünf minuten an den drucker", 1, true)
            .unwrap()
            .due_ms,
        300001
    );
    assert_eq!(
        reminder("remind me in 1 hour to eat", 0, false)
            .unwrap()
            .message,
        "Reminder. eat"
    );
    for bad in [
        "remind me in 31 days to work",
        "remind me in 2 minutes",
        "remind me in 18446744073709551615 hours to eat",
    ] {
        assert!(reminder(bad, 0, false).is_none());
    }
}
