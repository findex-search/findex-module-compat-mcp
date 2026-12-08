<p align="center"><img src="assets/banner.svg" alt="compat-mcp" width="100%"></p>

<p align="center"><a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a> <img src="https://img.shields.io/badge/WebAssembly-654ff0?logo=webassembly&logoColor=white" alt="Language"> <a href="https://github.com/topics/findex-plugin"><img src="https://img.shields.io/badge/topic-findex--plugin-2563eb" alt="findex-plugin"></a> <img src="https://img.shields.io/badge/status-alpha-orange" alt="Status: alpha"> <a href="https://findex-search.github.io"><img src="https://img.shields.io/badge/docs-findex-search.github.io-2563eb" alt="Docs"></a> <img src="https://img.shields.io/badge/AI--assisted-yes-8b5cf6" alt="AI-assisted"></p>

# compat-mcp

findex Module (plugin): a read-only Model Context Protocol endpoint, so AI assistants can search your findex Server.

Part of **[findex](https://github.com/findex-search)**, a self-hosted, multi-device file search: Agents on Windows, Linux and Android report their files to one Server, which you search from a web UI, the CLI, AI assistants (MCP) or the Everything app (works with the Everything app by voidtools).

<details>
<summary><b>Screenshots</b> (demo data)</summary>
<br>

<table>
<tr><td align="center" valign="top"><a href="assets/screenshots/modules.png"><img src="assets/screenshots/modules.png" alt="Modules" width="100%"></a><br><b>Modules</b><br><sub>Admins approve each Module's permissions</sub></td></tr>
</table>

</details>

## Install

1. Download `compat_mcp.wasm` from the [latest release](../../releases/latest) (the
   [server image](https://github.com/findex-search/findex-server) already ships it in
   `/opt/findex/modules`).
2. Copy it to `<data dir>/modules/` and restart the Server.
3. Enable it on the web UI's **Modules** page (admins only) after reviewing the permissions it
   asks for, or with `findex-server module enable compat-mcp`.

## Build

```sh
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2
```

Modules implement [`wit/module.wit`](wit/module.wit) (from
[findex-core](https://github.com/findex-search/findex-core)) and run sandboxed in the Server.
Find more with the [`findex-plugin`](https://github.com/topics/findex-plugin) topic.

## Docs

Architecture, glossary, threat model and operations: **https://findex-search.github.io**

> [!NOTE]
> **AI disclosure.** findex is written largely by AI coding agents (Claude, Codex) under the
> direction and review of a human maintainer. Every change goes through strict lints, tests and
> independent AI audits before release, but read the code and keep backups before you trust it
> with your data.

## License

MIT. See [LICENSE](LICENSE).
