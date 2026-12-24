//! One-time migration of the system launcher shipped before CLI support.
//! The privileged shell only sees compile-time constants. Never execute the
//! installed app, a downloaded script or an executable from PATH as root.
use std::process::Command;

// Run exactly the same checks before offering the upgrade and with administrator
// privileges. Require root-owned, non-writable-by-others directories throughout.
const CHECK: &str = concat!(
    r#"set -eu
trusted() {
    [ ! -L "$1" ] && [ -e "$1" ] || return 1
    case "$(/usr/bin/stat -f '%u:%Lp' "$1")" in
        0:[57][0145][0145]) return 0 ;;
        *) return 1 ;;
    esac
}
for dir in usr usr/local usr/local/bin; do
    trusted "$dir" && [ -d "$dir" ] || exit 1
done
cd usr/local/bin
legacy() {
    trusted ziff && [ -f ziff ] && [ -x ziff ] &&
    [ "$(/usr/bin/stat -f '%l' ziff)" = 1 ] &&
    /usr/bin/cmp -s ziff - <<'ZIFF_LEGACY'
"#,
    include_str!("legacy-ziff"),
    "ZIFF_LEGACY\n}\nlegacy || exit 1\n"
);

// Stage beside the target so an interruption cannot truncate the existing CLI.
const REPLACE: &str = concat!(
    r#"umask 077
tmp=$(/usr/bin/mktemp .ziff.XXXXXXXX)
trap '/bin/rm -f "$tmp"' EXIT
/bin/cat > "$tmp" <<'ZIFF_LAUNCHER'
"#,
    include_str!("../../scripts/ziff"),
    r#"ZIFF_LAUNCHER
/bin/chmod 755 "$tmp"
legacy || exit 1
/bin/mv -f "$tmp" ziff
"#
);

const AUTHORIZE: &str = r#"on run argv
    do shell script (item 1 of argv) with administrator privileges
end run"#;

pub(super) fn needs_update() -> bool {
    Command::new("/bin/sh")
        .env_clear()
        .current_dir("/")
        .args(["-c", CHECK])
        .output()
        .is_ok_and(|out| out.status.success())
}

pub(super) fn migrate() -> bool {
    needs_update()
        && Command::new("/usr/bin/osascript")
            .args([
                "-e",
                AUTHORIZE,
                &format!("cd / || exit 1\n{CHECK}{REPLACE}"),
            ])
            .output()
            .is_ok_and(|out| out.status.success())
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{MetadataExt, PermissionsExt},
        path::{Path, PathBuf},
    };

    #[cfg(test)]
    use std::os::unix::fs::symlink;

    fn fixture(root: &Path) -> PathBuf {
        let bin = root.join("usr/local/bin");
        fs::create_dir_all(&bin).unwrap();
        let path = bin.join("ziff");
        fs::write(&path, include_bytes!("legacy-ziff")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    // Use the test account as the expected owner in a private, disposable volume.
    // No authorization dialog or writes to the live installation during tests.
    fn run(root: &Path, action: &str) -> bool {
        let owner = fs::metadata(root).unwrap().uid();
        let check = CHECK.replace("0:[57]", &format!("{owner}:[57]"));
        Command::new("/bin/sh")
            .env_clear()
            .current_dir(root)
            .args(["-c", &format!("{check}{action}")])
            .status()
            .unwrap()
            .success()
    }

    pub fn migrate_fixture(root: &Path) -> PathBuf {
        let cli = fixture(root);
        assert!(run(root, ""));
        assert!(run(root, REPLACE));
        assert_eq!(
            fs::read(&cli).unwrap(),
            include_bytes!("../../scripts/ziff")
        );
        assert_eq!(fs::metadata(&cli).unwrap().mode() & 0o777, 0o755);
        cli
    }

    #[test]
    fn replaces_only_the_original_launcher_once() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let cli = migrate_fixture(root);
        let inode = fs::metadata(&cli).unwrap().ino();
        assert!(!run(root, REPLACE));
        assert_eq!(fs::metadata(&cli).unwrap().ino(), inode);
        assert_eq!(fs::read_dir(cli.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn leaves_missing_modified_and_linked_launchers_alone() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let cli = fixture(root);
        let other = root.join("other");
        fs::rename(&cli, &other).unwrap();
        assert!(!run(root, REPLACE));
        assert!(!cli.exists());
        symlink(&other, &cli).unwrap();
        assert!(!run(root, REPLACE));
        assert!(cli.is_symlink());
        fs::remove_file(&cli).unwrap();
        fs::hard_link(&other, &cli).unwrap();
        assert!(!run(root, REPLACE));
        fs::remove_file(&cli).unwrap();
        fs::rename(&other, &cli).unwrap();
        let custom = [include_str!("legacy-ziff"), "# locally modified\n"].concat();
        fs::write(&cli, &custom).unwrap();
        assert!(!run(root, REPLACE));
        assert_eq!(fs::read_to_string(&cli).unwrap(), custom);
    }

    #[test]
    fn rejects_symlinked_and_shared_writable_directories() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let cli = fixture(root);
        let bin = cli.parent().unwrap();
        fs::set_permissions(bin, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(!run(root, REPLACE));
        fs::set_permissions(bin, fs::Permissions::from_mode(0o755)).unwrap();
        let other = root.join("other");
        fs::rename(bin, &other).unwrap();
        symlink(other, bin).unwrap();
        assert!(!run(root, REPLACE));
        assert_eq!(fs::read(cli).unwrap(), include_bytes!("legacy-ziff"));
    }

    #[test]
    fn rechecks_the_original_before_committing_and_cleans_up_on_failure() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let cli = fixture(root);
        let changed = REPLACE.replace("legacy || exit 1", "echo modified > ziff\nlegacy || exit 1");
        assert!(!run(root, &changed));
        assert_eq!(fs::read_to_string(&cli).unwrap(), "modified\n");
        assert_eq!(fs::read_dir(cli.parent().unwrap()).unwrap().count(), 1);
    }
}
