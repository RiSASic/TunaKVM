# 0.0.3-dev2 开发中

基于 [dev1](DEV1.md) 的本地检查点，沿用其设备备份和未验收项。设备上仍为旧版。未冻结、未发布。

## 已构建但未实机验证

- Android 按笔指针 ID 跟踪多指移动，坐标、压力、方向和倾斜取同一个索引。触控取消和模式切换释放输入。数位屏手指开关默认关，单指模拟鼠标，手掌离开不自动接续点击。沿用原 INPUT_PEN 字段。
- Linux X11 适配器按需创建 uinput 笔，发送工具类型、接触、侧键、绝对坐标、压力与倾斜。释放和写入失败关闭设备文件。权限中心只报告节点访问状态。本机无 /dev/uinput，未验证桌面识别、首笔时序、实际绘画及多屏定位，未声明 stylus 就绪。
- 组成员端点新增系统域名解析，每轮最多四个主机名，每个等待上限 250 毫秒，解析后复核信任。测试覆盖 localhost、IPv4、IPv6 和撤销，未验证外部 DNS 或多网卡切换。

## 本地证据

工作区 45 项测试通过，桌面 TypeScript、Vite、Linux 调试构建通过。隔离 X11 运行两次，权限 IPC 正确返回 missing，身份不变，正常退出。Windows daemon 和 Helper 通过 MSVC 目标 cargo check。Mac 打包脚本只做 bash -n 检查，增加架构和版本核对、DMG 校验、旧产物保护，移除解除隔离建议。

Android 内部包 artifacts/pre-dev1.jWse/dev2.apk，versionCode 205。跳过 lintVital，签名与平板旧包一致。arm64-v8a 和 x86_64 库与 Gradle 去符号产物的 SHA-256 分别匹配。APK SHA-256 为 f181c922f1d9fcbd29f28e79dedf61ec50753a5189f1197e754818a4dc5451cf。不得部署此检查点。

## 尚未实现或未完成

完整 PenEvent 协商、旋转与距离、独立笔尖状态、时间戳、坐标校准、macOS 笔注入及硬件验收尚未完成。组密钥轮换和管理员批准流程、mDNS 与 Tailscale 路径诊断、ADB TCP 应用认证及热插拔回退、各平台完整权限中心仍待集成。dev1 的实机门槛未通过，尚未开始 dev3 和 Alpha 部署。

私有回滚目录 artifacts/pre-dev1.jWse 内 dev2-source.tar 为本阶段快照，dev1-updated.tar 为上阶段快照。先核对各自校验文件，在独立目录展开并比较差异，保留后续用户工作。不得将含用户工作区内容的快照打入发行包。
