//! The window's turn, made (lot C7.6): what the orchestrator asked
//! ([`TurnRequest`]) becomes one run of the code command line
//! (`subrosa-code run`, ADR-0123), which is the app's own runtime under its
//! own jail, guard, egress filter and rules, minus a window; and what the
//! run did becomes the report ([`TurnReport`]) the loop keeps.
//!
//! The executor decides nothing. It runs the turn it is given, on the model
//! the roster gave the role, and reports the reply and the cost it read,
//! or says the cost is not known (the loop then counts the whole
//! reservation: "maybe billed"). Its refusals are all before the call:
//!
//! - **The model is the role's.** A turn whose model is not a seat of its
//!   role in the roster the loop froze is refused, and a run that says it
//!   used another model than the one asked is an error, never a reply
//!   (the code command line does not fall back, and this checks it).
//! - **The confidentiality is the composition's.** In the confidential
//!   composition a model the operator does not declare `e2ee` or `private`
//!   is refused: the surface shows the same word, and the turn cannot
//!   quietly run elsewhere.
//! - **The builder's run is kept.** Its first turn starts a run, and every
//!   later one resumes it (`--resume`), so its session lives from one task to
//!   the next. The other roles start a run of their own each time, in Plan
//!   (read only): the check author writes its block in its reply, the lead
//!   its cards.
//!
//! The command line is a program beside the app (or named by
//! `SUBROSA_CODE_BIN`): the app bundle does not carry it yet, and without it
//! no turn is made and the surface offers no start ([`CliOperator::ready`]).
//! There is no other path: a turn is never made in-process, outside the
//! jail.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::Command;

use super::ledger::SeatRow;
use super::turns::{TurnReport, TurnRequest};
use crate::code::event::{CodeEvent, CodeEventLine, RunStatus};

/// The deadline of one turn.
pub const TURN_DEADLINE: Duration = Duration::from_secs(45 * 60);

/// The program's name, beside the app.
pub const PROGRAM: &str = "subrosa-code";

/// What the loop asks of an operator: one run.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub model: String,
    /// `build` or `plan`.
    pub mode: &'static str,
    pub tree: String,
    pub prompt: String,
    pub budget_usd: f64,
    /// The run to continue (the builder's, kept), or a new one.
    pub resume: Option<String>,
}

/// What a run gave back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub reply: Option<String>,
    /// The run's id: what a later turn resumes.
    pub session: Option<String>,
    /// What this turn cost, when the run said it whole.
    pub cost_usd: Option<f64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    /// The model the run says it used.
    pub model: Option<String>,
    /// A completion may have been billed that the cost leaves out.
    pub incomplete: bool,
    pub error: Option<String>,
}

/// Whoever makes a run: the command line, or a script in a test.
#[allow(async_fn_in_trait)]
pub trait Operator: Sync {
    async fn run(&self, call: &Call) -> Outcome;
}

/// What a turn is held to: the roster the loop froze and what the operator
/// declares of each model.
pub struct Policy<'a> {
    pub composition: &'a str,
    pub seats: &'a [SeatRow],
    /// The privacy the catalog declares of a model (`e2ee`, `private`...).
    pub privacy: &'a (dyn Fn(&str) -> Option<String> + Sync),
}

/// The mode a role works in: only the builder writes.
#[must_use]
pub fn mode_of(role: &str) -> &'static str {
    if role == "builder" {
        "build"
    } else {
        "plan"
    }
}

fn refused(line_id: &str, why: &str) -> TurnReport {
    // No call was made: nothing was billed.
    TurnReport {
        line_id: line_id.to_string(),
        cost_usd: Some(0.0),
        error: Some(why.to_string()),
        ..Default::default()
    }
}

/// Checks a turn against its policy, before anything runs. `Err` is the
/// sentence.
fn held(policy: &Policy<'_>, turn: &TurnRequest) -> Result<(), String> {
    if !matches!(turn.role.as_str(), "lead" | "builder" | "check_author") {
        return Err(format!("{} is not a role that makes a turn.", turn.role));
    }
    if !policy
        .seats
        .iter()
        .any(|seat| seat.role == turn.role && seat.model == turn.model)
    {
        return Err(format!(
            "{} is not the model of the {} seat.",
            turn.model, turn.role
        ));
    }
    if policy.composition == "confidential"
        && !matches!(
            (policy.privacy)(crate::code::guard::priced_model(&turn.model)).as_deref(),
            Some("e2ee" | "private")
        )
    {
        return Err(format!(
            "{} is not declared private by the operator, and this team is confidential.",
            turn.model
        ));
    }
    Ok(())
}

/// Makes the turn and reports it.
pub async fn make_turn<O: Operator>(
    operator: &O,
    policy: &Policy<'_>,
    turn: &TurnRequest,
) -> TurnReport {
    if let Err(why) = held(policy, turn) {
        return refused(&turn.line_id, &why);
    }
    let call = Call {
        model: turn.model.clone(),
        mode: mode_of(&turn.role),
        tree: turn.tree.clone(),
        prompt: turn.prompt.clone(),
        budget_usd: turn.reserved_usd,
        // Only the builder's run is kept between tasks.
        resume: (turn.role == "builder")
            .then(|| turn.session.clone())
            .flatten()
            .filter(|run| !run.is_empty()),
    };
    let outcome = operator.run(&call).await;
    // A run on another model than the one asked is not a reply: it may have
    // been billed, and the loop is told it came back with nothing.
    if let Some(used) = &outcome.model {
        if used != &turn.model {
            return TurnReport {
                line_id: turn.line_id.clone(),
                session: outcome.session,
                error: Some(format!(
                    "The run used {used} where {} was asked.",
                    turn.model
                )),
                ..Default::default()
            };
        }
    }
    let known_cost = outcome.cost_usd.filter(|_| !outcome.incomplete);
    TurnReport {
        line_id: turn.line_id.clone(),
        reply: outcome.reply,
        session: outcome.session,
        cost_usd: known_cost,
        input_tokens: known_cost.and(outcome.input_tokens),
        output_tokens: known_cost.and(outcome.output_tokens),
        error: outcome.error,
    }
}

/// The command line as an operator.
pub struct CliOperator {
    program: PathBuf,
    data_dir: Option<PathBuf>,
}

impl CliOperator {
    /// The program beside the app, or `SUBROSA_CODE_BIN`; `None` when there
    /// is none.
    #[must_use]
    pub fn find(data_dir: Option<PathBuf>) -> Option<Self> {
        let program = std::env::var_os("SUBROSA_CODE_BIN")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::current_exe()
                    .ok()?
                    .parent()
                    .map(|dir| dir.join(PROGRAM))
            })
            .filter(|path| path.is_file())?;
        Some(Self { program, data_dir })
    }

    #[must_use]
    pub fn at(program: &Path, data_dir: Option<PathBuf>) -> Self {
        Self {
            program: program.to_path_buf(),
            data_dir,
        }
    }

    fn arguments(&self, call: &Call) -> Vec<String> {
        let mut args = vec![
            "run".into(),
            "--dir".into(),
            call.tree.clone(),
            "--model".into(),
            call.model.clone(),
            "--mode".into(),
            call.mode.into(),
            "--budget".into(),
            format!("{:.4}", call.budget_usd.max(0.0001)),
            "--prompt-file".into(),
            "-".into(),
        ];
        if let Some(run) = &call.resume {
            args.push("--resume".into());
            args.push(run.clone());
        }
        if let Some(dir) = &self.data_dir {
            args.push("--data-dir".into());
            args.push(dir.to_string_lossy().into_owned());
        }
        args
    }
}

/// Reads the run's lines into an outcome.
fn read(lines: &[String]) -> Outcome {
    let mut out = Outcome::default();
    let (mut before, mut usage_cost, mut finished) = (0.0_f64, None::<f64>, false);
    for text in lines {
        let Ok(line) = serde_json::from_str::<CodeEventLine>(text) else {
            continue;
        };
        out.session = Some(line.run_id.clone());
        match line.event {
            CodeEvent::RunStarted {
                model, spent_usd, ..
            } => {
                out.model = Some(model);
                before = spent_usd.unwrap_or(0.0);
            }
            CodeEvent::MessageCompleted { text, interim, .. } if !interim => {
                out.reply = Some(text);
            }
            CodeEvent::Usage {
                input_tokens,
                output_tokens,
                cost_usd,
                estimated,
                ..
            } => {
                out.input_tokens = Some(input_tokens);
                out.output_tokens = Some(output_tokens);
                usage_cost = cost_usd;
                // An estimate is not what the operator billed.
                if estimated {
                    out.incomplete = true;
                }
            }
            CodeEvent::Error { message, .. } => out.error = Some(message),
            CodeEvent::RunFinished {
                status,
                reason,
                cost_usd,
                cost_incomplete,
                ..
            } => {
                finished = true;
                out.incomplete |= cost_incomplete;
                // Cumulative across the run's invocations: this turn's own
                // cost is what it added.
                out.cost_usd = cost_usd.or(usage_cost).map(|total| (total - before).max(0.0));
                if status == RunStatus::Failed {
                    out.error
                        .get_or_insert_with(|| reason.unwrap_or_else(|| "The run failed.".into()));
                }
            }
            _ => {}
        }
    }
    if !finished {
        // No last line: the run was cut, and a completion may be billed.
        out.incomplete = true;
        out.cost_usd = None;
        out.error
            .get_or_insert_with(|| "The run ended without saying how.".into());
    }
    out
}

impl Operator for CliOperator {
    async fn run(&self, call: &Call) -> Outcome {
        let mut child = match Command::new(&self.program)
            .args(self.arguments(call))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                // Nothing started: nothing was billed.
                return Outcome {
                    cost_usd: Some(0.0),
                    error: Some(format!("The code command line did not start: {error}")),
                    ..Default::default()
                };
            }
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(call.prompt.as_bytes()).await;
        }
        let Some(stdout) = child.stdout.take() else {
            return Outcome::default();
        };
        let mut lines = Vec::new();
        let collect = async {
            let mut reader = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                lines.push(line);
            }
        };
        let finished = tokio::time::timeout(TURN_DEADLINE, collect).await.is_ok();
        if !finished {
            let _ = child.kill().await;
        }
        let _ = child.wait().await;
        let mut out = read(&lines);
        if !finished {
            out.incomplete = true;
            out.error
                .get_or_insert_with(|| "The turn ran past its deadline.".into());
        }
        out
    }
}

// --- The window's command ---------------------------------------------------------

/// A turn as the window hands it back.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnInput {
    pub line_id: String,
    pub mandate_id: String,
    pub task_id: String,
    pub phase: super::Phase,
    pub role: String,
    pub model: String,
    pub attempt: i64,
    pub turn: i64,
    pub session: Option<String>,
    pub tree: String,
    pub prompt: String,
    pub reserved_usd: f64,
}

impl<'de> serde::Deserialize<'de> for super::Phase {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let word = String::deserialize(deserializer)?;
        Self::parse(&word).ok_or_else(|| serde::de::Error::custom("unknown phase"))
    }
}

impl From<TurnInput> for TurnRequest {
    fn from(turn: TurnInput) -> Self {
        Self {
            line_id: turn.line_id,
            mandate_id: turn.mandate_id,
            task_id: turn.task_id,
            phase: turn.phase,
            role: turn.role,
            model: turn.model,
            attempt: turn.attempt,
            turn: turn.turn,
            session: turn.session,
            tree: turn.tree,
            prompt: turn.prompt,
            reserved_usd: turn.reserved_usd,
        }
    }
}

/// What the window reports on, as it sends it to `code_team_loop_report`.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnOutput {
    pub reply: Option<String>,
    pub session: Option<String>,
    pub cost_usd: Option<f64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub error: Option<String>,
}

impl From<TurnReport> for TurnOutput {
    fn from(report: TurnReport) -> Self {
        Self {
            reply: report.reply,
            session: report.session,
            cost_usd: report.cost_usd,
            input_tokens: report.input_tokens,
            output_tokens: report.output_tokens,
            error: report.error,
        }
    }
}
