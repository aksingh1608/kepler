//! A fresh, supervised voice session for each visit. The camera stays running.
use anyhow::Result;
use kepler_core::{Bus, Config, Room, SightReceiver, Supervisor};
use kepler_openai::Client;
use std::sync::Arc;

pub async fn run(
    bus: Bus,
    config: Arc<Config>,
    client: Client,
    mut sight: SightReceiver,
    services: super::Services,
) -> Result<()> {
    tracing::info!("room mode: waiting for one person, microphone off");
    let mut room = Room::default();
    while room.wait_for_change(&bus, &mut sight).await? {
        tracing::info!("person present, starting voice session");
        let session = Bus::new(config.bus_capacity);
        let mut parts = Supervisor::new(session.clone());
        let dialogue = super::start_conversation(
            &mut parts,
            &session,
            &config,
            client.clone(),
            super::Conversation::Voice(Some(sight.clone())),
            &services,
        );
        parts
            .run(async {
                room.wait_for_change(&bus, &mut sight).await?;
                Ok(())
            })
            .await?;
        drop(dialogue);
        if let Some(monitor) = &services.monitor {
            monitor.clear()
        }
        tracing::info!("room session ended, microphone off");
    }
    Ok(())
}
