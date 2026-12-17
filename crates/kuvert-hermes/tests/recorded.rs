//! kuvert's parsing against what a real Hermes sent, recorded by conformance/hermes/run.py and
//! copied by conformance/hermes/fixtures.py. Every Hermes version under fixtures/ is checked.

use std::fs;
use std::path::{Path, PathBuf};

use kuvert_hermes::reconcile::{from_open_request, from_snapshot_prompt};
use kuvert_hermes::signal::{Delivery, Prompt, Signal, TurnOutcome};
use serde_json::Value;

fn versions() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/hermes/fixtures");
    let mut dirs: Vec<PathBuf> = fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("{}: {e}", root.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    assert!(
        !dirs.is_empty(),
        "no recorded Hermes versions under {}",
        root.display()
    );
    dirs
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap())
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn webhook(version: &Path, name: &str) -> Option<(Delivery, Signal)> {
    let path = version.join("webhooks").join(format!("{name}.json"));
    if !path.exists() {
        return None;
    }
    let body = read(&path);
    let delivery: Delivery = serde_json::from_value(body["delivery"].clone()).unwrap();
    let signal = delivery.signal();
    Some((delivery, signal))
}

#[test]
fn every_recorded_webhook_parses_to_the_signal_recorded_with_it() {
    for version in versions() {
        for entry in fs::read_dir(version.join("webhooks")).unwrap() {
            let path = entry.unwrap().path();
            let body = read(&path);
            let delivery: Delivery = serde_json::from_value(body["delivery"].clone())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let signal = serde_json::to_value(delivery.signal()).unwrap();
            assert_eq!(signal, body["kuvert_signal"], "{}", path.display());
        }
    }
}

#[test]
fn the_four_waits_and_their_ends_are_recognised() {
    for version in versions() {
        let v = version.display();
        let (_, approval) =
            webhook(&version, "on_session_prompt.approval").expect("approval webhook");
        match approval {
            Signal::PromptOpened {
                prompt:
                    Prompt::Approval {
                        prompt_id,
                        execution_generation,
                        command,
                        choices,
                        ..
                    },
                ..
            } => {
                assert!(
                    !prompt_id.is_empty() && execution_generation > 0 && !command.is_empty(),
                    "{v}"
                );
                assert!(
                    choices.iter().any(|c| c == "once") && choices.iter().any(|c| c == "deny"),
                    "{v}: {choices:?}"
                );
            }
            other => panic!("{v}: approval webhook read as {other:?}"),
        }
        let (_, clarify) = webhook(&version, "on_session_prompt.clarify").expect("clarify webhook");
        match clarify {
            Signal::PromptOpened {
                prompt:
                    Prompt::ClarifyBatch {
                        request_id,
                        questions,
                    },
                ..
            } => {
                assert!(request_id.starts_with("srq-"), "{v}");
                assert_eq!(questions.len(), 1, "{v}");
                assert_eq!(questions[0].qid, "q0", "{v}");
            }
            other => panic!("{v}: clarify webhook read as {other:?}"),
        }
        for (name, outcome) in [
            ("on_session_end.completed", TurnOutcome::Completed),
            ("on_session_end.interrupted", TurnOutcome::Interrupted),
        ] {
            let (_, end) = webhook(&version, name).unwrap_or_else(|| panic!("{v}: {name}"));
            assert!(
                matches!(end, Signal::TurnEnded { outcome: o, .. } if o == outcome),
                "{v}: {name} read as {end:?}"
            );
        }
        let (_, error) = webhook(&version, "api_request_error").expect("api_request_error webhook");
        assert!(
            matches!(
                error,
                Signal::ApiError {
                    status_code: Some(400),
                    ..
                }
            ),
            "{v}: {error:?}"
        );
        for reason in ["settled", "resolved"] {
            let name = format!("on_session_prompt_settled.{reason}");
            let (_, settled) = webhook(&version, &name).unwrap_or_else(|| panic!("{v}: {name}"));
            assert!(
                matches!(settled, Signal::PromptSettled { .. }),
                "{v}: {name} read as {settled:?}"
            );
        }
    }
}

#[test]
fn reconcile_reads_the_open_prompts_of_a_recorded_resume() {
    for version in versions() {
        let v = version.display();
        let frames = version.join("frames");
        let approval = read(&frames.join("session.resume.with-approval.json"));
        let prompts = approval["received"]["result"]["prompts"]
            .as_array()
            .expect("prompts");
        assert!(
            prompts
                .iter()
                .filter_map(from_snapshot_prompt)
                .any(|p| matches!(p, Prompt::Approval { .. })),
            "{v}: no approval in {prompts:?}"
        );
        let clarify = read(&frames.join("session.resume.with-clarify.json"));
        let requests = clarify["received"]["result"]["open_requests"]
            .as_array()
            .expect("open_requests");
        assert!(
            requests
                .iter()
                .filter_map(from_open_request)
                .any(|p| matches!(p, Prompt::ClarifyBatch { .. })),
            "{v}: no clarify in {requests:?}"
        );
    }
}
