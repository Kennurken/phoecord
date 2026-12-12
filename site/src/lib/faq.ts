// FAQ copy, English and Russian. Facts come from README.md, TERMS.md, SECURITY.md and docs/RUNBOOK.md;
// when those change, update the answers here. Inline formatting: `code`, **bold**, [text](url).
import type { Lang } from "../i18n";

export interface QA { q: string; a: string }
export interface Category { id: string; title: string; items: QA[] }

type Bi<T> = Record<Lang, T>;

const REPO = "https://github.com/Nanda070/phoecord";
const DC = "https://discord.gg/dV3pVd2aDY";

export const FAQ: Bi<Category[]> = {
  en: [
    {
      id: "basics",
      title: "The basics",
      items: [
        {
          q: "What is PhoeCord?",
          a: "PhoeCord is a free, open-source mod for Discord's native desktop client (Project Phoenix, built with Rust and GPUI). It also works with today's Discord. It adds plugins and themes, the way Vencord does for the Electron client. License: GPL-3.0-or-later.",
        },
        {
          q: "What is Discord Phoenix?",
          a: "Phoenix is Discord's new native desktop client: a compiled Rust program instead of a JavaScript app. That is why Vencord cannot patch it, and why PhoeCord works differently from it.",
        },
        {
          q: "How is PhoeCord different from Vencord?",
          a: "Vencord patches JavaScript inside Electron. Phoenix has no JavaScript to patch, so PhoeCord works in two layers: a local **network** layer that rewrites Discord's REST and Gateway traffic, and a small in-process **UI** layer (the loader) for themes, a settings tab and on-screen extras. Plugin names match Vencord's, so your settings import one to one.",
        },
        {
          q: "Does it work with the Discord I use now (Electron)?",
          a: "Partly. The network layer works with the ordinary Discord (Stable, PTB, Canary) and covers 60+ plugins. Everything PhoeCord draws on screen (its settings pages, themes, menu entries, buttons, windows) needs Discord Phoenix on Windows; on the Electron client PhoeCord stays network-only.",
        },
        {
          q: "Is it free?",
          a: "Yes, completely. No ads, no accounts, no subscriptions. The code is GPL-3.0-or-later; the plugin SDK and the plugin contract (`wit/`) are MIT.",
        },
        {
          q: "Who makes it?",
          a: "PhoeCord is made by Cheterin Group, led by Nanda, with contributors on GitHub. See the [Credits](/credits) page.",
        },
        {
          q: "Is it official or affiliated with Discord or Vencord?",
          a: "No. PhoeCord is unofficial and not affiliated with, endorsed by or supported by Discord Inc., Vencord or Zed Industries.",
        },
      ],
    },
    {
      id: "safety",
      title: "Safety and rules",
      items: [
        {
          q: "Can I get banned for using it?",
          a: "Modifying the Discord client is against Discord's Terms of Service, as with Vencord and every other client mod. Discord may limit, suspend or ban an account that uses one. You accept that risk when you install PhoeCord; the team cannot restore a banned account. Plugins that do many actions at once (mass delete, mass send, mass join) raise the risk.",
        },
        {
          q: "Does PhoeCord collect my data? Is there telemetry?",
          a: "No telemetry, no analytics, no accounts. Nothing is sent to the developers or to anyone else. The only network contact PhoeCord makes on its own is the daily update check (see below), and you can turn it off.",
        },
        {
          q: "Why does it install a certificate?",
          a: "To read Discord's API and Gateway traffic on your computer, PhoeCord runs a local proxy and shows the client a certificate from its own local certificate authority (CA). That CA is created on your machine on first run, never leaves it, is unique to your install, and is limited by an X.509 name constraint to `discord.com`, `discordapp.com`, `discord.gg` and their subdomains. It cannot impersonate your bank or any other site. Remove it any time with `phoecord untrust`.",
        },
        {
          q: "Can PhoeCord read my password or my token?",
          a: "It never asks for your password. To let plugins call Discord's API the way the client does, the proxy keeps the `Authorization` header of your own client's latest request in memory only: never on disk, never in logs, never given to a plugin (plugins get only the answer). It is dropped after 30 minutes without client traffic or when Discord answers 401.",
        },
        {
          q: "Is my traffic decrypted?",
          a: "Only Discord's API and Gateway traffic, on your computer, by the local proxy. Everything else (CDN, media, voice, other sites) goes through a plain tunnel that PhoeCord does not decrypt. The proxy accepts connections from `127.0.0.1` only.",
        },
        {
          q: "How do I know a download is genuine?",
          a: "Every release has a `SHA256SUMS` file, and `SHA256SUMS` is signed with the owner's offline minisign key. Check the hash of your file against it, and check the signature with `minisign -Vm SHA256SUMS -p update-key.pub` (the public key is `crates/phoecord-installer/update-key.pub` in the repository). Only download from [phoecord.dev](/download) or the [GitHub releases](" + REPO + "/releases).",
        },
        {
          q: "I found a vulnerability or a leak. What do I do?",
          a: "Report it privately, never in a public issue: DM `nandak070` on Discord, as described in [SECURITY.md](" + REPO + "/blob/main/SECURITY.md).",
        },
      ],
    },
    {
      id: "install",
      title: "Installing and updating",
      items: [
        {
          q: "Which systems are supported?",
          a: "Windows 10 and 11 (x64), macOS 13 Ventura or later (Apple Silicon only; Intel Macs build from source since 0.10.1) and Linux x86_64 (`.deb` for Debian, Ubuntu, Mint; `.rpm` for Fedora, openSUSE). Other Linux distributions can use the command-line archive. PhoeCord's on-screen part in Discord Phoenix runs on Windows only for now; on macOS and Linux you get the network plugins.",
        },
        {
          q: "Which file do I download?",
          a: "Windows: `PhoeCord_<version>_x64-setup.exe`. Mac with Apple Silicon (M1 and newer): `..._aarch64.dmg`. Intel Mac: no installer since 0.10.1, [build from source](/wiki#build). Debian, Ubuntu, Mint: `..._amd64.deb`. Fedora, openSUSE: `..._x86_64.rpm`. The `phoecord-*` archives are the command-line tool only. The [Download](/download) page links the right file for you.",
        },
        {
          q: "Windows says \"Windows protected your PC\". Is that normal?",
          a: "Yes. Releases have no publisher certificate, so SmartScreen warns. Click **More info**, then **Run anyway**. First check the file against `SHA256SUMS` with `Get-FileHash .\\<file> -Algorithm SHA256`.",
        },
        {
          q: "macOS says the app is blocked or \"damaged\".",
          a: "The app is only ad-hoc signed. Right-click it, choose **Open**, then **Open** again. If that is not enough: System Settings, Privacy and Security, **Open Anyway**. As a last resort run `xattr -dr com.apple.quarantine /Applications/PhoeCord.app` in Terminal.",
        },
        {
          q: "My antivirus flags `version.dll`.",
          a: "`version.dll` (in PhoeCord's `loader` folder) is PhoeCord's loader, the part that runs inside Discord Phoenix. If the file's hash matches `SHA256SUMS`, it is a false positive: tell us the release and the detection name in [Discord](" + DC + ") so it can be submitted to the vendor. If the hash does not match, do not run it and report it privately.",
        },
        {
          q: "Does it update itself?",
          a: "Yes. Once a day an installed PhoeCord checks GitHub for a new published release, downloads the installer, checks it against `SHA256SUMS` and the owner's signature, and installs it the next time you start Discord through PhoeCord's shortcut while no Discord is open (Discord then opens on the new version), or when the PhoeCord window or its background proxy starts; the background proxy also looks every 6 hours and installs once Discord is closed. It never updates in the middle of a session, and Discord shows a short note after an update with a link to what's new. Command-line archives and source builds are never updated automatically.",
        },
        {
          q: "How do I stop automatic updates?",
          a: "Turn off \"Install updates automatically\" in the window's Settings, or put `[update] auto = false` in `config.toml`. `phoecord upgrade` still checks when you ask.",
        },
        {
          q: "How do I update by hand?",
          a: "Install the new file over the old one: run the new setup (it keeps your settings), drag the new app into Applications, or install the new `.deb`/`.rpm`. Settings, the CA and plugins live in the data folder and stay.",
        },
        {
          q: "How do I uninstall it?",
          a: "Windows: Settings, Installed apps, remove PhoeCord. macOS and Linux: press **Uninstall** in the PhoeCord window (or run `phoecord uninstall`) first, then move the app to the Bin or run `sudo apt remove phoecord` / `sudo dnf remove phoecord`. It removes the certificate, the autostart entry, the shortcuts and the files PhoeCord added. Your `config.toml` and plugin packages stay until you delete them.",
        },
      ],
    },
    {
      id: "using",
      title: "Using it",
      items: [
        {
          q: "How do I get Discord Phoenix?",
          a: "If Discord offers you early access: open Discord, then **Settings → Phoenix → Switch to Phoenix**. Discord restarts into Phoenix. From then on start it with the **Discord Phoenix (PhoeCord)** shortcut (Start menu or desktop): PhoeCord loads only when it starts Phoenix itself, Discord's own shortcut starts Phoenix without it. You can switch back in the same place; it applies to this PC only. No **Phoenix** page in your settings? Open the PhoeCord app, tab **Install**, and press **Install Discord Phoenix** (Stable, or choose Canary). It downloads Discord's own package, checks its SHA-256, installs it and adds shortcuts that open it through PhoeCord. In a terminal: `phoecord phoenix install`.",
        },
        {
          q: "Which Discord Phoenix builds are supported?",
          a: "**Stable 2.0.101321** (the default), also when it is Discord's early-access Phoenix opened with the **Discord Phoenix (PhoeCord)** shortcut, and **Canary 2.0.101329**. Newer Canary builds start gate-only (Discord opens, without plugins) until a PhoeCord update supports them. Development builds are not supported.",
        },
        {
          q: "How do I start Discord with PhoeCord?",
          a: "With the **Discord Phoenix (PhoeCord)** shortcut (PhoeCord makes it again if it is gone), or with **Open Discord** in the PhoeCord window. From a terminal: `phoecord launch --channel phoenix` (`--release stable|canary`, Stable is the default; `--build latest` downloads the newest build first). The ordinary Discord starts with `phoecord launch --channel stable` (also `ptb`, `canary`). With several clients installed and no `--channel`, `launch` lists them and stops instead of guessing.",
        },
        {
          q: "What works on Phoenix?",
          a: "PhoeCord's own section in Discord's settings (**Plugins** with Vencord's filters, **Themes**, **Backup & Restore**, **Experiments** and **Sessions**), themes, PhoeCord's entries with their own icons in the message, user and channel menus, buttons in the chat bar, toasts, plugin windows, and many on-screen plugins such as MessageLogger, PinDMs, BetterFolders, PermissionsViewer, CallTimer, ShowConnections and ViewIcons, besides every network plugin. The [plugin list](/plugins) shows each plugin's status.",
        },
        {
          q: "What does not work yet?",
          a: "PhoeCord's menu entries are separate lines; they are not grouped in one submenu yet. A click on a member-list row opens no profile and no menu: that is Phoenix's own issue (it happens without PhoeCord's plugins too), so click the author of a message or open the DM instead. Newer Canary builds start gate-only until they are supported. Phoenix on Linux is being worked on and is not released yet.",
        },
        {
          q: "Does PhoeCord run in Discord Phoenix on Linux?",
          a: "Not yet. It is being worked on: PhoeCord already finds and installs the Linux Phoenix and starts it through a **Discord Phoenix (PhoeCord)** entry, but nothing of PhoeCord shows on screen there yet. Until it is released, Linux gets the network plugins.",
        },
        {
          q: "How do I turn plugins on and off?",
          a: "On Phoenix: in Discord's own settings, PhoeCord's section at the end of the sidebar, page **Plugins**. Anywhere: in the PhoeCord window's Settings, or with `phoecord enable <id>`, `phoecord disable <id>` and `phoecord toggle <id>`. Only `no_track` is on by default; everything else is off until you turn it on. `phoecord plugins` lists them.",
        },
        {
          q: "What do the `/phoecord` commands do?",
          a: "Many plugins with a data side answer in chat through a `/phoecord ...` command (for example `/phoecord members`, `/phoecord serverinfo`, `/phoecord tags`, `/phoecord rpc`). The answer is a local message that only you see.",
        },
        {
          q: "Where are my settings?",
          a: "In `config.toml` in PhoeCord's data folder, plus the Settings in the PhoeCord window and, on Phoenix, PhoeCord's section in Discord's settings (PhoeCord, Plugins, Themes, Backup & Restore). `phoecord paths` prints where the config, the CA and the logs are.",
        },
        {
          q: "Can I move my Vencord settings over?",
          a: "Yes. Plugin names match Vencord's, so the \"Import from Vencord\" button on the installer's Plugins tab (or `phoecord import-vencord`) switches on your plugins and copies their settings. Vencord themes convert with `phoecord theme import <theme.css>`; it also lists what does not carry over.",
        },
        {
          q: "Which plugins are available?",
          a: "Every Vencord plugin that makes sense on a native client, plus extra ones, mapped one by one with its status. See the [plugin list](/plugins) (searchable, always built from the repository).",
        },
        {
          q: "Why is a plugin marked Planned or Partial?",
          a: "The network side of many plugins is done; their on-screen parts arrive on Phoenix one by one, and the rest come before 1.0 or in 1.x. \"Ready\" works today, \"Partial\" works in part (the plugin's page says what is missing), \"Planned\" is not built yet.",
        },
        {
          q: "Can I use it with a VPN, zapret or behind a proxy?",
          a: "Yes, with one setting. PhoeCord's proxy connects to Discord itself, outside your VPN app's per-app rules. Set `upstream = \"socks5://127.0.0.1:1080\"` (or `http://host:port`) in `config.toml` to send its connections through the same tunnel, then check with `phoecord selftest`. Credentials in the upstream address are not supported. The update check does not use `upstream`.",
        },
        {
          q: "Does it work together with other mods?",
          a: "On Phoenix it can load another mod's DLL next to its own loader: `phoecord launch --channel phoenix --also-inject <DLL>` (repeatable) or `[phoenix] also_inject` in `config.toml`.",
        },
        {
          q: "Discord updated Phoenix and PhoeCord is gone. What now?",
          a: "Close Discord fully (also from the tray) and start it with the **Discord Phoenix (PhoeCord)** shortcut: it always starts the newest Phoenix with PhoeCord. If that build is not supported yet, Discord opens gate-only, without plugins, until the next PhoeCord update.",
        },
        {
          q: "How do I get the newest Phoenix?",
          a: "The early-access Phoenix is updated by Discord itself, and the shortcut starts the new one. A Phoenix PhoeCord installed follows its release by itself: each start looks for a newer build, downloads it in the background (checked against Discord's SHA-256) and uses it next time, once it passes PhoeCord's check; until then you stay on the previous one. In the app, tab **Install**, card **Discord build**, choose **Stable** or **Canary** and press **Update to …**; from a terminal, `phoecord launch --channel phoenix --release canary --build latest`.",
        },
        {
          q: "What is gate-only?",
          a: "Phoenix started without plugins, without the proxy and without PhoeCord's hooks (on a Phoenix PhoeCord installed, only its access-screen bypass stays). PhoeCord does it by itself on a Discord build it cannot find its hooks on (for example a newer Canary), so a new build still opens. The app's Settings has **Gate-only start** (Automatic, Always, Never); `phoecord launch` takes `--gate-only` and `--full`.",
        },
        {
          q: "Why is a plugin or a section gone?",
          a: "Some were removed because Phoenix does the job itself or they no longer did anything: the QuickDelete plugin in 0.10.3 (deleting your own message by click is MessageClickActions' job), and from the next release BetterActivities' \"Activities\" section in profiles (Phoenix's profile card shows the activity) and MutualGroupDMs' section in the profile popout (Phoenix's full profile has its own \"Mutual Groups\" tab). Settings left for them in `config.toml` are ignored.",
        },
        {
          q: "Where are Experiments and Sessions?",
          a: "They are pages in PhoeCord's section of Discord's own settings, listed while the Experiments or BetterSessions plugin is on.",
        },
        {
          q: "How do I hide a plugin's chat bar button?",
          a: "In Discord's settings open PhoeCord's **Plugins** page and press **Manage plugin UI elements**: each button a plugin puts over the chat box has a switch there.",
        },
        {
          q: "What languages does it speak?",
          a: "The installer, the window and plugin settings come in English and Russian, and so does this site.",
        },
      ],
    },
    {
      id: "problems",
      title: "Something is broken",
      items: [
        {
          q: "Discord says \"connecting\" forever.",
          a: "Is the proxy running (`phoecord run`)? Is the port free (`listen` in `config.toml`)? If the message is \"address used by another program\", something else holds the port: change `listen`. Start Discord with `phoecord launch` rather than directly.",
        },
        {
          q: "Certificate or TLS errors in the client.",
          a: "The local CA is not trusted. Run `phoecord trust` and restart Discord. On Linux the NSS `certutil` tool must be installed; Flatpak and Snap have their own NSS databases. If Discord restarts in a loop or never finishes \"Starting\", this is the usual cause.",
        },
        {
          q: "It works in the browser but not in the app.",
          a: "The app was started without the proxy. Quit Discord completely and start it through PhoeCord (`phoecord launch` or the shortcut).",
        },
        {
          q: "A plugin does nothing.",
          a: "Gateway plugins start when Discord reconnects: restart Phoenix with Ctrl+R (PhoeCord restarts it with itself) or with \"Restart now\" in PhoeCord's settings. Look for `config not reloaded` in the log: it means the TOML has an error. Check that the plugin is on in `phoecord plugins`.",
        },
        {
          q: "Plugins broke after a Discord update.",
          a: "Start Discord with the **Discord Phoenix (PhoeCord)** shortcut first. If Discord opens without plugins, the new build is not supported yet and started gate-only: it is expected, and a PhoeCord update brings support. Network plugins rarely break; `phoecord selftest` checks REST and Gateway against the real Discord with no login.",
        },
        {
          q: "Phoenix shows \"This app isn't available for your account\".",
          a: "Phoenix was started without PhoeCord. Close it and start it from the PhoeCord window or the **Discord Phoenix (PhoeCord)** shortcut (Discord's own shortcut starts Phoenix without PhoeCord).",
        },
        {
          q: "The client crashes on start with the loader installed.",
          a: "Start it once with `phoecord launch --channel phoenix --gate-only` and file a bug with the client version and `loader.log`: a hook is wrong for that build.",
        },
        {
          q: "An update was refused.",
          a: "Nothing was installed, and that is by design: the download did not match `SHA256SUMS`, or `SHA256SUMS` was not signed with the owner's key for that version. Run `phoecord upgrade` again; if it keeps failing, report it privately, with the release and file name.",
        },
        {
          q: "Where do I find the logs?",
          a: "`phoecord log` shows the recent log; `phoecord paths` shows where the files are. For more detail run with `PHOECORD_LOG=phoecord=debug phoecord run`. On Windows the loader writes `%LOCALAPPDATA%\\PhoeCord\\loader.log`, and `launch.log` sits in the data folder. Never post logs that contain private data without checking them first.",
        },
        {
          q: "How do I report a bug?",
          a: "Open an [issue](" + REPO + "/issues) or ask in [Discord](" + DC + "). Say when it started (UTC), your Discord client and version, your PhoeCord version, what you see and what the log says.",
        },
      ],
    },
    {
      id: "plugins",
      title: "Writing plugins",
      items: [
        {
          q: "Can I write my own plugin?",
          a: "Yes. Third-party plugins are WASM components, written in Rust or TypeScript (any language that can produce a component works). You do not rebuild PhoeCord: drop the package in `plugins/<id>/` or run `phoecord install`. See the [wiki](/wiki#plugin-dev) and the [plugin guide](" + REPO + "/tree/main/docs/plugins).",
        },
        {
          q: "Is the Plugin API stable?",
          a: "Plugin API v1 is frozen: a plugin built today keeps loading in every later 1.x PhoeCord. Additions are made without breaking existing plugins.",
        },
        {
          q: "Are third-party plugins safe?",
          a: "WASM plugins run in a sandbox with no files, network or process access, only through the host API and only with the `rights` their `plugin.toml` lists (none by default). You see what a plugin asks for and approve it before installing. Each event has a time limit and a 32 MiB memory limit. Native plugins have full rights: install them only from sources you trust.",
        },
        {
          q: "How do I port a Vencord plugin?",
          a: "Port it as a built-in Rust plugin, adapting the code with attribution (both projects are GPL-3.0-or-later). The step-by-step guide is [PORTING_PLUGINS.md](" + REPO + "/blob/main/docs/PORTING_PLUGINS.md).",
        },
        {
          q: "How do I contribute?",
          a: "Fork, branch, open a pull request: see [CONTRIBUTING.md](" + REPO + "/blob/main/CONTRIBUTING.md). Plugins, tests, fixtures, docs and research are open to everyone. Every pull request is reviewed and merged by Nanda.",
        },
        {
          q: "How do I get my plugin into the catalog?",
          a: "Package it, fill in `plugin.toml`, and follow the publishing guide in the repository (`docs/plugins/publishing.md`, `catalog/README.md`). The catalog review checks the rights you ask for: ask for the least.",
        },
      ],
    },
  ],
  ru: [
    {
      id: "basics",
      title: "Основы",
      items: [
        {
          q: "Что такое PhoeCord?",
          a: "PhoeCord: бесплатный мод с открытым кодом для нативного клиента Discord (Project Phoenix, написан на Rust и GPUI). Он работает и с нынешним Discord. Добавляет плагины и темы, так же как Vencord для Electron-клиента. Лицензия: GPL-3.0-or-later.",
        },
        {
          q: "Что такое Discord Phoenix?",
          a: "Phoenix: новый нативный клиент Discord для компьютера: скомпилированная программа на Rust вместо приложения на JavaScript. Поэтому Vencord не может его патчить, и поэтому PhoeCord работает иначе.",
        },
        {
          q: "Чем PhoeCord отличается от Vencord?",
          a: "Vencord патчит JavaScript внутри Electron. В Phoenix JavaScript нет, поэтому PhoeCord работает в два слоя: локальный **сетевой** слой, который переписывает REST- и Gateway-трафик Discord, и небольшой **UI-слой** внутри процесса (загрузчик) для тем, вкладки настроек и элементов на экране. Названия плагинов совпадают с Vencord, поэтому настройки переносятся один в один.",
        },
        {
          q: "Работает ли он с моим нынешним Discord (Electron)?",
          a: "Частично. Сетевой слой работает с обычным Discord (Stable, PTB, Canary) и покрывает 60+ плагинов. Всё, что PhoeCord рисует на экране (свои страницы настроек, темы, пункты меню, кнопки, окна), требует Discord Phoenix на Windows; в Electron-клиенте PhoeCord остаётся только сетевым.",
        },
        {
          q: "Это бесплатно?",
          a: "Да, полностью. Без рекламы, аккаунтов и подписок. Код под GPL-3.0-or-later; SDK плагинов и контракт плагинов (`wit/`) под MIT.",
        },
        {
          q: "Кто это делает?",
          a: "PhoeCord делает Cheterin Group во главе с Nanda, а также участники на GitHub. См. страницу [Авторы](/ru/credits).",
        },
        {
          q: "Это официальный проект? Связан ли он с Discord или Vencord?",
          a: "Нет. PhoeCord неофициальный и не связан с Discord Inc., Vencord и Zed Industries, не одобрен и не поддерживается ими.",
        },
      ],
    },
    {
      id: "safety",
      title: "Безопасность и правила",
      items: [
        {
          q: "Могут ли меня забанить?",
          a: "Модификация клиента Discord нарушает Условия использования Discord, как Vencord и любой другой мод. Discord может ограничить, заблокировать или забанить аккаунт, который использует мод. Ставя PhoeCord, вы принимаете этот риск; команда не может вернуть забаненный аккаунт. Плагины, которые делают много действий сразу (массовое удаление, рассылка, вступление), повышают риск.",
        },
        {
          q: "PhoeCord собирает мои данные? Есть ли телеметрия?",
          a: "Нет телеметрии, нет аналитики, нет аккаунтов. Ничего не отправляется ни разработчикам, ни кому-либо ещё. Единственное сетевое обращение, которое PhoeCord делает сам: ежедневная проверка обновлений (см. ниже), и её можно отключить.",
        },
        {
          q: "Зачем он ставит сертификат?",
          a: "Чтобы читать API- и Gateway-трафик Discord на вашем компьютере, PhoeCord запускает локальный прокси и показывает клиенту сертификат от собственного локального центра сертификации (CA). Этот CA создаётся на вашей машине при первом запуске, никуда не уходит, уникален для вашей установки и ограничен ограничением имён X.509 доменами `discord.com`, `discordapp.com`, `discord.gg` и их поддоменами. Он не может подменить ваш банк или любой другой сайт. Убрать его можно в любой момент: `phoecord untrust`.",
        },
        {
          q: "Может ли PhoeCord прочитать мой пароль или токен?",
          a: "Пароль он не спрашивает никогда. Чтобы плагины могли вызывать API Discord так же, как клиент, прокси хранит заголовок `Authorization` последнего запроса вашего клиента только в памяти: не на диске, не в логах и не отдаёт плагинам (плагины получают лишь ответ). Он сбрасывается через 30 минут без трафика клиента или когда Discord отвечает 401.",
        },
        {
          q: "Мой трафик расшифровывается?",
          a: "Только API- и Gateway-трафик Discord, на вашем компьютере, локальным прокси. Всё остальное (CDN, медиа, голос, другие сайты) идёт через обычный туннель, который PhoeCord не расшифровывает. Прокси принимает соединения только с `127.0.0.1`.",
        },
        {
          q: "Как убедиться, что файл настоящий?",
          a: "У каждого релиза есть файл `SHA256SUMS`, и он подписан офлайн-ключом minisign владельца. Сверьте хэш файла с ним и проверьте подпись командой `minisign -Vm SHA256SUMS -p update-key.pub` (публичный ключ: `crates/phoecord-installer/update-key.pub` в репозитории). Скачивайте только с [phoecord.dev](/ru/download) или из [релизов GitHub](" + REPO + "/releases).",
        },
        {
          q: "Нашёл уязвимость или утечку. Что делать?",
          a: "Сообщите приватно, никогда не в публичном issue: напишите в личку `nandak070` в Discord, как описано в [SECURITY.md](" + REPO + "/blob/main/SECURITY.md).",
        },
      ],
    },
    {
      id: "install",
      title: "Установка и обновление",
      items: [
        {
          q: "Какие системы поддерживаются?",
          a: "Windows 10 и 11 (x64), macOS 13 Ventura и новее (только Apple Silicon; на Intel Mac с 0.10.1 сборка из исходников) и Linux x86_64 (`.deb` для Debian, Ubuntu, Mint; `.rpm` для Fedora, openSUSE). Для других дистрибутивов Linux есть архив с консольной утилитой. Экранная часть PhoeCord в Discord Phoenix пока работает только на Windows; на macOS и Linux работают сетевые плагины.",
        },
        {
          q: "Какой файл скачать?",
          a: "Windows: `PhoeCord_<версия>_x64-setup.exe`. Mac с Apple Silicon (M1 и новее): `..._aarch64.dmg`. Intel Mac: установщика с 0.10.1 нет, [соберите из исходников](/ru/wiki#build). Debian, Ubuntu, Mint: `..._amd64.deb`. Fedora, openSUSE: `..._x86_64.rpm`. Архивы `phoecord-*` содержат только консольную утилиту. Страница [Скачать](/ru/download) сама ведёт на нужный файл.",
        },
        {
          q: "Windows пишет «Система Windows защитила ваш компьютер». Это нормально?",
          a: "Да. У релизов нет сертификата издателя, поэтому SmartScreen предупреждает. Нажмите **Подробнее**, затем **Выполнить в любом случае**. Сначала сверьте файл с `SHA256SUMS`: `Get-FileHash .\\<файл> -Algorithm SHA256`.",
        },
        {
          q: "macOS блокирует приложение или пишет «повреждено».",
          a: "Приложение подписано только ad-hoc. Нажмите на нём правой кнопкой, выберите **Открыть**, затем ещё раз **Открыть**. Если не помогло: «Системные настройки», «Конфиденциальность и безопасность», **Всё равно открыть**. В крайнем случае выполните в Терминале `xattr -dr com.apple.quarantine /Applications/PhoeCord.app`.",
        },
        {
          q: "Антивирус ругается на `version.dll`.",
          a: "`version.dll` (в папке `loader` PhoeCord) это загрузчик PhoeCord, часть, которая работает внутри Discord Phoenix. Если хэш файла совпадает с `SHA256SUMS`, это ложное срабатывание: сообщите нам релиз и название детекта в [Discord](" + DC + "), чтобы файл отправили вендору. Если хэш не совпадает, не запускайте файл и сообщите приватно.",
        },
        {
          q: "Он обновляется сам?",
          a: "Да. Раз в сутки установленный PhoeCord проверяет на GitHub новый опубликованный релиз, скачивает установщик, сверяет его с `SHA256SUMS` и подписью владельца и ставит при следующем запуске Discord через ярлык PhoeCord, если другой Discord не открыт (Discord откроется уже на новой версии), или при запуске окна PhoeCord или его фонового прокси; фоновый прокси ещё и проверяет каждые 6 часов и ставит обновление, когда Discord закрыт. В середине сессии он никогда не обновляется, а после обновления Discord показывает короткое уведомление со ссылкой на список изменений. Консольные архивы и сборки из исходников автоматически не обновляются.",
        },
        {
          q: "Как отключить автообновление?",
          a: "Выключите «Устанавливать обновления автоматически» в настройках окна или добавьте `[update] auto = false` в `config.toml`. `phoecord upgrade` по-прежнему проверяет по вашей просьбе.",
        },
        {
          q: "Как обновить вручную?",
          a: "Поставьте новый файл поверх старого: запустите новый установщик (он сохранит настройки), перетащите новое приложение в «Программы» или установите новый `.deb`/`.rpm`. Настройки, CA и плагины лежат в папке данных и остаются.",
        },
        {
          q: "Как удалить?",
          a: "Windows: «Параметры», «Установленные приложения», удалить PhoeCord. macOS и Linux: сначала нажмите **Удалить** в окне PhoeCord (или выполните `phoecord uninstall`), затем перенесите приложение в Корзину или выполните `sudo apt remove phoecord` / `sudo dnf remove phoecord`. Удаляются сертификат, автозапуск, ярлыки и файлы, которые добавил PhoeCord. Ваш `config.toml` и пакеты плагинов остаются, пока вы их не удалите.",
        },
      ],
    },
    {
      id: "using",
      title: "Использование",
      items: [
        {
          q: "Как получить Discord Phoenix?",
          a: "Если Discord предлагает вам ранний доступ: откройте Discord, затем **Настройки → Phoenix → Switch to Phoenix**. Discord перезапустится в Phoenix. Дальше запускайте его ярлыком **Discord Phoenix (PhoeCord)** (меню «Пуск» или рабочий стол): PhoeCord загружается, только когда сам запускает Phoenix, а собственный ярлык Discord запускает Phoenix без него. Вернуться можно там же; это действует только на этом ПК. Нет страницы **Phoenix** в настройках? Откройте приложение PhoeCord, вкладку **Установка**, и нажмите **Установить Discord Phoenix** (Stable или выберите Canary). Оно скачает пакет самого Discord, сверит SHA-256, установит его и добавит ярлыки, которые открывают его через PhoeCord. Из терминала: `phoecord phoenix install`.",
        },
        {
          q: "Какие сборки Discord Phoenix поддерживаются?",
          a: "**Stable 2.0.101321** (по умолчанию), в том числе Phoenix раннего доступа от Discord, если открывать его ярлыком **Discord Phoenix (PhoeCord)**, и **Canary 2.0.101329**. Более новые сборки Canary запускаются только с обходом (gate-only): Discord открывается, но без плагинов, пока их не поддержит обновление PhoeCord. Сборки Development не поддерживаются.",
        },
        {
          q: "Как запустить Discord с PhoeCord?",
          a: "Ярлыком **Discord Phoenix (PhoeCord)** (PhoeCord создаст его заново, если он пропал) или кнопкой **Открыть Discord** в окне PhoeCord. Из терминала: `phoecord launch --channel phoenix` (`--release stable|canary`, по умолчанию Stable; `--build latest` сначала скачает новейшую сборку). Обычный Discord запускается командой `phoecord launch --channel stable` (также `ptb`, `canary`). Если установлено несколько клиентов и `--channel` не указан, `launch` покажет список и остановится, а не будет угадывать.",
        },
        {
          q: "Что работает в Phoenix?",
          a: "Свой раздел PhoeCord в настройках Discord (**Plugins** с фильтрами как в Vencord, **Themes**, **Backup & Restore**, **Experiments** и **Sessions**), темы, пункты PhoeCord со своими иконками в меню сообщения, пользователя и канала, кнопки в поле ввода, уведомления, окна плагинов и много экранных плагинов: MessageLogger, PinDMs, BetterFolders, PermissionsViewer, CallTimer, ShowConnections, ViewIcons и другие. Плюс все сетевые плагины. Статус каждого плагина есть в [списке плагинов](/ru/plugins).",
        },
        {
          q: "Что пока не работает?",
          a: "Пункты PhoeCord в меню идут отдельными строками, в одно подменю они пока не собраны. Клик по участнику в списке участников не открывает ни профиль, ни меню: это ошибка самого Phoenix (бывает и без плагинов PhoeCord), так что кликайте по автору сообщения или откройте ЛС. Более новые сборки Canary запускаются только с обходом, пока их не поддержат. Phoenix на Linux в работе и ещё не вышел.",
        },
        {
          q: "Работает ли PhoeCord в Discord Phoenix на Linux?",
          a: "Пока нет. Работа идёт: PhoeCord уже находит и ставит Phoenix для Linux и запускает его через ярлык **Discord Phoenix (PhoeCord)**, но на экране от PhoeCord там пока ничего нет. До релиза на Linux работают сетевые плагины.",
        },
        {
          q: "Как включать и выключать плагины?",
          a: "В Phoenix: в настройках самого Discord, раздел PhoeCord в конце боковой панели, страница **Plugins**. Везде: в настройках окна PhoeCord или командами `phoecord enable <id>`, `phoecord disable <id>`, `phoecord toggle <id>`. По умолчанию включён только `no_track`, остальное выключено, пока вы не включите. Список: `phoecord plugins`.",
        },
        {
          q: "Что делают команды `/phoecord`?",
          a: "Многие плагины с «данными» отвечают в чате командой `/phoecord ...` (например, `/phoecord members`, `/phoecord serverinfo`, `/phoecord tags`, `/phoecord rpc`). Ответ приходит локальным сообщением, которое видите только вы.",
        },
        {
          q: "Где мои настройки?",
          a: "В `config.toml` в папке данных PhoeCord, в настройках окна PhoeCord и, в Phoenix, в разделе PhoeCord в настройках Discord (PhoeCord, Plugins, Themes, Backup & Restore). `phoecord paths` покажет, где лежат конфиг, CA и логи.",
        },
        {
          q: "Можно перенести настройки Vencord?",
          a: "Да. Названия плагинов совпадают с Vencord, поэтому кнопка «Импорт из Vencord» на вкладке «Плагины» установщика (или `phoecord import-vencord`) включает ваши плагины и переносит их настройки. Темы Vencord конвертируются командой `phoecord theme import <theme.css>`; она же перечислит, что не перенеслось.",
        },
        {
          q: "Какие плагины есть?",
          a: "Каждый плагин Vencord, который имеет смысл в нативном клиенте, и дополнительные: сопоставлены по одному, со статусом. Смотрите [список плагинов](/ru/plugins) (с поиском, всегда собирается из репозитория).",
        },
        {
          q: "Почему плагин помечен «В планах» или «Частично»?",
          a: "Сетевая часть многих плагинов готова, а экранные части приходят в Phoenix по одной; остальные будут до 1.0 или в 1.x. «Готов» работает уже сегодня, «Частично» работает не целиком (на странице плагина сказано, чего не хватает), «В планах» ещё не сделан.",
        },
        {
          q: "Работает ли с VPN, zapret или за прокси?",
          a: "Да, с одной настройкой. Прокси PhoeCord сам подключается к Discord, мимо правил вашего VPN-приложения для отдельных программ. Укажите `upstream = \"socks5://127.0.0.1:1080\"` (или `http://host:port`) в `config.toml`, чтобы его соединения шли через тот же туннель, и проверьте `phoecord selftest`. Логин и пароль в адресе upstream не поддерживаются. Проверка обновлений `upstream` не использует.",
        },
        {
          q: "Работает ли вместе с другими модами?",
          a: "В Phoenix он может загрузить DLL другого мода рядом со своим загрузчиком: `phoecord launch --channel phoenix --also-inject <DLL>` (можно повторять) или `[phoenix] also_inject` в `config.toml`.",
        },
        {
          q: "Discord обновил Phoenix, и PhoeCord пропал. Что делать?",
          a: "Полностью закройте Discord (и в трее тоже) и запустите его ярлыком **Discord Phoenix (PhoeCord)**: он всегда запускает новейший Phoenix с PhoeCord. Если эта сборка ещё не поддерживается, Discord откроется только с обходом, без плагинов, до следующего обновления PhoeCord.",
        },
        {
          q: "Как получить новейший Phoenix?",
          a: "Phoenix раннего доступа обновляет сам Discord, а ярлык запускает уже новый. Phoenix, который поставил PhoeCord, сам следит за своим релизом: при каждом запуске ищет сборку новее, скачивает её в фоне (сверяя с SHA-256 от Discord) и берёт в следующий раз, когда она пройдёт проверку PhoeCord; до этого остаётся предыдущая. В приложении на вкладке **Установка**, в карточке **Сборка Discord**, выберите **Stable** или **Canary** и нажмите **Обновить до …**; из терминала: `phoecord launch --channel phoenix --release canary --build latest`.",
        },
        {
          q: "Что такое запуск только с обходом (gate-only)?",
          a: "Phoenix запускается без плагинов, без прокси и без хуков PhoeCord (в Phoenix, который поставил PhoeCord, остаётся только обход экрана доступа). PhoeCord делает это сам на сборке Discord, где не находит свои хуки (например, на более новом Canary), поэтому новая сборка всё равно открывается. В настройках приложения есть **Запуск только с обходом** (Автоматически, Всегда, Никогда); у `phoecord launch` есть `--gate-only` и `--full`.",
        },
        {
          q: "Куда пропал плагин или раздел?",
          a: "Некоторые убраны, потому что Phoenix делает это сам или они больше ничего не делали: плагин QuickDelete в 0.10.3 (удалять своё сообщение кликом умеет MessageClickActions), а со следующего релиза раздел «Activities» плагина BetterActivities в профиле (карточка профиля Phoenix сама показывает активность) и раздел MutualGroupDMs во всплывающем профиле (в полном профиле Phoenix есть своя вкладка «Mutual Groups»). Оставшиеся для них настройки в `config.toml` игнорируются.",
        },
        {
          q: "Где Эксперименты и Сеансы?",
          a: "Это страницы в разделе PhoeCord в настройках самого Discord; они есть, пока включён плагин Experiments или BetterSessions.",
        },
        {
          q: "Как скрыть кнопку плагина над полем ввода?",
          a: "В настройках Discord откройте страницу **Plugins** раздела PhoeCord и нажмите **Элементы интерфейса плагинов**: у каждой кнопки, которую плагины добавляют над полем ввода, там есть переключатель.",
        },
        {
          q: "На каких языках он работает?",
          a: "Установщик, окно и настройки плагинов есть на английском и русском. Этот сайт тоже.",
        },
      ],
    },
    {
      id: "problems",
      title: "Что-то сломалось",
      items: [
        {
          q: "Discord вечно «подключается».",
          a: "Запущен ли прокси (`phoecord run`)? Свободен ли порт (`listen` в `config.toml`)? Если сообщение «address used by another program», порт занят другой программой: поменяйте `listen`. Запускайте Discord через `phoecord launch`, а не напрямую.",
        },
        {
          q: "Ошибки сертификата или TLS в клиенте.",
          a: "Локальному CA не доверяют. Выполните `phoecord trust` и перезапустите Discord. В Linux должна быть установлена утилита NSS `certutil`; у Flatpak и Snap свои базы NSS. Если Discord перезапускается по кругу или не заканчивает «Starting», обычно причина в этом.",
        },
        {
          q: "В браузере работает, в приложении нет.",
          a: "Приложение запущено без прокси. Полностью закройте Discord и запустите его через PhoeCord (`phoecord launch` или ярлык).",
        },
        {
          q: "Плагин ничего не делает.",
          a: "Плагины Gateway стартуют при переподключении Discord: перезапустите Phoenix по Ctrl+R (PhoeCord перезапускает его вместе с собой) или кнопкой «Перезапустить» в настройках PhoeCord. Поищите в логе `config not reloaded`: значит, в TOML ошибка. Убедитесь, что плагин включён в `phoecord plugins`.",
        },
        {
          q: "Плагины сломались после обновления Discord.",
          a: "Сначала запустите Discord ярлыком **Discord Phoenix (PhoeCord)**. Если Discord открылся без плагинов, новая сборка пока не поддерживается и запущена только с обходом: так и задумано, поддержку принесёт обновление PhoeCord. Сетевые плагины ломаются редко; `phoecord selftest` проверит REST и Gateway на настоящем Discord без входа в аккаунт.",
        },
        {
          q: "Phoenix показывает «This app isn't available for your account».",
          a: "Phoenix запущен без PhoeCord. Закройте его и запустите из окна PhoeCord или ярлыком **Discord Phoenix (PhoeCord)** (собственный ярлык Discord запускает Phoenix без PhoeCord).",
        },
        {
          q: "Клиент падает при запуске с загрузчиком.",
          a: "Запустите его один раз командой `phoecord launch --channel phoenix --gate-only` и сообщите об ошибке, указав версию клиента и приложив `loader.log`: для этой сборки хук неверен.",
        },
        {
          q: "Обновление отклонено.",
          a: "Ничего не установлено, и так задумано: загрузка не совпала с `SHA256SUMS`, либо `SHA256SUMS` не подписан ключом владельца для этой версии. Выполните `phoecord upgrade` ещё раз; если снова отказ, сообщите приватно, указав релиз и имя файла.",
        },
        {
          q: "Где логи?",
          a: "`phoecord log` показывает последние строки лога; `phoecord paths` покажет, где лежат файлы. Подробнее: `PHOECORD_LOG=phoecord=debug phoecord run`. В Windows загрузчик пишет `%LOCALAPPDATA%\\PhoeCord\\loader.log`, а `launch.log` лежит в папке данных. Не публикуйте логи с личными данными, не проверив их.",
        },
        {
          q: "Как сообщить об ошибке?",
          a: "Откройте [issue](" + REPO + "/issues) или спросите в [Discord](" + DC + "). Укажите, когда началось (UTC), ваш клиент Discord и его версию, версию PhoeCord, что видите и что пишет лог.",
        },
      ],
    },
    {
      id: "plugins",
      title: "Свои плагины",
      items: [
        {
          q: "Можно написать свой плагин?",
          a: "Да. Сторонние плагины это WASM-компоненты на Rust или TypeScript (подойдёт любой язык, который собирает компонент). Пересобирать PhoeCord не нужно: положите пакет в `plugins/<id>/` или выполните `phoecord install`. См. [вики](/ru/wiki#plugin-dev) и [руководство](" + REPO + "/tree/main/docs/plugins).",
        },
        {
          q: "Стабилен ли Plugin API?",
          a: "Plugin API v1 заморожен: плагин, собранный сегодня, продолжит загружаться во всех следующих 1.x. Дополнения делаются без поломки существующих плагинов.",
        },
        {
          q: "Безопасны ли сторонние плагины?",
          a: "WASM-плагины работают в песочнице без доступа к файлам, сети и процессу, только через API хоста и только с теми правами (`rights`), что перечислены в `plugin.toml` (по умолчанию никаких). Перед установкой вы видите, что просит плагин, и подтверждаете. У каждого события есть лимит времени и лимит памяти 32 МиБ. Нативные плагины имеют полные права: ставьте их только из источников, которым доверяете.",
        },
        {
          q: "Как портировать плагин Vencord?",
          a: "Портируйте его как встроенный плагин на Rust, адаптируя код с указанием авторства (оба проекта под GPL-3.0-or-later). Пошаговое руководство: [PORTING_PLUGINS.md](" + REPO + "/blob/main/docs/PORTING_PLUGINS.md).",
        },
        {
          q: "Как принять участие в разработке?",
          a: "Форк, ветка, pull request: см. [CONTRIBUTING.md](" + REPO + "/blob/main/CONTRIBUTING.md). Плагины, тесты, фикстуры, документация и исследования открыты для всех. Каждый pull request проверяет и вливает Nanda.",
        },
        {
          q: "Как добавить плагин в каталог?",
          a: "Упакуйте его, заполните `plugin.toml` и следуйте руководству по публикации в репозитории (`docs/plugins/publishing.md`, `catalog/README.md`). При проверке каталога смотрят на запрошенные права: просите минимум.",
        },
      ],
    },
  ],
};
