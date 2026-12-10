mod api;
mod config;

use anyhow::{Context, Result, bail};
use api::{DownloadItem, WssClient, parse_target};
use clap::{CommandFactory, Parser, Subcommand};
use futures_util::StreamExt;
use indicatif::{ProgressBar, ProgressStyle};
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

#[derive(Parser, Debug)]
#[command(
    name = "wss",
    version,
    about = "Download files from wenshushu.cn via pickup code or share link",
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// 5-character pickup code (e.g. rnxmb), share URL, or task ID
    code: Option<String>,

    /// Output directory (overrides WSS_OUTPUT_DIR and saved default)
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Access password for password-protected shares
    #[arg(short, long, default_value = "")]
    password: String,

    /// List files without downloading
    #[arg(short, long)]
    list: bool,

    /// Overwrite existing files
    #[arg(short, long)]
    force: bool,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Show or set the default download directory (~/.config/wss/config.toml)
    Dir {
        /// Default download directory to save (omit to show current setting)
        path: Option<String>,

        /// Reset to default directory (removes config file)
        #[arg(short, long, conflicts_with = "path")]
        reset: bool,
    },
}

fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit_idx = 0;
    while size >= 1024.0 && unit_idx + 1 < UNITS.len() {
        size /= 1024.0;
        unit_idx += 1;
    }
    if unit_idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.2} {}", UNITS[unit_idx])
    }
}

async fn download_file(
    client: &WssClient,
    item: &DownloadItem,
    output_dir: &Path,
    force: bool,
) -> Result<PathBuf> {
    let dest = output_dir.join(&item.relative_path);
    if dest.exists() && !force {
        bail!(
            "file already exists: {} (use -f/--force to overwrite)",
            dest.display()
        );
    }

    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("failed to create directory: {}", parent.display()))?;
    }

    let url = client.get_download_url(&item.fid).await?;
    let resp = client
        .http()
        .get(&url)
        .send()
        .await
        .with_context(|| format!("download request failed: {}", item.relative_path.display()))?;

    let status = resp.status();
    if !status.is_success() {
        bail!(
            "failed to download {} (HTTP {status})",
            item.relative_path.display()
        );
    }

    let total_size = resp.content_length().unwrap_or(item.size);
    let pb = if total_size > 0 {
        let pb = ProgressBar::new(total_size);
        pb.set_style(
            ProgressStyle::with_template(
                "{msg} [{bar:30.cyan/blue}] {bytes}/{total_bytes} ({bytes_per_sec}, {eta})",
            )
            .unwrap()
            .progress_chars("=> "),
        );
        pb
    } else {
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::with_template("{msg} {spinner} {bytes} ({bytes_per_sec})").unwrap(),
        );
        pb
    };
    pb.set_message(item.relative_path.display().to_string());

    let part_path = dest.with_file_name(format!(
        "{}.wss.part",
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("download")
    ));

    let mut file = tokio::fs::File::create(&part_path)
        .await
        .with_context(|| format!("failed to create temp file: {}", part_path.display()))?;

    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.context("failed to read download stream")?;
        file.write_all(&chunk)
            .await
            .context("failed to write local file")?;
        pb.inc(chunk.len() as u64);
    }

    file.flush().await.context("failed to flush file buffer")?;
    drop(file);

    tokio::fs::rename(&part_path, &dest)
        .await
        .with_context(|| format!("failed to rename temp file to {}", dest.display()))?;

    pb.finish_and_clear();
    Ok(dest)
}

fn handle_dir(path: Option<String>, reset: bool) -> Result<()> {
    if reset {
        let (cfg_path, removed) = config::reset()?;
        if removed {
            println!("Reset default download directory (removed {})", cfg_path.display());
        } else {
            println!("Already using default directory ({} does not exist)", cfg_path.display());
        }
        return Ok(());
    }

    if let Some(value) = path {
        let cfg_path = config::set_output_dir(&value)?;
        let expanded = config::expand_tilde(value.trim())?;
        println!("Default download directory: {}", expanded.display());
        println!("Config: {}", cfg_path.display());
        return Ok(());
    }

    let cfg_path = config::config_path()?;
    let cfg = config::load()?;
    let effective = config::resolve_output_dir(None, &cfg)?;
    println!("Default download directory: {}", effective.display());
    if let Ok(env_dir) = std::env::var("WSS_OUTPUT_DIR")
        && !env_dir.trim().is_empty()
    {
        println!("Source: WSS_OUTPUT_DIR environment variable");
    } else if cfg_path.exists() {
        println!("Config: {}", cfg_path.display());
    } else {
        println!("Config: {} (not created)", cfg_path.display());
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    if let Some(Commands::Dir { path, reset }) = cli.command {
        return handle_dir(path, reset);
    }

    let Some(code) = cli.code else {
        Cli::command().print_help()?;
        println!();
        return Ok(());
    };

    let cfg = config::load()?;
    let output_dir = config::resolve_output_dir(cli.output.as_deref(), &cfg)?;
    let target = parse_target(&code)?;

    let mut client = WssClient::new()?;
    client.login_anonymous().await?;

    let tid = client.resolve_tid(&target).await?;
    let task = client.get_task_info(&tid, &cli.password).await?;

    if !task.remark.is_empty() {
        println!("Remark: {}", task.remark);
    }

    let files = client.collect_files(&task.boxid, &task.ufileid).await?;
    if files.is_empty() {
        println!("No downloadable files found.");
        return Ok(());
    }

    let total_bytes: u64 = files.iter().map(|f| f.size).sum();
    let noun = if files.len() == 1 { "file" } else { "files" };
    println!(
        "Found {} {noun} ({}):",
        files.len(),
        format_size(total_bytes)
    );
    for (idx, f) in files.iter().enumerate() {
        println!(
            "  {}. {} ({})",
            idx + 1,
            f.relative_path.display(),
            format_size(f.size)
        );
    }

    if cli.list {
        return Ok(());
    }

    for item in &files {
        let saved = download_file(&client, item, &output_dir, cli.force).await?;
        println!("Saved: {}", saved.display());
    }

    Ok(())
}
