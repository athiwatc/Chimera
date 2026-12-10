use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command};

/// Discard stderr and keep only bounded stdout from local capability probes.
async fn probe(binary: &OsStr, args: &[&str], dir: &Path) -> Option<String> {
    let mut child = Command::new(binary)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    tokio::time::timeout(Duration::from_secs(4), async {
        let mut bytes = Vec::new();
        child
            .stdout
            .take()?
            .take(262145)
            .read_to_end(&mut bytes)
            .await
            .ok()?;
        if bytes.len() > 262144 || !child.wait().await.ok()?.success() {
            return None;
        }
        String::from_utf8(bytes).ok()
    })
    .await
    .ok()
    .flatten()
}

fn version(output: &str) -> Option<&str> {
    output
        .split_whitespace()
        .map(|w| w.trim_start_matches('v'))
        .find(|w| {
            let parts: Vec<_> = w.split('.').collect();
            (2..=4).contains(&parts.len())
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()))
        })
}

fn config_entry(file: PathBuf, pointer: &str) -> Option<bool> {
    let meta = match fs::metadata(&file) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    let s = fs::read_to_string(file).ok()?;
    let config: Value = jsonc_parser::parse_to_serde_value(&s, &Default::default()).ok()?;
    Some(config.pointer(pointer).is_some())
}

pub async fn run(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<()> {
    let mut machine = false;
    let mut project = env::var_os("CHIMERA_PROJECT").map(PathBuf::from);
    while let Some(arg) = args.next() {
        if arg == "--json" {
            machine = true
        } else if arg == "--project" {
            project = Some(
                args.next()
                    .context("--project requires a directory.")?
                    .into(),
            )
        } else if arg == "--help" {
            println!("chimera doctor [--project DIRECTORY] [--json]");
            return Ok(());
        } else {
            bail!("Use chimera doctor [--project DIRECTORY] [--json].")
        }
    }
    let path = project
        .map_or_else(env::current_dir, Ok)?
        .canonicalize()
        .context("Could not resolve project.")?;
    anyhow::ensure!(path.is_dir(), "Choose a project directory.");
    let mut rows = Vec::new();
    for (name, var) in [
        ("codex", "CHIMERA_CODEX_BIN"),
        ("claude", "CHIMERA_CLAUDE_BIN"),
        ("opencode", "CHIMERA_OPENCODE_BIN"),
    ] {
        let bin = env::var_os(var)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| name.into());
        let output = probe(&bin, &["--version"], &path).await;
        let ver = output.as_deref().and_then(version);
        let capability = match name {
            "codex" => "thread/items/list",
            "claude" => "--restricted",
            _ => "OpenCode 2.x session API",
        };
        let compatible = match name {
            "opencode" => ver.map(|v| v.starts_with("2.")),
            "claude" if ver.is_some() => probe(&bin, &["--help"], &path)
                .await
                .map(|h| h.contains("--restricted")),
            "codex" if ver.is_some() => {
                let tmp = tempfile::tempdir()?;
                let dest = tmp
                    .path()
                    .to_str()
                    .context("Invalid temporary directory.")?;
                probe(
                    &bin,
                    &["app-server", "generate-json-schema", "--out", dest],
                    &path,
                )
                .await
                .map(|_| {
                    tmp.path().join("v2/ThreadItemsListParams.json").is_file()
                        || fs::read_to_string(tmp.path().join("ClientRequest.json"))
                            .is_ok_and(|s| s.contains("\"thread/items/list\""))
                })
            }
            _ => None,
        };
        let registered = match name {
            "opencode" => match (
                config_entry(path.join("opencode.json"), "/mcp/servers/chimera"),
                config_entry(path.join("opencode.jsonc"), "/mcp/servers/chimera"),
            ) {
                (Some(a), Some(b)) => Some(a || b),
                _ => None,
            },
            "codex" if ver.is_some() => probe(&bin, &["mcp", "list", "--json"], &path)
                .await
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| {
                    v.as_array()
                        .map(|list| list.iter().any(|e| e["name"] == "chimera"))
                }),
            "claude" => env::home_dir().and_then(|home| {
                let key = path.to_string_lossy().replace('~', "~0").replace('/', "~1");
                config_entry(
                    home.join(".claude.json"),
                    &format!("/projects/{key}/mcpServers/chimera"),
                )
            }),
            _ => None,
        };
        rows.push(json!({"harness":name,"executableResponded":output.is_some(),"version":ver,"capability":capability,"compatible":compatible,"registered":registered}));
    }
    if machine {
        println!("{}", json!({"project":path,"harnesses":rows}))
    } else {
        println!("Project {}", path.display());
        for row in rows {
            println!(
                "{}  version {}  {}: {}  registered {}",
                row["harness"].as_str().unwrap_or_default(),
                row["version"].as_str().unwrap_or("unavailable"),
                row["capability"].as_str().unwrap_or_default(),
                row["compatible"],
                row["registered"]
            )
        }
    }
    Ok(())
}
