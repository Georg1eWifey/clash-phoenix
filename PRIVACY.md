# How Clash Phoenix handles data

This document describes the desktop client in this repository as of December 26, 2026.
You can run it without a Phoenix account. The client has no built-in analytics or
crash-reporting service. It uses the network for proxying, name resolution, profile
management and the features described below.

## Local files

Open **Settings → Open Conf Dir** to find your own configuration. Release builds use
the folder `io.github.georg1ewifey.clash-phoenix` under the platform data directory.

| Platform | Usual starting directory |
| --- | --- |
| Windows | `%APPDATA%` |
| Linux | `$XDG_DATA_HOME` or `~/.local/share` |
| macOS | `~/Library/Application Support` |

A debug build appends `.dev` to the folder name. A portable archive still uses the
platform data directory. Phoenix does not automatically copy another client's profile.

The folder can contain `config.yaml`, `verge.yaml`, `profiles.yaml`, profile files,
enhancements, generated runtime configuration, converted blocklists, icon and update
caches, local backups,
logs, UI preferences and window geometry. Optional core downloads live in a separate
adjacent directory. Local files can include working subscription links, authentication
details, controller secrets, hostnames, traffic metadata and connection history.
Protect the whole directory, backups and exports as sensitive information.

Traffic history is off by default. If you start recording on the **Usage** tab of
Connections, Phoenix saves how much data each visited site and app used in
`traffic-history.json` in the same folder. It keeps 30 days and sends none of it
anywhere. Stopping keeps the saved history until it expires. **Clear history** deletes
it at once.

The operating system may keep notifications, clipboard history, launch entries,
protocol associations, service settings and network preferences outside that directory.
Close the client normally to let it restore managed settings. Check proxy and DNS
settings before removing the app if it previously stopped unexpectedly.

## Network activity

- **Profiles and traffic.** A subscription import or refresh contacts the configured
  provider. The request can contain a token in the URL and a configured user agent.
  Mihomo uses the active routing rules. Proxy servers and DNS resolvers can observe
  data appropriate to their role. Profiles can contain remote providers, test URLs,
  scripts, DNS settings and routing rules. Review them before use.
- **Home.** When the IP card is visible, the client can resolve the outgoing IP and
  approximate location through an external provider. Supported sources include
  ip.sb, ipapi.co, ipwho.is, ipapi.is, skk.moe and GeoJS. The request goes through
  the configured mixed port. Hiding the card avoids its lookup. Automatic refresh
  can repeat the lookup while Home is active. Traffic and memory charts use local
  core statistics. Configured remote site and group icons may be fetched and cached.
- **Tests.** Delay checks contact the selected test URL. The default is Cloudflare's
  connectivity endpoint. Automatic delay detection and profile health checks can run
  without another click. Website and availability tests contact their listed services.
  The optional node speed test downloads up to 50 MB through the chosen node, from
  Cloudflare unless you set another address. It runs only when you click it.
- **Ad blocking.** Adding a blocklist to a profile downloads it from the address of its
  publisher, and again once a day while a profile uses it. The request goes through the
  configured mixed port, or directly if that fails. Matching happens in the local core,
  so publishers do not learn which sites you visit.
- **Updates.** Release builds ask GitHub for a newer version shortly after launch and
  then daily. They download it in the background, verify its signature and wait for
  you to install it. Turn off **Auto Check Update** in Settings to stop this. If the
  GitHub download fails or stalls, it is retried through update.hwdns.net or
  gh-proxy.org. Builds from source have no update feed unless one is compiled in, and
  link to the release page instead. Optional Mihomo releases come from MetaCubeX.
  Building from source downloads dependencies and runtime resources from their
  respective distributors.
- **Backups.** WebDAV transfers go to the configured server. Scheduled backups can
  upload without further interaction. An archive can include proxy credentials,
  private servers, subscription URLs and scripts. Use a trusted server and protect
  exported files.
- **Local access.** Phoenix uses private IPC to communicate with its core and a
  loopback listener for desktop coordination. Changing LAN access, listeners,
  controller settings or allowed origins affects who can connect. An external
  dashboard is a website in your browser and can interact with that controller.

## Sharing diagnostics

The Graphics panel and diagnostic export can include OS, GPU and driver details.
Review any copied data before sharing. Remove profile links, tokens, passwords,
server names, personal paths and private addresses. Share only the relevant
sanitized excerpt in a [Phoenix issue](https://github.com/luminebitten/clash-phoenix/issues).
If a working subscription URL is disclosed, rotate it with the provider.
