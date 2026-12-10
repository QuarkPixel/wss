# wss

用 Rust 编写的轻量级命令行工具，通过 5 位取件码或分享链接直接下载 [文叔叔 (wenshushu.cn)](https://www.wenshushu.cn) 文件，省去网页端繁琐点击。

## 功能特性

- 直接输入 5 位取件码即可下载：`wss rnxmb`
- 同时支持完整分享链接（`/f/<tid>`、`/t/<token>`）与裸任务 ID
- 自动递归下载文件夹及分页文件列表
- 支持带密码的分享（`-p <密码>`）
- 下载带实时进度条，先写入 `.wss.part` 临时文件，完成后原子重命名
- 支持 XDG 规范持久化配置（`~/.config/wss/config.toml`），按需创建、零残留

## 安装

### 方式一：通过 Cargo 安装

```bash
cargo install --git https://github.com/QuarkPixel/wss
```

或在本地克隆后安装：

```bash
git clone https://github.com/QuarkPixel/wss.git
cd wss
cargo install --path .
```

### 方式二：通过 Homebrew（个人 Tap）

如果你配置了个人 Homebrew Tap（例如 `QuarkPixel/homebrew-tap`），之后即可一键安装与升级：

```bash
brew install QuarkPixel/tap/wss
```

## 使用方式

```bash
# 通过 5 位取件码直接下载
wss rnxmb

# 指定本次下载目录
wss rnxmb -o ~/Downloads

# 如果分享设置了访问密码
wss rnxmb -p 1234

# 仅列出文件，不执行下载
wss rnxmb -l

# 覆盖已存在的同名文件
wss rnxmb -f

# 也支持直接传入分享链接
wss https://www.wenshushu.cn/f/d93veb8ag39
```

## 持久化配置

配置文件遵循 XDG 规范，保存在 `~/.config/wss/config.toml`（若设置了 `$XDG_CONFIG_HOME`，则为 `$XDG_CONFIG_HOME/wss/config.toml`）。
平时运行 `wss` 不会自动创建配置文件；只有手动执行 `wss config set` 时才会写入。

```bash
# 设置默认下载目录（支持 ~ 展开）
wss config set output ~/Downloads

# 查看当前配置和生效的下载目录
wss config show

# 删除配置文件，恢复默认行为
wss config reset
```

下载目录优先级（从高到低）：
1. 命令行参数 `-o / --output`
2. 环境变量 `WSS_OUTPUT_DIR`
3. 配置文件 `~/.config/wss/config.toml` 中的 `output_dir`
4. 默认当前目录 `.`
