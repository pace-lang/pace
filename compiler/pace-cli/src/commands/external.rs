use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn is_valid_subcommand_name(cmd: &str) -> bool {
    !cmd.is_empty() && !cmd.contains('/') && !cmd.contains('\\') && cmd != "." && cmd != ".."
}

fn candidate_filenames(cmd: &str, is_windows: bool) -> Vec<String> {
    let base = format!("pace-{}", cmd);
    if is_windows {
        vec![
            format!("{}.exe", base),
            format!("{}.cmd", base),
            format!("{}.bat", base),
            base,
        ]
    } else {
        vec![base]
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn default_pace_bin_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)?;
    Some(home.join(".pace").join("bin"))
}

pub(crate) fn find_external_subcommand_with(
    cmd: &str,
    path_var: Option<&OsStr>,
    pace_bin_dir: Option<&Path>,
    is_windows: bool,
) -> Option<PathBuf> {
    if !is_valid_subcommand_name(cmd) {
        return None;
    }

    let names = candidate_filenames(cmd, is_windows);
    let mut dirs: Vec<PathBuf> = path_var
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    if let Some(bin_dir) = pace_bin_dir {
        dirs.push(bin_dir.to_path_buf());
    }

    for dir in dirs {
        for name in &names {
            let candidate = dir.join(name);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }

    None
}

pub(crate) fn find_external_subcommand(cmd: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH");
    let pace_bin = default_pace_bin_dir();
    find_external_subcommand_with(cmd, path_var.as_deref(), pace_bin.as_deref(), cfg!(windows))
}

pub(crate) fn execute_external(args: &[OsString]) -> ! {
    let Some(first) = args.first() else {
        eprintln!("Error: missing subcommand name");
        std::process::exit(1);
    };
    let cmd = first.to_string_lossy();
    let Some(exe_path) = find_external_subcommand(&cmd) else {
        eprintln!("Error: no such command: '{}'", cmd);
        eprintln!(
            "Tip: install a 'pace-{}' executable on your PATH or in ~/.pace/bin/",
            cmd
        );
        std::process::exit(1);
    };

    let status = Command::new(&exe_path)
        .args(&args[1..])
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();

    match status {
        Ok(exit_status) => {
            if let Some(code) = exit_status.code() {
                std::process::exit(code);
            }
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                if let Some(sig) = exit_status.signal() {
                    std::process::exit(128 + sig);
                }
            }
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("Error: failed to execute '{}': {}", exe_path.display(), e);
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn make_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pace_external_test_{}_{}_{}",
            label,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_fake_exe(path: &Path, body: &str) {
        fs::write(path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).unwrap();
        }
    }

    #[test]
    fn test_finds_external_on_path_and_pace_bin() {
        let base = make_temp_dir("lookup");
        let path_dir = base.join("bin");
        let pace_bin = base.join("pace_home_bin");
        fs::create_dir_all(&path_dir).unwrap();
        fs::create_dir_all(&pace_bin).unwrap();

        let on_path = path_dir.join(if cfg!(windows) {
            "pace-husk.exe"
        } else {
            "pace-husk"
        });
        write_fake_exe(&on_path, "#!/bin/sh\nexit 0\n");

        let in_home = pace_bin.join(if cfg!(windows) {
            "pace-tool.exe"
        } else {
            "pace-tool"
        });
        write_fake_exe(&in_home, "#!/bin/sh\nexit 0\n");

        let joined_path = std::env::join_paths([&path_dir]).unwrap();
        assert_eq!(
            find_external_subcommand_with(
                "husk",
                Some(&joined_path),
                Some(&pace_bin),
                cfg!(windows)
            ),
            Some(on_path)
        );
        assert_eq!(
            find_external_subcommand_with(
                "tool",
                Some(&joined_path),
                Some(&pace_bin),
                cfg!(windows)
            ),
            Some(in_home)
        );
        assert_eq!(
            find_external_subcommand_with(
                "missing",
                Some(&joined_path),
                Some(&pace_bin),
                cfg!(windows)
            ),
            None
        );

        // Reject path traversal / separators
        assert_eq!(
            find_external_subcommand_with(
                "../husk",
                Some(&joined_path),
                Some(&pace_bin),
                cfg!(windows)
            ),
            None
        );
        assert_eq!(
            find_external_subcommand_with(
                "a/b",
                Some(&joined_path),
                Some(&pace_bin),
                cfg!(windows)
            ),
            None
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn test_ignores_non_executable_and_forwards_args_and_exit_code() {
        let base = make_temp_dir("exec");
        let path_dir = base.join("bin");
        fs::create_dir_all(&path_dir).unwrap();

        let non_exec = path_dir.join("pace-noexec");
        fs::write(&non_exec, "#!/bin/sh\nexit 0\n").unwrap();
        let joined_path = std::env::join_paths([&path_dir]).unwrap();
        assert_eq!(
            find_external_subcommand_with("noexec", Some(&joined_path), None, false),
            None
        );

        let echo_cmd = path_dir.join("pace-demo");
        write_fake_exe(&echo_cmd, "#!/bin/sh\nprintf 'args:%s' \"$*\"\nexit 42\n");

        let pace_bin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/debug/pace");
        if !pace_bin.exists() {
            let status = Command::new("cargo")
                .args(["build", "--manifest-path"])
                .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml"))
                .args(["--bin", "pace"])
                .status()
                .unwrap();
            assert!(status.success(), "cargo build --bin pace failed");
        }
        let out = Command::new(&pace_bin)
            .args(["demo", "dev", "--port", "3000"])
            .env("PATH", &joined_path)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(42));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "args:dev --port 3000");

        let _ = fs::remove_dir_all(&base);
    }
}
