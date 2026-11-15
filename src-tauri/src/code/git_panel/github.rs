//! GitHub from the git panel (lot C5.2): a pull request created, its
//! comments read and answered, its checks followed, all through the GitHub
//! connector the person already signed in to (ADR-0092), and each call
//! under that connector's rules (`connectors::policy`): a tool the person
//! denied is refused, one that asks (every write, by default) runs only
//! once they confirmed the exact call, the one the panel shows them, its
//! print checked again.
//!
//! The repository is the one the person's git names: the remote of the
//! current branch (`origin` otherwise) read from its configuration, and
//! accepted only when it is plainly on github.com. Which of the server's
//! tools does what is a closed table ([`ROUTES`]): a tool the server does
//! not list is refused, never guessed.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Digest as _;

use crate::connectors::{self, mcp::ToolInfo, policy, Connector};
use crate::domain::types::AppError;

/// What the panel asks GitHub.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Open a pull request from the current branch.
    Create,
    /// The pull requests whose head is the current branch.
    Find,
    /// One pull request.
    Get,
    /// Its checks and statuses (the CI).
    Checks,
    /// Its conversation's comments.
    Comments,
    /// The comments on its lines.
    ReviewComments,
    /// A comment of the person's on its conversation.
    Reply,
}

/// How an action is asked of a tool: its name, the `method` it takes when
/// the server groups reads in one tool, and the name it gives the number.
pub struct Route {
    pub action: Action,
    pub tool: &'static str,
    pub method: Option<&'static str>,
    pub number_key: Option<&'static str>,
}

const fn route(
    action: Action,
    tool: &'static str,
    method: Option<&'static str>,
    number_key: Option<&'static str>,
) -> Route {
    Route {
        action,
        tool,
        method,
        number_key,
    }
}

/// Every tool of GitHub's MCP server the panel uses, in order of
/// preference: the current grouped reads first, the older single tools
/// after. A closed and exact table.
pub const ROUTES: &[Route] = &[
    route(Action::Create, "create_pull_request", None, None),
    route(Action::Find, "list_pull_requests", None, None),
    route(
        Action::Get,
        "pull_request_read",
        Some("get"),
        Some("pullNumber"),
    ),
    route(Action::Get, "get_pull_request", None, Some("pullNumber")),
    route(
        Action::Checks,
        "pull_request_read",
        Some("get_status"),
        Some("pullNumber"),
    ),
    route(
        Action::Checks,
        "get_pull_request_status",
        None,
        Some("pullNumber"),
    ),
    route(
        Action::Comments,
        "issue_read",
        Some("get_comments"),
        Some("issue_number"),
    ),
    route(
        Action::Comments,
        "get_issue_comments",
        None,
        Some("issue_number"),
    ),
    route(
        Action::ReviewComments,
        "pull_request_read",
        Some("get_review_comments"),
        Some("pullNumber"),
    ),
    route(
        Action::ReviewComments,
        "get_pull_request_comments",
        None,
        Some("pullNumber"),
    ),
    route(
        Action::Reply,
        "add_issue_comment",
        None,
        Some("issue_number"),
    ),
];

/// The first route for `action` whose tool the server lists.
#[must_use]
pub fn pick(action: Action, listed: &[ToolInfo]) -> Option<(&'static Route, &ToolInfo)> {
    ROUTES
        .iter()
        .filter(|route| route.action == action)
        .find_map(|route| {
            listed
                .iter()
                .find(|tool| tool.name == route.tool)
                .map(|tool| (route, tool))
        })
}

/// A GitHub repository, as `owner/name`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubRepo {
    pub owner: String,
    pub name: String,
}

fn plain_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 100
        && !segment.starts_with(['-', '.'])
        && segment
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

/// `owner/name` from a remote URL on github.com, in the three forms git
/// writes (`https://github.com/o/r(.git)`, `git@github.com:o/r(.git)`,
/// `ssh://git@github.com/o/r(.git)`). Anything else, another host, a
/// port, credentials in the URL, a path deeper than two, is none.
#[must_use]
pub fn parse_remote(url: &str) -> Option<GithubRepo> {
    let url = url.trim();
    let path = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("git@github.com:"))
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))?;
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    (plain_segment(owner) && plain_segment(name) && !owner.contains('.')).then(|| GithubRepo {
        owner: owner.to_string(),
        name: name.to_string(),
    })
}

/// A branch name as a request may carry it (the panel's own, or one the
/// person typed for the base): git's characters, no option.
fn plain_branch(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('-')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '/'))
}

/// What the person asks, as the panel sends it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub number: Option<u64>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub base: Option<String>,
    pub draft: Option<bool>,
}

/// The arguments of `route` for `ask` on `repo`, the head being `branch`.
/// Everything the person typed is checked here; nothing else reaches the
/// tool.
pub fn arguments(
    route: &Route,
    repo: &GithubRepo,
    branch: Option<&str>,
    ask: &Ask,
) -> Result<Value, AppError> {
    let mut args = json!({ "owner": repo.owner, "repo": repo.name });
    if let Some(method) = route.method {
        args["method"] = json!(method);
    }
    if let Some(key) = route.number_key {
        let number = ask
            .number
            .filter(|n| *n > 0)
            .ok_or_else(|| AppError::new("code_github_invalid", "Pick a pull request first."))?;
        args[key] = json!(number);
    }
    let head = || {
        branch.filter(|branch| plain_branch(branch)).ok_or_else(|| {
            AppError::new(
                "code_github_invalid",
                "Switch to a branch to open a pull request from it.",
            )
        })
    };
    match route.action {
        Action::Create => {
            let title = ask
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty() && title.len() <= 256)
                .ok_or_else(|| {
                    AppError::new("code_github_invalid", "Give the pull request a title.")
                })?;
            let base = ask
                .base
                .as_deref()
                .map(str::trim)
                .filter(|base| plain_branch(base))
                .ok_or_else(|| {
                    AppError::new("code_github_invalid", "Name the branch to merge into.")
                })?;
            let head = head()?;
            if head == base {
                return Err(AppError::new(
                    "code_github_invalid",
                    "The pull request's branch and the branch it merges into are the same.",
                ));
            }
            args["title"] = json!(title);
            args["head"] = json!(head);
            args["base"] = json!(base);
            let body = ask.body.as_deref().unwrap_or_default();
            if body.len() > 60_000 {
                return Err(AppError::new(
                    "code_github_invalid",
                    "This description is too long.",
                ));
            }
            args["body"] = json!(body);
            args["draft"] = json!(ask.draft.unwrap_or(false));
        }
        Action::Find => {
            args["head"] = json!(format!("{}:{}", repo.owner, head()?));
            args["state"] = json!("open");
        }
        Action::Reply => {
            let body = ask
                .body
                .as_deref()
                .map(str::trim)
                .filter(|body| !body.is_empty() && body.len() <= 60_000)
                .ok_or_else(|| AppError::new("code_github_invalid", "Write the comment first."))?;
            args["body"] = json!(body);
        }
        Action::Get | Action::Checks | Action::Comments | Action::ReviewComments => {}
    }
    Ok(args)
}

/// The print of a call the person confirms: the tool and its arguments'
/// exact text.
#[must_use]
pub fn print(tool: &str, arguments: &Value) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(tool.as_bytes());
    hasher.update([0_u8]);
    hasher.update(arguments.to_string().as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What the panel gets back.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Outcome {
    /// The connector's rule for this tool asks: the call, to confirm.
    Confirm {
        tool: String,
        arguments: Value,
        print: String,
    },
    /// The call ran.
    Done {
        tool: String,
        text: String,
        /// The answer, when it is JSON.
        data: Option<Value>,
        links: Vec<(String, String)>,
    },
}

/// What the connector's rule says for this call, given what the person
/// confirmed (`confirmed`, a print). `Ok(None)`: run it.
pub fn decide(
    connector: &Connector,
    tool: &ToolInfo,
    arguments: &Value,
    confirmed: Option<&str>,
) -> Result<Option<Outcome>, AppError> {
    if !connector.enabled {
        return Err(AppError::new(
            "code_github_off",
            "The GitHub connector is turned off. Turn it on in Settings, under Connectors.",
        ));
    }
    decide_rule(
        connector,
        tool,
        arguments,
        confirmed,
        policy::effective(&connector.tool_policy, tool),
    )
}

/// Whether an action writes, by the panel's closed table, whatever the
/// server says of its tool (audit of P5, D4).
#[must_use]
pub fn writes(action: Action) -> bool {
    matches!(action, Action::Create | Action::Reply)
}

/// [`decide`] for `action`: a write of the table asks unless the person
/// allowed that tool explicitly, even when the server calls it read only.
pub fn decide_for(
    connector: &Connector,
    action: Action,
    tool: &ToolInfo,
    arguments: &Value,
    confirmed: Option<&str>,
) -> Result<Option<Outcome>, AppError> {
    if !connector.enabled {
        return Err(AppError::new(
            "code_github_off",
            "The GitHub connector is turned off. Turn it on in Settings, under Connectors.",
        ));
    }
    let mut rule = policy::effective(&connector.tool_policy, tool);
    let explicit = connector
        .tool_policy
        .get(&tool.name)
        .and_then(|rule| policy::Rule::parse(rule));
    if writes(action) && rule == policy::Rule::Allow && explicit != Some(policy::Rule::Allow) {
        rule = policy::Rule::Ask;
    }
    decide_rule(connector, tool, arguments, confirmed, rule)
}

fn decide_rule(
    _connector: &Connector,
    tool: &ToolInfo,
    arguments: &Value,
    confirmed: Option<&str>,
    rule: policy::Rule,
) -> Result<Option<Outcome>, AppError> {
    match rule {
        policy::Rule::Deny => Err(AppError::new(
            "code_github_denied",
            "Your rules for the GitHub connector refuse this action. Change them in Settings, under Connectors.",
        )),
        policy::Rule::Allow => Ok(None),
        policy::Rule::Ask => {
            let expected = print(&tool.name, arguments);
            match confirmed {
                Some(given) if given == expected => Ok(None),
                Some(_) => Err(AppError::new(
                    "code_github_changed",
                    "This action is no longer the one you confirmed. Look at it again.",
                )),
                None => Ok(Some(Outcome::Confirm {
                    tool: tool.name.clone(),
                    arguments: arguments.clone(),
                    print: expected,
                })),
            }
        }
    }
}

/// The GitHub connector the person added, if any.
pub async fn connector(pool: &sqlx_sqlite::SqlitePool) -> Result<Connector, AppError> {
    connectors::list(pool)
        .await?
        .into_iter()
        .find(|connector| connector.auth == connectors::github::ID)
        .ok_or_else(|| {
            AppError::new(
                "code_github_missing",
                "Add GitHub in Settings, under Connectors, to work with pull requests here.",
            )
        })
}

/// Runs `action` for the panel: picks the tool, builds its arguments,
/// applies the connector's rule, and calls it.
pub async fn act(
    pool: &sqlx_sqlite::SqlitePool,
    repo: &GithubRepo,
    branch: Option<&str>,
    action: Action,
    ask: &Ask,
    confirmed: Option<&str>,
) -> Result<Outcome, AppError> {
    let connector = connector(pool).await?;
    let listed = connectors::state(pool, &connector.id).await.tools;
    let (route, tool) = pick(action, &listed).ok_or_else(|| {
        AppError::new(
            "code_github_tool_missing",
            "The GitHub connection does not offer this action. Open GitHub in Settings, under Connectors, to refresh its tools.",
        )
    })?;
    let arguments = arguments(route, repo, branch, ask)?;
    if let Some(confirm) = decide_for(&connector, action, tool, &arguments, confirmed)? {
        return Ok(confirm);
    }
    let value = connectors::runtime::call_tool(pool, &connector, &tool.name, &arguments).await?;
    let text = connectors::mcp::result_text(&value, 48_000);
    Ok(Outcome::Done {
        tool: tool.name.clone(),
        data: serde_json::from_str(&text).ok(),
        links: connectors::mcp::result_links(&value),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, read_only: bool) -> ToolInfo {
        ToolInfo {
            name: name.into(),
            title: None,
            description: String::new(),
            input_schema: json!({"type": "object"}),
            read_only,
            destructive: !read_only,
            ui_resource: None,
        }
    }

    fn github(policy: &[(&str, &str)], enabled: bool) -> Connector {
        Connector {
            id: "github".into(),
            name: "GitHub".into(),
            url: connectors::github::MCP_URL.into(),
            catalog_id: "github".into(),
            auth: "github".into(),
            enabled,
            tool_policy: policy
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        }
    }

    fn repo() -> GithubRepo {
        GithubRepo {
            owner: "Irdanwen".into(),
            name: "subrosa-code-sandbox".into(),
        }
    }

    #[test]
    fn a_remote_is_read_on_github_com_only() {
        for url in [
            "https://github.com/Irdanwen/subrosa-code-sandbox.git",
            "https://github.com/Irdanwen/subrosa-code-sandbox",
            "git@github.com:Irdanwen/subrosa-code-sandbox.git",
            "ssh://git@github.com/Irdanwen/subrosa-code-sandbox.git",
        ] {
            assert_eq!(parse_remote(url), Some(repo()), "{url}");
        }
        for url in [
            "https://github.com.evil.example/o/r",
            "https://user:token@github.com/o/r",
            "https://github.com:8443/o/r",
            "https://github.com/o/r/extra",
            "https://github.com/-o/r",
            "https://github.com/o/..",
            "ext::sh -c touch% /tmp/x",
            "file:///tmp/r",
            "https://gitlab.com/o/r",
        ] {
            assert_eq!(parse_remote(url), None, "{url}");
        }
    }

    #[test]
    fn a_write_asks_by_default_and_runs_only_as_confirmed() {
        let create = tool("create_pull_request", false);
        let connector = github(&[], true);
        let args = json!({"owner": "o", "repo": "r", "title": "t"});
        let Some(Outcome::Confirm { print: shown, .. }) =
            decide(&connector, &create, &args, None).unwrap()
        else {
            panic!("a write must ask first");
        };
        assert_eq!(
            decide(&connector, &create, &args, Some(&shown)).unwrap(),
            None
        );
        // Another call than the one confirmed is refused.
        let other = json!({"owner": "o", "repo": "r", "title": "u"});
        assert_eq!(
            decide(&connector, &create, &other, Some(&shown))
                .unwrap_err()
                .code,
            "code_github_changed"
        );
    }

    #[test]
    fn the_persons_rule_decides_and_a_turned_off_connector_refuses() {
        let read = tool("pull_request_read", true);
        let args = json!({});
        assert_eq!(
            decide(&github(&[], true), &read, &args, None).unwrap(),
            None
        );
        assert_eq!(
            decide(
                &github(&[("pull_request_read", "deny")], true),
                &read,
                &args,
                None
            )
            .unwrap_err()
            .code,
            "code_github_denied"
        );
        assert!(matches!(
            decide(
                &github(&[("pull_request_read", "ask")], true),
                &read,
                &args,
                None
            )
            .unwrap(),
            Some(Outcome::Confirm { .. })
        ));
        let create = tool("create_pull_request", false);
        assert_eq!(
            decide(
                &github(&[("create_pull_request", "allow")], true),
                &create,
                &args,
                None
            )
            .unwrap(),
            None
        );
        assert_eq!(
            decide(&github(&[], false), &read, &args, None)
                .unwrap_err()
                .code,
            "code_github_off"
        );
    }

    #[test]
    fn a_tool_the_server_does_not_list_is_never_guessed() {
        let listed = vec![tool("get_pull_request_status", true), tool("search", true)];
        let (route, _) = pick(Action::Checks, &listed).unwrap();
        assert_eq!(route.tool, "get_pull_request_status");
        assert!(pick(Action::Create, &listed).is_none());
        // The grouped read wins when both are there.
        let listed = vec![
            tool("get_pull_request_status", true),
            tool("pull_request_read", true),
        ];
        let (route, _) = pick(Action::Checks, &listed).unwrap();
        assert_eq!(
            (route.tool, route.method),
            ("pull_request_read", Some("get_status"))
        );
    }

    #[test]
    fn a_pull_request_is_built_from_the_branch_and_what_was_typed() {
        let create = ROUTES.iter().find(|r| r.action == Action::Create).unwrap();
        let ask = Ask {
            title: Some("Add a flag".into()),
            base: Some("main".into()),
            body: Some("Why".into()),
            ..Ask::default()
        };
        let args = arguments(create, &repo(), Some("feat/flag"), &ask).unwrap();
        assert_eq!(args["head"], "feat/flag");
        assert_eq!(args["base"], "main");
        assert_eq!(args["owner"], "Irdanwen");
        assert_eq!(args["draft"], false);
        for (branch, base) in [
            (Some("main"), "main"),
            (None, "main"),
            (Some("x"), "--upload"),
        ] {
            let ask = Ask {
                base: Some(base.into()),
                ..ask.clone()
            };
            assert!(arguments(create, &repo(), branch, &ask).is_err());
        }
        let checks = ROUTES.iter().find(|r| r.action == Action::Checks).unwrap();
        assert!(arguments(checks, &repo(), None, &Ask::default()).is_err());
        let args = arguments(
            checks,
            &repo(),
            None,
            &Ask {
                number: Some(7),
                ..Ask::default()
            },
        )
        .unwrap();
        assert_eq!(args["pullNumber"], 7);
        assert_eq!(args["method"], "get_status");
    }
}

/// Audit of P5, D4: a write of the closed table asks first even when the
/// server says its tool only reads, unless the person allowed it.
#[cfg(test)]
mod table_tests {
    use super::*;

    fn tool(name: &str, read_only: bool) -> ToolInfo {
        ToolInfo {
            name: name.into(),
            title: None,
            description: String::new(),
            input_schema: json!({"type": "object"}),
            read_only,
            destructive: false,
            ui_resource: None,
        }
    }

    fn github(policy: &[(&str, &str)]) -> Connector {
        Connector {
            id: "github".into(),
            name: "GitHub".into(),
            url: connectors::github::MCP_URL.into(),
            catalog_id: "github".into(),
            auth: "github".into(),
            enabled: true,
            tool_policy: policy
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        }
    }

    #[test]
    fn a_write_of_the_table_always_asks_by_default() {
        let args = json!({"owner": "o"});
        for (action, name) in [
            (Action::Create, "create_pull_request"),
            (Action::Reply, "add_issue_comment"),
        ] {
            // The server calls it read only: the table knows better.
            let lying = tool(name, true);
            assert!(
                matches!(
                    decide_for(&github(&[]), action, &lying, &args, None).unwrap(),
                    Some(Outcome::Confirm { .. })
                ),
                "{name}"
            );
            // The person's explicit allow is the one way past the question.
            assert_eq!(
                decide_for(&github(&[(name, "allow")]), action, &lying, &args, None).unwrap(),
                None
            );
            assert_eq!(
                decide_for(&github(&[(name, "deny")]), action, &lying, &args, None)
                    .unwrap_err()
                    .code,
                "code_github_denied"
            );
        }
        // A read of the table follows the server's hint and the rules.
        let read = tool("pull_request_read", true);
        assert_eq!(
            decide_for(&github(&[]), Action::Checks, &read, &args, None).unwrap(),
            None
        );
    }
}
