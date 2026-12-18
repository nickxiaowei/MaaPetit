# Quick Start & Install

Follow these steps to extract the portable package, verify display and permission settings, and run your first task on Windows.

## System Requirements

| Requirement | Details |
| --- | --- |
| **Operating System** | Windows 10 or Windows 11 (64-bit / x64) |
| **System Runtime** | Latest [Microsoft Visual C++ Redistributable (x64, v14)](https://aka.ms/vc14/vc_redist.x64.exe). MaaPetit detects missing or outdated runtimes on launch and offers a one-click official installer prompt |
| **Game Client** | *Petit Planet* PC client. Both `星布谷地` (CN) and `Petit Planet` (global) window titles are detected automatically, though built-in OCR and UI templates currently target the **Simplified Chinese** in-game text |
| **Display & HDR** | **16:9 Windowed** (default; `1920x1080` or `1280x720` recommended), **16:10 Fullscreen** (such as `2560x1600`), or **21:9 Ultrawide** (such as `3440x1440` or `2560x1080`). Windows HDR displays are supported out of the box via built-in WGC FP16 tone mapping. Turn off third-party GPU filters (NVIDIA Game Filter, ReShade) and screen overlays |
| **Permissions** | If *Petit Planet* runs as Administrator, start `MaaPetit.exe` as Administrator so Windows allows simulated mouse and keyboard input |

## Download & Extraction

### Public listings and personal notifications

Public listings are enabled by default on desktop. Turn them off in Settings → General. Searches and subscription checks send query terms to `xbgd.sanha2333.cn`. They do not publish shop scans or your game UID. Star-code visits require a click.

In Settings → Notifications, add a QQ bot or WeChat ClawBot. The same Windows user keeps the existing QQ binding and switch. Scan to pair, add the QQ bot as a friend or send the verification code to the WeChat bot. Scanning may affect existing WeChat connections. Verify the recipient with a test message and choose automatic delivery and individual channels.

In Settings → Notifications, Special catch alerts covers radiant catches on coastal patrol and in ponds. New pond fish entries uses the in-game discovery dialog. Both work without progress timers or screenshots. A radiant discovery sends one message per enabled channel, even if the fish name is unknown. A previous opt-out of special alerts initially disables both switches.

Completion, failure, stops, tree chopping and bridge fishing have separate switches. Tree and bridge progress share an interval. Configure coastal and pond intervals in the task. Tree progress counts processed points. Tencent carries the messages, including elapsed time, catch statistics, fish names and subscribed listings with public star codes. Disabling automatic delivery preserves bindings. Credentials stay in the OS vault. Remove the channel locally and revoke platform access separately.

> For the offline Windows build, extract the archive and run `MaaPetit.exe`. Settings live in `%LOCALAPPDATA%\MaaPetit-Offline\config`. The same Windows user can extract future versions to new folders. The online download and update instructions below apply only to upstream builds.
>
> Close the old app first. Extract the new version alongside the old one and check the suggested source on first launch. Alternatively, copy the old `config` folder next to the new EXE before launching it. That copy takes priority. Existing profile folders are never replaced. Keep the original until you have checked your tasks and settings. Old caches and logs stay in place.

1. Open [GitHub Releases](https://github.com/architect9331/MaaPetit/releases) (or [MirrorChyan](https://mirrorchyan.com/zh/projects?rid=MaaPetit&source=maapetit_readme) if you use a MirrorChyan CDK) and download the **Windows x64 full package**: `MaaPetit-v*-win-x86_64.zip`.
2. Extract the entire archive into a dedicated folder with normal user write permissions, such as `D:\Apps\MaaPetit\`.

> [!WARNING]
> Do **not** download `*-from-v*.patch.zip` for a fresh installation. `.patch.zip` archives contain only changed files for the built-in updater and lack the native framework and bundled Python runtime. Also avoid running `MaaPetit.exe` directly inside a zip previewer, from a bare drive root (`C:\` or `D:\`), or under `C:\Program Files\`.

## First-Launch Checklist

1. Launch `MaaPetit.exe`. If Windows prompts that the Visual C++ runtime is missing or outdated, finish the guided installation and restart if asked.
2. Read the **Free & Open-Source Statement** and usage notice on the first-run wizard, then click through to open the main window.
3. To switch the client interface to English, open **Settings** (top-right gear icon) -> **Appearance** -> **Language** -> **English**.
4. Open **Settings -> Task Settings -> Runtime Behavior** and verify **Game Display Profile** matches your game (`16:9 Windowed (default)`, `16:10 Fullscreen`, or `21:9 Ultrawide`). The option is also detected and synced when you connect the game window and at each automated flow start.
5. If you changed any in-game shortcuts, sync them under **Settings -> Task Settings -> Game Keybinds & Dialogue Assist** (`Phone Key`, `Map Key`, `Backpack Key`, `Interact Key`, and `Auto-Dialogue Advance Key`).
6. Enter an interactive screen inside *Petit Planet* (not minimized to the taskbar), pick a preset tab such as **Daily Claims**, check the tasks you want, and click **Start Tasks** (or press `F10`).

![First-run notice dialog](../../images/first-run-notice-en.png)

> [!NOTE]
> MaaPetit is an unofficial open-source project unaffiliated with the game developer. It operates strictly via window screenshots and simulated keyboard/mouse input without modifying game files or reading/writing process memory. Third-party automation may still conflict with game terms of service; please evaluate the risk before use.
