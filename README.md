# wss

通过取件码或分享链接直接下载 [文叔叔](https://www.wenshushu.cn) 文件的命令行工具。

## 安装

```bash
brew install QuarkPixel/tap/wss
```

## 使用

```bash
wss rnxmb                                     # 取件码直接下载
wss rnxmb -o ~/Downloads                      # 指定本次下载目录
wss rnxmb -p 1234                             # 带密码下载
wss rnxmb -l                                  # 仅查看文件列表
wss rnxmb -f                                  # 覆盖同名文件
wss https://www.wenshushu.cn/f/d93veb8ag39    # 也支持分享链接
```

## 默认下载目录

配置保存在 `~/.config/wss/config.toml`（按需创建）。

```bash
wss dir ~/Downloads   # 设置默认下载目录
wss dir               # 查看当前默认下载目录
wss dir --reset       # 恢复默认（当前目录）
```

优先级：`-o` > 环境变量 `WSS_OUTPUT_DIR` > `wss dir` > 当前目录。
