# wss

通过取件码或分享链接直接下载 [文叔叔](https://www.wenshushu.cn) 文件的命令行工具。

## 安装

```bash
brew install QuarkPixel/tap/wss
```

升级：

```bash
brew upgrade wss
```

## 使用

```bash
wss rnxmb                                     # 取件码直接下载
wss rnxmb -o ~/Downloads                      # 指定下载目录
wss rnxmb -p 1234                             # 带密码下载
wss rnxmb -l                                  # 仅查看文件列表
wss rnxmb -f                                  # 覆盖同名文件
wss https://www.wenshushu.cn/f/d93veb8ag39    # 也支持分享链接
```

## 配置

配置文件位于 `~/.config/wss/config.toml`（按需创建）。

```bash
wss config set output ~/Downloads   # 设置默认下载目录
wss config show                     # 查看当前配置
wss config reset                    # 重置配置
```

下载目录优先级：`-o` > 环境变量 `WSS_OUTPUT_DIR` > 配置文件 > 当前目录。
