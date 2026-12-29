//! Camera-relative directions and monitor markers. No laser or servo interface.
use kepler_core::{Observation, World};

#[derive(Debug, PartialEq)]
pub struct Location {
    pub description: String,
    pub marker: Option<(f32, f32)>,
}

fn named(question: &str, item: &Observation) -> bool {
    let noun = match item.label.as_str() {
        "cell phone" => &["handy", "telefon", "smartphone", "phone"][..],
        "cup" => &["tasse", "becher", "mug"],
        "bottle" => &["flasche"],
        "mouse" => &["maus"],
        "backpack" => &["rucksack"],
        "book" => &["buch"],
        "keyboard" => &["tastatur"],
        "remote" => &["remote control", "fernbedienung"],
        "scissors" => &["schere"],
        "chair" => &["stuhl"],
        "laptop" => &["notebook"],
        "apple" => &["apfel"],
        "bowl" => &["schüssel"],
        "spoon" => &["löffel"],
        "fork" => &["gabel"],
        "knife" => &["messer"],
        "refrigerator" => &["kühlschrank"],
        _ => &[],
    };
    let words = question
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let words = format!(" {words} ");
    item.label != "person"
        && std::iter::once(item.label.as_str())
            .chain(noun.iter().copied())
            .any(|name| words.contains(&format!(" {name} ")))
}

pub fn locate(world: &World, question: &str, now: u64, german: bool) -> Option<Location> {
    let mut matches = world.visible(now).filter(|o| named(question, o));
    let item = matches.next();
    if matches.next().is_some() {
        let description = if german {
            "Ich sehe mehrere mögliche Treffer. Welchen meinst du?"
        } else {
            "I see several matches. Which one do you mean?"
        };
        return Some(Location {
            description: description.into(),
            marker: None,
        });
    }
    let item = item?;
    let x = item.center().0;
    let (left, center, right) = if german {
        ("links", "in der Mitte", "rechts")
    } else {
        ("on the left", "in the middle", "on the right")
    };
    let side = if x < 0.33 {
        left
    } else if x > 0.67 {
        right
    } else {
        center
    };
    let mut description = if german {
        format!("Im Kamerabild {side}")
    } else {
        format!("In the camera view, {side}")
    };
    if let Some(d) = item.distance_mm {
        let meters = f32::from(d) / 1000.;
        description += &if german {
            format!(", etwa {meters:.1} Meter von mir entfernt").replace('.', ",")
        } else {
            format!(", about {meters:.1} metres from me")
        };
    }
    description.push('.');
    Some(Location {
        description,
        marker: Some(item.center()),
    })
}

pub fn last_seen(world: &World, question: &str, now: u64, german: bool) -> Option<String> {
    let item = world
        .recent(now)
        .filter(|o| named(question, o))
        .max_by_key(|o| o.seen_ms)?;
    let seconds = (now - item.seen_ms) / 1000;
    Some(if german {
        format!("Jetzt nicht sichtbar. Vor ungefähr {seconds} Sekunden war es im Kamerabild.")
    } else {
        format!("It’s out of view. I last saw it about {seconds} seconds ago.")
    })
}
