//! The outside caller check and the status projection of the brg CLI.

use std::collections::HashSet;
use std::io;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::Deserialize;
use serde_json::value::RawValue;

use crate::bounded_process::{self, Limits};

pub enum Status {
    Loading,
    Complete {
        trees: usize,
    },
    Partial {
        trees: usize,
        unreadable_teams: usize,
    },
    Failed(&'static str),
}

pub fn require_outside() -> Result<(), &'static str> {
    let team_context = [
        "BORGCHART_TEAM",
        "BORGCHART_MEMBER",
        "BORGCHART_INCARNATION",
        "BORGCHART_ROLE",
        "BORGCHART_NOTES",
        "BORGCHART_PARENT",
    ];
    if team_context
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()))
    {
        return Err("run brg-hud from a shell outside a borgchart team");
    }
    Ok(())
}

pub fn status(cancelled: &AtomicBool) -> Status {
    let limits = Limits {
        timeout: Duration::from_secs(5),
        stdout_bytes: 2 * 1024 * 1024,
        stderr_bytes: 64 * 1024,
    };
    let output = bounded_process::run(
        Command::new("brg").args(["status", "--json"]),
        limits,
        cancelled,
    );
    match output {
        Ok(output) => project(&output.stdout, output.status.success()),
        Err(bounded_process::Error::Spawn(io::ErrorKind::NotFound)) => {
            Status::Failed("brg was not found on PATH.")
        }
        Err(bounded_process::Error::Spawn(_)) => Status::Failed("Could not start brg."),
        Err(bounded_process::Error::Io) => Status::Failed("Could not read status from brg."),
        Err(bounded_process::Error::Deadline) => Status::Failed("Status read timed out."),
        Err(bounded_process::Error::OutputLimit) => {
            Status::Failed("Status output exceeded its limit.")
        }
        Err(bounded_process::Error::Cancelled) => Status::Failed("Status read cancelled."),
    }
}

#[derive(Deserialize)]
struct StatusRow {
    team: String,
    kind: String,
    state: String,
}

const INVALID_JSON: &str = "brg returned invalid status JSON.";
const NONZERO: &str = "brg could not read local status.";

fn project(bytes: &[u8], success: bool) -> Status {
    let Ok(rows) = serde_json::from_slice::<Vec<&RawValue>>(bytes) else {
        return Status::Failed(if !success && bytes.iter().all(u8::is_ascii_whitespace) {
            NONZERO
        } else {
            INVALID_JSON
        });
    };
    let mut roots = HashSet::new();
    let mut unreadable = HashSet::new();
    let mut invalid_row = false;
    for raw in rows {
        if raw.get().starts_with('{')
            && let Ok(row) = serde_json::from_str::<StatusRow>(raw.get())
            && row.team.split('/').all(valid_segment)
        {
            roots.insert(row.team.split('/').next().unwrap().to_owned());
            if row.kind == "team" && row.state == "unreadable" {
                unreadable.insert(row.team);
            }
        } else {
            invalid_row = true;
        }
    }

    let trees = roots.len();
    if success && !invalid_row && unreadable.is_empty() {
        Status::Complete { trees }
    } else if trees > 0 {
        Status::Partial {
            trees,
            unreadable_teams: unreadable.len(),
        }
    } else {
        Status::Failed(if invalid_row { INVALID_JSON } else { NONZERO })
    }
}

// The status address is slash-separated. A template or member name is not a
// tree identifier, and malformed address segments cannot contribute a root.
fn valid_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 40
        && (segment.as_bytes()[0].is_ascii_lowercase() || segment.as_bytes()[0].is_ascii_digit())
        && segment.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
}
