//! The tests of `code::confined`.

use super::*;

/// A file's mode is the one in place (a `.env` at 0600 stays 0600); a
/// tree only says whether it is executable.
#[cfg(unix)]
#[test]
fn a_rewrite_keeps_the_mode_in_place_and_only_the_execute_bit_moves() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap();
    let mode = |name: &str| {
        std::fs::metadata(folder.join(name))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777
    };
    std::fs::write(folder.join(".env"), "A=1\n").unwrap();
    std::fs::set_permissions(folder.join(".env"), std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(folder.join("run.sh"), "x\n").unwrap();
    std::fs::set_permissions(
        folder.join("run.sh"),
        std::fs::Permissions::from_mode(0o750),
    )
    .unwrap();
    let root = Root::open(&folder).unwrap();
    root.write_file(".env", b"A=2\n", Mode::Executable(false))
        .unwrap();
    assert_eq!(mode(".env"), 0o600);
    root.write_file(".env", b"A=3\n", Mode::Keep).unwrap();
    assert_eq!(mode(".env"), 0o600);
    root.write_file("run.sh", b"y\n", Mode::Keep).unwrap();
    assert_eq!(mode("run.sh"), 0o750);
    root.write_file("run.sh", b"z\n", Mode::Executable(false))
        .unwrap();
    assert_eq!(mode("run.sh"), 0o640);
    root.write_file("run.sh", b"w\n", Mode::Executable(true))
        .unwrap();
    assert_eq!(mode("run.sh"), 0o750);
    // setuid, setgid and sticky never carry over.
    // (the sticky bit, which a person may set and a write does not clear)
    std::fs::set_permissions(
        folder.join("run.sh"),
        std::fs::Permissions::from_mode(0o1755),
    )
    .unwrap();
    assert_eq!(mode("run.sh"), 0o1755);
    root.write_file("run.sh", b"s\n", Mode::Keep).unwrap();
    assert_eq!(mode("run.sh"), 0o755);
    // New files follow the umask, never a fixed mode.
    root.write_file("new.txt", b"n\n", Mode::Keep).unwrap();
    root.write_file("new.sh", b"n\n", Mode::Executable(true))
        .unwrap();
    assert_eq!(mode("new.txt") & 0o111, 0);
    assert_eq!(mode("new.sh") & 0o100, 0o100);
}

#[cfg(unix)]
#[test]
fn a_link_on_the_way_or_at_the_name_is_never_followed() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("folder");
    let outside = base.join("outside");
    std::fs::create_dir_all(folder.join("real")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret"), "outside\n").unwrap();
    symlink(&outside, folder.join("out")).unwrap();
    symlink(outside.join("secret"), folder.join("link")).unwrap();
    let root = Root::open(&folder).unwrap();
    assert!(matches!(
        root.write_file("out/secret", b"x", Mode::Keep),
        Err(Refusal::LinkOnTheWay)
    ));
    assert!(matches!(
        root.remove("out/secret"),
        Err(Refusal::LinkOnTheWay)
    ));
    // At the name itself, the link is replaced, not written through.
    root.write_file("link", b"inside\n", Mode::Keep).unwrap();
    assert_eq!(
        std::fs::read_to_string(outside.join("secret")).unwrap(),
        "outside\n"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("link")).unwrap(),
        "inside\n"
    );
    assert_eq!(root.kind("link").unwrap(), Kind::File);
    // A predictable temporary planted as a link is not used.
    symlink(outside.join("secret"), folder.join("real/.a.subrosa-step")).unwrap();
    root.write_file("real/a", b"a\n", Mode::Keep).unwrap();
    assert_eq!(
        std::fs::read_to_string(outside.join("secret")).unwrap(),
        "outside\n"
    );
    // Missing folders are made; emptied ones go with the removal.
    root.write_file("new/deep/b", b"b\n", Mode::Executable(true))
        .unwrap();
    assert!(root.remove("new/deep/b").unwrap());
    assert!(!folder.join("new").exists());
    assert!(root.remove("link").unwrap());
    assert_eq!(
        std::fs::read_to_string(outside.join("secret")).unwrap(),
        "outside\n"
    );
    assert!(!root.remove("missing/x").unwrap());
    // A name as long as a name can be still gets its temporary.
    let long = "n".repeat(250);
    root.write_file(&long, b"long\n", Mode::Keep).unwrap();
    assert_eq!(
        std::fs::read_to_string(folder.join(&long)).unwrap(),
        "long\n"
    );
    assert!(matches!(
        root.write_file("../x", b"x", Mode::Keep),
        Err(Refusal::NotInside)
    ));
}

/// A folder swapped for a link to somewhere else after the walk met it
/// (the agent racing the listing): the walk does not go into the link,
/// so no name it reports stands for a file outside the root.
#[cfg(unix)]
#[test]
fn a_walk_never_follows_a_folder_swapped_for_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("work");
    let outside = base.join("outside");
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(folder.join("sub/inside.txt"), "in").unwrap();
    std::fs::write(outside.join("SECRET_NAME"), "key").unwrap();
    let root = Root::open(&folder).unwrap();
    let mut seen = Vec::new();
    root.visit(|found| {
        if found.name == "sub" && found.kind == Kind::Folder {
            // Swapped between the listing and the descent.
            std::fs::rename(folder.join("sub"), folder.join("sub.real")).unwrap();
            std::os::unix::fs::symlink(&outside, folder.join("sub")).unwrap();
        }
        seen.push(found.name.clone());
        Visit::Descend
    })
    .unwrap();
    assert!(
        seen.iter().all(|name| !name.contains("SECRET_NAME")),
        "{seen:?}"
    );
    // A second walk sees the link as a link, and the real folder.
    let mut again = Vec::new();
    root.visit(|found| {
        again.push((found.name.clone(), found.kind));
        Visit::Descend
    })
    .unwrap();
    assert!(
        again.contains(&("sub".to_string(), Kind::Link)),
        "{again:?}"
    );
    assert!(again.contains(&("sub.real/inside.txt".to_string(), Kind::File)));
    assert!(again.iter().all(|(name, _)| !name.contains("SECRET_NAME")));
}
