# Security policy

## Supported versions

Only the [latest release](https://github.com/luminebitten/clash-phoenix/releases/latest)
gets security fixes. Update before reporting, in case the problem is already fixed.

## Reporting a vulnerability

Please don't open a public issue, pull request or discussion for a vulnerability.
[Report it privately](https://github.com/luminebitten/clash-phoenix/security/advisories/new)
through GitHub instead. Only you and the maintainer can see the report.

Include:

- the app version, operating system and how you installed it
- what an attacker needs, and what they gain
- steps or a small example that reproduces it

Remove subscription links, tokens, server addresses and other personal data from logs
and profiles first. If a real credential is needed to show the problem, say so and
wait for a reply before sending it.

Clash Phoenix is maintained by one person, so replies can take a while. Please give me
a chance to release a fix before you publish details. I'll credit you in the advisory
unless you'd rather stay anonymous.

## What to report

Examples of problems that belong here:

- a profile, subscription or share link that runs code or changes files it shouldn't
- another program or user gaining elevated rights through the background service
- the updater accepting a package that wasn't signed for this project
- leaked subscription links, controller secrets or other credentials
- access to the local controller from somewhere that shouldn't have it
- a workflow in this repository that exposes secrets or lets someone alter a release

Report problems in the proxy core itself to
[Mihomo](https://github.com/MetaCubeX/mihomo). If you're not sure where a problem
belongs, report it here.

The Windows builds aren't code signed and the macOS builds aren't notarized. Both are
known, so the warnings they cause don't need a report. Ordinary bugs go in
[issues](https://github.com/luminebitten/clash-phoenix/issues).
