// Resolve and persist through Pi's SDK; never load extensions or execute a skill.
import * as fs from "node:fs";
import path from "node:path";
import os from "node:os";
import { randomUUID, createHash } from "node:crypto";
import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";

const fail = message => { throw new Error(message); };
const inside = (base, value) => {
  const rel = path.relative(path.resolve(base), path.resolve(value));
  return rel === "" || (rel !== ".." && !rel.startsWith(`..${path.sep}`) && !path.isAbsolute(rel));
};
const hash = text => createHash("sha256").update(text).digest("hex");
const exists = value => fs.existsSync(value);
const entryExists = value => {
  try { fs.lstatSync(value); return true; }
  catch (error) { if (error.code === "ENOENT") return false; throw error; }
};
const json = file => exists(file) ? JSON.parse(fs.readFileSync(file, "utf8")) : {};
const validName = value => typeof value === "string" && /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(value) && value.length <= 64;

function sdkRoot(bin) {
  const candidates = [process.env.PI_DESKTOP_SKILLS_SDK];
  const executable = bin || (process.env.PATH || "").split(path.delimiter)
    .map(dir => path.join(dir, "pi")).find(exists);
  for (let current of [executable, path.join(os.homedir(), ".local/lib/node_modules/@earendil-works/pi-coding-agent")]) {
    if (!current || !exists(current)) continue;
    current = fs.realpathSync(current);
    if (!fs.statSync(current).isDirectory()) current = path.dirname(current);
    for (;;) {
      candidates.push(current);
      const parent = path.dirname(current);
      if (parent === current) break;
      current = parent;
    }
  }
  for (const root of candidates.filter(Boolean)) {
    if (!exists(path.join(root, "package.json"))) continue;
    const manifest = json(path.join(root, "package.json"));
    if (["@earendil-works/pi-coding-agent", "@mariozechner/pi-coding-agent"].includes(manifest.name)
        && exists(path.join(root, "dist/index.js"))) return root;
  }
  fail("Pi's Node SDK was not found. Install the npm version of Pi to manage skills.");
}

function atomic(file, text) {
  if (exists(file) && fs.lstatSync(file).isSymbolicLink()) fail("Refusing to overwrite a symbolic link.");
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const temp = `${file}.${randomUUID()}.tmp`;
  try {
    fs.writeFileSync(temp, text, { flag: "wx", mode: 0o600 });
    fs.renameSync(temp, file);
  } finally {
    if (exists(temp)) fs.unlinkSync(temp);
  }
}

async function main(request) {
  if (typeof fs.globSync !== "function") fail("Skill management needs a current Node.js runtime (22.17+). Update Node.js on the selected host.");
  const root = sdkRoot(request.bin);
  const sdk = await import(pathToFileURL(path.join(root, "dist/index.js")).href);
  const lockfile = createRequire(path.join(root, "package.json"))("proper-lockfile");
  const cwd = path.resolve(request.cwd.replace(/^~(?=\/|$)/, os.homedir()));
  const agent = path.resolve(request.agent || process.env.PI_CODING_AGENT_DIR || path.join(os.homedir(), ".pi/agent"));
  const storePath = path.join(agent, "desktop-skills.json");
  fs.mkdirSync(agent, { recursive: true });
  // proper-lockfile keys ownership by target, not lockfilePath. Sharing the agent
  // target with Pi's trust store invalidates its lock even with a different name.
  const release = await lockfile.lock(path.join(agent, ".desktop-skills"), {
    realpath: false, retries: { retries: 30, minTimeout: 50, maxTimeout: 100 },
  });
  try {
    const trusted = !sdk.hasTrustRequiringProjectResources(cwd) || new sdk.ProjectTrustStore(agent).get(cwd) === true;
    const settings = sdk.SettingsManager.create(cwd, agent, { projectTrusted: trusted });
    const errors = settings.drainErrors();
    if (errors.length) fail(`Cannot read Pi settings: ${errors.map(e => e.error.message).join("; ")}`);
    const manager = new sdk.DefaultPackageManager({ cwd, agentDir: agent, settingsManager: settings });
    const state = json(storePath);
    state.groups ??= {};
    state.removed ??= {};
    if (typeof state.groups !== "object" || typeof state.removed !== "object") fail("Invalid desktop skill metadata.");
    const saveState = () => atomic(storePath, `${JSON.stringify(state, null, 2)}\n`);
    const flush = async () => {
      await settings.flush();
      const errors = settings.drainErrors();
      if (errors.length) fail(errors.map(e => e.error.message).join("; "));
    };
    const resolve = async () => {
      const resources = (await manager.resolve(async () => "skip")).skills;
      for (const extra of request.extra || []) {
        const file = path.resolve(cwd, extra.replace(/^~(?=\/)/, os.homedir()));
        const loaded = sdk.loadSkills({ cwd, agentDir: agent, skillPaths: [file], includeDefaults: false });
        for (const skill of loaded.skills) {
          const existing = resources.find(r => r.path === skill.filePath);
          if (existing) { existing.cli = true; existing.enabled = true; }
          else resources.unshift({
            path: skill.filePath, enabled: true, cli: true,
            metadata: { source: "CLI --skill", scope: "temporary", origin: "top-level", baseDir: path.dirname(file) },
          });
        }
      }
      return resources;
    };
    let resources = await resolve();
    const find = key => resources.find(r => r.path === key) || fail("Skill no longer exists. Refresh the list.");
    const parsed = resource => sdk.loadSkills({
      cwd, agentDir: agent, skillPaths: [resource.path], includeDefaults: false,
    });
    function describe(resource) {
      const result = parsed(resource);
      const skill = result.skills[0];
      return {
        key: resource.path, name: skill?.name || path.basename(path.dirname(resource.path)),
        description: skill?.description || "Invalid skill — open to inspect diagnostics.",
        enabled: resource.enabled, scope: resource.metadata.scope, source: resource.metadata.source,
        origin: resource.metadata.origin, group: state.groups[resource.path] || "",
        valid: Boolean(skill), diagnostics: result.diagnostics.map(d => d.message),
        cli: Boolean(resource.cli), removed: false,
        editable: resource.metadata.origin !== "package" && !fs.lstatSync(resource.path).isSymbolicLink()
          && inside(fs.realpathSync(path.dirname(resource.path)), fs.realpathSync(resource.path)),
      };
    }
    async function toggle(resource, enabled) {
      if (resource.cli) fail("This skill is forced by --skill. Remove it from advanced Pi settings first.");
      const project = resource.metadata.scope === "project";
      if (project && !trusted) fail("Trust this project in Pi before changing project skills.");
      const scope = project ? settings.getProjectSettings() : settings.getGlobalSettings();
      const pattern = resource.path; // Absolute exact paths cannot accidentally toggle a namesake in another root.
      const strip = value => /^[!+-]/.test(value) ? value.slice(1) : value;
      const base = resource.metadata.baseDir || (project ? path.join(cwd, ".pi") : agent);
      const matches = value => {
        if (!/^[+-]/.test(value)) return false;
        const target = path.resolve(base, strip(value));
        return target === resource.path || (path.basename(resource.path) === "SKILL.md"
          && target === path.dirname(resource.path));
      };
      let rollback;
      if (resource.metadata.origin === "package") {
        const packages = structuredClone(scope.packages || []);
        rollback = () => project ? settings.setProjectPackages(scope.packages || []) : settings.setPackages(scope.packages || []);
        const index = packages.findIndex(p => (typeof p === "string" ? p : p.source) === resource.metadata.source);
        if (index < 0) fail("The owning package changed. Refresh the list.");
        const pkg = typeof packages[index] === "string" ? { source: packages[index] } : packages[index];
        let entries = pkg.skills === undefined ? [] : pkg.skills;
        // [] means *all off*, unlike an absent array. Enabling one must not enable its siblings.
        if (pkg.skills?.length === 0) entries = ["!**"];
        pkg.skills = entries.filter(value => !matches(value));
        pkg.skills.push(`${enabled ? "+" : "-"}${pattern}`);
        packages[index] = pkg;
        if (project) settings.setProjectPackages(packages); else settings.setPackages(packages);
      } else {
        rollback = () => project ? settings.setProjectSkillPaths(scope.skills || []) : settings.setSkillPaths(scope.skills || []);
        const entries = (scope.skills || []).filter(value => !matches(value));
        entries.push(`${enabled ? "+" : "-"}${pattern}`);
        if (project) settings.setProjectSkillPaths(entries); else settings.setSkillPaths(entries);
      }
      try {
        await flush();
        const actual = (await resolve()).find(r => r.path === resource.path);
        if (!actual || actual.enabled !== enabled) fail("Pi did not apply the skill change. Check inherited resource filters.");
      } catch (error) {
        rollback();
        await flush();
        throw error;
      }
    }
    const ownedRoots = [path.join(agent, "skills"), path.join(cwd, ".pi/skills"),
      path.join(os.homedir(), ".agents/skills")];
    function ownedTarget(resource) {
      if (resource.metadata.origin === "package" || resource.cli) return null;
      const target = path.basename(resource.path) === "SKILL.md" ? path.dirname(resource.path) : resource.path;
      return ownedRoots.find(base => target !== base && inside(base, target) && exists(base)
        && !fs.lstatSync(target).isSymbolicLink()
        && inside(fs.realpathSync(base), fs.realpathSync(target))) ? target : null;
    }
    const removed = key => state.removed[key] || fail("Removed skill was not found.");
    function trashFile(key, record) {
      const target = record.target;
      const base = ownedRoots.find(base => target !== base && inside(base, target));
      if (!base || !inside(path.join(base, ".pi-desktop-trash"), record.trash)
          || !inside(fs.realpathSync(base), fs.realpathSync(record.trash))) fail("Invalid trash location; nothing changed.");
      return path.basename(key) === "SKILL.md" ? path.join(record.trash, "SKILL.md") : record.trash;
    }
    const action = request.action || "list";
    if (action === "toggle") await toggle(find(request.key), Boolean(request.enabled));
    else if (action === "group") {
      find(request.key);
      const group = String(request.group || "").trim();
      if (group.length > 80 || /[\x00-\x1f]/.test(group)) fail("Use a group name of at most 80 characters.");
      if (group) state.groups[request.key] = group; else delete state.groups[request.key];
      saveState();
    } else if (action === "read") {
      const resource = resources.find(r => r.path === request.key);
      const record = state.removed[request.key];
      if (!resource && !record) fail("Skill was not found.");
      const file = record?.trash ? trashFile(request.key, record) : request.key;
      if (fs.statSync(file).size > 1024 * 1024) fail("This SKILL.md exceeds the 1 MiB reader limit.");
      const text = fs.readFileSync(file, "utf8");
      return { text, hash: hash(text), item: resource ? describe(resource) : { ...record.item, removed: true } };
    } else if (action === "save") {
      const resource = find(request.key);
      if (!describe(resource).editable) fail("Package skills and external file links are read-only.");
      const text = fs.readFileSync(resource.path, "utf8");
      if (hash(text) !== request.hash) fail("The file changed outside Pi Desktop. Reopen it before saving.");
      validate(request.text);
      atomic(resource.path, request.text);
    } else if (action === "create" || action === "import") {
      let text, source;
      if (action === "create") {
        if (!validName(request.name)) fail("Use a lowercase skill name with letters, numbers and single hyphens (up to 64 characters).");
        if (!String(request.description || "").trim()) fail("A description is required.");
        text = `---\nname: ${request.name}\ndescription: ${JSON.stringify(request.description.trim())}\n---\n\n${String(request.text || "").trim()}\n`;
      } else {
        source = fs.realpathSync(path.resolve(cwd, request.path.replace(/^~(?=\/|$)/, os.homedir())));
        if (fs.statSync(source).isDirectory()) source = path.join(source, "SKILL.md");
        if (!fs.statSync(source).isFile() || path.basename(source) !== "SKILL.md") fail("Choose a folder containing SKILL.md or SKILL.md itself.");
        text = fs.readFileSync(source, "utf8");
      }
      const skill = validate(text, source ? path.basename(path.dirname(source)) : request.name);
      if (!validName(skill.name)) fail("The imported skill must have a valid name field.");
      const base = path.join(agent, "skills");
      fs.mkdirSync(base, { recursive: true });
      const target = path.join(base, skill.name);
      if (!inside(base, target) || entryExists(target)) fail("A skill with that folder name already exists. Nothing was overwritten.");
      const stage = fs.mkdtempSync(path.join(agent, ".desktop-skill-stage-"));
      try {
        if (source) copyTree(path.dirname(source), stage);
        else fs.writeFileSync(path.join(stage, "SKILL.md"), text);
        if (entryExists(target) || !inside(fs.realpathSync(base), path.resolve(fs.realpathSync(base), skill.name))) fail("Invalid destination.");
        fs.renameSync(stage, target);
      } finally {
        if (exists(stage)) fs.rmSync(stage, { recursive: true });
      }
    } else if (action === "remove") {
      const resource = find(request.key);
      if (resource.cli) fail("Remove this --skill entry from advanced Pi settings first.");
      const item = describe(resource);
      const target = ownedTarget(resource);
      const record = { item, enabled: resource.enabled,
        workspace: resource.metadata.scope === "project" ? cwd : null };
      if (target) {
        const base = ownedRoots.find(base => target !== base && inside(base, target));
        const trashBase = path.join(base, ".pi-desktop-trash");
        fs.mkdirSync(trashBase, { recursive: true });
        if (!inside(fs.realpathSync(base), fs.realpathSync(trashBase))) fail("Trash directory escapes the skill root.");
        const trash = path.join(trashBase, randomUUID());
        fs.renameSync(target, trash);
        Object.assign(record, { target, trash });
        try { state.removed[request.key] = record; saveState(); }
        catch (error) { fs.renameSync(trash, target); throw error; }
      } else {
        await toggle(resource, false);
        try { state.removed[request.key] = record; saveState(); }
        catch (error) { await toggle(resource, record.enabled); throw error; }
      }
    } else if (action === "restore") {
      const record = removed(request.key);
      if (record.trash) {
        trashFile(request.key, record);
        const base = ownedRoots.find(base => record.target !== base && inside(base, record.target));
        if (!base || !inside(fs.realpathSync(base), fs.realpathSync(path.dirname(record.target)))) fail("The restore location escapes its skill root.");
        if (entryExists(record.target)) fail("The original location is occupied. Nothing was overwritten.");
        fs.renameSync(record.trash, record.target);
        try { delete state.removed[request.key]; saveState(); }
        catch (error) { fs.renameSync(record.target, record.trash); throw error; }
      } else {
        const resource = find(request.key);
        await toggle(resource, record.enabled);
        try { delete state.removed[request.key]; saveState(); }
        catch (error) { await toggle(resource, false); throw error; }
      }
    } else if (action !== "list") fail("Unknown skill action.");

    function validate(text, fallback = "skill") {
      if (typeof text !== "string" || Buffer.byteLength(text) > 1024 * 1024) fail("SKILL.md must be text of at most 1 MiB.");
      const stage = fs.mkdtempSync(path.join(agent, ".desktop-skill-check-"));
      try {
        const folder = path.join(stage, validName(fallback) ? fallback : "skill");
        fs.mkdirSync(folder);
        fs.writeFileSync(path.join(folder, "SKILL.md"), text);
        const result = sdk.loadSkills({ cwd, agentDir: agent, skillPaths: [folder], includeDefaults: false });
        if (result.skills.length !== 1) fail(result.diagnostics.map(d => d.message).join("; ") || "A valid description is required in SKILL.md frontmatter.");
        return result.skills[0];
      } finally { fs.rmSync(stage, { recursive: true }); }
    }
    function copyTree(source, target, root = fs.realpathSync(source), seen = new Set(), budget = { files: 0, bytes: 0 }) {
      const real = fs.realpathSync(source);
      if (!inside(root, real) || seen.has(real)) fail("The skill contains an escaping or cyclic symbolic link.");
      seen.add(real);
      try {
        for (const entry of fs.readdirSync(real, { withFileTypes: true })) {
          if ([".git", "node_modules"].includes(entry.name)) continue;
          const from = path.join(real, entry.name), to = path.join(target, entry.name);
          const resolved = fs.realpathSync(from), stat = fs.statSync(resolved);
          if (!inside(root, resolved)) fail("The skill contains a link outside its folder.");
          if (stat.isDirectory()) {
            fs.mkdirSync(to);
            copyTree(resolved, to, root, seen, budget);
          } else if (stat.isFile()) {
            if (++budget.files > 5000 || (budget.bytes += stat.size) > 64 * 1024 * 1024) fail("Skill exceeds 5,000 files or 64 MiB.");
            fs.copyFileSync(resolved, to, fs.constants.COPYFILE_EXCL);
          } else fail("Only regular files and folders can be imported.");
        }
      } finally { seen.delete(real); }
    }
    resources = await resolve();
    const visible = resources.filter(r => !state.removed[r.path]);
    const winners = new Set(sdk.loadSkills({ cwd, agentDir: agent,
      skillPaths: visible.filter(r => r.enabled).map(r => r.path), includeDefaults: false,
    }).skills.map(s => s.filePath));
    const items = visible.map(resource => {
      const item = describe(resource);
      item.shadowed = item.enabled && item.valid && !winners.has(resource.path);
      return item;
    });
    for (const [key, record] of Object.entries(state.removed)) {
      if (record.workspace && record.workspace !== cwd) continue;
      items.push({
        ...record.item, key, enabled: false, removed: true, editable: false,
        group: state.groups[key] || "", removal: record.trash ? "Files moved to local trash" : "Reference removed; package/external files kept",
      });
    }
    return { items, trusted, no_skills: Boolean(request.no_skills),
      notice: !trusted ? "Project is not trusted in Pi. Project skills are excluded."
        : request.no_skills ? "Automatic skill loading is disabled in advanced Pi settings." : "" };
  } finally { await release(); }
}

try {
  const request = JSON.parse(fs.readFileSync(0, "utf8"));
  process.stdout.write(`${JSON.stringify({ ok: true, data: await main(request) })}\n`);
} catch (error) {
  process.stdout.write(`${JSON.stringify({ ok: false, error: error.message || String(error) })}\n`);
  process.exitCode = 1;
}
