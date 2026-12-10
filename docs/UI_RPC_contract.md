# TunaKVM 2.0 后端接口契约

冻结范围：Windows、Linux X11 守护进程与 Android JNI 控制面。日期：2026-12-10。Mac 按用户最新要求暂停，其新增适配层未列入本轮冻结验收；恢复后须重新通过原生构建和实机门禁。现有桌面前端仍需在下一阶段适配本契约，不能把旧 UI 的控件当成新功能已接线的证据。

## 传输与错误

- Windows：`\\.\pipe\tunakvm-daemon`；Linux：`$TUNAKVM_SOCKET`，未设置时使用 `$XDG_RUNTIME_DIR/tunakvm-daemon.sock`，再回退至 `/tmp/tunakvm-<uid>/tunakvm-daemon.sock`。Unix socket 权限为 0600；不会修改已有共享父目录的权限。
- 每个连接处理一个请求或一个批次，然后关闭；前端每次调用重新连接。消息为 `u32 little-endian` 字节长度 + UTF-8 JSON，最大 262144 字节。视频、音频和文件数据不经过本地 JSON-RPC，不使用 Base64。
- 请求：`{"jsonrpc":"2.0","id":1,"method":"mode.get","params":{}}`。成功为 `result`，失败为 `error:{code,message}`，两者互斥。无 `id` 的通知不返回消息。批次顺序执行，最多 32 项；全通知批次无响应。
- `-32700`：解析/帧错误；`-32600`：无效请求；`-32601`：未知或未开放方法；`-32602`：参数容器错误；`-32000`：参数取值、过期 generation、未配对/离线、平台不支持、驱动/权限/运行失败。不得把这些错误转换成成功或默认开启功能。
- `peer_id` 是证书指纹，不是 IP；IP 仅是连接地址。前端读取能力后再显示相应操作。Windows MF 注册/可用状态和正在运行的硬编状态是不同字段。

## 状态、能力、发现与权限

| 方法 | params | result |
| --- | --- | --- |
| `status` / `node.status` | `{}` | `NodeStatus` |
| `topology` | `{}` | `{local:{node_id,monitors:Monitor[]},peers:[{node_id,monitors,edge}]}` |
| `capabilities.get` | `{}` | `{local:Capabilities,peers:[{peer_id,capabilities}]}` |
| `permissions.get` | `{}` | `{platform,input:DesktopStatus,video:VideoReadiness|null}`；这是平台实际状态，不是统一伪造的 TCC 三个布尔值 |
| `discovery.list` | `{target?:"255.255.255.255:24874",timeout_ms?:1000}` | 发现提示数组；timeout 范围 50–5000 ms，每项包含 `node_id,address,port,capabilities,authenticated:false` |
| `keyboard.mapping.get` | `{}` | `{mode:"raw"|"smart"}` |
| `keyboard.mapping.set` | `{mode:"raw"|"smart"}` | 同上；先清空按键并回本地焦点，视频会话保留，之后可重新 `switch` |
| `switch` | `{target:"<peer_id>"|"local"}` | `NodeStatus`，切换输入焦点，不改变已建立的视频资源 |
| `release` | `{}` | `NodeStatus`，停止全部接管/扩展会话，回收本进程拥有的虚拟屏、释放输入 |
| `topology.set_peer_edge` | `{peer_id,edge:"left"|"right"|"top"|"bottom"}` | `{peer_id,edge}`；在线节点，双端协商热更新，冲突返回错误 |

`Capabilities`：`platform`、`roles:["host","display_sink","input_source"]` 的实际子集、`features:{virtual_display,hardware_encode,hardware_decode,touch,stylus,audio_capture,usb_ip}`、`codecs:["h264","hevc","bgra_lossless"]` 的子集、`max_displays`。角色可组合。`codecs` 是设备角色的格式能力集合；双向角色设备可能只在某一方向支持某格式，最终以接收端初始化结果为准。自动选择优先 HEVC，接收端/编码器初始化失败时回退 H.264，原因保存在 `ModeStatus.negotiation_errors`。显式指定的 codec 失败会报错，不偷偷替换。

发现使用 UDP 24874，仅提供未认证提示；不自动信任设备。配对是显式 CLI/JNI 操作，通过 SPAKE2 和实际双方证书确认后保存证书；后续 QUIC 使用固定证书的双向 TLS。保留原有生产配对的 120 秒窗口和异步重试；测试时显式传 `--auto-exit-secs 60`。自定义密钥从 `TUNAKVM_PAIRING_KEY` 或交互输入取得，不放进普通状态返回。六位配对码或 8–128 字节、无控制字符的 UTF-8 自定义密钥可用。

`Monitor`：`name,rect:[left,top,right,bottom],physical:[width,height],dpi:[x,y],primary,refresh_hz`。`DesktopStatus`：`captured_keys,injected_keys,injected_buttons,injected_events,uipi_blocked,emergency_latched`。`NodeStatus` 保留 `node_id,listen,listening,online,peers,focus,controlled_by,sent_keys,last_release,last_disconnect_error,disconnect_release_us,last_heartbeat_release_ms,last_reconnect_gap_ms,input,working_set_bytes,test_rpc,mode,audio,usb,scene,clipboard`；未注册的服务可为 null。`online` 表示至少有一个已认证节点，不能等同于正在推流。

`raw` 保留原始键位含义；`smart` 对跨 Windows/macOS 的常用 Control/Command 快捷键作映射，Alt/Option 保持对应。同平台 Windows/Linux 的通常键位不变。统一 `INPUT_KEY` 仍可显式携带帧级 mapping；中文/日文输入法使用 `INPUT_TEXT.commit_text`，不得拆成拼音按键。Mac 的这部分尚待恢复实机验收。

## 三态模式和逐屏资源

| 方法 | params | result / 约束 |
| --- | --- | --- |
| `mode.get` | `{}` | `ModeStatus` |
| `mode.set` | `{mode:"coop"}` | 回收本机全部视频会话和所拥有虚拟屏，保留物理屏 |
| `mode.set` | `{mode:"extend"|"takeover",target,display_id?,codec?:"auto"|"hevc"|"h264"|"lossless"}` | `ModeStatus`；target 必须在线且支持 Display Sink |
| `display.enumerate` | `{}` | `DisplayResource[]`，来自真实 OS 枚举与所有权账本 |
| `display.create` | `{spec:DisplaySpec}` | 一个 `DisplayResource`；OS 创建成功且可枚举后才提交账本 |
| `display.assign` | `{display_id,sink_peer_id,generation?}` | 当前 `DisplayResource[]`；必须先停止该屏的流，目标在线且是 Sink |
| `display.stream.start` | `{display_id,generation?,mode?:"extend"|"takeover",codec?}` | 当前资源数组；需已有 assignment，缺省 extend/auto |
| `display.stream.stop` | `{display_id,generation?}` | 当前资源数组，停止该屏会话；显式创建的屏可保留以便重启 |
| `display.resize` | `{display_id,spec:DisplaySpec,generation?}` | 当前资源数组；停止该屏流、调整 OS 资源，原来在推流则重新建流；不影响其他屏 |
| `display.destroy` | `{display_id,generation?}` | 当前资源数组；先停止该屏流再释放 OS 资源；物理屏一律拒绝 |
| `video.status` | `{}` | `{mode:ModeStatus,driver:VideoReadiness}` |

`DisplaySpec`：`{width,height,refresh_millihz,dpi,rotation}`，rotation 为 `landscape|portrait|landscape_flipped|portrait_flipped`。协议范围每轴 200–8192、最多 33554432 像素、24000–240000 mHz、DPI 48–768；当前桌面视频路径每轴 320/200–8192、最多 8388608 像素、24–240 Hz。平台/驱动可施加更窄限制。Windows 只接受实际 MttVDD 提供的显示模式，不能承诺任意自定义尺寸、刷新率或 DPI；返回的资源规格以 OS 实际枚举结果为准，前端须读回并更新选择器。`driver.supported_modes` 可供 Windows 分辨率选择。Linux X11 当前提供物理屏推流和接收，不提供虚拟屏创建，`virtual_display=false`，创建会明确报错。

`DisplayResource`：`{display_id,virtual_display,spec,sink_peer_id:string|null,streaming,generation}`。ID 是不透明资源标识，不能解析成 OS 显示器名称。Windows 自有虚拟屏在 OS 重建后保持同一个逻辑 ID。当前 Windows 的 virtual_display 标识由本服务管理的虚拟资源；false 也可能是不可销毁的第三方显示源，不能据此声称已识别为真实物理显示硬件。generation 是逻辑资源 incarnation，不是每次 resize 都变化的版本；前端保存枚举返回值并在修改时回传，过期值会报错。省略 generation 是 CLI 便捷行为，交互式前端宜始终携带。数值 session/generation 保持在 JavaScript 安全整数范围。

省略 `display_id` 的 extend/takeover 会创建会话拥有的虚拟屏，优先接收端主屏规格；若 Windows 驱动不支持该模式，会尝试真实 1920×1080@60，并在返回 spec 中显示最终规格。此自动创建屏会在会话结束时销毁。提供 `display_id` 可绑定已创建虚拟屏或可捕获的物理屏。`takeover` 是接收端全屏覆盖并回传输入，`extend` 是接收窗口；Windows 接收窗口保持画面比例并随窗口调整渲染目标。模式和显示分配是运行时状态，方法不自动保存前端偏好。

单个 Sink 断线仅回收它的会话/虚拟屏。Sink 主动退出或紧急释放会通知 Host 回收对应虚拟屏。`Ctrl+Alt+F12` 保留最高优先级；锁存后禁止重新接管，需重启守护进程。正常 `coop`/`release` 不锁存。物理屏禁止 destroy。

`ModeStatus`：

```json
{"mode":"extend","target":"<peer_id>","role":"source","session":123,"spec":{"width":1920,"height":1080,"refresh_hz":60,"edge":"right","display_id":"<id>","codec":"h264","presentation":"extend"},"video":{},"sessions":[{"peer_id":"<id>","session":123,"source":true,"spec":{},"video":{}}],"recent_sessions":[],"negotiation_errors":[]}
```

`target/role/session/spec/video` 是首个会话的兼容视图；多屏 UI 使用 `sessions[]`，不能以兼容字段代表所有屏。空会话时 mode 为 coop。混合会话中有 takeover 时 mode 为 takeover，否则有流即 extend。`recent_sessions` 最多 16 项，保留结束/失败时的真实状态；`negotiation_errors` 最多 8 项。

`VideoReadiness.ready` 是平台视频前置条件检查：Windows 对应虚拟显示驱动，Linux 对应软件媒体工具可用性；不能当作视频已在运行，也不能替代 virtual_display 能力标志。Windows 同时返回 `codecs,decode_codecs,hardware_encode_available,hardware_decode_available,supported_modes,max_displays,reason`。运行态 `video` 包含 `running,frames,last_error,codec,hardware_encoding,hardware_decoding,frame_work_us,encoded_bytes`；Windows 增加 `capture_backend,hardware_encoder,encoder_input_memory,overlay,last_frame_hash,capture_to_present_ack_us,intra_only`。`capture_backend` 为 dxgi 或 gdi_compatibility（无捕获时可为空）；第三方显示驱动一秒内没有首个 DXGI 桌面帧，或发生 DXGI ACCESS_LOST/INVALID_CALL 时，使用真实桌面 BitBlt 的兼容路径，保持硬件编码，绝不注入合成画面。GDI 路径明确不属于全程 GPU 零拷贝。硬编标志只在硬件 MFT 已产生真实桌面编码输出后为 true；硬解标志依据解码器输出的 D3D11 decoder surface。纹理输入和 CPU NV12 上传会明确区分，不能把后者称作全程零拷贝。

`capture_to_present_ack_us` 为 null 或 `{samples,min,p50,p95,max,definition}`，p95 使用 nearest rank。DXGI 路径计时从真实帧取得开始；GDI 兼容路径从实际桌面 BitBlt 开始，二者都至远端 GPU 完成、Present 返回和认证回执抵达源端，包含返程网络，排除显示扫描输出；编码器黑帧预热属于连接准备，不计为桌面帧。它不是光学测得的屏幕到屏幕延迟。Linux `frames` 记录编码单元/提交给 ffplay 的单元数；实际显示另由验收截图证明，不冒称硬解或逐帧扫描输出计数。

## 音频、剪贴板、外设与既有显示控制

| 方法 | params | result / 约束 |
| --- | --- | --- |
| `audio.list-devices` | `{}` | `AudioDevice[]`：`id,name,flow,default` |
| `audio.status` | `{}` | 平台 `AudioStatus`，读取实际开关、capture_active、captured_frames、rendered_frames 和平台附加状态 |
| `audio.set_transceiver` | `{send_enabled:bool,receive_enabled:bool,mute_local_on_send?:bool}` | 两个方向独立；第三项省略时保持原偏好，返回状态 |
| `audio.configure` | `AudioSettings` | 完整配置，返回状态，不作任意 JSON patch |
| `audio.set-peer` | `{peer,gain?:0..2,mute?:bool,output?:string}` | 指定接收端增益/静音/输出路由，返回状态；平台不支持的端点路由报错 |
| `audio.route` | `{mode:"mix"|"focus"|"local"}` | 旧接口兼容，仅映射接收开关，不联动发送 |
| `clipboard.status` | `{}` | `{offer,source,metadata_enqueue_rtt_ms,transfer:{bytes,requests,cancelled}}` |
| `clipboard.cancel` / `.resume` | `{}` | `{bytes,requests,cancelled}` |
| `clipboard.clear-cache` | `{}` | `{cleared:true}`，同时取消当前拉取 |
| `usb.list` | `{include_system?:false}` | `{devices,state,environment}`；默认过滤系统设备 |
| `usb.status` | `{}` | `{authorizations,leases,imports}` |
| `usb.authorize` | `{fingerprint,allow:bool}` | 授权状态；受保护设备后端也拒绝授权 |
| `usb.assign` | `{fingerprint,target:"<peer_id>"|"local"}` | 安全租约/归还结果；忙卷或驱动失败不伪报转移成功 |
| `display.list` | `{}` | Windows DDC 物理监视器列表；与视频 `display.enumerate` 不同 |
| `display.read` / `.probe` | `{monitor?,write_test?:false}` | Windows VCP/探测报告 |
| `display.set-input` / `.set-brightness` | `{monitor,value}` | VCP 0x60 / 0x10，亮度 0–100 |
| `display.set-vcp` | `{monitor,code,value}` | Windows 原生 DDC 控制及其写入策略 |
| `scene.list` / `.status` | `{}` | 配置场景映射 / `{active,last_transaction}` |
| `scene.apply` | `{name}` | 既有场景事务结果；失败按配置回滚 |

`AudioSettings` 字段：`send_enabled,receive_enabled,mute_local_on_send,route,capture,microphone,input,output,mute_local,codec,peers`。`peers` 为 peer→`{gain,mute,output}`。`route/capture/mute_local` 是旧场景兼容字段；新 UI 使用独立收发字段。Windows 提供 WASAPI/PCM/Opus；Linux 使用 PulseAudio 或 PipeWire-Pulse 的系统 PCM，未加载 Opus 工厂时选 Opus 明确报错。音频状态附加字段按平台展示，不填造峰值、丢包或延迟。

Windows 保留 OLE 虚拟文件按需拉取、文本/HTML/图片。Linux GTK 适配支持文本与 PNG；当前未提供 Linux 虚拟文件承诺，含 files 的 publish 明确报错。USB/IP、DDC 当前是 Windows 原生能力；Linux 不注册这些服务，不得显示为已启用。集线器、基础键鼠、板载无线等保护规则保留。

## CLI 与 Android JNI

桌面 CLI：

```text
tunakvm-cli status | topology | permissions | discover [address:24874] [timeout_ms]
tunakvm-cli keyboard get | keyboard set raw|smart
tunakvm-cli display enumerate
tunakvm-cli display create '{"width":1920,"height":1080,"refresh_millihz":60000,"dpi":96,"rotation":"landscape"}'
tunakvm-cli display assign <display_id> <sink_peer_id> [generation]
tunakvm-cli display start <display_id> [extend|takeover] [auto|h264|hevc|lossless]
tunakvm-cli display stop <display_id>
tunakvm-cli display resize <display_id> <spec-json> [generation]
tunakvm-cli display destroy <display_id> [generation]
tunakvm-cli mode set coop|extend|takeover [--target <id>] [--display <id>] [--codec auto|h264|hevc|lossless]
tunakvm-cli rpc <method> [params-json]
tunakvm-cli identity <directory>
tunakvm-cli pair-listen|pair-connect <identity-dir> <address> <peer-cert-output> [--auto-exit-secs 60]
```

Windows shell 的 JSON 引号按其命令行规则转义。CLI 收到 RPC error 会非零退出，同时保留 JSON 错误内容。Linux 私钥由用户权限文件保护，不冒称 DPAPI/Keychain 加密。测试 daemon 使用 `--auto-exit-secs 60 --enable-test-rpc`；生产不开放 `inject-test,cursor,emergency,test-hotkey,test-heartbeat-pause,stop`。

JNI 类 `org.tunakvm.bridge.NativeBridge`：

| 导出 | 参数/返回 |
| --- | --- |
| `createIdentity` | directory→Boolean；应用私有目录，新身份不覆盖旧文件 |
| `discover` | targetAddress,timeoutMs→发现 JSON 数组 |
| `pairWithKey` | JSON `{identity_dir,address,key}`→`{fingerprint,certificate}` JSON；最多 60 秒，不覆盖 enrolled host |
| `connect` | config JSON,Callback→Long handle；失败抛异常 |
| `sendInput` | handle,InputFrame JSON→Boolean，表示通过验证并入队 |
| `requestInputFocus` | handle,active→Boolean；显式申请/释放输入；Host 回收输入后不因自动重连重新抢占 |
| `setAudio` | handle,sendEnabled,receiveEnabled→Boolean；设置客户端实际收发门控，Host 的开关由 Host 自己配置 |
| `sendAudioPcm` | handle,byte[]→Boolean；48 kHz stereo s16le，每包最多 1152 字节，长度是 4 的倍数 |
| `sendClipboard` | handle,MIME,byte[]→Boolean；text/plain 为 UTF-8，或 image/png；上限 16 MiB |
| `disconnect` | handle→Unit，停止连接与重连 |
| `validateInput` / `releaseFrame` | InputFrame JSON→Boolean / frame token→Boolean |

`connect` 配置：`{identity_dir,peer_certificate,address,codecs,width,height,auto_exit_secs}`；codecs 仅 h264/hevc，身份与信任证书必须已存在。失败的旧输入不在重连后重放。Callback：`onState(String)`、`onVideoFrame(ByteBuffer,Long token,String mime,Long ptsUs,Int flags,Long session)`、`onData(String mime,byte[])`。视频 buffer 是 Rust 内存的直接视图，全局最多三个未释放帧；必须且只能在消费后 `releaseFrame` 一次。MediaCodec 输入缓冲提交仍有一次复制，不称端到端零拷贝。

`onData` 的音频 MIME 为 `audio/pcm-s16le-48000-stereo`；剪贴板为 text/plain 或 image/png。音频回调不能阻塞心跳执行器；原生侧已转到有界的阻塞工作路径。JNI Boolean 表示接受/入队，不代表远端应用已经处理；状态与失败通过异常/回调返回。设备触摸/触笔的协议帧存在，不代表所有 Host 都支持原生注入；前端依据 Host features 决定原生事件或指针降级。

## 冻结和验收边界

本轮支持范围和真实数据以 [联合验收记录](./TunaKVM_2.0_verification.md) 为准。Windows 双机实测、Linux 本机双进程回环实测、Android AVD 接口加载三类证据必须分开。物理 Android 不在本轮门禁；Mac 恢复前不标记通过。后续前端不得把不存在的权限、物理硬解、合盖或 25 ms 全场景保证填成成功状态。

`onState` 还报告 `video.spec`（含真实 session/spec）、`video.stopped`、`input.released`、`input.focus` 和音频设置事件。显示端须按 session 丢弃旧帧；退出时停止并清黑 Surface。结束某块屏的流不会把正常 resize 误当整条 QUIC 连接故障。
