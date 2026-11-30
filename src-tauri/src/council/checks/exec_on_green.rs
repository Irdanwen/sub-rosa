//! What a control runs once its checks are green (moved out of `exec.rs`
//! unchanged, the file-size ratchet: a file never grows past its ceiling):
//! the mutation probe of the builder's diff, and the objection seat's rival
//! judged by the app, with the reading of the project's answers.

use super::*;

/// The mutation probe of a control: the mutants of the builder's diff
/// (`mutation`), every one when affordable, else a draw without bias, each
/// run like the control itself (the same proxies, the same jails), in
/// parallel and bounded, and each one's fate; and whether the diff held
/// code at all.
pub(super) fn mutation_probe(
    control: &Control<'_>,
    loaded: &store::Loaded,
    changed: &[String],
    seed: u64,
    same: &(dyn Fn() -> Result<(), Broken> + Sync),
    bound: Duration,
) -> (Vec<super::super::mutation::Tried>, bool) {
    let jail = Jail {
        deadline: bound.min(control.jail.deadline),
        ..*control.jail
    };
    use super::super::mutation::{self, Fate, Tried};
    let ecosystem = loaded.manifest.ecosystem;
    let lang = super::super::vet::lang(ecosystem);
    let read = |tree: &str, name: &str| {
        control
            .timeline
            .file_at(tree, name)
            .ok()
            .flatten()
            .and_then(|bytes| String::from_utf8(bytes).ok())
    };
    // What a Rust crate loads by `#[path]` is its code, whatever its name.
    let mut loaded_by_path = BTreeSet::new();
    if ecosystem == Ecosystem::Cargo {
        for name in changed {
            if name.to_ascii_lowercase().ends_with(".rs") {
                if let Some(now) = read(control.tree, name) {
                    loaded_by_path.extend(mutation::rust_path_targets(name, &now));
                }
            }
        }
    }
    let mut all = Vec::new();
    let mut code_diff = false;
    for name in changed {
        if !mutation::is_code_of(lang, name) && !loaded_by_path.contains(name) {
            continue;
        }
        let Some(now) = read(control.tree, name) else {
            continue;
        };
        code_diff = true;
        all.extend(mutation::of_file(
            lang,
            name,
            read(control.base_tree, name).as_deref(),
            &now,
        ));
    }
    let picked = mutation::drawn(
        all,
        mutation::affordable(ecosystem),
        &mut super::super::probe::Draw::new(seed),
    );
    let files: Vec<String> = loaded.files.iter().map(|file| file.path.clone()).collect();
    let fates = in_parallel(picked.clone(), &|mutant: mutation::Mutant| {
        let overlay = [CheckFile {
            path: mutant.path.clone(),
            content: mutant.content.clone(),
        }];
        let ran = run_checks_with(
            &jail,
            control.timeline,
            control.tree,
            ecosystem,
            &loaded.files,
            &loaded.extra(&overlay),
            same,
        );
        match ran {
            Err(_) => Fate::Stillborn,
            Ok(runs) => {
                let verdicts: Vec<Option<bool>> = files
                    .iter()
                    .map(|file| super::super::probe::green(&runs, file))
                    .collect();
                if verdicts.contains(&Some(false)) {
                    Fate::Killed
                } else if verdicts.iter().all(|verdict| *verdict == Some(true)) {
                    Fate::Survived
                } else {
                    Fate::Stillborn
                }
            }
        }
    });
    let tried = picked
        .into_iter()
        .zip(fates)
        .map(|(mutant, fate)| Tried { mutant, fate })
        .collect();
    (tried, code_diff)
}

/// The objection seat's rival for a verified green, judged by the app
/// (pass 5): the checks run against the rival (condition a), then the
/// seat's input called on the builder's code and on the rival, in the
/// project's own process (condition b). Proved only if both hold.
pub(super) fn contest(
    control: &Control<'_>,
    loaded: &store::Loaded,
    seat: &dyn super::super::ObjectionSeat,
) -> super::super::objection::Contestation {
    use super::super::objection::{self, Contestation, Reply, SetAside};
    let ecosystem = loaded.manifest.ecosystem;
    let lang = super::super::vet::lang(ecosystem);
    let modules = super::super::probe::interface_modules(lang, &loaded.manifest.interface);
    let proposal = super::super::Proposal {
        ecosystem,
        files: loaded.files.clone(),
    };
    let message = objection::rival_message(&loaded.manifest.interface, &modules, &proposal);
    let set_aside = |why: SetAside, input: String, detail: String| Contestation {
        proved: false,
        set_aside: Some(why),
        input,
        builder: None,
        rival: None,
        why: String::new(),
        detail,
        proposal: None,
    };
    let reply = match seat.contest(&message) {
        Ok(reply) => reply,
        // The seat's model refused: said, with its cause; no other model.
        Err(objection::SeatFailure::ModelRefused(cause)) => {
            return set_aside(SetAside::SeatRefused, String::new(), cause)
        }
        // Cut at its tokens, or empty (pass 7): said with its cause,
        // counted, never a proof, never asked again.
        Err(objection::SeatFailure::Cut(cause)) => {
            return set_aside(SetAside::Cut, String::new(), cause)
        }
        Err(objection::SeatFailure::Unavailable(cause)) => {
            return set_aside(SetAside::Unread, String::new(), cause)
        }
    };
    let rival = match objection::read(Some(&reply)) {
        Reply::Rival(rival) => rival,
        Reply::None => return set_aside(SetAside::NoRoom, String::new(), String::new()),
        Reply::Unread(why) => return set_aside(SetAside::Unread, String::new(), why),
    };
    let input = objection::input_text(&rival);
    let names = separation::proxied_names(&loaded.manifest.interface);
    if !modules.contains(&rival.path) || !names.contains(&rival.call) {
        return set_aside(
            SetAside::NotTheModule,
            input,
            format!(
                "{} is not a module and a function the card names",
                rival.path
            ),
        );
    }
    // The input must be in the card's domain (pass 6), checked by the app
    // on the form received: not of the types or the number the signature
    // writes, no proof.
    if let Err(why) = objection::in_domain(&loaded.manifest.interface, &rival.call, &rival.args) {
        return set_aside(SetAside::OutOfDomain, input, why);
    }
    let overlay = [CheckFile {
        path: rival.path.clone(),
        content: rival.content.clone(),
    }];
    let same = || Ok(());
    // (a) Every check passes on the rival.
    let green = run_checks_with(
        control.jail,
        control.timeline,
        control.tree,
        ecosystem,
        &loaded.files,
        &loaded.extra(&overlay),
        &same,
    )
    .ok()
    .map(|runs| {
        loaded
            .files
            .iter()
            .all(|file| super::super::probe::green(&runs, &file.path) == Some(true))
    });
    // (b) The input, on the builder's code and on the rival.
    let builder = evaluate(control, loaded, &[], &rival);
    let rival_outcome = evaluate(control, loaded, &overlay, &rival);
    let why = objection::judge(green, &builder, &rival_outcome);
    Contestation {
        proved: why.is_none(),
        set_aside: why,
        input,
        builder: Some(builder),
        rival: Some(rival_outcome),
        why: rival.why.clone(),
        detail: String::new(),
        proposal: Some(rival),
    }
}

/// What the call `rival.call(rival.args)` gives on the builder's tree with
/// `overlay` over it, measured in the project's own process, under its own
/// jail, by the separation's wire: a value, an exception by its name, or
/// nothing comparable.
fn evaluate(
    control: &Control<'_>,
    loaded: &store::Loaded,
    overlay: &[CheckFile],
    rival: &super::super::objection::Rival,
) -> super::super::objection::Outcome {
    use super::super::objection::Outcome;
    use std::io::Write as _;
    let unknown = |why: &str| Outcome::Unknown(why.to_string());
    let ecosystem = loaded.manifest.ecosystem;
    let jail = control.jail;
    let Ok(runs_root) = validated_runs_root(jail) else {
        return unknown("no runs folder");
    };
    let mut extra = loaded.extra(overlay);
    if super::super::deps::lent(extra.deps, "node_modules") && ecosystem == Ecosystem::NodeTest {
        extra
            .links
            .push(("node_modules".into(), jail.folder.join("node_modules")));
    }
    let Ok(made) = export(
        &runs_root,
        control.timeline,
        control.tree,
        &[],
        &extra,
        true,
    ) else {
        return unknown("the tree could not be exported");
    };
    let Ok(line) = command(
        ecosystem,
        &[],
        &made,
        jail,
        extra.deps,
        &loaded.manifest.interface,
        &token(),
    ) else {
        return unknown("no runner");
    };
    let Some(server) = line.server else {
        return unknown("not separated");
    };
    use crate::hermes_bridge::headless::{checks_jail_profile_for, ChecksRole};
    let Some(profile) = checks_jail_profile_for(
        jail.data_dir,
        &made.dir,
        &made.aux.join(PROJECT_WORK),
        ChecksRole::Project {
            server: &server.script,
            mirror: &made.checks,
        },
    ) else {
        return unknown("no jail on this system");
    };
    let profile_path = made.dir.join("project.sb");
    if write_file(&profile_path, profile.as_bytes(), false).is_err() {
        return unknown("the profile could not be written");
    }
    let launch = Launch {
        profile: Some(profile_path),
        envs: Vec::new(),
        closed: true,
    };
    let module = if ecosystem == Ecosystem::Pytest {
        rival
            .path
            .strip_prefix("src/")
            .unwrap_or(&rival.path)
            .trim_end_matches(".py")
            .replace('/', ".")
    } else {
        rival.path.clone()
    };
    let messages = [
        serde_json::json!({"op": "import", "module": module}),
        serde_json::json!({"op": "attr", "module": module, "name": rival.call}),
    ];
    let args: Vec<serde_json::Value> = rival
        .args
        .iter()
        .map(|arg| separation::wire_arg(ecosystem, arg))
        .collect();
    let [(up_dir, up), (down_dir, down)] = PIPES;
    let request = made.aux.join(up_dir).join(up);
    let reply = made.aux.join(down_dir).join(down);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let deadline = jail.deadline.min(Duration::from_secs(30));
    std::thread::scope(|scope| {
        let served = scope.spawn(|| {
            jailed_run::run_until(
                &jailed_run::Request {
                    launch: &launch,
                    command: &server.command,
                    cwd: &made.tree,
                    stdin: Vec::new(),
                    deadline,
                    extra: server.envs.clone(),
                },
                &jailed_run::Unwatched,
                &stop,
            )
        });
        let (send, receive) = std::sync::mpsc::channel();
        let (request, reply, messages, args) = (
            request.clone(),
            reply.clone(),
            messages.clone(),
            args.clone(),
        );
        // The app's own side of the wire, on a thread of its own: a server
        // that never opens its pipes would block it, never the control.
        std::thread::spawn(move || {
            let talk = || -> Option<serde_json::Value> {
                let mut writer = open_fifo(&request, true)?;
                let mut reader = std::io::BufReader::new(open_fifo(&reply, false)?);
                let mut ask = |message: &serde_json::Value| -> Option<serde_json::Value> {
                    writeln!(writer, "{message}").ok()?;
                    let line = read_answer_line(&mut reader, MAX_ANSWER, Duration::from_secs(20))?;
                    serde_json::from_slice(&line).ok()
                };
                // The module, the name, then the call by the name's handle.
                let mut answer = serde_json::Value::Null;
                for message in &messages {
                    answer = ask(message)?;
                    if answer.get("ok").is_none() {
                        return Some(answer);
                    }
                }
                let Some(handle) = answer["ok"]["$handle"].as_u64() else {
                    return Some(serde_json::json!({"refused": "the name is not a function"}));
                };
                ask(&serde_json::json!({"op": "call", "h": handle, "args": args, "kwargs": {}}))
            };
            let _ = send.send(talk());
        });
        let outcome = match receive.recv_timeout(deadline).ok().flatten() {
            Some(answer) => read_answer(&answer),
            None => unknown("the project's process did not answer in time"),
        };
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = served.join();
        outcome
    })
}

/// One end of a pipe of the app's, opened without ever blocking for good:
/// the writing end retried while no reader is there (bounded), the reading
/// end opened at once; then both made blocking again.
#[cfg(unix)]
fn open_fifo(path: &Path, write: bool) -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::os::unix::io::AsRawFd as _;
    let started = std::time::Instant::now();
    let file = loop {
        let mut options = std::fs::OpenOptions::new();
        options
            .read(!write)
            .write(write)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
        match options.open(path) {
            Ok(file) => break file,
            Err(error)
                if error.raw_os_error() == Some(libc::ENXIO)
                    && started.elapsed() < Duration::from_secs(20) =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return None,
        }
    };
    // SAFETY: fcntl(2) on a descriptor this function owns.
    unsafe {
        let flags = libc::fcntl(file.as_raw_fd(), libc::F_GETFL);
        if flags < 0 || libc::fcntl(file.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK) < 0
        {
            return None;
        }
    }
    Some(file)
}

/// No pipe of the app's is opened off Unix: the separated run needs a jail
/// this build has not (lot C7.5 found it compiling for Windows).
#[cfg(not(unix))]
fn open_fifo(_path: &Path, _write: bool) -> Option<std::fs::File> {
    None
}

/// The most bytes the app reads of one answer of the project's process:
/// past it, or without an end of line, nothing comparable.
pub(crate) const MAX_ANSWER: usize = 64 * 1024;

/// The most characters of a value the report keeps, the cut said.
pub(crate) const MAX_KEPT: usize = 400;

/// One answer of the project's process: one line of `reader`, at most
/// `max` bytes, its end of line included, from a pipe whose writer may not
/// be there yet: an end of file is waited out for `wait` (the pass-5
/// measure lost answers to that race). `None` past the bound, or still no
/// end of line once `wait` is over.
pub(crate) fn read_answer_line(
    reader: &mut impl std::io::BufRead,
    max: usize,
    wait: Duration,
) -> Option<Vec<u8>> {
    use std::io::{BufRead as _, Read as _};
    let started = std::time::Instant::now();
    let mut line = Vec::new();
    loop {
        let room = u64::try_from(max.saturating_sub(line.len())).unwrap_or(0);
        let read = (&mut *reader)
            .take(room)
            .read_until(b'\n', &mut line)
            .ok()?;
        if line.last() == Some(&b'\n') {
            return Some(line);
        }
        if line.len() >= max || started.elapsed() > wait {
            return None;
        }
        if read == 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// `text` kept to [`MAX_KEPT`] characters, the cut said.
pub(crate) fn kept(text: &str) -> String {
    if text.chars().count() <= MAX_KEPT {
        return text.to_string();
    }
    let head: String = text.chars().take(MAX_KEPT).collect();
    format!("{head}... (cut at {MAX_KEPT} characters)")
}

/// What one reply of the separation's wire says, as an outcome.
fn read_answer(answer: &serde_json::Value) -> super::super::objection::Outcome {
    use super::super::objection::Outcome;
    if let Some(raised) = answer.get("raise") {
        return Outcome::Raised(kept(
            raised
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Error"),
        ));
    }
    if let Some(value) = answer.get("ok") {
        if value.to_string().contains("\"$handle\"") {
            return Outcome::Unknown("a value that is not data".into());
        }
        return Outcome::Value(kept(&value.to_string()));
    }
    Outcome::Unknown(
        answer
            .get("refused")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("an answer the app does not read")
            .chars()
            .take(200)
            .collect(),
    )
}
