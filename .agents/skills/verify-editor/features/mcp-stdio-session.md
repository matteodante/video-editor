# MCP stdio session

Verifies the zero-Chromium MCP stdio server (`editor-mcp`) end to end against a real temporary project and test video fixture.

## Sub-features

- `mcp-init-search-catalog`: answers `initialize`, lists native capabilities (`catalog`), and indexes English guides/SDK symbols (`search`) over stdio JSON-RPC.
- `mcp-probe-beats`: inspects media metadata (`probe`) and detects beats/markers natively (`beats`) via the Rust engine.
- `mcp-run-frame-export`: mutates/queries a timeline via `run`, extracts a real GPU PNG via `frame`, and exports an MP4 via `export`.
- `cli-same-tools`: the same tool table as terminal commands (`src/cli.mjs`), native subcommands such as `scenes` included, with exit code 2 for wrong usage and 1 for a tool that fails (a native subcommand checks its own flags, so `scenes <file> --clip 0` exits 1).

## How to get to it (user POV)

- Configure an AI agent client to launch `desktop/packages/mcp-server/src/index.mjs` (`editor-mcp`) via stdio.
- Or run `video-editor <tool>` in a terminal.

## Driving it with verify-editor.sh

Preconditions: `verify-editor.sh doctor` exits 0.

- Run full MCP stdio test suite: `RUN_ID=verify-1 .agents/skills/verify-editor/scripts/verify-editor.sh drive-mcp` -> prints passing `node --test` summary, writes `/tmp/editor-verify-evidence-verify-1/mcp/mcp-test.log`, and exits 0.

## Gotchas

- `mcp-server.test.mjs` looks for the `editor` binary in `target/{debug,release}` relative to the repo root; build `editor-cli` before running it on a clean checkout.
- The tests that find real beats skip without `vendor/models/beat-this-small/` (`sh scripts/fetch-beat-model.sh`).
