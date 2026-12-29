use super::*;
// A dropped future (timeout, stop, disconnect) cannot leave a turn running.
struct Pending<'a>(&'a Agent, bool);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if !self.1 {
            self.0.body.lock().unwrap().turn = None;
        }
    }
}
impl Agent {
    pub(super) fn bearing(&self, target: &str) -> std::result::Result<Angles, &'static str> {
        let profile = self.store.snapshot();
        let key = profile.aliases.get(target).map_or(target, String::as_str);
        if let Some(&goal) = profile.places.get(key)
            && profile
                .bearings
                .get(key)
                .is_some_and(|(base, _)| base == &self.base)
        {
            return Ok(goal);
        }
        if profile.places.contains_key(key) {
            return Err(
                "Base or calibration unconfirmed. Please teach this place again. No movement.",
            );
        }
        Err("Nobody taught me a place with that name. No movement.")
    }
    pub(super) async fn visit(&self, goal: Angles, target: String) -> Result<String> {
        let before = self.awareness.tracks(unix_ms());
        let people = before
            .iter()
            .filter(|t| t.item.label == "person" && !t.ambiguous)
            .collect::<Vec<_>>();
        {
            let mut t = self.task.lock().unwrap();
            let b = self.body.lock().unwrap();
            if b.turn.is_none() {
                t.previous = Some(b.follow);
                t.person = if let [one] = people.as_slice() {
                    Some(one.id)
                } else {
                    None
                };
            }
        }
        self.begin_turn(goal)?;
        let mut guard = Pending(self, false);
        self.wait_turn(goal).await?;
        let settled_at = unix_ms();
        let start = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(25)).await;
            let p = self.pose()?;
            ensure!(
                p.armed && !self.stopping.load(std::sync::atomic::Ordering::Acquire),
                "motion stopped"
            );
            {
                let b = self.body.lock().unwrap();
                ensure!(
                    b.turn
                        .as_ref()
                        .is_some_and(|t| t.goal == goal && !t.returning),
                    "turn cancelled"
                );
            }
            let at = self.awareness.timestamp();
            if p.at > settled_at
                && settled(p, goal)
                && at > settled_at
                && unix_ms().abs_diff(at) < 400
            {
                break;
            }
            ensure!(start.elapsed() < Duration::from_secs(2), "stale-view");
        }
        guard.1 = true;
        self.task.lock().unwrap().place = Some(target);
        Ok(format!(
            "Arrived at the requested bearing. Check the fresh view before identifying the place. Previous tracking resumes after ten seconds. {}",
            self.route_scene("now")
        ))
    }
    pub(super) fn manage(&self, args: &Value) -> Result<String> {
        let action = argument(args, "action")?;
        let name = argument(args, "name")?;
        let value = argument(args, "value")?;
        let key = name.to_lowercase();
        if matches!(
            action,
            "review" | "correct_note" | "forget_note" | "forget_reminder"
        ) && !self.household_clear()
        {
            return Ok("I only read or change saved notes for the owner alone, and I have not recognised the owner's face yet.".into());
        }
        if action == "review" {
            let p = self.store.snapshot();
            return Ok(serde_json::json!({"household_notes":p.facts.iter().rev().take(6).collect::<Vec<_>>(),"pending":p.reminders.iter().take(6).collect::<Vec<_>>()}).to_string());
        }
        self.store.update(|p| {
            match action {
                "list_places" => {
                    return Ok(format!(
                        "Taught places {:?}. Aliases {:?}",
                        p.places
                            .keys()
                            .map(|k| p.place_names.get(k).unwrap_or(k))
                            .collect::<Vec<_>>(),
                        p.aliases
                    ));
                }
                "alias_place" => {
                    let alias = value.to_lowercase();
                    ensure!(
                        alias.len() <= 64
                            && p.places.contains_key(&key)
                            && !p.places.contains_key(&alias)
                            && p.aliases.len() < 128,
                        "invalid alias"
                    );
                    p.aliases.insert(alias, key);
                }
                "forget_place" => {
                    if p.aliases.remove(&key).is_none() {
                        p.aliases.retain(|_, v| v != &key);
                        p.bearings.remove(&key);
                        p.places.remove(&key);
                        p.place_names.remove(&key);
                        p.room_map.retain(|v| v.place != key);
                        p.things.retain(|t| t.name != key);
                    }
                }
                "base_moved" => {
                    p.start_map(&self.base);
                }
                "correct_note" | "forget_note" => {
                    let i = p
                        .facts
                        .iter()
                        .position(|v| v == name)
                        .context("no such note")?;
                    if action == "forget_note" {
                        p.facts.remove(i);
                    } else {
                        p.facts[i] = value.to_string();
                    }
                }
                "forget_reminder" => {
                    let i = p
                        .reminders
                        .iter()
                        .position(|v| v.message == name)
                        .context("no such reminder")?;
                    p.reminders.remove(i);
                }
                _ => bail!("unknown edit"),
            }
            Ok("Local change complete.".into())
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[tokio::test]
    async fn named_bearing_restricted_rear_stale_and_reachable_with_fresh_frame() {
        for limit in [30, 90] {
            let mut a = super::super::tests::agent();
            a.neck.pan.min_deg = -limit;
            a.neck.pan.max_deg = limit;
            a.feedback([2048, 2048], false, true);
            a.store
                .update(|p| {
                    for (name, angle) in [("pantry", 60.), ("rear", 178.)] {
                        p.places.insert(name.into(), [angle, 0.]);
                        p.bearings.insert(name.into(), (a.base.clone(), unix_ms()));
                    }
                    Ok(())
                })
                .unwrap();
            for name in ["rear", "unknown"] {
                let r = a.call("look_at", json!({"target":name})).await.unwrap();
                assert!(r.contains("No movement") && a.body.lock().unwrap().turn.is_none());
            }
            a.call(
                "manage",
                json!({"action":"alias_place","name":"pantry","value":"kitchen"}),
            )
            .await
            .unwrap();
            let turn = a.call("look_at", json!({"target":"kitchen"}));
            if limit == 30 {
                assert!(
                    turn.await.unwrap().contains("outside")
                        || a.body.lock().unwrap().turn.is_none()
                );
                assert!(a.body.lock().unwrap().turn.is_none());
            } else {
                a.body.lock().unwrap().follow = Follow::Owner;
                let (r, ()) = tokio::join!(turn, async {
                    for _ in 0..6 {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        a.feedback([2731, 2048], false, true);
                        let Sight::Frame(mut f) = super::super::tests::frame(unix_ms()) else {
                            panic!()
                        };
                        let f0 = Arc::get_mut(&mut f).unwrap();
                        f0.detections.frame = f0.detections.captured_at_ms;
                        a.select(&Sight::Frame(f), None);
                    }
                });
                assert!(r.unwrap().contains("Arrived"));
                assert!(a.route_scene("now").contains("kitchen"));
                a.call("set_follow", json!({"target":"resume"}))
                    .await
                    .unwrap();
                assert_eq!(a.body.lock().unwrap().follow, Follow::Owner);
                let (result, ()) =
                    tokio::join!(a.call("look_at", json!({"target":"centre"})), async {
                        tokio::task::yield_now().await;
                        a.cancel_request(true);
                    });
                assert!(result.is_err() && a.body.lock().unwrap().turn.is_none());
            }
            a.call(
                "manage",
                json!({"action":"base_moved","name":"-","value":"-"}),
            )
            .await
            .unwrap();
            assert!(a.bearing("kitchen").is_err());
        }
    }
}
