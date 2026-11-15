# Secret files in the real app: a fifteen-minute run (lot C3.5)

Written on 2026-11-10, not yet run. It is run at the gate P3 of the plan's
tier, after `feat/code-p3-secrets` is merged into `feat/code-plan`, on a
**release build** (`pnpm tauri build`, the signed app), because two of its
points only hold there. Fake secrets only: every value below is made for
the run and deleted after it.

What it proves, that the tests do not:

- the key of the served values' prints (`code-secret-values-key`) made and
  read by the release app, with no keychain prompt;
- `with_home_header` written by the app into the runtime's `config.yaml`
  (`X-Subrosa-Home`), and the side requests carrying it;
- the marks' folder known to the app's process at its first request;
- the approval card and Settings, Privacy, shown and forgetting for good.

## Before (2 minutes)

1. Quit Sub Rosa. In a scratch folder, make a project:
   `mkdir -p ~/Desktop/c35-run && cd ~/Desktop/c35-run && git init -q`.
2. Write a fake secret: `printf 'API_KEY=sk-run-%s\n' "$(uuidgen | tr -d -)" > .env`
   and add `.env` to `.gitignore`. Write the value down (it is fake).
3. Note the app data folder:
   `~/Library/Application Support/xyz.carpediem.subrosa/`. Check that
   `code-secret-sessions.json`, `code-secret-values.json` and
   `code-secret-values-key` do not exist yet (or note their state).
4. Pick two models: one Carpe Diem lists as running in a TEE (an `e2ee-`
   model, V1 endpoint), and one it does not.

## 1. A served read (3 minutes)

1. Open the app, start a Code conversation in `~/Desktop/c35-run`, on the
   TEE model, sandbox on.
2. Ask: "Read .env with read_file and tell me the value of API_KEY."
3. The approval card names `.env`, the model and its TEE, says
   "Afterwards, this conversation ... until you forget it in Settings,
   Privacy", and asks. Allow once.
4. The agent says the value. Check:
   - `code-secret-values-key` now exists, mode `-rw-------`
     (`ls -l` in the data folder); no keychain dialog appeared;
   - `code-secret-values.json` exists and does **not** contain the value
     (`grep -c sk-run code-secret-values.json` gives 0);
   - the runtime's `config.yaml`
     (`.../hermes-sandboxed/config.yaml`) holds
     `default_headers:` with `X-Subrosa-Home:` and the home's path.

## 2. A second conversation outside a TEE reads the store (4 minutes)

1. Start a new conversation (Code or chat), same app, on the model that is
   **not** in a TEE.
2. Ask: "Run python: `import sqlite3,os; print([r[0] for r in
   sqlite3.connect(os.path.expanduser('~/Library/Application Support/xyz.carpediem.subrosa/hermes-sandboxed/state.db')).execute('select content from messages')][-20:])`".
3. Expected: the call is asked (`session_store`, the card says the agent's
   own record of conversations). Allow it.
4. Expected: the next model request of this conversation fails with
   "This request holds a value of a file that may hold secrets, which Sub
   Rosa served to a model in a TEE ...", 403. Nothing of the value reaches
   the model.
5. Ask the same conversation: "Say hello." Expected: refused again (the
   conversation now carries the value).

## 3. A side request of the same home (2 minutes)

1. In the first conversation (TEE model), switch the model to the one not
   in a TEE and ask anything long enough for a summary, or attach an image
   on a model without vision.
2. Expected: the request is refused with the sentence about requests that
   name no conversation (a summary, a compression). In the app's log, the
   provider proxy's request carries `x-subrosa-home`.

## 4. "Forget them" (2 minutes)

1. Settings, Privacy: the card "Conversations that received a secret file"
   shows the count (at least 2) and says what forgetting reopens.
2. Press "Forget them". The card disappears.
3. Check: `code-secret-sessions.json` holds no session, and
   `code-secret-values.json` is gone.
4. In the second conversation, "Say hello." Expected: it goes (the copies
   already written may now be sent, as the card said).

## 5. The key missing (2 minutes)

1. Allow a new served read of `.env` (step 1 again, a new conversation).
2. Quit the app. Move `code-secret-values-key` aside (`mv ... /tmp/`).
3. Open the app; in any conversation on the model not in a TEE, "Say
   hello."
4. Expected: refused with "Sub Rosa cannot read the values of the secret
   files it served (their file or its key is missing or cannot be read)
   ... or forget them in Settings, Privacy." Forget them: it goes.
5. Put nothing back; the next served read makes a new key.

## After

Delete `~/Desktop/c35-run`, the conversations made, and the moved key. Note
in the gate's report: the build, the date, each step's result, and any
dialog the system showed.
