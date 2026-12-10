use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Config {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_dir: Option<String>,
}

/// Returns `$XDG_CONFIG_HOME/wss/config.toml` if `$XDG_CONFIG_HOME` is set and non-empty,
/// otherwise `~/.config/wss/config.toml`.
pub fn config_path() -> Result<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        let xdg_path = PathBuf::from(xdg);
        if !xdg_path.as_os_str().is_empty() {
            return Ok(xdg_path.join("wss").join("config.toml"));
        }
    }

    let home = std::env::var_os("HOME").context("无法获取 HOME 环境变量")?;
    Ok(PathBuf::from(home)
        .join(".config")
        .join("wss")
        .join("config.toml"))
}

/// Expands a leading `~` or `~/` using `$HOME`.
pub fn expand_tilde(path: &str) -> Result<PathBuf> {
    if path == "~" {
        let home = std::env::var_os("HOME").context("无法获取 HOME 环境变量")?;
        return Ok(PathBuf::from(home));
    }
    if let Some(rest) = path.strip_prefix("~/") {
        let home = std::env::var_os("HOME").context("无法获取 HOME 环境变量")?;
        return Ok(PathBuf::from(home).join(rest));
    }
    Ok(PathBuf::from(path))
}

/// Loads config if it exists; returns default config without creating any files if absent.
pub fn load() -> Result<Config> {
    let path = config_path()?;
    load_from(&path)
}

fn load_from(path: &Path) -> Result<Config> {
    if !path.exists() {
        return Ok(Config::default());
    }
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("读取配置文件失败: {}", path.display()))?;
    toml::from_str(&content)
        .with_context(|| format!("解析配置文件失败: {}", path.display()))
}

/// Saves config to disk (creates parent directories only when explicitly saving).
pub fn save(cfg: &Config) -> Result<PathBuf> {
    let path = config_path()?;
    save_to(&path, cfg)?;
    Ok(path)
}

fn save_to(path: &Path, cfg: &Config) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建配置目录失败: {}", parent.display()))?;
    }
    let content = toml::to_string_pretty(cfg).context("序列化配置失败")?;
    std::fs::write(path, content)
        .with_context(|| format!("写入配置文件失败: {}", path.display()))?;
    Ok(())
}

/// Removes the config file (and its parent directory if empty).
pub fn reset() -> Result<(PathBuf, bool)> {
    let path = config_path()?;
    if !path.exists() {
        return Ok((path, false));
    }
    std::fs::remove_file(&path)
        .with_context(|| format!("删除配置文件失败: {}", path.display()))?;
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent); // Only succeeds if empty
    }
    Ok((path, true))
}

/// Resolves effective output directory using priority:
/// 1. CLI `-o/--output`
/// 2. Env `WSS_OUTPUT_DIR`
/// 3. Config `output_dir`
/// 4. Default `.`
pub fn resolve_output_dir(cli_output: Option<&Path>, cfg: &Config) -> Result<PathBuf> {
    if let Some(dir) = cli_output {
        if let Some(s) = dir.to_str() {
            return expand_tilde(s);
        }
        return Ok(dir.to_path_buf());
    }

    if let Ok(env_dir) = std::env::var("WSS_OUTPUT_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return expand_tilde(trimmed);
        }
    }

    if let Some(cfg_dir) = &cfg.output_dir {
        let trimmed = cfg_dir.trim();
        if !trimmed.is_empty() {
            return expand_tilde(trimmed);
        }
    }

    Ok(PathBuf::from("."))
}

pub fn set_key(key: &str, value: &str) -> Result<PathBuf> {
    let mut cfg = load()?;
    match key {
        "output" | "output_dir" | "output-dir" => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                bail!("output_dir 不能为空；如需恢复默认请运行 `wss config reset`");
            }
            cfg.output_dir = Some(trimmed.to_string());
        }
        _ => {
            bail!("不支持的配置项: \"{key}\"（目前支持: output / output_dir）");
        }
    }
    save(&cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_expand_tilde() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(
            expand_tilde("~/Downloads").unwrap(),
            PathBuf::from(&home).join("Downloads")
        );
        assert_eq!(expand_tilde("~").unwrap(), PathBuf::from(&home));
        assert_eq!(expand_tilde("/tmp/wss").unwrap(), PathBuf::from("/tmp/wss"));
    }

    #[test]
    fn test_config_roundtrip() {
        let dir = std::env::temp_dir().join(format!("wss-cfg-test-{}", std::process::id()));
        let path = dir.join("config.toml");
        let cfg = Config {
            output_dir: Some("~/Downloads".to_string()),
        };
        save_to(&path, &cfg).unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded, cfg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_resolve_priority() {
        let cfg = Config {
            output_dir: Some("/from/config".to_string()),
        };
        assert_eq!(
            resolve_output_dir(Some(Path::new("/from/cli")), &cfg).unwrap(),
            PathBuf::from("/from/cli")
        );
        assert_eq!(
            resolve_output_dir(None, &cfg).unwrap(),
            PathBuf::from("/from/config")
        );
        assert_eq!(
            resolve_output_dir(None, &Config::default()).unwrap(),
            PathBuf::from(".")
        );
    }
}
