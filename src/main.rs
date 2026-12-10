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
    /// 管理 ~/.config/wss/config.toml 持久化配置
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
}

#[derive(Subcommand, Debug)]
enum ConfigAction {
    /// 查看当前配置和生效的下载目录
    Show,
    /// 设置配置项（如: wss config set output ~/Downloads）
    Set {
        /// 配置项名称（output / output_dir）
        key: String,
        /// 配置项值
        value: String,
    },
    /// 删除配置文件并恢复默认设置
    Reset,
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

fn handle_config(action: ConfigAction) -> Result<()> {
    match action {
        ConfigAction::Show => {
            let path = config::config_path()?;
            let cfg = config::load()?;
            let effective = config::resolve_output_dir(None, &cfg)?;
            println!(
                "配置文件: {} ({})",
                path.display(),
                if path.exists() { "已存在" } else { "未创建" }
            );
            println!(
                "config.output_dir: {}",
                cfg.output_dir.as_deref().unwrap_or("<未设置>")
            );
            if let Ok(env_dir) = std::env::var("WSS_OUTPUT_DIR")
                && !env_dir.trim().is_empty()
            {
                println!("env.WSS_OUTPUT_DIR: {env_dir}");
            }
            println!("当前生效下载目录: {}", effective.display());
            Ok(())
        }
        ConfigAction::Set { key, value } => {
            let path = config::set_key(&key, &value)?;
            let expanded = config::expand_tilde(value.trim())?;
            println!("已更新配置: {}", path.display());
            println!("默认下载目录: {} (展开为 {})", value.trim(), expanded.display());
            Ok(())
        }
        ConfigAction::Reset => {
            let (path, removed) = config::reset()?;
            if removed {
                println!("已删除配置文件: {}", path.display());
            } else {
                println!("配置文件不存在，无需重置: {}", path.display());
            }
            Ok(())
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    if let Some(Commands::Config { action }) = cli.command {
        return handle_config(action);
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
