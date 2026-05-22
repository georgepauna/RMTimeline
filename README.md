# RMTimeline

Slice a finished reMarkable note into presentation reveal stages, **entirely on the tablet**.

You drafted a whole presentation freehand on your reMarkable Paper Pro. You forgot to put each step on its own layer before you started drawing. RMTimeline rebuilds the layer structure after the fact: pick a page, scrub through the strokes in drawing order, mark the cut points, tap Apply. Your notebook now has named stage layers you can reveal one at a time in xochitl's native layer panel while presenting.

The whole tool runs inside xochitl as an [rm-appload](https://github.com/asivery/rm-appload) extension. No PC in the loop while you're using it.

## What you need first

- **reMarkable Paper Pro** (firmware 3.2x or later — tested on 3.27 "snorlax"). The reMarkable 2 may work but is untested.
- **Developer mode** on. Settings → General → Paper Tablet → Software → Advanced → Developer Mode. SSH password is shown under Settings → General → Help → About → Copyrights and Licenses.
- **Vellum** installed. One-time bootstrap:
  ```sh
  wget --no-check-certificate -O bootstrap.sh \
    https://github.com/vellum-dev/vellum-cli/releases/latest/download/bootstrap.sh && \
    echo "922568cb6540f73e77715c44bed1f777f592920d1049fcf4fb00e601cd7f8ede  bootstrap.sh" | \
    sha256sum -c && bash bootstrap.sh
  ```
- **XOVI + appload** installed via Vellum:
  ```sh
  vellum add xovi appload
  /home/root/xovi/rebuild_hashtable
  /home/root/xovi/start
  ```
  See the [XOVI](https://github.com/asivery/xovi) and [rm-appload](https://github.com/asivery/rm-appload) docs for details.

## Install RMTimeline

SSH into the device, then:

```sh
wget -qO- https://github.com/georgepauna/RMTimeline/releases/latest/download/install.sh | sh
```

Open xochitl's **AppLoad** menu in the sidebar. **RMTimeline** appears alongside any other apps you've installed. Tap it to launch.

## Use it

1. Pick a notebook from the grid.
2. Pick a page (thumbnails are xochitl's, so what you see matches the canvas).
3. The detail screen renders the strokes in-app. Drag the scrub slider or tap `−1` / `+1` / `−10` / `+10` to step through them in drawing order.
4. At the visual end of each stage you want, tap **Use scrub @ K** — that appends `K` to the cut indices field.
5. Type stage names in the names field (one more than cuts: e.g. cuts `4,7` needs names `Intro,Demo,Wrap`).
6. Tap **Apply plan**.
7. Close the app, open the notebook in xochitl, go to the page. The layer panel now shows `Intro`, `Demo`, `Wrap`. Only `Intro` is visible by default. Tap the eye icons to reveal each stage in turn while presenting.

The original file is backed up next to the modified one as `<page-uuid>.rm.rmtimeline.bak`. Tap **Restore backup** in the app to undo.

## Build from source

You need Rust (`stable-x86_64-pc-windows-gnu` works fine on Windows, GNU or MSVC on Linux), Python 3 with `pyside6-essentials` for the Qt `rcc` tool, and Zig (used as the aarch64 cross-linker via the wrapper in `tools/zigcc-aarch64-linux-gnu.cmd`).

```sh
# Build the app package — produces apps/rmtimeline/output/{manifest.json, icon.png, resources.rcc, backend/entry}
.\apps\rmtimeline\build.ps1

# Cut a release — produces target/release-artifacts/{rmtimeline-VERSION-aarch64.tar.gz, SHASUMS256.txt}
.\release.ps1 -Version 0.1.0
```

The codebase is split into:
- `crates/rm-blocks` — Rust parser/writer for reMarkable `.rm` v6 files. Block-level preserve-unknowns + deep parsing of `TreeNodeBlock`, `SceneLineItemBlock`, `SceneTreeBlock`, `SceneGroupItemBlock`. Point geometry decoded for both Line v1 (24-byte) and Line v2 (14-byte) formats.
- `crates/rmtimeline-backend` — the backend binary. Speaks the appload Unix-socket protocol, dispatches messages, calls into rm-blocks.
- `crates/appload-client` — vendored from [asivery/rm-appload](https://github.com/asivery/rm-appload). Diff cleanly against upstream.
- `apps/rmtimeline` — the user-facing app: manifest, QML frontend, icon, build script.

`tools/phase0/` has Python validation scripts using [rmscene](https://github.com/ricklupton/rmscene) as a cross-language oracle.

## License

Dual-licensed under [MIT](LICENSE-MIT) and [Apache 2.0](LICENSE-APACHE) — pick whichever fits your project.

## Acknowledgements

This couldn't exist without the reMarkable hacking community:
- [rmscene](https://github.com/ricklupton/rmscene) (Rick Lupton) — the reference Python parser for v6 .rm files. We use it as the ground truth for cross-checking our Rust output.
- [XOVI](https://github.com/asivery/xovi) and [rm-appload](https://github.com/asivery/rm-appload) (asivery) — the extension framework and app runtime that lets us inject this UI into xochitl.
- [Vellum](https://github.com/vellum-dev/vellum) — the package manager that replaced Toltec on rMPP.
- [remarkable.guide](https://remarkable.guide) and [awesome-reMarkable](https://github.com/reHackable/awesome-reMarkable) — the canonical knowledge bases.
