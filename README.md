# Bigma — save your Figma life

Bigma archives your whole Figma account to a folder on your computer, so you can stop paying for Figma without losing years of work.

**Connect Figma → choose a folder → Archive Everything → done.**

The result is an ordinary folder you own. It holds the complete design data, a picture of every screen, the original images, comments and version history. It also contains an `index.html` you can double-click years from now to browse and search everything, with no Figma, no Bigma, no server and no internet.

Nothing leaves your computer except requests to Figma's own API: no accounts, no cloud, no analytics, no telemetry.

---

## Install

1. Open `Bigma.dmg` and drag **Bigma** into **Applications**. You can also use `Bigma.app` directly.
2. Open Bigma. The app isn't notarized, so if macOS objects, right-click Bigma and choose **Open** once.

## Use it

1. **Connect Figma.** Bigma uses a *personal access token*, a read-only key you create in Figma. Bigma shows each step and opens the right settings page for you:
   - Figma → account menu → **Settings → Security → Personal access tokens → Generate new token**.
   - Choose the longest expiry. Figma allows at most 90 days, and Bigma asks for a new token when it expires.
   - Allow **read-only** access to: File content, File metadata, File versions, Comments, Folders, Current user.
   - The token is stored only in the macOS Keychain (or Windows Credential Manager). It is never written to a file.
2. **Add teams.** Figma's API can't list the teams you belong to, so paste each team's link once.
   - Team links omit Drafts. Open a draft in Figma, click its **Drafts** breadcrumb, and paste the resulting folder URL to include that Drafts space. Individual file links also work.
   - Paste as many links as you like at once. Bigma checks team and folder links as you paste; a batch of file links is checked during the scan.
3. **Choose a folder.** The default is `~/Documents/Figma Archive`.
4. **Archive Everything.** Bigma scans everything reachable, gives an honest time estimate, and archives it all.
   - Pause any time, or just quit. Bigma picks up exactly where it stopped, even after a crash or a sleep.
5. **Done.** Bigma verifies every saved file against its checksum. Only then does it say your work is safe.
   - The completion screen has a **Before you cancel Figma** checklist.
   - Anything that couldn't be saved is listed with the reason and a Retry button.

A month later, open Bigma and choose **Update Archive**. It re-scans and downloads only new or changed files, new comments and changed metadata. Renamed or moved files follow their new names. Files deleted in Figma stay in your archive, marked *removed from Figma*.

## What's preserved

| For every file | Where |
|---|---|
| Complete design data, exactly as Figma's API returns it: all layers, text, styles, components, vector paths, shared plugin data | `document.json` (very large files: `document-pages/`) |
| A PNG of every screen (top-level frames, big components, section contents, slides), crisp 2× where sensible | `pages/<Page>/frames/…` |
| A preview of each whole page, laid out like the canvas, plus a PDF of all its screens with bookmarks | `pages/<Page>/preview.png`, `overview.pdf` |
| Components, icons and vector art as SVG, in folders following their names (`Icons/Arrow/Left.svg`) | `assets/svg/` |
| Original images placed in the design, in their original format | `assets/images/` |
| Full version history (every version, named ones highlighted); optional Deep Archive of named versions' full data | `versions/` |
| Comments with replies, reactions and resolved state, as JSON and a printable page | `comments/` |
| Branches: their design data and a preview | `branches/` |
| Metadata: file key, original URL, team, folder path, creator, timestamps, editor type, version, sharing, archive date | `metadata.json` |
| Checksums of every file, verifiable without Bigma: `shasum -a 256 -c checksums.sha256` | `checksums.sha256` |

The archive root also holds:
- `index.html`: the visual browser, with search, filters, pages, a canvas view, a lightbox, comments and versions.
- `manifest.json`: machine-readable. It lists every file with its Figma IDs, status, version, failed exports and local path.
- `README.txt`

### What Figma's API can't provide (and what Bigma does instead)

- **Native `.fig` / `.jam` / `.deck` / `.site` / `.make` / `.buzz` files.** No official API downloads them, and Bigma doesn't fake it.
  - Each file is marked *Native Figma file: manual backup required*.
  - The fix is **File → Save local copy** in Figma. Drop the saved files onto Bigma and it files each one next to its archive, matched by name and type.
  - You don't need them to keep your work viewable. They only matter if you want to re-open a file in Figma someday.
- **Drafts** can't be listed by any API. Either paste links to the drafts you want, or move them into a team folder in Figma before scanning.
- **Teams** can't be listed either, which is why you paste each team's link once.
- **Trash / deleted files** are not accessible.
- **Historical versions in full**: the complete version list is always saved. Full design data for named versions is opt-in (*Deep Archive*), because each version costs a scarce Figma download.
- **Figma Make code and published Sites**: the REST API only exposes design data, so Bigma saves whatever design data Figma returns for those files.

## Designed around Figma's real limits

The design is based on a review of Figma's current official REST API documentation and OpenAPI spec (September 2026).

- **Rate limits are tiered, and "get file" or "render" calls are the scarce budget.** Paid plans allow 10–20 of these a minute for Full/Dev seats.
  - Bigma paces each tier separately and probes gently upward.
  - It batches many screens into each render request, splitting a batch only if Figma times out.
  - It uses cheap metadata calls to detect changes before spending a file download.
- **Free (Starter) teams and View/Collab seats only get a few file downloads a month.**
  - Bigma recognizes Figma's rate-limit headers and stops asking for that plan.
  - It still saves metadata, comments, versions and images for those files, then tells you exactly what to do: move the files to a paid team, or get a Full seat temporarily, then Retry.
  - **Archive before your paid plan ends.**
- **Folders can now be nested.** Bigma walks Figma's current folder API recursively. For teams without it, it falls back to the older projects API.
- **Tokens expire after at most 90 days.** When one does, Bigma pauses and asks for a new one, then continues.

## Reliability

- **One bad file never stops the run.** Every failure is recorded with a plain-language reason. Only a rejected token, a full disk or Pause stops the run, and all of those resume cleanly.
- **Resumable at any point.**
  - Every file is written to a temporary name and renamed into place.
  - Every step is recorded against the Figma version it was done for.
  - A run that is interrupted, even by force-quitting, resumes with no re-downloads.
- **Incremental by design.**
  - Unchanged files cost no downloads.
  - Image assets are content-addressed.
  - Screens keep their file names across runs.
  - When a file changes, the previous `document.json` is kept as a local snapshot.
- **Verified.** After every run, each recorded file is checked for:
  - existence
  - size
  - SHA-256
  - a complete format (PNG, PDF, SVG, JSON…)

  Anything wrong is invalidated and re-downloaded on Retry.
- **Big files** fall back to saving without vector path data, then to page-by-page downloads.
- **Enormous screens** are rendered at a safe scale.
- **Awkward names** are made safe for macOS and Windows: forbidden characters, reserved names, case-insensitive clashes, and very long names.

## Architecture

A small **Tauri 2** app (Rust + the system webview), about a tenth the size of an Electron app.

```
crates/bigma-core/     Archive engine (no UI), shared by the app and the CLI
  figma/               API client: auth, per-tier rate limiting, retries, streaming downloads
  scan.rs              Discovery: teams → nested folders → files (v2, with v1 fallback)
  plan.rs              What's worth exporting, and stable human-readable names
  archive.rs           The resumable, incremental pipeline
  verify.rs            Checksums and format checks
  viewer.rs, viewer/   The offline archive browser (single static index.html)
  report.rs            README.txt, metadata.json, manifest.json, comments.html
  native.rs            Filing hand-saved .fig files into the archive
src-tauri/             Desktop shell: commands, keychain, folder picker, keep-awake
src/                   Svelte UI (welcome, connect, teams, folder, scan, results, archiving, done)
```

## Development

Requirements: Rust (stable), Node 20+, and on macOS the Xcode command line tools.

```bash
npm install
npm run tauri dev
```

Tests:

```bash
cargo test -p bigma-core
```

Build the app:

```bash
npm run tauri build
```

On Windows, the same command produces an MSI and an NSIS installer. The code is cross-platform: Credential Manager is used for the token and Windows-safe file names are enforced. It has only been tested on macOS so far.

### Command line

`bigma-cli` uses the same engine, which is handy for scheduled backups:

```bash
FIGMA_TOKEN=figd_… bigma-cli archive --dest ~/Documents/Figma\ Archive --link https://www.figma.com/files/team/123/My-Team
```

- `bigma-cli archive --dest …` re-uses the links saved in the archive, so later runs can drop `--link`.
- `bigma-cli verify --dest …` checks the archive.
- `bigma-cli import --dest … *.fig` files hand-saved native files into the archive.
