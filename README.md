# 🐒 Monke Tool

**Roblox Auto-Rejoin Tool for Android (Termux)**

Monke Tool monitors your Roblox accounts and force-restarts them into the configured game when they disconnect or crash. Built for multi-instance setups — works with normal `com.roblox.*` packages **and renamed clones** (e.g. `free.nokaA`, `free.nokaB`).

The current GitHub build hash is shown under the banner. It is resolved automatically at runtime (from git when available, otherwise from the repo's public commits feed).

---

## ✨ Features

- 🔄 **Auto rejoin** — detects offline users and force-restarts Roblox into the server
- 💀 **Clean start** — kills every Roblox client before the initial launch, and on stop
- 👥 **Multi-account** — monitor multiple Roblox instances at once
- 📦 **Clone support** — works with renamed Roblox packages, not just `com.roblox.client`
- 🌐 **Shared default server** — set one place ID/server for all users, with optional per-user overrides
- 📊 **Live status dashboard** — user table with status and uptime
- 📨 **Discord webhooks** — optional status updates + screenshots
- ⚙️ **Configurable** — check intervals, launch timeout, failure limit
- 💾 **Auto backup** — config backups before changes

---

## 📦 Requirements

- **Android** phone/tablet
- **Termux** (F-Droid version recommended)
- **Root access** — `su`, or an equivalent root wrapper such as `vu`/`xu` on cloud phones. Needed to read app data and kill processes.
- Roblox logged in on the device

---

## 🚀 Quick Install (One-Liner)

```bash
curl -fsSL "https://raw.githubusercontent.com/inCythe/monke-tool/main/install.sh" | bash
```

The installer only installs what's missing — if Python and the dependencies are already present it skips `pkg update`/`upgrade` and `pip`. It then downloads the latest `monke_tool.py` and runs it. Re-run it any time to update.

---

## 🛠 Manual Install

### 1. Install Termux packages

```bash
yes | pkg update -y && yes | pkg upgrade -y && yes | termux-setup-storage && pkg install python python-pip && pip install requests discord-webhook rich
```

### 2. Download the tool

```bash
curl -fsSL "https://raw.githubusercontent.com/inCythe/monke-tool/main/monke_tool.py" -o monke_tool.py
```

### 3. Run it

```bash
python monke_tool.py
```

---

## 📖 Usage

### Menu Options

| # | Option | Description |
|---|--------|-------------|
| 1 | **Auto Setup** | Scans the device for installed Roblox packages and **replaces** the configured user list with every logged-in account it finds. No server prompt — users inherit the shared default server. |
| 2 | **Start Monitoring** | Begins the auto-rejoin monitoring loop |
| 3 | **Add User** | Manually add a user — enter the **full package name** (e.g. `com.roblox.client`, `free.nokaA`) |
| 4 | **Remove User** | Remove a configured user |
| 5 | **Edit User** | Edit user ID, per-user server, or package name |
| 6 | **Configuration** | Intervals, webhook, timeouts, failure limits, default server |
| 7 | **Exit** | Quit (no confirmation prompt) |

### Server setup

Set the server once in **Configuration → Default Server** (place ID or full link). Every user with no per-user server uses it. In **Add User** / **Edit User**, entering a server creates a per-user override; enter `none` to use the shared default.

### Package Names

The tool accepts either format:

- Full package name: `com.roblox.client`, `free.nokaA`, `free.nokaB`
- Legacy short name: `clientu` → resolves to `com.roblox.clientu`

---

## ⚙️ Configuration

Settings are saved to `config.json` in the script directory (auto-created).

| Setting | Default | Description |
|---------|---------|-------------|
| Check Interval | 60s | How often to check user status |
| Double Check Interval | 15s | Delay before the single offline re-check |
| Double Check Count | 1 | Number of re-checks before declaring offline |
| Launch Timeout | 120s | Max wait for a user to come online after launch |
| Webhook Interval | 600s | Discord status update frequency |
| Max Failures | 5 | Consecutive offline checks before giving up |
| Default Server | none | Shared server/place ID used by all users without an override |

### Discord Webhook (optional)

Set a webhook URL in **Configuration → Webhook URL** to get status updates and screenshots in Discord. Webhooks fire immediately on status changes and periodically at the configured interval.

---

## 🔍 How monitoring works

1. Every configured Roblox client is force-killed.
2. Each user is launched fresh: kill → `am start` main activity → join the server deep link → wait for presence.
3. Every 60s, presence is checked. If a user is offline, the client is force-restarted (`am start -S`, switching to the next configured client first).
4. `Ctrl+C` stops monitoring and force-kills all Roblox clients before exiting.

Large `appStorage.json` files (over ~512 KB) are read in 256 KB chunks through the root shell, which works around the stdout limit of `vu`/`xu`-style root shims.

---

## 📝 Notes

- Logs are written to `monke.log` (rotates automatically)
- Config backups are stored in `backups/`
- Result messages stay on screen for 2 seconds; there are no y/n confirmation prompts
- The tool probes for a working root shell once (`su`, `vu`, `xu`, …) and reuses it

---

## 📄 License

MIT
