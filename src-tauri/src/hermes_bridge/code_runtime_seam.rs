//! What a hand over or a give back of a Code mode run's conversation takes
//! from a running app, and everything around it that a test can run (X2,
//! final, B-f). Split from `code_runtime.rs` to keep it under the size
//! ceiling; it is the same module's own, and reads its private items.

use super::*;

/// The table of both homes' readers, as a hand over or a give back reads it.
pub(super) type ReaderTable = Vec<(PathBuf, PathBuf)>;

/// What a hand over or a give back takes from a running app, and nothing
/// else: the table of both homes' readers, and the admin script over a
/// Python and that table. Given to [`take_in_via`] and [`give_back_via`], so
/// a test runs everything around them with its own (X2, final, B-f); the
/// only lines no test can run are the two in [`Seam::of`].
pub(super) struct Seam<'a> {
    pub(super) readers: ReadersOf<'a>,
    pub(super) admin: AdminOver<'a>,
}

/// Asks for the table of readers of the two homes a move is between.
type ReadersOf<'a> = Box<dyn Fn(&Homes<'_>) -> Result<ReaderTable, AppError> + Send + Sync + 'a>;

/// Makes the admin script over a Python and a table of readers.
type AdminOver<'a> = Box<dyn Fn(&Path, ReaderTable) -> Admin + Send + Sync + 'a>;

#[cfg(target_os = "macos")]
impl<'a> Seam<'a> {
    /// The app's own: each home read under its reader, by the runtime's
    /// admin script on the Python given.
    pub(super) fn of(app: &'a AppHandle) -> Self {
        Self {
            readers: Box::new(move |homes| readers_on(app, homes)),
            admin: Box::new(|python, readers| {
                let python = python.to_path_buf();
                Arc::new(move |home, request| admin_with(&python, &readers, home, request))
            }),
        }
    }
}

/// The hand over of [`take_in`], the app's two steps given by a [`Seam`]:
/// the readers are asked for these homes and a failure to make them ends the
/// hand over before anything moves, and the admin script is made over the
/// Python and the table asked for, never an emptier one.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) async fn take_in_via(
    seam: &Seam<'_>,
    data_dir: &Path,
    homes: &Homes<'_>,
    python: &Path,
    run: RunId<'_>,
    session: SessionId<'_>,
) -> Result<(), AppError> {
    let admin = (seam.admin)(python, (seam.readers)(homes)?);
    take_in_core(admin, data_dir, homes, run, session).await
}

/// What a give back prepares once it knows the home holds a conversation
/// that was taken in: the sandboxed home, the Python that runs the admin
/// script, and the reader of the run's home.
pub(super) struct GiveBackParts {
    pub(super) sandboxed: PathBuf,
    pub(super) python: PathBuf,
    pub(super) reader: PathBuf,
}

/// The give back of [`give_back`], the app's steps given: nothing is
/// prepared, asked or moved for a home the app never took a conversation
/// into (the mark of its take in is the one thing that says so), and
/// `Ok(None)` is what it says. Else the parts are prepared, then the readers
/// are asked for the homes they name, then the admin script is made over
/// the Python and the table asked for.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) async fn give_back_via<Prepare, Prepared>(
    seam: &Seam<'_>,
    prepare: Prepare,
    data_dir: &Path,
    home: &Path,
    run: RunId<'_>,
    session: SessionId<'_>,
) -> Result<Option<code_handoff::Returned>, AppError>
where
    Prepare: FnOnce() -> Prepared,
    Prepared: std::future::Future<Output = Result<GiveBackParts, AppError>>,
{
    if !home.join(IMPORTED_MARK).is_file() {
        return Ok(None);
    }
    let GiveBackParts {
        sandboxed,
        python,
        reader,
    } = prepare().await?;
    let homes = Homes {
        sandboxed: &sandboxed,
        home,
        reader: &reader,
    };
    let admin = (seam.admin)(&python, (seam.readers)(&homes)?);
    give_back_core(admin, data_dir, &homes, run, session)
        .await
        .map(Some)
}
