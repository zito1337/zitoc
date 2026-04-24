use std::env;
use std::io::{self, Write};
use std::path::PathBuf;

use zito::project;
use zito::project::install::{
    add_to_path_interactive, clear_runner_path, destroy_interactive, runner_status, set_runner_path,
};
use zito::project::scaffold::create_project_scaffold;

fn main() {
    if project::maybe_run_embedded() {
        return;
    }

    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        print_help();
        println!();
        println!("Type `help` for commands, `exit` to quit.");
        run_shell();
        return;
    }

    let _ = execute_command(&args);
}

fn run_shell() {
    loop {
        print!("zitoc> ");
        let _ = io::stdout().flush();

        let mut line = String::new();
        if io::stdin().read_line(&mut line).is_err() {
            break;
        }

        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        let args = tokenize_command_line(line);
        if args.is_empty() {
            continue;
        }

        if !execute_command(&args) {
            break;
        }
    }
}

fn execute_command(args: &[String]) -> bool {
    match args[0].as_str() {
        "help" => {
            print_help();
        }
        "exit" | "quit" => return false,
        "init" => {
            let clean = args.iter().skip(1).any(|arg| arg == "--clean");
            let target = args
                .iter()
                .skip(1)
                .find(|arg| arg.as_str() != "--clean")
                .map(String::as_str)
                .unwrap_or(".");
            match resolve_init_dir(target).and_then(|dir| create_project_scaffold(&dir, clean)) {
                Ok(()) => {
                    println!("Zito project scaffold created.");
                    println!("Use `zitoc run .` to compile and launch it.");
                }
                Err(err) => eprintln!("Init failed: {err}"),
            }
        }
        "." => {
            let custom_name = extract_custom_name(&args[1..]);
            match project::compile_project(Some("."), custom_name) {
                Ok(path) => println!("Compilation successful: {}", path.display()),
                Err(err) => eprintln!("Compilation failed: {err}"),
            }
        }
        "run" => {
            let target = args
                .get(1)
                .map(String::as_str)
                .filter(|arg| !arg.starts_with("--"));
            match project::run_project(target) {
                Ok(()) => {}
                Err(err) => eprintln!("Run failed: {err}"),
            }
        }
        "addpath" => match add_to_path_interactive() {
            Ok(message) => println!("{message}"),
            Err(err) => eprintln!("{err}"),
        },
        "runner" => handle_runner_command(&args[1..]),
        "destroy" => match destroy_interactive() {
            Ok(message) => println!("{message}"),
            Err(err) => eprintln!("{err}"),
        },
        path_like => {
            let custom_name = extract_custom_name(&args[1..]);
            match project::compile_project(Some(path_like), custom_name) {
                Ok(path) => println!("Compilation successful: {}", path.display()),
                Err(err) => {
                    eprintln!("Compilation failed: {err}");
                    print_help();
                }
            }
        }
    }

    true
}

fn handle_runner_command(args: &[String]) {
    match args.first().map(String::as_str) {
        Some("status") | None => match runner_status() {
            Ok(message) => println!("{message}"),
            Err(err) => eprintln!("{err}"),
        },
        Some("set") => match args.get(1) {
            Some(path) => match set_runner_path(path) {
                Ok(message) => println!("{message}"),
                Err(err) => eprintln!("{err}"),
            },
            None => eprintln!("Usage: zitoc runner set <path-to-zito-runner.exe>"),
        },
        Some("clear") => match clear_runner_path() {
            Ok(message) => println!("{message}"),
            Err(err) => eprintln!("{err}"),
        },
        Some(other) => {
            eprintln!("Unknown runner command: {other}");
            println!("Usage:");
            println!("  zitoc runner status");
            println!("  zitoc runner set C:\\Path\\To\\zito-runner.exe");
            println!("  zitoc runner clear");
        }
    }
}

fn extract_custom_name(args: &[String]) -> Option<String> {
    args.iter()
        .find(|arg| arg.starts_with("--"))
        .map(|arg| arg.trim_start_matches("--").replace('"', ""))
}

fn resolve_init_dir(target: &str) -> Result<PathBuf, String> {
    let base = if target == "." {
        env::current_dir().map_err(|err| err.to_string())?
    } else {
        PathBuf::from(target)
    };

    let absolute = if base.is_absolute() {
        base
    } else {
        env::current_dir()
            .map_err(|err| err.to_string())?
            .join(base)
    };

    if absolute
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("zito.project"))
    {
        return Err("`init` expects a directory, not a zito.project file".to_string());
    }

    if absolute.exists() && !absolute.is_dir() {
        return Err(format!("Target is not a directory: {}", absolute.display()));
    }

    if !absolute.exists() {
        std::fs::create_dir_all(&absolute).map_err(|err| err.to_string())?;
    }

    Ok(absolute)
}

fn tokenize_command_line(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut escape = false;

    for ch in input.chars() {
        if escape {
            current.push(ch);
            escape = false;
            continue;
        }

        match ch {
            '\\' if in_quotes => escape = true,
            '"' => in_quotes = !in_quotes,
            ' ' | '\t' if !in_quotes => {
                if !current.is_empty() {
                    args.push(current.clone());
                    current.clear();
                }
            }
            _ => current.push(ch),
        }
    }

    if !current.is_empty() {
        args.push(current);
    }

    args
}

fn print_help() {
    println!("Zitoc usage:");
    println!("  zitoc init .                      - create a project in the current folder");
    println!("  zitoc init . --clean              - create a minimal project in the current folder");
    println!("  zitoc init C:\\Path\\To\\Project  - create a project in another folder");
    println!("  zitoc init C:\\Path --clean       - create a minimal project elsewhere");
    println!("  zitoc .                           - compile the current project");
    println!("  zitoc . --myapp                   - compile current project as myapp.exe");
    println!("  zitoc C:\\Path\\zito.project      - compile another project");
    println!("  zitoc run .                       - compile and run the current project");
    println!("  zitoc run C:\\Path\\To\\Project   - compile and run another project");
    println!("  zitoc addpath                     - install zitoc and add it to user PATH");
    println!("  zitoc runner status               - show where zito-runner is resolved from");
    println!("  zitoc runner set C:\\Path\\...    - register/copy a zito-runner for slim builds");
    println!("  zitoc runner clear                - clear an explicit zito-runner override");
    println!("  zitoc destroy                     - remove installed zitoc and clean PATH");
}
