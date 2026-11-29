## Change

The sync panel repeated the same status in several places and showed self-healing queue states above problems that needed the user. It now says the status once, then lists only what needs you.

- **Now block:** one state at a time with one action, ranked so failures outrank progress (signed out, sync off, can't connect, offline, then progress, retry, pending, connecting, synced).
- **Needs you / Up next:** an underline switcher. Needs you groups review and fix rows by project, and each row has a heading, a reason and one action. Up next is a table of queued projects with status pills and a cancel button.
- **Header chip:** mirrors the Now block. Its badge counts Needs you only.
- **Progress:** a copper gradient line, plus a ring loader when the total is unknown.
- **Moved out of the panel:** account diagnostics go to Settings › Sync & startup, and affected copies go to the skill review. History and the footer are dropped, and so are the success toasts, because the panel confirms in place.
- **Structure:** `sync-panel-model.ts` is a pure resolver with a registry of row kinds. The component only renders it.
- **Sign-in fix:** saving a new session clears a stale signed-out sync status.

## Verification

- `typecheck`, `lint`, `format:check` and `npm test` (71 node + 299 vitest) exit 0.
- The affected Playwright specs pass: 256 passed, 1 skipped.
- Every state was captured from the browser fixture and compared against the approved design.
- An independent review fixed 5 defects, each with a test that fails on the old code.
- The Rust changes are not compiled locally (Linux can't build the Tauri crate). They rely on macOS CI.

## Data and compatibility

- Sync progress JSON gains an optional `direction` (upload/download), and failed sync status gains a `reason`. Both are additive.
- Older clients ignore them. A status written before this change shows as "Can't connect" until the next run.

## Screenshots

| Needs you | Up next | Uploading |
|---|---|---|
| ![](https://github.com/quaylabshq/orka/blob/7c7eb9e507310b17218abcbd05f95ec365723162/sync-panel-redesign/d1a5309/after/g3-00-all-rows-panel.png?raw=true) | ![](https://github.com/quaylabshq/orka/blob/7c7eb9e507310b17218abcbd05f95ec365723162/sync-panel-redesign/d1a5309/after/g2-02-up-next.png?raw=true) | ![](https://github.com/quaylabshq/orka/blob/7c7eb9e507310b17218abcbd05f95ec365723162/sync-panel-redesign/d1a5309/after/g1-01-uploading.png?raw=true) |
| **Before** | **Overflow** | **Settings › Diagnostics** |
| ![](https://github.com/quaylabshq/orka/blob/7c7eb9e507310b17218abcbd05f95ec365723162/sync-panel-redesign/d1a5309/before/2-syncing-queue.png?raw=true) | ![](https://github.com/quaylabshq/orka/blob/7c7eb9e507310b17218abcbd05f95ec365723162/sync-panel-redesign/d1a5309/after/g2-06-overflow-list-scrolls-title-bar-and-now-stay-fixed.png?raw=true) | ![](https://github.com/quaylabshq/orka/blob/7c7eb9e507310b17218abcbd05f95ec365723162/sync-panel-redesign/d1a5309/after/g5-01-settings-sync-startup-gains-diagnostics.png?raw=true) |

All 73 state captures: [after](https://github.com/quaylabshq/orka/tree/7c7eb9e507310b17218abcbd05f95ec365723162/sync-panel-redesign/d1a5309/after) · [before](https://github.com/quaylabshq/orka/tree/7c7eb9e507310b17218abcbd05f95ec365723162/sync-panel-redesign/d1a5309/before)
