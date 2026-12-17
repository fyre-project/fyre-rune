<p align="center">
  <img src="assets/fyre-mark.svg" alt="Fyre Mark" width="72" height="72" />
</p>

<h1 align="center">fyre-rune</h1>

<p align="center">
  <strong>Native GPU-accelerated Fyre UI client powered by Rune</strong><br />
  <code>text/rune+vml</code> · <code>text/rune+vss</code> · <code>text/vss</code> · <code>client-spec v1.2.0</code> · <code>VML 2.1.0</code> · <code>VSS 1.1.0</code>
</p>

---

## Architecture

`fyre-rune` implements the 4-layer Fyre client architecture backed by [Crane](https://github.com/crana-casa/crane) (`crane-mock v0.3.0`), [`fyre-bridge-rs v0.3.0`](https://github.com/fyre-project/fyre-bridge-rs), and [`anomalyco/rune`](https://github.com/anomalyco/rune) (keyed `El` trees, Taffy layout, analytic springs, Windfoil/Parley text, Metal/Vulkan/DX12 GPU rendering):

| Layer | Crate | Purpose |
| :--- | :--- | :--- |
| **Layer 1** | `fyre-bridge` (`v0.3.0`) | Zero-dependency `FYRE_WIRE_V1` binary wire codec, `libcrane_mock.a` C ABI, URL/font sanitization, `GeometrySnapshot`, `DevToolsSecurityGuard` |
| **Layer 2** | `crates/fyre-rune` | Boot-frozen `FyreElementRegistry` (81 concrete Rune elements), `RuneModifierParser` (512-entry LRU + DoS caps + one-way `attr()` across 10 CSS types + lock-free `@supports` probe), iterative stack-safe `El` renderer (`El::virtual_rows`, `TextEdit`, `Shape`/`Path`, `Pixels`, `rune-kit` Markdown), all 14 WAI-ARIA attributes, 4-tier `<head>` lifecycle templates, binary font registration, 4 privacy-safe capabilities (`fyre.clipboard`, `fyre.filePicker`, `fyre.share`, `fyre.haptics`), debug-only `DevToolsServer` |
| **Layer 3** | `crates/fyre-location`<br>`crates/fyre-motion`<br>`crates/fyre-notifications` | Strictly opt-in, privacy-isolated capabilities (`fyre.geolocation`, `fyre.motion`, `fyre.notifications` backed by `rune-notify`). Never linked by Layer 2, showcase, or starter binaries |
| **Layer 4** | `crates/fyre-showcase-kit`<br>`crates/fyre-showcase-app` | 16-route canonical VML 2.1.0 + VSS 1.1.0 desktop showcase (`fyre-rune`) with WCAG AA Light & Dark themes, native macOS menus, 3-tab monospace syntax-highlighted Source Inspector (`VML` / `rune.vss` / `tokens.vss`), live `fyre.clipboard` Copy, headless checks, benchmarks, and offscreen GPU `--snap` |

## Quick Start

```bash
# Run the interactive 16-route native GPU showcase
./scripts/run-showcase.sh run

# Start on a specific route with Light theme and Source Inspector open
./scripts/run-showcase.sh run --route /vss --theme light --inspector

# Run the minimal Layer-2-only starter example
cargo run -p fyre-rune --example fyre_starter

# Render an offscreen 1280x800 HiDPI GPU PNG snapshot
cargo run -p fyre-showcase-app -- --route /vss --theme dark --inspector --snap /tmp/fyre-rune.png
```

## Verification & Conformance Gates

```bash
# Strict Clippy (0 warnings)
cargo clippy --workspace --all-targets -- -D warnings

# Full Debug & Release test suites (including Category 11 headless multi-frame Runtime tests)
cargo test --workspace
cargo test --workspace --release

# Fyre Technology Compatibility Kit (fyre-tck) conformance adapter
./scripts/run-tck-adapter.sh

# Release build, perf budgets, 16-route sweep, privacy isolation (cargo tree + otool -L),
# and Release DevTools symbol strip (nm) audit
./scripts/benchmark.sh
```

## Weekly Upstream Rune Pin Updates

`anomalyco/rune` is pre-1.0 and pinned to an exact Git revision in `Cargo.toml`. To bump to the latest upstream `dev` revision (automatically checking `rust-toolchain.toml`, refreshing `Cargo.lock`, and re-running Clippy, tests, and `fyre-tck`):

```bash
# Preview the latest upstream rev without modifying files
./scripts/update-rune-pin.sh --dry-run

# Bump to latest upstream dev HEAD and verify all gates
./scripts/update-rune-pin.sh

# Or pin a specific 40-character commit SHA
./scripts/update-rune-pin.sh --rev <40-char-sha>
```

## License

MIT — Copyright (c) 2026 Brian Cardarella. See [LICENSE](LICENSE).
