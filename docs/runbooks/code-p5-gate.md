# The P5 gate: one pull request end to end (lots C5.1 and C5.2)

The gate of palier P5 of the Code plan: a pull request created end to end,
from a run's changes to a pull request on GitHub, on a disposable private
repository. Nothing here is done by an agent alone: creating and deleting
the repository need Morgan's agreement, given for this gate.

## Before

- Morgan's agreement to create, then delete, the private repository
  `Irdanwen/subrosa-code-sandbox`.
- A build of the app with `SUBROSA_GITHUB_CLIENT_ID` set at build time:
  without it, the GitHub connector is not offered (HANDOFF.md, OAuth
  clients).
- `gh` signed in as `Irdanwen`, with the `delete_repo` scope for the last
  step (`gh auth refresh -s delete_repo`).

## The nine steps

1. **Create the repository** (with Morgan's agreement):
   `gh repo create Irdanwen/subrosa-code-sandbox --private --add-readme --description "Sub Rosa P5 gate, disposable"`.
2. **Clone it** into a working folder outside `Documents/Codage/` (for
   example `~/Developer/subrosa-code-sandbox`).
3. **Connect GitHub** in the app: Settings, Connectors, GitHub, then the
   code shown, typed on github.com. Leave its rules as they are (every
   write asks).
4. **Start a run**: a chat whose working folder is the clone, Code mode on,
   and a small request ("add a line to README.md").
5. **Review and stage**: in Changes, turn on "Stage what I keep" and keep
   the part.
6. **Branch and commit** in the Git tab: "Create and switch" with
   `sr-gate-1`, then "Propose a message", edit it if needed, and "Commit"
   (without your hooks).
7. **Push** with your own git, from your terminal:
   `git push -u origin sr-gate-1`. The app does not push.
8. **Open the pull request** in the Git tab: a title, `main` to merge into,
   "Open the pull request", then "Send it" on the confirmation that shows
   the exact call. Check the checks and the comments it shows, add a
   comment from the panel, and confirm it too. Verify from a terminal:
   `gh pr view --repo Irdanwen/subrosa-code-sandbox sr-gate-1`.
9. **Delete the repository** (with Morgan's agreement, given in step 1):
   `gh repo delete Irdanwen/subrosa-code-sandbox --yes`, then the local
   clone.

## What it proves, and what it does not

It proves the panel's path: review, staging, a commit by the app, and a
pull request, its checks and its comments through the connector and its
rules. It does not run the `/sr` workflow (docs/code-cli.md, "On a pull
request"): that needs a published `subrosa-code` bundle for GitHub's
runners, which does not exist yet.
