# 本地 IPC 与 CLI 合同

三个管道分别为 `\\.\pipe\lankvm-daemon`、`\\.\pipe\lankvm-helper`、`\\.\pipe\lankvm-microphone`；DACL仅当前用户SID，拒绝远程客户端。daemon/helper不共用权限：helper只接受固定USB操作，不暴露网络监听或任意命令执行。

## daemon JSON-RPC 2.0

每个请求/响应由 `u32 little-endian` 字节长度 + UTF-8 JSON 组成，最大256KiB；单连接一次请求、通知或最多32项batch。请求示例：

```json
{"jsonrpc":"2.0","id":1,"method":"audio.set-peer","params":{"peer":"DEVICE_ID","gain":0.5,"mute":false}}
```

响应使用`result`或`error`，保留`id`；通知无响应。参数错误、未知方法、运行时失败按JSON-RPC错误码返回。并发上限16，处理截止30秒，适合未来Tauri直接封装。

| 方法 | params |
| --- | --- |
| `status` / `node.status` / `topology` | `{}` |
| `switch` | `{"target":"peer_id 或 local"}` |
| `release` | `{}` |
| `clipboard.status` / `clipboard.cancel` / `clipboard.resume` / `clipboard.clear-cache` | `{}` |
| `audio.list-devices` / `audio.status` | `{}` |
| `audio.route` | `{"mode":"mix 或 focus 或 local"}` |
| `audio.configure` | 完整AudioSettings；缺省字段采用默认值，不是局部patch |
| `audio.set-peer` | `{"peer":"id","gain":0.0到2.0,"mute":true或false,"output":"可选端点ID"}` |
| `usb.list` / `usb.status` | `{}` |
| `usb.authorize` | `{"fingerprint":"稳定指纹","allow":true或false}` |
| `usb.assign` | `{"fingerprint":"稳定指纹","target":"peer_id 或 local"}` |
| `display.list` | `{}` |
| `display.probe` | `{"monitor":"可选物理显示器ID","write_test":false}` |
| `display.read` | `{"monitor":"物理显示器ID","code":96}` |
| `display.set-input` | `{"monitor":"物理显示器ID","value":15}` |
| `display.set-brightness` | `{"monitor":"物理显示器ID","value":100}` |
| `display.set-vcp` | `{"monitor":"物理显示器ID","code":214,"value":1}` |
| `scene.list` / `scene.status` | `{}` |
| `scene.apply` | `{"name":"配置中的场景名"}` |

AudioSettings字段：`route`、`capture`、`microphone`、`input`（捕获端点或null）、`output`（播放端点或null）、`mute_local`、`codec`（pcm/opus）、`peers`（每peer含gain/mute/output）。场景的audio条目更新route与指定peers，并保存完整旧设置用于回滚。状态公开实际捕获/输出计数、缓冲水位、重采样比率、丢包/迟到/欠载、最近原生错误；不能将配置成功当作物理音箱听感通过。

`status`包含节点/连接/RTT/焦点/输入安全/UIPI/工作集，以及audio、usb、scene、clipboard状态。显示器ID来自`display list`，显示拓扑来自`topology`，USB指纹来自`usb list`；不得从易变Bus ID生成持久配置。

测试专用的`inject-test`、`emergency`、`test-hotkey`、`test-heartbeat-pause`、`cursor`、`stop`仅在`--enable-test-rpc`开启时存在，普通运行禁止依赖。原生CLI的`clipboard offer-test/pull-test`、`audio tone-test`用于有界验收，不是Tauri主流程。

## 麦克风桥

读管道后先接收上述长度前缀JSON头：`protocol=lankvm-microphone/1`、`sample_rate=48000`、`channels=2`、`sample_format=f32le`。随后每帧为u32字节长度及交错双声道float PCM。接收缓冲有界、慢消费者丢弃旧帧，不阻塞输入。下游虚拟设备适配器负责将PCM交给系统虚拟音频端点。

## 场景事务边界

场景先采集可回滚快照，再串行执行并记录逆操作；失败时逆序补偿、逐项公开回滚错误。没有可用DDC快照且未指定rollback值时，在任何变更前拒绝。它是跨设备补偿事务，不能保证断电、进程强杀或不可逆硬件故障下仍具有数据库式原子提交。


## 0.0.3-dev 本地补充

[输入、显示会话和权限状态](v0.0.3/LOCAL.md)
