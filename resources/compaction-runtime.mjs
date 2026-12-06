// Desktop-only adapter. Pi still owns RPC, auth, trust, retries and session lifecycle.
import fs from "node:fs";
import path from "node:path";
import os from "node:os";
import { pathToFileURL } from "node:url";

export function reserveTokens(window, percent) {
  if (!Number.isSafeInteger(window) || window <= 0) throw new Error("Unknown model context window");
  if (!Number.isInteger(percent) || percent < 50 || percent > 95) throw new Error("Compaction trigger must be 50–95%");
  return window - Math.floor(window * percent / 100);
}

export function installSettingsAdapter(SettingsManager, preferences) {
  // main() has no settings-manager injection point. Decorate only managers in
  // this child process; never edit Pi's files or the installed SDK. Keep native
  // enabled/keepRecentTokens/project trust and overflow recovery unchanged.
  const create = SettingsManager.create;
  SettingsManager.create = function (...args) {
    const settings = create.apply(this, args);
    const original = settings.getCompactionReserveTokens.bind(settings);
    settings.getCompactionReserveTokens = model => model?.contextWindow
      ? reserveTokens(model.contextWindow, preferences.trigger) : original(model);
    return settings;
  };
  return () => { SettingsManager.create = create; };
}

export function compactionExtension(sdk, preferences) {
  return pi => {
    pi.on("session_before_compact", async (event, ctx) => {
      try {
        const configured = preferences.model;
        const split = configured.indexOf("/");
        const model = configured
          ? ctx.modelRegistry.find(configured.slice(0, split), configured.slice(split + 1))
          : ctx.model;
        if (!model) throw new Error(`Model unavailable: ${configured || "session model"}`);
        // Reuse Pi's own summary generator: split turns, previous summary, file
        // operations, focus instructions and recent messages retain native semantics.
        const stream = (selected, context, options) => ctx.modelRegistry.streamSimple(selected, context, options);
        const result = await sdk.compact(event.preparation, model, undefined, undefined,
          event.customInstructions, event.signal, preferences.thinking, stream);
        if (!result.summary?.trim()) throw new Error("Empty compaction summary");
        event.signal.throwIfAborted();
        return { compaction: result };
      } catch (error) {
        // Never silently retry with the expensive chat model or commit a partial summary.
        if (!event.signal.aborted) ctx.ui.notify(`Compaction failed: ${error.message}. History was kept.`, "error");
        return { cancel: true };
      }
    });
  };
}

function sdkRoot(bin) {
  const candidates = [process.env.PI_DESKTOP_COMPACTION_SDK];
  if (bin && !bin.includes(path.sep)) {
    bin = (process.env.PATH || "").split(path.delimiter)
      .map(dir => path.join(dir, bin)).find(file => fs.existsSync(file));
  }
  if (bin && fs.existsSync(bin)) {
    let current = path.dirname(fs.realpathSync(bin));
    for (;;) {
      candidates.push(current);
      const parent = path.dirname(current);
      if (parent === current) break;
      current = parent;
    }
  }
  candidates.push(path.join(os.homedir(), ".local/lib/node_modules/@earendil-works/pi-coding-agent"));
  for (const root of candidates.filter(Boolean)) {
    const manifest = path.join(root, "package.json");
    if (!fs.existsSync(manifest)) continue;
    const name = JSON.parse(fs.readFileSync(manifest, "utf8")).name;
    if (["@earendil-works/pi-coding-agent", "@mariozechner/pi-coding-agent"].includes(name)
        && fs.existsSync(path.join(root, "dist/index.js"))) return root;
  }
  throw new Error("Custom compaction requires Pi's npm SDK and Node.js. Disable custom compaction to use the standalone Pi binary.");
}

export async function main(bin, preferences, args) {
  reserveTokens(100000, preferences.trigger);
  if (preferences.model && !/^[^/]+\/.+$/.test(preferences.model)) throw new Error("Compaction model must be provider/id");
  if (!["off", "minimal", "low", "medium", "high", "xhigh", "max"].includes(preferences.thinking)) {
    throw new Error("Invalid compaction thinking level");
  }
  const sdk = await import(pathToFileURL(path.join(sdkRoot(bin), "dist/index.js")).href);
  if (typeof sdk.SettingsManager?.create !== "function" || typeof sdk.compact !== "function"
      || typeof sdk.main !== "function") throw new Error("This Pi SDK does not support custom compaction");
  installSettingsAdapter(sdk.SettingsManager, preferences);
  await sdk.main(args, { extensionFactories: [compactionExtension(sdk, preferences)] });
}

// Tests import a file; the native client evaluates the embedded module with -e.
if (process.argv[1] === "--desktop-compaction") {
  main(process.argv[2], JSON.parse(process.argv[3]), process.argv.slice(4)).catch(error => {
    console.error(`Pi Desktop compaction: ${error.message}`);
    process.exitCode = 1;
  });
}
