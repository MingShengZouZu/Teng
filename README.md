<div align="center">
  <img src="icons/icon.png" width="92" alt="Teng Icon" />

  <h1>✦ 誊 · Teng</h1>

  <p><strong>Windows 逐进程无损音频录制与归档工具</strong></p>

  <p>
    <img src="https://img.shields.io/badge/Version-v1.0.0-a8362a?style=flat-square" alt="Version" />
    <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-2b2926?style=flat-square&logo=windows&logoColor=ebe0cc" alt="Platform" />
    <img src="https://img.shields.io/badge/Stack-Rust%20%2B%20Tauri%20v2-d4a962?style=flat-square" alt="Stack" />
    <img src="https://img.shields.io/badge/License-MIT-528c6b?style=flat-square" alt="License" />
  </p>

  <p>
    <a href="#1-界面预览">界面预览</a> ·
    <a href="#2-核心特性">核心特性</a> ·
    <a href="#3-规格与参数总览">规格参数</a> ·
    <a href="#4-关于外部-flacexe-编码器可选加速">编码器说明</a> ·
    <a href="#5-快速开始与构建">快速开始</a> ·
    <a href="docs/USER_GUIDE.md">用户手册</a> ·
    <a href="#6-合规与免责声明">合规声明</a>
  </p>
</div>

---

**誊 (`Teng`)** 基于 Windows 10/11 原生公开接口 **WASAPI Process Loopback** 与 **SMTC (System Media Transport Controls)**，实现对任意单个桌面进程（本地媒体播放器、浏览器、播客、在线会议、DAW、游戏等）的物理隔离无损 PCM 录制与 FLAC 归档。

- **免装虚拟声卡 · 零进程注入 · 零 DRM 触碰**：纯绿色单文件便携运行，关闭即彻底退出，不写注册表、不留后台服务。
- **静默后台录制**：采集节点位于系统总音量衰减之前，**将 Windows 任务栏总音量静音至 0% 也不影响录制电平**。

---

## 1. 界面预览

<div align="center">
  <img src="docs/screenshots/desk-main.webp" width="92%" alt="誊 · Teng 水墨书案双栏主界面" />
  <br />
  <sub>水墨书案双栏主界面：实时水墨声波、宣纸装裱封面与「已誊」朱砂落款印、右侧案卷归档与频谱带宽印章</sub>
</div>

<br />

<details open>
<summary><strong>展开 / 折叠更多界面截图（音质环境体检 · 偏好设置抽屉 · 三步新手引导）</strong></summary>
<br />

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshots/health-check.webp" width="100%" alt="音质环境体检弹窗" />
      <br />
      <sub><strong>音质环境体检</strong>：自动实测采样率/位深、Windows APO、合成器音量与 FLAC 编码器状态</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshots/settings-drawer.webp" width="100%" alt="右侧水墨偏好设置抽屉" />
      <br />
      <sub><strong>偏好设置抽屉</strong>：位深、母带 WAV、自动归零、指定标题队列与 flac.exe 回退提示</sub>
    </td>
  </tr>
  <tr>
    <td align="center" colspan="2">
      <img src="docs/screenshots/onboarding-guide.webp" width="68%" alt="三步新手引导向导" />
      <br />
      <sub><strong>三步新手引导</strong>：首次启动自动完成环境扫描、播放端通用设置核对与录制上手</sub>
    </td>
  </tr>
</table>

</details>

---

## 2. 核心特性

- **逐进程物理隔离采集**：仅录制所选单个应用进程树的音频输出，不受系统提示音、聊天提醒声干扰，且无视系统总音量静音。
- **母带级无损管线**：原生采集 32-bit IEEE Float PCM，采用精确 $2^{23}$ / $2^{15}$ 量化封装为标准 24-bit / 16-bit 无损 FLAC，可选同目录保留 32-bit 浮点母带 `.wav`。
- **智能起录门控与防串音**：支持 `00:00` 起录门控、过渡缓冲清空、单段自动停与连续分段录，并支持逗号分隔的「指定标题队列」按序录制。
- **音质环境一键体检**：自动扫描 Windows 默认输出格式、音频增强（APO / SysFx）开关、目标进程系统合成器音量（支持 **一键拉满 100%**）与外部 `flac.exe` 就绪状态。
- **频谱带宽鉴真**：内置轻量 Goertzel 多频段能量分析，客观标注 `Hi-Res`（>22 kHz 有效高频延展）、`真无损` 或 `疑似有损` 印章。
- **标准 SMTC 元数据与开放同步文本**：直接读取 Windows SMTC 公开接口提供的标题、作者、专辑与缩略图；可选对接开放公益库 [LRCLIB](https://lrclib.net/) 匹配同步 `.lrc`（带时长防错配校验）。
- **独立案卷编号归档**：每段音频自动创建独立子目录 `<输出目录>\<作者 - 标题>\`，重名自动递增 `(2)`、`(3)` 防覆盖。

---

## 3. 规格与参数总览

| 参数类别 | 详细规格 |
| :--- | :--- |
| **操作系统** | Windows 10 (Build 20348+) / Windows 11 (x64) |
| **运行依赖** | WebView2 Runtime（Windows 11 默认内置）；无其他运行时依赖 |
| **音频采集接口** | Windows WASAPI Process Loopback（32-bit IEEE Float 原生直采，零虚拟声卡） |
| **支持采样率** | 44.1 / 48 / 88.2 / 96 kHz（内置 `flacenc`）；最高 176.4 / 192 kHz+（配合可选 `flac.exe`） |
| **输出格式** | FLAC（24-bit / 16-bit 可选），可选额外保存 32-bit IEEE Float `.wav` 母带 |
| **元数据与封面** | Windows SMTC 公开会话接口（VorbisComment + 内嵌 PICTURE），可选 LRCLIB `.lrc` |
| **系统改动** | **不写注册表、不装驱动、不留后台服务**；仅在点击「一键拉满」时调整目标进程音量合成器 |
| **本地数据位置** | 成品位于用户选定输出目录（默认 `dist\output\`）；界面偏好位于 `%LOCALAPPDATA%\com.teng.audio.scribe\` |
| **开源协议** | MIT License（详见 [LICENSE](LICENSE)） |

---

## 4. 关于外部 `flac.exe` 编码器（可选加速）

出于开源许可证洁净原则，本仓库（MIT License）**不随源码或 Release 打包分发 GPLv2 协议的预编译 `flac.exe`**。程序启动与体检时会自动探测程序同目录及系统 `PATH` 中是否存在 `flac.exe`：

| 对比维度 | 放置 Xiph 官方 `flac.exe`（推荐） | 未检测到 `flac.exe`（内置纯 Rust `flacenc`） |
| :--- | :--- | :--- |
| **采样率上限** | 最高 **655 kHz / 24-bit**（完整支持 176.4 / 192 kHz） | **上限 96 kHz / 24-bit**（>96 kHz 自动保存 32-bit 无损 `.wav` 兜底，不丢音轨） |
| **音质保真度** | **100% 逐比特无损** | **≤96 kHz 下 100% 逐比特无损**（解码还原 PCM 完全一致） |
| **编码速度** | 极快（通常 1~2 秒完成封装） | 较慢（高采样率 24-bit 下耗时更明显） |
| **文件体积** | 最优压缩率（`-8` 级） | 体积略大约 **5% ~ 15%** |
| **开箱体验** | 自动优先调用 | **≤96 kHz 开箱即用；192 kHz 建议放 `flac.exe`** |

> 如需最佳速度与 192 kHz FLAC 支持，请前往 [Xiph.org FLAC 官方下载页](https://xiph.org/flac/download.html) 获取 Windows 版 `flac.exe`（及同包 `libFLAC.dll`），放在 `teng.exe` 同级目录或加入系统 `PATH`，程序将自动识别。

---

## 5. 快速开始与构建

### 方式 A：直接下载绿色便携版（推荐）
1. 前往本仓库 [Releases](https://github.com/MingShengZouZu/Teng/releases) 下载 `Teng-v1.0.0-win64-portable.zip` 并解压到任意目录。
2. 双击 **`teng.exe`**（已内置 UAC 提权清单），跟随三步新手引导完成音质环境体检即可使用。
3. 详细操作说明请参阅 **[用户操作手册](docs/USER_GUIDE.md)**。

### 方式 B：从源码一键测试并构建
环境要求：Rust Toolchain (`1.75+`)、Windows 10/11 SDK、WebView2 Runtime。

```powershell
# 一键运行 10 项 Rust 单元测试 + 前端 ES Module 语法校验 + Release 编译并同步到 dist\
powershell -ExecutionPolicy Bypass -File .\scripts\build-dist.ps1
```

---

## 6. 合规与免责声明

- 本项目仅用于**个人合法音频录制、播客与会议归档、本地音频管理、科研声学测试与无障碍互操作**。
- 本工具完全依托 Windows 公开系统接口工作，**不破解任何加密算法、不绕过任何 DRM 技术保护措施、不注入或修改任何第三方客户端程序**。
- 使用者须自行遵守所在司法管辖区的著作权法律法规及目标软件的服务条款，**严禁将本工具用于侵犯第三方著作权或其他合法权益的用途**。因违规使用产生的一切法律责任由使用者自行承担。
