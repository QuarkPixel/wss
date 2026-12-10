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
    about = "通过取件码或分享链接直接下载文叔叔 (wenshushu.cn) 文件",
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// 5 位取件码（如 rnxmb）、分享链接或任务 ID
    code: Option<String>,

    /// 下载保存目录（优先级高于环境变量 WSS_OUTPUT_DIR 和配置文件）
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// 访问密码（如果分享设置了密码）
    #[arg(short, long, default_value = "")]
    password: String,

    /// 仅列出文件，不执行下载
    #[arg(short, long)]
    list: bool,

    /// 覆盖已存在的同名文件
    #[arg(short, long)]
    force: bool,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// 查看或设置默认下载目录（保存在 ~/.config/wss/config.toml）
    Dir {
        /// 要设置的默认下载目录（不传则查看当前设置）
        path: Option<String>,

        /// 重置为默认下载目录（删除配置文件）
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
            "文件已存在: {}（如需覆盖请加上 -f / --force）",
            dest.display()
        );
    }

    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("创建目录失败: {}", parent.display()))?;
    }

    let url = client.get_download_url(&item.fid).await?;
    let resp = client
        .http()
        .get(&url)
        .send()
        .await
        .with_context(|| format!("下载请求失败: {}", item.relative_path.display()))?;

    let status = resp.status();
    if !status.is_success() {
        bail!(
            "下载 {} 失败，HTTP 状态码: {status}",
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
        .with_context(|| format!("创建临时文件失败: {}", part_path.display()))?;

    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.context("读取下载数据流失败")?;
        file.write_all(&chunk).await.context("写入本地文件失败")?;
        pb.inc(chunk.len() as u64);
    }

    file.flush().await.context("刷新文件缓冲失败")?;
    drop(file);

    tokio::fs::rename(&part_path, &dest)
        .await
        .with_context(|| format!("重命名文件失败: {}", dest.display()))?;

    pb.finish_and_clear();
    Ok(dest)
}

fn handle_dir(path: Option<String>, reset: bool) -> Result<()> {
    if reset {
        let (cfg_path, removed) = config::reset()?;
        if removed {
            println!("已重置默认下载目录（删除 {}）", cfg_path.display());
        } else {
            println!("当前已是默认设置（{} 不存在）", cfg_path.display());
        }
        return Ok(());
    }

    if let Some(value) = path {
        let cfg_path = config::set_output_dir(&value)?;
        let expanded = config::expand_tilde(value.trim())?;
        println!("默认下载目录已设为: {}", expanded.display());
        println!("配置文件: {}", cfg_path.display());
        return Ok(());
    }

    let cfg_path = config::config_path()?;
    let cfg = config::load()?;
    let effective = config::resolve_output_dir(None, &cfg)?;
    println!("当前默认下载目录: {}", effective.display());
    if let Ok(env_dir) = std::env::var("WSS_OUTPUT_DIR")
        && !env_dir.trim().is_empty()
    {
        println!("（来自环境变量 WSS_OUTPUT_DIR）");
    } else if cfg_path.exists() {
        println!("配置文件: {}", cfg_path.display());
    } else {
        println!("配置文件: {}（未创建）", cfg_path.display());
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
        println!("备注: {}", task.remark);
    }

    let files = client.collect_files(&task.boxid, &task.ufileid).await?;
    if files.is_empty() {
        println!("该任务下没有可下载的文件。");
        return Ok(());
    }

    let total_bytes: u64 = files.iter().map(|f| f.size).sum();
    println!(
        "共找到 {} 个文件（总大小 {}）：",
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
        println!("已保存至: {}", saved.display());
    }

    Ok(())
}
