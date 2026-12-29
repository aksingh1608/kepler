//! One place that carries out a tool, whoever asked for it: the voice, its
//! backend or the planner of a longer request.
use super::*;
use kepler_openai::Client;
use kepler_openai::look::LookCamera;
use kepler_openai::think::{Act, Hands};

const NO_PICTURES: &str = "pictures are switched off";
pub const NO_PICTURE: &str = "the picture check failed or timed out";

fn picture(reply: &str) -> Result<String> {
    let value: Value = serde_json::from_str(reply)?;
    let answer = value["answer"].as_str().context(NO_PICTURE)?;
    Ok(match value["owner_match"].as_str() {
        Some(owner) => format!("{answer} {owner}"),
        None => answer.to_owned(),
    })
}

/// The exact local reason in one line. Bodies of cloud replies stay out.
pub fn reason(e: &anyhow::Error) -> String {
    let text = format!("{e:#}");
    let line = text.lines().next().unwrap_or_default();
    if line.contains(['{', '<'])
        || line.contains("sk-")
        || line.contains("://")
        || line.contains("key=")
    {
        return "the cloud request failed".into();
    }
    line.chars().filter(|c| !c.is_control()).take(320).collect()
}

struct Steps<'a> {
    agent: &'a Agent,
    camera: Option<&'a LookCamera>,
    client: &'a Client,
}
impl Hands for Steps<'_> {
    fn act<'a>(&'a self, name: &'a str, args: Value) -> Act<'a> {
        Box::pin(async move {
            let start = Instant::now();
            self.agent.trace.push("tool", format!("{name} {args}"));
            let result = self
                .agent
                .carry_out(name, args, self.camera, self.client, false)
                .await;
            let ms = start.elapsed().as_millis();
            let (state, text) = match result {
                Ok(text) => ("ok", text),
                Err(e) => ("failed", format!("It did not work: {}.", reason(&e))),
            };
            println!("FEATURE step_{name} {state} {ms} planned");
            self.agent.trace.push("result", format!("{name}: {text}"));
            text
        })
    }
}

impl Agent {
    /// `whole`: a task may be split into steps, not inside one.
    pub async fn carry_out(
        &self,
        name: &str,
        args: Value,
        camera: Option<&LookCamera>,
        client: &Client,
        whole: bool,
    ) -> Result<String> {
        let sight = || camera.context(NO_PICTURES);
        match name {
            "task" if whole => {
                let hands = Steps {
                    agent: self,
                    camera,
                    client,
                };
                let mut tools = kepler_openai::tools::schemas(camera.is_some(), self.has_pointer());
                let still = self.motion_range().is_none();
                tools.as_array_mut().unwrap().retain(|t| {
                    !matches!(
                        t["name"].as_str().unwrap_or_default(),
                        "task" | "learn_face" | "learn_face_photo" | "correct_face" | "forget_face"
                    ) && !(still
                        && matches!(
                            t["name"].as_str().unwrap_or_default(),
                            "look_at" | "set_follow" | "teach_place" | "scan_room" | "find_me"
                        ))
                });
                client
                    .plan(
                        args["request"].as_str().context("nothing to do")?,
                        &self.situation(),
                        tools,
                        &hands,
                    )
                    .await
            }
            "find_me" => self.find().await,
            "scan_room" => self.scan(sight()?, client.clone(), &args).await,
            "point_at" => self.point_at(&args, sight()?, client.clone()).await,
            "look_again" => self.look_again(&args, sight()?, client.clone()).await,
            "look_at" => {
                let report = self.turn_to(&args, camera, client.clone()).await?;
                let question = args["question"].as_str().unwrap_or("-").trim();
                let Some(camera) = camera
                    .filter(|_| question.chars().any(char::is_alphabetic) && !asks_back(&report))
                else {
                    return Ok(report);
                };
                camera
                    .wait_after(unix_ms())
                    .await
                    .context("no fresh picture after the turn")?;
                let seen = picture(&client.look(Some(camera), Some(question)).await)?;
                Ok(format!("{report} Answer to the question: {seen}"))
            }
            "inventory" => self.inventory(sight()?, client.clone(), &args).await,
            "look" => picture(&client.look(camera, args["question"].as_str()).await),
            "where_is" if let Some(camera) = camera => {
                if self.motion_range().is_none() {
                    let q = format!(
                        "Where is this in the picture: {}? Name a landmark beside it and the direction.",
                        args["object"]
                    );
                    return picture(&client.look(Some(camera), Some(&q)).await);
                }
                let target = args["object"]
                    .as_str()
                    .context("the request was incomplete")?;
                self.look_toward(target, false, camera, client.clone())
                    .await
            }
            _ => self.call(name, args).await,
        }
    }

    /// What is known about this place, for decisions about the next step.
    fn situation(&self) -> String {
        let profile = self.store.snapshot();
        let mut out = self.motion_range().unwrap_or_default();
        if let Ok(p) = self.pose() {
            out += &format!(
                " The head points {:.0} degrees to the right now.",
                p.angles[0]
            );
        }
        if profile.mapped_base == self.base {
            for t in profile
                .things
                .iter()
                .rev()
                .filter(|t| t.missed == 0)
                .take(40)
            {
                out += &format!("\n{} at {:.0} degrees", t.name, t.angles[0]);
            }
        }
        out + &self.lessons.context(unix_ms())
    }
}

/// The search ended with a question for the user.
fn asks_back(report: &str) -> bool {
    report.contains("Ask the user only this")
}
