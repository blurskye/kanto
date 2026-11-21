# Kanto

Kanto is a chat and coding agent. One backend runs on each computer. It keeps
chats, agent runs, provider accounts, tools, projects and memory in one SQLite
database. The terminal app, web app, desktop apps and phone app are frontends
that show that state and send requests to the backend.

## Backend and shared crates

| Folder | Crate | What it does |
| --- | --- | --- |
| `shared/contracts` | `kanto-contracts` | Request, response and event types shared by the backend and every client. |
| `shared/platform` | `kanto-platform` | Paths, private files and installation records used by more than one program. |
| `shared/transport/iroh` | `kanto-iroh-transport` | Framing and streaming over Iroh, for paired machines. |
| `backend/runtime` | `kanto-runtime` | The backend: chats, runs, providers, tools, projects, memory and storage. |
| `backend/api` | `kanto-api` | Entry points over HTTP and Iroh. Checks who is calling. |
| `backend/daemon` | `kanto-daemon` | Starts and stops the installed backend and renders its server-side pages. |

## Frontends

| Folder | Crate | What it does |
| --- | --- | --- |
| `frontends/cli` | `kanto-cli` | The `kanto` command and its terminal UI. |
| `frontends/client` | `kanto-client` | Typed calls to the backend, over the local socket, HTTP, Iroh or in-process. |
| `frontends/shared` | `kanto-frontend-shared` | Logic with no screen or network code: commands, shortcuts, replay and diffs. |
| `frontends/graphical/shared` | `kanto-ui` | Dioxus screens shared by the web, desktop and Android webview apps. |
| `frontends/graphical/web` | `kanto-web` | Web app in Dioxus, with desktop and phone layouts, and its server. |
| `frontends/graphical/desktop` | `kanto-desktop` | Linux desktop app in the system WebView. |
| `frontends/graphical/mobile` | `kanto-mobile` | Android app in the system WebView. Remote client only. |
| `frontends/native/desktop` | `kanto-desktop-native` | Native desktop app built with GPUI. |
| `frontends/native/mobile` | Flutter | Android phone app written in Dart. |
| `frontends/native/mobile_bridge` | `kanto-mobile-bridge` | Rust side of the Flutter app. |

## Build

The dev shell has the toolchain and system libraries:

```bash
nix develop
cargo build --release --locked -p kanto-cli -p kanto-daemon
cargo test --locked -p kanto-cli -p kanto-client
```

Build packages with `-p`, not `--workspace`: some crates need OpenSSL or platform
toolchains (Android, Flutter) that a plain Linux setup may not have.

## Run

- Put `kanto-daemon` beside `kanto`, or set `KANTO_DAEMON_EXE`. `kanto --headless`
  starts the daemon or attaches to a running one.
- Data lives in `KANTO_DATA_DIR`, else `$XDG_DATA_HOME/kanto`, else
  `~/.local/share/kanto`.
- To try things out, point `KANTO_DATA_DIR` at a throwaway folder.

## License

See [LICENSE](LICENSE). Code under `vendor/` keeps its own license, and the
files in `licenses/` cover bundled third-party parts.
