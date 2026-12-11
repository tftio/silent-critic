//! Regression coverage for the dependency-update task's scoped and full modes.

use std::error::Error;
use std::os::unix::fs::PermissionsExt as _;
use std::process::{Command, Output};

fn run_update(
    package: Option<&str>,
    fail_cargo: bool,
) -> Result<(Output, String, String), Box<dyn Error>> {
    let config: toml::Value = toml::from_str(include_str!("../.mise.toml"))?;
    let script = config
        .get("tasks")
        .and_then(|tasks| tasks.get("update"))
        .and_then(|update| update.get("run"))
        .and_then(toml::Value::as_str)
        .ok_or("update task lost its run script")?;
    let dir = tempfile::tempdir()?;
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin)?;
    let commands = dir.path().join("commands");
    let toolchain = dir.path().join("rust-toolchain.toml");
    std::fs::write(&toolchain, "original toolchain\n")?;
    let program = r#"#!/bin/sh
printf '%s' "${0##*/}" >> "$COMMAND_LOG"
printf '<%s>' "$@" >> "$COMMAND_LOG"
printf '\n' >> "$COMMAND_LOG"
if [ "${0##*/}" = cargo ] && [ "$FAIL_CARGO" = true ]; then
  exit 42
fi
if [ "${0##*/}" = taplo ] && [ "$1" = get ]; then
  case "$*" in
    *tools.rust.version*) printf '1.97.1\n' ;;
    *tools.rust.profile*) printf 'minimal\n' ;;
    *tools.rust.components*) printf '["clippy","rustfmt"]\n' ;;
    *) exit 1 ;;
  esac
fi
"#;
    for name in ["mise", "cargo", "prek", "taplo"] {
        let path = bin.join(name);
        std::fs::write(&path, program)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
    }
    let mut command = Command::new("/bin/sh");
    command
        .args(["-eu", "-c", script])
        .current_dir(dir.path())
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("COMMAND_LOG", &commands)
        .env("FAIL_CARGO", if fail_cargo { "true" } else { "false" });
    if let Some(package) = package {
        command.env("usage_cargo_package", package);
    }
    Ok((
        command.output()?,
        std::fs::read_to_string(commands)?,
        std::fs::read_to_string(toolchain)?,
    ))
}

#[test]
fn targeted_update_leaves_toolchain_and_hook_updates_alone() -> Result<(), Box<dyn Error>> {
    for package in ["serde_json", "sha2@0.11.2", "package with spaces; exit 99"] {
        let (output, commands, toolchain) = run_update(Some(package), false)?;
        assert!(output.status.success(), "{output:?}");
        assert_eq!(format!("cargo<update><--package><{package}>\n"), commands);
        assert_eq!("original toolchain\n", toolchain);
    }
    Ok(())
}

#[test]
fn default_update_still_refreshes_all_dependencies_and_derives_the_toolchain()
-> Result<(), Box<dyn Error>> {
    let (output, commands, toolchain) = run_update(None, false)?;
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        concat!(
            "mise<upgrade><--bump><--yes>\n",
            "mise<lock>\n",
            "cargo<update>\n",
            "prek<update>\n",
            "taplo<get><-f><.mise.toml><tools.rust.version>\n",
            "taplo<get><-f><.mise.toml><tools.rust.profile>\n",
            "taplo<get><-o><json><-f><.mise.toml><tools.rust.components>\n",
            "taplo<fmt><rust-toolchain.toml>\n",
        ),
        commands,
    );
    assert!(toolchain.contains("channel = \"1.97.1\""));
    assert!(toolchain.contains("profile = \"minimal\""));
    assert!(toolchain.contains("components = [\"clippy\",\"rustfmt\"]"));
    Ok(())
}

#[test]
fn failed_cargo_updates_stop_without_changing_the_toolchain() -> Result<(), Box<dyn Error>> {
    for package in [None, Some("serde_json")] {
        let (output, commands, toolchain) = run_update(package, true)?;
        assert_eq!(Some(42), output.status.code(), "{output:?}");
        let expected = package.map_or_else(
            || "mise<upgrade><--bump><--yes>\nmise<lock>\ncargo<update>\n".to_owned(),
            |package| format!("cargo<update><--package><{package}>\n"),
        );
        assert_eq!(expected, commands);
        assert_eq!("original toolchain\n", toolchain);
    }
    Ok(())
}
