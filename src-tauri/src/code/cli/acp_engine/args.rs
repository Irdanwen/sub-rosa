//! The arguments of `acp`, `trust` and the hidden `__acp-session`.

use std::path::PathBuf;

/// `subrosa-code acp --model <id> --budget <usd> [--data-dir <folder>]`.
#[derive(Clone, Debug, PartialEq)]
pub struct AcpArgs {
    pub model: String,
    /// Each session's own budget, in dollars.
    pub budget_usd: f64,
    pub data_dir: Option<PathBuf>,
}

/// `__acp-session`, started by the facade only.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionArgs {
    pub id: String,
    pub dir: PathBuf,
    pub model: String,
    pub budget_usd: f64,
    pub data_dir: PathBuf,
    pub read_only: bool,
    /// What the editor's session spent in its earlier processes.
    pub spent_usd: f64,
}

/// `subrosa-code trust <folder> [--fingerprint <fp> [--read-only]]`.
#[derive(Clone, Debug, PartialEq)]
pub struct TrustArgs {
    pub dir: PathBuf,
    /// The fingerprint shown, to answer for exactly that content.
    pub fingerprint: Option<String>,
    pub read_only: bool,
    pub data_dir: Option<PathBuf>,
}

pub const SESSION_COMMAND: &str = "__acp-session";

fn value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("`{flag}` takes a value."))
}

pub fn parse_acp(mut args: impl Iterator<Item = String>) -> Result<AcpArgs, String> {
    let (mut model, mut budget, mut data_dir) = (None, None, None);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--model" if model.is_none() => model = Some(value(&mut args, "--model")?),
            "--budget" if budget.is_none() => {
                budget = Some(super::super::args::parse_budget(&value(
                    &mut args, "--budget",
                )?)?);
            }
            "--data-dir" if data_dir.is_none() => {
                data_dir = Some(PathBuf::from(value(&mut args, "--data-dir")?));
            }
            other => return Err(format!("`acp` does not take `{other}`.")),
        }
    }
    let (Some(model), Some(budget_usd)) = (model, budget) else {
        return Err("`acp` needs --model and --budget (each session's own).".into());
    };
    Ok(AcpArgs {
        model,
        budget_usd,
        data_dir,
    })
}

pub fn parse_session(mut args: impl Iterator<Item = String>) -> Result<SessionArgs, String> {
    let (mut id, mut dir, mut model, mut budget, mut data_dir) = (None, None, None, None, None);
    let mut read_only = false;
    let mut spent_usd = 0.0;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--id" if id.is_none() => id = Some(value(&mut args, "--id")?),
            "--dir" if dir.is_none() => dir = Some(PathBuf::from(value(&mut args, "--dir")?)),
            "--model" if model.is_none() => model = Some(value(&mut args, "--model")?),
            "--budget" if budget.is_none() => {
                budget = Some(super::super::args::parse_budget(&value(
                    &mut args, "--budget",
                )?)?);
            }
            "--data-dir" if data_dir.is_none() => {
                data_dir = Some(PathBuf::from(value(&mut args, "--data-dir")?));
            }
            "--read-only" => read_only = true,
            "--spent" => {
                spent_usd = value(&mut args, "--spent")?
                    .parse::<f64>()
                    .ok()
                    .filter(|spent| spent.is_finite() && *spent >= 0.0)
                    .ok_or("`--spent` takes what was spent, in dollars.")?;
            }
            other => return Err(format!("`{SESSION_COMMAND}` does not take `{other}`.")),
        }
    }
    match (id, dir, model, budget, data_dir) {
        (Some(id), Some(dir), Some(model), Some(budget_usd), Some(data_dir)) => Ok(SessionArgs {
            id,
            dir,
            model,
            budget_usd,
            data_dir,
            read_only,
            spent_usd,
        }),
        _ => Err(format!("`{SESSION_COMMAND}` is started by `acp` only.")),
    }
}

pub fn parse_trust(mut args: impl Iterator<Item = String>) -> Result<TrustArgs, String> {
    let (mut dir, mut fingerprint, mut data_dir) = (None, None, None);
    let mut read_only = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--fingerprint" if fingerprint.is_none() => {
                fingerprint = Some(value(&mut args, "--fingerprint")?);
            }
            "--read-only" => read_only = true,
            "--data-dir" if data_dir.is_none() => {
                data_dir = Some(PathBuf::from(value(&mut args, "--data-dir")?));
            }
            other if !other.starts_with('-') && dir.is_none() => dir = Some(PathBuf::from(other)),
            other => return Err(format!("`trust` does not take `{other}`.")),
        }
    }
    let dir = dir.ok_or("`trust` names a folder.")?;
    if read_only && fingerprint.is_none() {
        return Err("`--read-only` answers for a fingerprint: pass --fingerprint.".into());
    }
    Ok(TrustArgs {
        dir,
        fingerprint,
        read_only,
        data_dir,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn of(args: &[&str]) -> std::vec::IntoIter<String> {
        args.iter()
            .map(|arg| (*arg).to_string())
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn acp_needs_its_model_and_budget() {
        let parsed = parse_acp(of(&["--model", "m", "--budget", "0.30"])).unwrap();
        assert_eq!(parsed.model, "m");
        assert!((parsed.budget_usd - 0.30).abs() < 1e-9);
        assert!(parse_acp(of(&["--model", "m"])).is_err());
        assert!(parse_acp(of(&["--model", "m", "--budget", "1", "--trust-folder"])).is_err());
        assert!(parse_acp(of(&["--model", "m", "--budget", "500"])).is_err());
    }

    #[test]
    fn trust_answers_only_for_a_fingerprint() {
        let shown = parse_trust(of(&["/w"])).unwrap();
        assert_eq!(shown.fingerprint, None);
        let given = parse_trust(of(&["/w", "--fingerprint", "ab"])).unwrap();
        assert_eq!(given.fingerprint.as_deref(), Some("ab"));
        assert!(parse_trust(of(&["/w", "--read-only"])).is_err());
        assert!(parse_trust(of(&[])).is_err());
    }

    #[test]
    fn a_session_is_named_in_full() {
        let parsed = parse_session(of(&[
            "--id",
            "0123456789abcdef",
            "--dir",
            "/w",
            "--model",
            "m",
            "--budget",
            "1",
            "--data-dir",
            "/d",
            "--read-only",
        ]))
        .unwrap();
        assert!(parsed.read_only);
        assert!(parse_session(of(&["--id", "x"])).is_err());
    }
}
