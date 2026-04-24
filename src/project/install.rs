use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const RUNNER_CONFIG_FILE: &str = "runner_path.txt";

pub struct RuntimeResolution {
    pub path: PathBuf,
    pub warning: Option<String>,
    pub uses_runner: bool,
}

pub fn add_to_path_interactive() -> Result<String, String> {
    confirm("Install zitoc into a system folder and add it to your user PATH? (y/n)")?;

    let current_exe = env::current_exe().map_err(|err| err.to_string())?;
    let install_dir = install_dir()?;
    let installed_exe = install_dir.join("zitoc.exe");
    let installed_runner = install_dir.join(runner_file_name());

    fs::create_dir_all(&install_dir).map_err(|err| err.to_string())?;
    if !same_path(&current_exe, &installed_exe) {
        fs::copy(&current_exe, &installed_exe).map_err(|err| err.to_string())?;
    }
    let runner_message = sync_runner_into_install(&current_exe, &installed_runner)?;

    ensure_user_path(&install_dir)?;

    Ok(format!(
        "zitoc installed to {}\n{}\nRestart your terminal so PATH refreshes everywhere.",
        installed_exe.display(),
        runner_message
    ))
}

pub fn destroy_interactive() -> Result<String, String> {
    confirm("Remove zitoc from PATH and delete the installed compiler copy? (y/n)")?;

    let install_dir = install_dir()?;
    let installed_exe = install_dir.join("zitoc.exe");
    let installed_runner = install_dir.join(runner_file_name());
    let runner_config = runner_config_path()?;
    let current_exe = env::current_exe().map_err(|err| err.to_string())?;

    remove_user_path(&install_dir)?;

    if same_path(&current_exe, &installed_exe) {
        schedule_self_delete(
            &installed_exe,
            &installed_runner,
            &runner_config,
            &install_dir,
        )?;
        Ok(
            "zitoc uninstall scheduled.\nClose this process and the installed copy will remove itself."
                .to_string(),
        )
    } else {
        if installed_exe.exists() {
            fs::remove_file(&installed_exe).map_err(|err| err.to_string())?;
        }
        if installed_runner.exists() {
            fs::remove_file(&installed_runner).map_err(|err| err.to_string())?;
        }
        if runner_config.exists() {
            fs::remove_file(&runner_config).map_err(|err| err.to_string())?;
        }
        if install_dir.exists() {
            let _ = fs::remove_dir_all(&install_dir);
        }
        Ok("Installed zitoc copy removed and PATH cleaned.".to_string())
    }
}

pub fn set_runner_path(path: &str) -> Result<String, String> {
    let source = resolve_user_path(path)?;
    if !source.exists() {
        return Err(format!("Runner not found: {}", source.to_string_lossy()));
    }
    if !source.is_file() {
        return Err(format!(
            "Runner path is not a file: {}",
            source.to_string_lossy()
        ));
    }

    let install_dir = install_dir()?;
    let installed_runner = install_dir.join(runner_file_name());
    fs::create_dir_all(&install_dir).map_err(|err| err.to_string())?;
    if !same_path(&source, &installed_runner) {
        fs::copy(&source, &installed_runner).map_err(|err| err.to_string())?;
    }
    write_runner_config(Some(&installed_runner))?;

    Ok(format!(
        "zito-runner configured at {}\nSlim builds will use this runner, and `zitoc addpath` will keep it next to the installed compiler.",
        installed_runner.display()
    ))
}

pub fn clear_runner_path() -> Result<String, String> {
    write_runner_config(None)?;
    Ok("Explicit zito-runner path cleared. Compilation will now look only for a sibling zito-runner binary.".to_string())
}

pub fn runner_status() -> Result<String, String> {
    let current_exe = env::current_exe().map_err(|err| err.to_string())?;
    let sibling = sibling_runner_path(&current_exe);
    let configured = read_runner_config()?;
    let resolution = resolve_runtime_exe(&current_exe)?;
    let mut lines = Vec::new();

    lines.push(format!("zitoc: {}", current_exe.display()));
    lines.push(format!(
        "sibling runner: {}",
        if sibling.exists() {
            sibling.display().to_string()
        } else {
            "missing".to_string()
        }
    ));
    lines.push(format!(
        "configured runner: {}",
        configured
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "none".to_string())
    ));
    lines.push(format!(
        "active runtime base: {}",
        resolution.path.display()
    ));
    if let Some(warning) = resolution.warning {
        lines.push(format!("warning: {warning}"));
    } else if resolution.uses_runner {
        lines.push("status: compact runner builds are available".to_string());
    }

    Ok(lines.join("\n"))
}

pub fn resolve_runtime_exe(current_exe: &Path) -> Result<RuntimeResolution, String> {
    let sibling = sibling_runner_path(current_exe);
    if sibling.exists() {
        return Ok(RuntimeResolution {
            path: sibling,
            warning: None,
            uses_runner: true,
        });
    }

    if let Some(configured) = read_runner_config()? {
        if configured.exists() {
            return Ok(RuntimeResolution {
                path: configured,
                warning: None,
                uses_runner: true,
            });
        }
        return Ok(RuntimeResolution {
            path: current_exe.to_path_buf(),
            warning: Some(format!(
                "Configured zito-runner is missing at {}. Falling back to zitoc.exe, so output binaries will be bloated. Restore the runner with `zitoc runner set <path-to-zito-runner.exe>`.",
                configured.display()
            )),
            uses_runner: false,
        });
    }

    Ok(RuntimeResolution {
        path: current_exe.to_path_buf(),
        warning: Some(
            "zito-runner was not found next to zitoc.exe. Falling back to zitoc.exe, so output binaries will be bloated. Put zito-runner next to zitoc or run `zitoc runner set <path-to-zito-runner.exe>`."
                .to_string(),
        ),
        uses_runner: false,
    })
}

fn confirm(prompt: &str) -> Result<(), String> {
    println!("{prompt}");
    print!("> ");
    io::stdout().flush().map_err(|err| err.to_string())?;

    let mut answer = String::new();
    io::stdin()
        .read_line(&mut answer)
        .map_err(|err| err.to_string())?;

    let answer = answer.trim().to_ascii_lowercase();
    if answer == "y" || answer == "yes" {
        Ok(())
    } else {
        Err("Cancelled by user.".to_string())
    }
}

fn install_dir() -> Result<PathBuf, String> {
    if cfg!(windows) {
        let base = env::var("LOCALAPPDATA")
            .or_else(|_| env::var("APPDATA"))
            .map_err(|_| "LOCALAPPDATA/APPDATA is unavailable".to_string())?;
        Ok(Path::new(&base).join("Programs").join("Zitoc"))
    } else {
        let home = env::var("HOME").map_err(|_| "HOME is unavailable".to_string())?;
        Ok(Path::new(&home).join(".local").join("bin").join("zitoc"))
    }
}

fn ensure_user_path(dir: &Path) -> Result<(), String> {
    let dir_str = dir.to_string_lossy().to_string();
    let mut entries = user_path_entries()?;
    if !entries.iter().any(|entry| same_entry(entry, &dir_str)) {
        entries.push(dir_str);
        set_user_path_entries(&entries)?;
    }
    Ok(())
}

fn remove_user_path(dir: &Path) -> Result<(), String> {
    let dir_str = dir.to_string_lossy().to_string();
    let entries = user_path_entries()?;
    let filtered = entries
        .into_iter()
        .filter(|entry| !same_entry(entry, &dir_str))
        .collect::<Vec<_>>();
    set_user_path_entries(&filtered)
}

fn user_path_entries() -> Result<Vec<String>, String> {
    let path = read_user_path()?;
    Ok(path
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(ToOwned::to_owned)
        .collect())
}

fn set_user_path_entries(entries: &[String]) -> Result<(), String> {
    let joined = entries.join(";");
    let escaped = joined.replace('\'', "''");
    let script = format!("[Environment]::SetEnvironmentVariable('Path', '{escaped}', 'User')");
    let status = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .status()
        .map_err(|err| err.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Failed to update user PATH".to_string())
    }
}

fn read_user_path() -> Result<String, String> {
    let output = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "[Environment]::GetEnvironmentVariable('Path', 'User')",
        ])
        .output()
        .map_err(|err| err.to_string())?;
    if !output.status.success() {
        return Err("Failed to read user PATH".to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn schedule_self_delete(
    exe_path: &Path,
    runner_path: &Path,
    config_path: &Path,
    install_dir: &Path,
) -> Result<(), String> {
    let exe = exe_path.to_string_lossy();
    let runner = runner_path.to_string_lossy();
    let config = config_path.to_string_lossy();
    let dir = install_dir.to_string_lossy();
    let command = format!(
        "ping 127.0.0.1 -n 3 > nul && if exist \"{runner}\" del /f /q \"{runner}\" && if exist \"{config}\" del /f /q \"{config}\" && del /f /q \"{exe}\" && rmdir /s /q \"{dir}\""
    );
    Command::new("cmd")
        .args(["/C", &command])
        .spawn()
        .map_err(|err| err.to_string())?;
    Ok(())
}

fn sync_runner_into_install(current_exe: &Path, installed_runner: &Path) -> Result<String, String> {
    if let Some(source) = preferred_runner_source(current_exe, installed_runner)? {
        if !same_path(&source, installed_runner) {
            fs::copy(&source, installed_runner).map_err(|err| err.to_string())?;
        }
        write_runner_config(Some(installed_runner))?;
        Ok(format!(
            "zito-runner available at {}. Compiled apps will use the slim runtime stub.",
            installed_runner.display()
        ))
    } else {
        write_runner_config(None)?;
        Ok(
            "zito-runner was not found. `zitoc` was installed, but slim builds are disabled until you run `zitoc runner set <path-to-zito-runner.exe>`."
                .to_string(),
        )
    }
}

fn preferred_runner_source(
    current_exe: &Path,
    installed_runner: &Path,
) -> Result<Option<PathBuf>, String> {
    let sibling = sibling_runner_path(current_exe);
    if sibling.exists() {
        return Ok(Some(sibling));
    }
    if let Some(configured) = read_runner_config()? {
        if configured.exists() {
            return Ok(Some(configured));
        }
    }
    if installed_runner.exists() {
        return Ok(Some(installed_runner.to_path_buf()));
    }
    Ok(None)
}

fn runner_config_path() -> Result<PathBuf, String> {
    Ok(install_dir()?.join(RUNNER_CONFIG_FILE))
}

fn read_runner_config() -> Result<Option<PathBuf>, String> {
    let path = runner_config_path()?;
    if !path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(&path).map_err(|err| err.to_string())?;
    let trimmed = content.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(trimmed)))
    }
}

fn write_runner_config(path: Option<&Path>) -> Result<(), String> {
    let config_path = runner_config_path()?;
    if let Some(path) = path {
        if let Some(parent) = config_path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(&config_path, path.to_string_lossy().as_ref()).map_err(|err| err.to_string())?;
    } else if config_path.exists() {
        fs::remove_file(&config_path).map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn sibling_runner_path(current_exe: &Path) -> PathBuf {
    current_exe
        .parent()
        .map(|dir| dir.join(runner_file_name()))
        .unwrap_or_else(|| PathBuf::from(runner_file_name()))
}

fn runner_file_name() -> &'static str {
    if cfg!(windows) {
        "zito-runner.exe"
    } else {
        "zito-runner"
    }
}

fn resolve_user_path(raw: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        Ok(path)
    } else {
        Ok(env::current_dir()
            .map_err(|err| err.to_string())?
            .join(path))
    }
}

fn same_entry(left: &str, right: &str) -> bool {
    normalize_entry(left).eq_ignore_ascii_case(&normalize_entry(right))
}

fn normalize_entry(value: &str) -> String {
    value
        .trim()
        .trim_end_matches('\\')
        .trim_end_matches('/')
        .to_string()
}

fn same_path(left: &Path, right: &Path) -> bool {
    normalize_entry(&left.to_string_lossy())
        .eq_ignore_ascii_case(&normalize_entry(&right.to_string_lossy()))
}
