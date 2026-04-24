use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::lang::bytecode::Instruction;
use crate::lang::compiler::Compiler;
use crate::lang::parser::Parser;
use crate::lang::vm::VM;
use install::resolve_runtime_exe;

pub mod install;
pub mod scaffold;

const BYTECODE_MAGIC: &[u8; 8] = b"ZITO_APP";
const BUNDLE_MAGIC: &[u8; 8] = b"ZITO_PKG";

#[derive(Serialize, Deserialize)]
struct EmbeddedApp {
    bytecode: Vec<Instruction>,
    libs: Vec<EmbeddedLibrary>,
}

#[derive(Serialize, Deserialize)]
struct EmbeddedLibrary {
    name: String,
    bytes: Vec<u8>,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct ProjectManifest {
    pub name: String,
    pub version: String,
    pub main_file: String,
    pub architecture: String,
    pub bundle_libs: bool,
}

#[derive(Clone, Debug)]
pub struct ProjectPaths {
    pub manifest_path: PathBuf,
    pub project_dir: PathBuf,
}

pub fn maybe_run_embedded() -> bool {
    let Ok(exe_path) = env::current_exe() else {
        return false;
    };
    let Ok(mut file) = File::open(&exe_path) else {
        return false;
    };
    let Ok(metadata) = file.metadata() else {
        return false;
    };
    if metadata.len() <= 16 {
        return false;
    }

    if file.seek(SeekFrom::End(-16)).is_err() {
        return false;
    }
    let mut magic = [0u8; 8];
    if file.read_exact(&mut magic).is_err() {
        return false;
    }

    let mut size_bytes = [0u8; 8];
    if file.read_exact(&mut size_bytes).is_err() {
        return false;
    }
    let size = u64::from_le_bytes(size_bytes) as usize;
    if file.seek(SeekFrom::End(-(16 + size as i64))).is_err() {
        return false;
    }
    let mut payload = vec![0u8; size];
    if file.read_exact(&mut payload).is_err() {
        return false;
    }

    let app_dir = exe_path.parent().map(Path::to_path_buf);
    if &magic == BYTECODE_MAGIC {
        let Ok(bytecode) = bincode::deserialize::<Vec<Instruction>>(&payload) else {
            return false;
        };
        let mut vm = VM::with_runtime_paths(app_dir, None);
        vm.run(&bytecode);
        return true;
    }

    if &magic == BUNDLE_MAGIC {
        let Ok(app) = bincode::deserialize::<EmbeddedApp>(&payload) else {
            return false;
        };
        let embedded_lib_dir = match unpack_embedded_libraries(&exe_path, &app.libs) {
            Ok(dir) => dir,
            Err(err) => {
                eprintln!("Failed to unpack embedded libraries: {err}");
                std::process::exit(1);
            }
        };
        let mut vm = VM::with_runtime_paths(app_dir, embedded_lib_dir);
        vm.run(&app.bytecode);
        return true;
    }

    false
}

pub fn resolve_project_paths(target: Option<&str>) -> Result<ProjectPaths, String> {
    let raw = target.unwrap_or(".");
    let base = if raw == "." {
        env::current_dir().map_err(|err| err.to_string())?
    } else {
        PathBuf::from(raw)
    };

    let absolute = if base.is_absolute() {
        base
    } else {
        env::current_dir()
            .map_err(|err| err.to_string())?
            .join(base)
    };

    let manifest_path = if absolute.is_dir() {
        absolute.join("zito.project")
    } else if absolute
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("zito.project"))
    {
        absolute.clone()
    } else {
        return Err(format!(
            "Target '{}' must be a project folder or zito.project file",
            absolute.display()
        ));
    };

    if !manifest_path.exists() {
        return Err(format!(
            "Project file not found: {}",
            manifest_path.display()
        ));
    }

    let project_dir = manifest_path
        .parent()
        .ok_or_else(|| "Cannot resolve project directory".to_string())?
        .to_path_buf();

    Ok(ProjectPaths {
        manifest_path,
        project_dir,
    })
}

pub fn read_manifest(target: Option<&str>) -> Result<(ProjectManifest, ProjectPaths), String> {
    let paths = resolve_project_paths(target)?;
    let content = fs::read_to_string(&paths.manifest_path).map_err(|err| err.to_string())?;
    let mut name = "app".to_string();
    let mut version = "1.0".to_string();
    let mut main_file = "main.zito".to_string();
    let mut architecture = env::consts::ARCH.to_string();
    let mut bundle_libs = false;

    for line in content.lines() {
        if let Some(value) = line.strip_prefix("Name: ") {
            name = value.trim().to_string();
        } else if let Some(value) = line.strip_prefix("Version: ") {
            version = value.trim().to_string();
        } else if let Some(value) = line.strip_prefix("Main: ") {
            main_file = value.trim().to_string();
        } else if let Some(value) = line.strip_prefix("Architecture: ") {
            architecture = value.trim().to_string();
        } else if let Some(value) = line.strip_prefix("BundleLibs: ") {
            bundle_libs = parse_manifest_bool("BundleLibs", value)?;
        }
    }

    Ok((
        ProjectManifest {
            name,
            version,
            main_file,
            architecture,
            bundle_libs,
        },
        paths,
    ))
}

pub fn compile_project(
    target: Option<&str>,
    custom_name: Option<String>,
) -> Result<PathBuf, String> {
    let (manifest, paths) = read_manifest(target)?;
    let output_name = custom_name.unwrap_or_else(|| manifest.name.clone());
    let source_path = resolve_main_source_path(&paths.project_dir, &manifest.main_file);
    let source = fs::read_to_string(&source_path).map_err(|err| err.to_string())?;
    let display_path = source_path.to_string_lossy().replace('\\', "/");

    let mut parser = Parser::from_source(&source, display_path);
    let ast = parser.parse();
    let mut compiler = Compiler::new(false);
    let bytecode = compiler.compile(&ast, true);

    compile_to_exe(&bytecode, &paths.project_dir, &output_name, &manifest)
}

pub fn run_project(target: Option<&str>) -> Result<(), String> {
    let (_, paths) = read_manifest(target)?;
    let output_path = compile_project(target, None)?;
    let status = Command::new(&output_path)
        .current_dir(&paths.project_dir)
        .status()
        .map_err(|err| err.to_string())?;
    if !status.success() {
        return Err(format!(
            "Compiled app exited with status {:?}",
            status.code()
        ));
    }
    Ok(())
}

fn resolve_main_source_path(project_dir: &Path, main_file: &str) -> PathBuf {
    let path = Path::new(main_file);
    if path.is_absolute() {
        path.to_path_buf()
    } else if path.starts_with("src") {
        project_dir.join(path)
    } else {
        project_dir.join("src").join(path)
    }
}

fn compile_to_exe(
    bytecode: &[Instruction],
    output_dir: &Path,
    output_name: &str,
    manifest: &ProjectManifest,
) -> Result<PathBuf, String> {
    let current_exe = env::current_exe().map_err(|err| err.to_string())?;
    if cfg!(debug_assertions) {
        eprintln!(
            "Warning: zitoc is running in debug mode, so compiled apps will embed a debug runtime and can be dramatically slower. Use a release build of zitoc/zito-runner for performance-sensitive projects."
        );
    }
    let runtime = resolve_runtime_exe(&current_exe)?;
    if let Some(warning) = &runtime.warning {
        eprintln!("Warning: {warning}");
    }
    let runtime_exe = runtime.path;
    let exe_bytes = fs::read(&runtime_exe).map_err(|err| err.to_string())?;
    let bytecode_bytes = bincode::serialize(bytecode).map_err(|err| err.to_string())?;
    let size = bytecode_bytes.len() as u64;
    let output_file = if cfg!(windows) {
        format!("{output_name}.exe")
    } else {
        output_name.to_string()
    };
    let output_path = output_dir.join(output_file);

    let mut output = File::create(&output_path).map_err(|err| err.to_string())?;
    output
        .write_all(&exe_bytes)
        .map_err(|err| err.to_string())?;

    if manifest.bundle_libs {
        let app = EmbeddedApp {
            bytecode: bytecode.to_vec(),
            libs: collect_embedded_libraries(bytecode, output_dir)?,
        };
        let app_bytes = bincode::serialize(&app).map_err(|err| err.to_string())?;
        output
            .write_all(&app_bytes)
            .map_err(|err| err.to_string())?;
        output
            .write_all(BUNDLE_MAGIC)
            .map_err(|err| err.to_string())?;
        output
            .write_all(&(app_bytes.len() as u64).to_le_bytes())
            .map_err(|err| err.to_string())?;
    } else {
        output
            .write_all(&bytecode_bytes)
            .map_err(|err| err.to_string())?;
        output
            .write_all(BYTECODE_MAGIC)
            .map_err(|err| err.to_string())?;
        output
            .write_all(&size.to_le_bytes())
            .map_err(|err| err.to_string())?;
    }
    Ok(output_path)
}

fn parse_manifest_bool(key: &str, value: &str) -> Result<bool, String> {
    match value.trim() {
        "0" => Ok(false),
        "1" => Ok(true),
        other => Err(format!("{key} must be 0 or 1, got '{other}'")),
    }
}

fn collect_embedded_libraries(
    bytecode: &[Instruction],
    project_dir: &Path,
) -> Result<Vec<EmbeddedLibrary>, String> {
    let mut libs = BTreeMap::new();
    collect_extern_libraries(bytecode, &mut libs);

    let mut embedded = Vec::new();
    for lib in libs.keys() {
        let Some(path) = resolve_bundle_library(lib, project_dir) else {
            eprintln!(
                "Warning: library '{lib}' was not bundled because it was not found as a local file."
            );
            continue;
        };
        let name = library_file_name(lib, &path)?;
        let bytes = fs::read(&path)
            .map_err(|err| format!("Failed to read library {}: {err}", path.display()))?;
        embedded.push(EmbeddedLibrary { name, bytes });
    }
    Ok(embedded)
}

fn collect_extern_libraries(bytecode: &[Instruction], libs: &mut BTreeMap<String, ()>) {
    for instruction in bytecode {
        match &instruction.opcode {
            crate::lang::bytecode::OpCode::DefExtern(lib, ..) => {
                libs.insert(lib.clone(), ());
            }
            crate::lang::bytecode::OpCode::DefFunc(_, _, _, body) => {
                collect_extern_libraries(body, libs);
            }
            _ => {}
        }
    }
}

fn resolve_bundle_library(lib: &str, project_dir: &Path) -> Option<PathBuf> {
    let raw = Path::new(lib);
    let mut candidates = Vec::new();
    if raw.is_absolute() {
        candidates.push(raw.to_path_buf());
    } else {
        candidates.push(project_dir.join(raw));
        if let Some(name) = raw.file_name() {
            candidates.push(project_dir.join(name));
            candidates.push(project_dir.join("lib").join(name));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn library_file_name(lib: &str, resolved_path: &Path) -> Result<String, String> {
    resolved_path
        .file_name()
        .or_else(|| Path::new(lib).file_name())
        .and_then(|name| name.to_str())
        .map(sanitize_embedded_file_name)
        .ok_or_else(|| format!("Cannot derive file name for library '{lib}'"))
}

fn sanitize_embedded_file_name(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

fn unpack_embedded_libraries(
    exe_path: &Path,
    libs: &[EmbeddedLibrary],
) -> Result<Option<PathBuf>, String> {
    if libs.is_empty() {
        return Ok(None);
    }

    let exe_stem = exe_path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("zito_app");
    let dir = env::temp_dir()
        .join("zito-embedded-libs")
        .join(format!("{exe_stem}-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;

    for lib in libs {
        let file_name = sanitize_embedded_file_name(&lib.name);
        fs::write(dir.join(file_name), &lib.bytes).map_err(|err| err.to_string())?;
    }
    Ok(Some(dir))
}
