# Compaction — 1.8.3

Settings → **Tools → Compaction** contains:

- **Custom compaction**, opt-in. Off preserves existing Pi behavior and supports
  standalone Pi executables without adding a Node dependency.
- A **50–95%** trigger, initially 80%. It follows the **chat model's** current
  context window, not the summary model's window.
- A searchable **compaction model**, with **Same as session model** and retention
  of saved custom IDs even when discovery no longer lists them.
- Independent **thinking**, initially Off. **Off · Recommended** and
  **Minimum · Recommended** are display labels; the protocol values remain
  `off` and `minimal`. Chat and auxiliary model settings are not changed.

These preferences cover automatic context compaction and `/compact [focus]`.
Memory/personality/system-prompt document editors retain their separate workflow.

## Runtime and scope

Custom compaction uses the npm installation of Pi and Node.js on the selected
local or SSH host. The standard remote command is supported; an explicit custom
remote command cannot be wrapped and must be cleared in Settings first.

The embedded `resources/compaction-runtime.mjs` calls Pi's `main()` with the same
RPC CLI arguments and one inline compaction extension. Pi still owns project
trust, provider discovery, authentication, session persistence, cancellation,
message queues and overflow recovery.

Pi's `main()` currently exposes extension factories but no settings-manager
injection point. The adapter therefore decorates `SettingsManager.create()` and
its returned manager's `getCompactionReserveTokens()` **only inside the child
process**. It never rewrites the installed SDK, user/project `settings.json`, or
global CLI configuration. The reserve is:

```
contextWindow - floor(contextWindow × trigger / 100)
```

Pi's strict `>` comparison determines the threshold. Native `enabled` and
`keepRecentTokens`, including project/per-model overrides, are preserved.
Changing the chat model recalculates the threshold. Disabling native automatic
compaction remains respected; the custom switch does not force it back on.

The extension delegates to Pi's exported `compact()` generator with
`ctx.modelRegistry.streamSimple()`. This retains recent-message boundaries,
previous summaries, split-turn handling, file-operation metadata, focus
instructions and request-time provider authentication. A chosen summary model
must have enough context for the history being summarized. Errors, incomplete
output, aborts and unavailable models cancel compaction and retain history;
there is no silent retry using the chat model.

Saving reconnects an idle current session. A running turn is not interrupted:
the app asks for an explicit reconnect afterwards. Background sessions retain
their existing runtime until reconnected.

## Verification

Verified against the installed Pi SDK **1.5.0**, December 5, 2026:

```sh
cargo test --quiet
node --test tests/compaction-contract.mjs
python3 tests/verify-compaction-rpc.py
python3 tools/verify-ui.py compaction-390 compaction-1280 --temp-root /tmp/opencode
```

The RPC tests run the real SDK, native summary generator and OpenAI stream parser
against an ephemeral **loopback-only** HTTP fixture. They verify automatic/manual
compaction, context-window changes, selected model/thinking, unchanged chat
reasoning and byte-for-byte preservation of Pi's settings. No external API calls.

PNG screenshots and measured reports are in `dist/qa/1.8.3/compaction-*`.
At 1280 px the actual Settings window is measured. At 390 px the same page is
hosted alone in a native test window: this does **not** claim that the existing
desktop-wide Settings sidebar is mobile-responsive.
Slider and pickers measure at least **44 px** high. The toggle uses the shared
compact Settings switch inside the standard row (at least **44 px** high);
no horizontal overflow.
Text/background contrast: **15.94:1 dark / 15.24:1 light**.
Secondary text: **7.07:1 dark / 4.92:1 light**.
