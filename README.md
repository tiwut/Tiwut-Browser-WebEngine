# Tiwut Browser & WebEngine

A lightweight, from-scratch Unix web engine and browser written in Rust (with minimal native OS shims), featuring a modern GTK4/Libadwaita-inspired UI and multi-process OS sandboxing.

## Architecture

- **`tiwut-platform`** (`crates/tiwut-platform`): Unix abstraction layer (POSIX `shm_open`/`mmap` shared memory, `AF_UNIX` `socketpair` + `SCM_RIGHTS` FD passing, `rlimit`, macOS Seatbelt SBPL sandbox, native Cocoa `AppKit` window + CoreText font shaping/rasterization, and documented Linux porting hooks in `src/linux.rs`).
- **`tiwut-gfx`** (`crates/tiwut-gfx`): From-scratch 2D rasterizer (SDF rounded rects, borders, gradients, shadows, clipping), custom SVG path parser & scanline AA rasterizer, freshly authored geometric UI icons, and pure-Rust decoders for DEFLATE/zlib/gzip, PNG, Baseline+Progressive JPEG, GIF, BMP, ICO, and SVG.
- **`tiwut-net`** (`crates/tiwut-net`): From-scratch URL parser/resolver, HTTP/1.1 client over `rustls` TLS 1.2/1.3, SSRF private-IP firewall, tracker blocker, CSP parser, HTTPS-First mode, and third-party cookie partitioning.
- **`tiwut-dom`** (`crates/tiwut-dom`): Arena-based DOM, HTML5 tokenizer/tree builder, and CSS3 parser, selector engine (`:hover`, `:nth-child`, `:not`, `:is`, `:where`, combinators), cascade, custom properties (`var(--x)`), `calc()`, and `@media`.
- **`tiwut-layout`** (`crates/tiwut-layout`): From-scratch layout engine (Block, Inline/Text, Flexbox, CSS Grid, Tables, Positioning/z-index, Form controls) + painter and hit tester.
- **`tiwut-js`** (`crates/tiwut-js`): From-scratch sandboxed JavaScript lexer, parser, bytecode compiler, and stack VM with instruction-fuel DoS protection, closures, JSON, Promises, timers, `fetch`, and live DOM manipulation.
- **`tiwut-ipc`** (`crates/tiwut-ipc`): Typed length-framed binary IPC messages between Browser UI, Network Broker, and Renderer workers.
- **`tiwut-renderer`** (`crates/tiwut-renderer`): Sandboxed per-tab worker binary (`Seatbelt` + `rlimit` on macOS: zero network access, zero filesystem writes, zero subprocess spawn).
- **`tiwut-browser`** (`crates/tiwut-browser`): Main browser binary with a clean, banner-free GTK4/Adwaita-styled UI (Tab bar, default Back/Forward buttons, centered Search/URL bar, and Settings to enable optional buttons such as Home, Reload, Bookmark, History, or custom URL quick buttons).

## Build & Run (macOS Edition)

```bash
cargo build --release
./target/release/tiwut-browser
```

Or run in debug mode:

```bash
cargo build --workspace
./target/debug/tiwut-browser
```

## Shortcuts

- `Cmd+T` / `Cmd+W`: Open / close tab (`Cmd+1..9` to switch tabs)
- `Cmd+L`: Focus search / URL bar
- `Cmd+R`: Reload active tab
- `Cmd+[` / `Cmd+]`: Back / Forward
- `Cmd+,`: Open Settings

## Porting to Linux

All OS-specific logic is isolated in `crates/tiwut-platform`. To target Linux:
1. Implement `crates/tiwut-platform/src/linux.rs` using Wayland/X11/GTK4 for `PlatformWindow`, Fontconfig + FreeType2 for `fonts`, and `seccomp-bpf` + Landlock for `enter_linux_sandbox()`.
2. Update `crates/tiwut-platform/build.rs` to link `wayland-client`/`x11`/`freetype`/`fontconfig` on `target_os = "linux"`.
3. All engine crates (`tiwut-gfx`, `tiwut-net`, `tiwut-dom`, `tiwut-js`, `tiwut-layout`, `tiwut-ipc`, `tiwut-renderer`, `tiwut-browser`) require zero OS-specific changes.
