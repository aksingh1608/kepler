//! Offline report. Only structured, non-sensitive observations count as evidence.
use std::collections::BTreeMap;
use std::fmt::Write;

const CHECKS: &str = "idle readiness perception laser_id neck_scan devices key camera microphone detector_preview calibration companion voice video fallback preview pose_model pose matcher owner two_people introduction reminder_delivery owner_enrollment friend_enrollment face left_hand right_hand range_limit room_map laser_pulse";
const TOOLS: &str = "inventory compare manage learn_face_photo correct_face time remember recall set_reminder who_is_here scene look find_me look_at teach_place scan_room where_is set_follow learn_face forget_face point_at laser_off";
const ACTIONS: &str = "sitting standing left_raised right_raised both_raised lowered wave picked_up put_down turned_away facing closer left returned";
#[derive(Default)]
struct Row {
    open: Vec<usize>,
    failed: Vec<usize>,
    /// Ended by the requested stop.
    stopped: u32,
    successes: u32,
    ms: u64,
}

/// Every attempted arm invalidates the previous release, even if the
/// program dies before torque enable is acknowledged.
pub fn torque(log: &str) -> (&str, bool) {
    let mut attempted = false;
    let mut confirmed = None;
    let mut outstanding = false;
    let mut fault = log.trim().is_empty();
    for line in log.lines() {
        if line == "HEAD arm attempt" {
            fault |= outstanding;
            attempted = true;
            outstanding = true;
            confirmed = None;
        } else if line.contains("NECK: torque off unconfirmed") {
            fault = true;
        } else if line == "HEAD release verified" {
            if outstanding {
                outstanding = false;
                confirmed = Some("Torque off confirmed on both servos.");
            } else {
                fault = true;
            }
        } else if line.starts_with("Head armed:") && !outstanding {
            fault = true;
        } else if let Some((pan, tilt)) = line
            .strip_prefix("Parked: pan ")
            .and_then(|v| v.strip_suffix(", torque off on both servos."))
            .and_then(|v| v.split_once(" tilt "))
            && confirmed.is_some()
            && [pan, tilt]
                .iter()
                .all(|v| v.parse::<u16>().is_ok_and(|n| n <= 4095))
        {
            confirmed = Some(line);
        }
    }
    if fault || outstanding {
        (
            "Torque off NOT CONFIRMED. Switch the 12 V off by hand NOW.",
            false,
        )
    } else if !attempted {
        ("Head was never armed in this run", true)
    } else {
        (confirmed.expect("release follows last arm"), true)
    }
}

fn controller(log: &str) -> (&'static str, bool) {
    let mut pending = false;
    let mut attempted = false;
    for line in log.lines() {
        match line {
            "LASER connection attempt" if !pending => {
                pending = true;
                attempted = true;
            }
            "LASER controller verified OFF" if pending => pending = false,
            "LASER connection attempt" | "LASER controller verified OFF" => {
                pending = true;
                break;
            }
            _ if line.starts_with("LASER OFF unconfirmed")
                || line.starts_with("LASER interval_ms=") && !pending =>
            {
                pending = true;
                break;
            }
            _ => {}
        }
    }
    if pending {
        (
            "Laser OFF NOT CONFIRMED. Disconnect pointer USB NOW.",
            false,
        )
    } else if attempted {
        (
            "Laser controller OFF confirmed. Optical output unmeasured.",
            true,
        )
    } else {
        ("Laser not opened. Physical state unverified.", true)
    }
}

pub fn run_status(log: &str, id: &str) -> (String, bool) {
    let mut lines = log.lines();
    let complete = id.len() == 12
        && id.bytes().all(|c| c.is_ascii_alphanumeric())
        && lines.next() == Some(&format!("RUN {id} BEGIN")[..])
        && lines.next_back() == Some(&format!("RUN {id} END")[..])
        && log.ends_with('\n')
        && !lines.any(|l| l.starts_with("RUN "))
        && log.contains("\nFEATURE idle ok 0\n")
        && (!log.contains("\nPHASE companion\n") || log.contains("\nCOMPANION cleanup complete\n"));
    if !complete {
        return (
            "Run evidence incomplete. Switch off 12 V and pointer USB NOW.".into(),
            false,
        );
    }
    let (a, t) = torque(log);
    let (b, l) = controller(log);
    (format!("{a}\n{b}"), t && l)
}

pub fn render(log: &str) -> String {
    let mut rows = BTreeMap::<&str, Row>::new();
    let mut report = String::from(
        "=== Full test | asked means a tool call arrived | OK records execution only ===\n",
    );
    let skipped = log.lines().find_map(|line| match line {
        "LASER skipped: no calibration" => Some("no calibration"),
        "LASER skipped: disabled" => Some("disabled"),
        "LASER skipped: physical pointing suspended" => Some("physical pointing suspended"),
        _ => None,
    });
    let mut phase = None;
    let mut stopping = false;
    let mut in_stats = false;
    let mut block = String::new();
    let mut laser_ms = 0;
    let mut uncertain = false;
    let (mut input, mut output) = (0u64, 0u64);
    let mut missing = 0;
    let mut rates = BTreeMap::<&str, (f64, f64, usize)>::new();
    let mut actions = BTreeMap::<&str, Vec<(u64, u64, u64)>>::new();
    let mut notes = Vec::new();
    for (i, line) in log.lines().enumerate() {
        let n = i + 1;
        if let Some(record) = line.strip_prefix("ACTION ") {
            let mut fields = record.split_ascii_whitespace();
            if let (Some(key), Some(ms), Some(at), Some(rev)) = (
                fields.next(),
                fields.next().and_then(|v| v.parse::<u64>().ok()),
                number(line, "known_ms="),
                number(line, "revision="),
            ) {
                actions.entry(key).or_default().push((ms, at, rev));
            }
        }
        if line.starts_with("SCENE note ")
            && let (Some(at), Some(rev)) = (number(line, "at_ms="), number(line, "revision="))
        {
            notes.push((at, rev));
        }
        stopping |= line.starts_with("STOP requested");
        if line.starts_with("PHASE ") {
            phase = line.strip_prefix("PHASE ");
            in_stats = false;
        }
        if (line.starts_with("SAFETY STOP:")
            || line.starts_with("NECK:")
            || line.starts_with("Error:"))
            && let Some(key) = phase
        {
            rows.entry(key).or_default().failed.push(n);
        }
        if let Some(fields) = line.strip_prefix("FEATURE ") {
            let mut fields = fields.split_ascii_whitespace();
            let (Some(key), Some(state)) = (fields.next(), fields.next()) else {
                continue;
            };
            let row = rows.entry(key).or_default();
            if state == "start" {
                row.open.push(n);
                continue;
            }
            row.open.pop();
            row.ms += fields
                .next()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or_default();
            if state == "ok" {
                row.successes += 1;
            } else if stopping && !matches!(key, "companion" | "laser_pulse" | "laser_off") {
                row.stopped += 1;
            } else {
                row.failed.push(n);
            }
            continue;
        }
        if line.starts_with("LASER interval_ms=") {
            laser_ms += number(line, "interval_ms=").unwrap_or_default();
            uncertain |= !line.contains("off=true acknowledged=true");
        }
        if line.starts_with("look ") {
            if let (Some(a), Some(b)) = (
                number(line, "input_tokens="),
                number(line, "output_tokens="),
            ) {
                input += a;
                output += b;
            } else {
                missing += 1
            }
        }
        if line.starts_with("video ") && line.contains("detector=") {
            let f = |k: &str| {
                line.split_once(k)?
                    .1
                    .split(['f', '%'])
                    .next()?
                    .parse::<f64>()
                    .ok()
            };
            if let (Some(size), Some(cpu), Some(fps)) =
                (line.split_whitespace().nth(1), f("cpu="), f("detector="))
            {
                let v = rates.entry(size).or_default();
                v.0 += cpu;
                v.1 += fps;
                v.2 += 1;
            }
        }
        if line == "=== Voice ===" {
            in_stats = true;
        }
        if in_stats && !line.starts_with("Error:") && !line.starts_with("NECK:") {
            writeln!(block, "{line}").unwrap();
        }
    }
    for (names, kind) in [(CHECKS, "observed"), (TOOLS, "asked")] {
        for key in names.split_whitespace() {
            if let Some(reason) = skipped
                && matches!(key, "laser_pulse" | "laser_off" | "point_at")
                && !rows.contains_key(key)
            {
                writeln!(report, "{key:<20} skipped: {reason}").unwrap();
            } else if let Some(row) = rows.get(key) {
                let errors = row
                    .failed
                    .iter()
                    .chain(row.open.iter().filter(|_| !stopping))
                    .map(usize::to_string)
                    .collect::<Vec<_>>();
                let ended = row.stopped > 0 || (stopping && !row.open.is_empty());
                let status = if errors.is_empty() && ended {
                    format!("OK x{}, last one ended by the stop", row.successes)
                } else if errors.is_empty() {
                    format!("OK x{}", row.successes)
                } else {
                    format!(
                        "FAILED/incomplete at ~/companion.log line {} ({} OK)",
                        errors.join(","),
                        row.successes
                    )
                };
                writeln!(report, "{key:<20} {kind} yes  {:>7} ms  {status}", row.ms).unwrap();
            } else {
                writeln!(report, "{key:<20} {kind} no   —  untested").unwrap();
            }
        }
    }
    report.push_str("=== Actions | first evidence to local estimate and next Live note | speech accuracy needs operator check ===\n");
    for key in ACTIONS.split_whitespace() {
        if let Some(events) = actions.get(key) {
            let (ms, at, rev) = events[0];
            let sent = notes
                .iter()
                .find(|(t, r)| *t >= at && *r >= rev)
                .map_or_else(
                    || "unobserved".to_owned(),
                    |(t, _)| format!("{} ms", t - at + ms),
                );
            writeln!(
                report,
                "{key:<20} detected x{}  first local {ms} ms  next note {sent}",
                events.len()
            )
            .unwrap();
        } else {
            writeln!(report, "{key:<20} no local evidence").unwrap();
        }
    }
    report.push_str(&block);
    for (size, (cpu, fps, count)) in rates {
        writeln!(
            report,
            "Video {size} mean CPU {:.1}% detector {:.1} fps ({count} windows)",
            cpu / count as f64,
            fps / count as f64
        )
        .unwrap();
    }
    writeln!(
        report,
        "Laser ON request through OFF check, including calibration: {laser_ms} ms{}",
        if uncertain {
            " (uncertain, check LASER lines)"
        } else {
            ""
        }
    )
    .unwrap();
    writeln!(
        report,
        "Picture cost estimate ${:.5} at Luna list rates, {missing} calls without token counts",
        (input as f64 * 0.10 + output as f64 * 0.50) / 1e6
    )
    .unwrap();
    if let Some(id) = log
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("RUN "))
        .and_then(|l| l.strip_suffix(" BEGIN"))
    {
        report.push_str(&run_status(log, id).0);
    } else {
        report.push_str(torque(log).0);
    }
    report
}
fn number(s: &str, key: &str) -> Option<u64> {
    s.split_once(key)?.1.split_whitespace().next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_requested_stop_is_not_a_failure() {
        let run = |stop: &str| {
            render(&format!(
                "FEATURE scan_room start 0\n{stop}FEATURE voice failed 0 closed\nFEATURE look failed 3 x\n"
            ))
        };
        let line =
            |log: &str, key: &str| log.lines().find(|l| l.starts_with(key)).unwrap().to_owned();
        let asked = run("STOP requested: closing\n");
        for key in ["scan_room", "voice", "look "] {
            assert!(!line(&asked, key).contains("FAILED"), "{asked}");
            assert!(line(&run(""), key).contains("FAILED"));
        }
        let shutdown = "STOP requested\nFEATURE laser_pulse failed 3 x\nHEAD arm attempt\n";
        assert!(line(&render(shutdown), "laser_pulse").contains("FAILED"));
        assert!(render(shutdown).contains("NOT CONFIRMED"));
    }
    #[test]
    fn reports_evidence_separately_from_speech_and_skips_older_notes() {
        let r = render(
            "ACTION wave 450 known_ms=1500 revision=4\nSCENE note revision=3 at_ms=1600\nSCENE note revision=4 at_ms=2000",
        );
        assert!(r.contains("first local 450 ms  next note 950 ms"));
        assert!(
            r.lines()
                .any(|l| l.starts_with("standing") && l.contains("no local evidence"))
        );
    }
    #[test]
    fn calibration_park_cannot_cover_a_crashed_companion() {
        let report = render(
            "HEAD arm attempt\nParked: pan 1 tilt 2, torque off on both servos.\nHEAD arm attempt\nFEATURE look start 0\nFEATURE look failed 50\nFEATURE look ok 10\nFEATURE point_at start 0\nLASER interval_ms=501 off=true acknowledged=true",
        );
        assert!(
            report.contains("NOT CONFIRMED")
                && report.contains("line 5 (1 OK)")
                && report.contains("line 7")
                && report.contains("501 ms")
        );
    }
    #[test]
    fn refusal_before_arm_has_no_alarm() {
        let log = "PHASE calibration\nError: person in view\nFEATURE calibration failed 3501\nLASER skipped: no calibration";
        let report = render(log);
        assert!(report.ends_with("Head was never armed in this run"));
        assert!(!report.contains("NOT CONFIRMED"));
        assert_eq!(report.matches("skipped: no calibration").count(), 3);
    }
    #[test]
    fn disabled_policy_cannot_hide_reported_laser_activity() {
        let log =
            "LASER skipped: physical pointing suspended\nFEATURE laser_pulse failed 5 off-unknown";
        let report = render(log);
        assert_eq!(
            report
                .matches("skipped: physical pointing suspended")
                .count(),
            2
        );
        assert!(report.contains("line 2"));
    }
    #[test]
    fn run_evidence_is_scoped_and_complete() {
        let id = "abcdef123456";
        let log = format!(
            "RUN {id} BEGIN\nFEATURE idle ok 0\nPHASE companion\nLASER connection attempt\nHEAD arm attempt\nHEAD release verified\nLASER controller verified OFF\nCOMPANION cleanup complete\nRUN {id} END\n"
        );
        assert!(run_status(&log, id).1);
        assert!(!run_status(&log, "654321abcdef").1);
        for part in [
            "HEAD release verified",
            "LASER controller verified OFF",
            "COMPANION cleanup complete",
            "END",
            "FEATURE idle ok 0",
        ] {
            assert!(!run_status(&log.replace(part, ""), id).1);
        }
    }
    #[test]
    fn release_is_required_after_every_attempt() {
        for log in [
            "HEAD arm attempt",
            "HEAD release verified\nHEAD arm attempt",
            "HEAD arm attempt\nHEAD arm attempt\nHEAD release verified",
        ] {
            assert!(!torque(log).1 && render(log).contains("NOT CONFIRMED"));
        }
        let log = "HEAD arm attempt\nHEAD release verified\nPHASE companion";
        assert_eq!(torque(log), ("Torque off confirmed on both servos.", true));
    }
    #[test]
    fn only_a_readback_marker_can_close_an_arm_attempt() {
        for log in [
            "",
            "Head armed: following.",
            "HEAD release verified",
            "HEAD arm attempt\nTorque off confirmed on both servos.",
            "HEAD arm attempt\nParked: pan 1 tilt 2, torque off on both servos.",
        ] {
            assert!(!torque(log).1);
        }
    }
    #[test]
    fn final_park_and_usage() {
        let r = render(
            "PHASE companion\nHEAD arm attempt\nlook ok 10 ms input_tokens=1000 output_tokens=100\nvideo 960x540 detector=28.1fps sent=5.0fps cpu=24.0%\nHEAD release verified\nParked: pan 1 tilt 2, torque off on both servos.",
        );
        assert!(r.contains("$0.00015") && r.contains("24.0%") && r.ends_with("both servos."));
    }
}
