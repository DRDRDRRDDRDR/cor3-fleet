# 网络与两台机器的分工

## 地址

| 机器 | 内网 | 公网 | 端口映射 |
|---|---|---|---|
| A（主控，服务器跑这里） | 172.16.0.67 | 114.28.145.65 | 27070–27080 → 本机同号端口 |
| B（三个号的浏览器） | — | 45.125.44.183 | 34251（CuAgent）、32621、23423 |

服务器监听 `0.0.0.0:27070`，防火墙已放行入站。面板地址：
`http://114.28.145.65:27070/`（内网 `http://172.16.0.67:27070/`）。

节点配置：
- A 节点连 `http://127.0.0.1:27070`
- B 节点连 `http://114.28.145.65:27070`

## B 机上有什么

| 项 | 状态 |
|---|---|
| 比特浏览器 | 在跑，54345 只绑本机（正常） |
| 三个环境 | seq4 `f7c5a072…`、seq5 `975e4ee9…`、seq6 `69d7b7d…` |
| 旧 cor3-control | **还在跑，必须停**（会和节点抢同一个浏览器） |
| 旧 DeepSeek Harness | **还在跑，必须停** |
| CuAgent | 只读为主：`/info` `/windows` `/screenshot` `/processes` `/file`(GET) `/clipboard`；`PUT /file` 可写文件；**没有执行命令的接口** |

## B 机怎么装的

CuAgent 不能执行命令，所以走「远程写文件 + 人工点一次」：

1. 用 `PUT /file?path=...` 把 `cor3-node.exe`、`node.json`、`run-node.cmd`、`bitbrowser.key` 写进 `C:/cor3-node/`
2. 把 `cor3-node.cmd` 写进启动文件夹（下次登录自启）
3. 人工在 B 机双击一次 `C:/cor3-node/run-node.cmd`

## 换端口后要同步的三处

- `data/env-server.sh`、`data/run-server.cmd` 里的 `COR3_LISTEN`
- `data/node-a.json` 里的 `server`
- B 机 `C:/cor3-node/node.json` 里的 `server`

## 防火墙

```
netsh advfirewall firewall add rule name="COR3-Server-27070" dir=in action=allow protocol=TCP localport=27070
```
