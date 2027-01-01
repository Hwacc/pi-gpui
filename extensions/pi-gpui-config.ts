/**
 * What `pi config` does, without its terminal.
 *
 * Pi GPUI starts `pi --no-extensions --extension <this file>
 * --pi-gpui-config <request>` to list the extensions, skills and prompt
 * templates of a pi setup or a project and to switch them on and off. All the
 * work happens while pi loads this file, and the process ends here: no
 * session, no model, no other extension.
 *
 * The request is base64 of `{"project"?, "changes"?, "trust"?}`. The answer is
 * one line on stdout after `MARK`. pi's own modules find the resources and
 * write the settings files; the rules for the entries (`+path`, `-path`) are
 * those of pi's `config-selector.ts`.
 */
import { existsSync, readFileSync, writeSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
	CONFIG_DIR_NAME,
	DefaultPackageManager,
	getAgentDir,
	getPackageDir,
	hasTrustRequiringProjectResources,
	ProjectTrustStore,
	SettingsManager,
} from "@earendil-works/pi-coding-agent";

const FLAG = "--pi-gpui-config";
const MARK = "pi-gpui-config:";
const BUILTIN = "builtin:";
const TYPES = ["extensions", "skills", "prompts"] as const;
/** All kinds of entries a package can have; themes are left alone. */
const PACKAGE_KEYS = ["extensions", "skills", "prompts", "themes"];

type Type = (typeof TYPES)[number];
type Resource = { path: string; enabled: boolean; metadata: any };
/** `value`: on, off, or `null` for "as in the setup" (projects only). */
type Change = { type: Type; path: string; value: boolean | null };

export default async function () {
	const at = process.argv.indexOf(FLAG);
	if (at < 0) return;
	let answer: unknown;
	try {
		const request = JSON.parse(Buffer.from(process.argv[at + 1] ?? "", "base64").toString("utf8"));
		answer = await work(request);
	} catch (error) {
		answer = { error: error instanceof Error ? error.message : String(error) };
	}
	print(`\n${MARK}${JSON.stringify(answer)}\n`);
	process.exit(0);
}

/** Past pi, which keeps stdout for itself, and to the last byte. */
function print(text: string) {
	const bytes = Buffer.from(text, "utf8");
	let written = 0;
	while (written < bytes.length) {
		try {
			written += writeSync(1, bytes, written);
		} catch (error: any) {
			// The pipe is full: wait for its reader.
			if (error?.code !== "EAGAIN") throw error;
			Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5);
		}
	}
}

async function work(request: { project?: string | null; changes?: Change[]; trust?: boolean }) {
	const agentDir = getAgentDir();
	const project = request.project ?? undefined;
	const cwd = project ?? homedir();
	const trust = new ProjectTrustStore(agentDir);
	if (project && request.trust) trust.set(project, true);

	const setup = SettingsManager.create(cwd, agentDir, { projectTrusted: false });
	const trusted = project ? isTrusted(project, trust, setup) : false;
	const own = project ? SettingsManager.create(cwd, agentDir, { projectTrusted: trusted }) : setup;

	let listed = await list(cwd, agentDir, setup, own, project !== undefined);
	if (request.changes?.length) {
		if (project && !trusted) throw new Error("pi does not trust this project.");
		// Without resources that need trust nobody was ever asked. The file
		// written below is such a resource, and pi would leave it out.
		const undecided = project !== undefined && !hasTrustRequiringProjectResources(project);
		for (const change of request.changes) {
			const item = listed.find((item) => item.type === change.type && item.path === change.path);
			if (!item) throw new Error(`Not there any more: ${change.path}`);
			if (project) item.rules.override(change.value);
			else item.rules.toggle(change.value === true);
		}
		await own.flush();
		const failed = own.drainErrors();
		if (failed.length > 0) throw failed[0].error;
		if (undecided && project) trust.set(project, true);
		listed = await list(cwd, agentDir, setup, own, project !== undefined);
	}
	const file = (path: string) => ({ path, exists: existsSync(path) });
	return {
		trusted,
		agentDir,
		settings: file(project ? join(project, CONFIG_DIR_NAME, "settings.json") : join(agentDir, "settings.json")),
		models: file(join(agentDir, "models.json")),
		items: listed.map(({ rules: _, ...item }) => item),
	};
}

/** What pi decides without asking; see its `resolveProjectTrusted`. */
function isTrusted(project: string, trust: ProjectTrustStore, settings: SettingsManager): boolean {
	const decided = trust.get(project);
	if (decided !== null) return decided;
	return !hasTrustRequiringProjectResources(project) || settings.getDefaultProjectTrust() === "always";
}

/** The extensions that come with pi. Their list is not exported. */
function builtinExtensions(): string[] {
	try {
		const source = readFileSync(join(getPackageDir(), "dist", "extensions", "index.js"), "utf8");
		const names = [...source.matchAll(/\{\s*name:\s*"([^"]+)"[^}]*\bbuiltin:\s*true/g)].map((match) => match[1]);
		if (names.length > 0) return names;
	} catch {}
	return ["llama.cpp", "codemode", "tool-search", "mcp"];
}

async function list(cwd: string, agentDir: string, setup: SettingsManager, own: SettingsManager, forProject: boolean) {
	const find = (settingsManager: SettingsManager) =>
		new DefaultPackageManager({
			cwd,
			agentDir,
			settingsManager,
			builtinExtensions: builtinExtensions(),
		} as any).resolve(async () => "skip"); // Nothing is installed from here.
	const inSetup: any = await find(setup);
	const inProject: any = forProject ? await find(own) : inSetup;

	const key = (path: string) => (path.startsWith(BUILTIN) ? path : resolve(path));
	const items = [];
	for (const type of TYPES) {
		const inherited = new Map<string, boolean>(
			(inSetup[type] as Resource[])
				.filter((resource) => resource.metadata.scope === "user")
				.map((resource) => [key(resource.path), resource.enabled]),
		);
		const resources = (inProject[type] as Resource[]).filter(
			(resource) => forProject || resource.metadata.scope === "user",
		);
		const inPackage = new Map<string, number>();
		for (const { metadata } of resources) {
			if (metadata.origin !== "package") continue;
			inPackage.set(metadata.source, (inPackage.get(metadata.source) ?? 0) + 1);
		}
		for (const resource of resources) {
			const { path, enabled, metadata } = resource;
			const fromSetup = inherited.get(key(path));
			const rules = new Rules(type, resource, cwd, agentDir, own, fromSetup !== undefined);
			items.push({
				type,
				path,
				name: displayName(type, resource, inPackage.get(metadata.source) === 1),
				source: metadata.origin === "package" ? "package" : metadata.source === "builtin" ? "builtin" : "folder",
				from:
					metadata.origin === "package"
						? metadata.source
						: metadata.source === "builtin"
							? ""
							: dirname(type === "skills" && basename(path) === "SKILL.md" ? dirname(path) : path),
				enabled,
				/** On in the setup; `null` for what only the project has. */
				setup: fromSetup ?? null,
				/** What the project itself says; `null` for nothing. */
				own: forProject ? rules.state() : null,
				rules,
			});
		}
	}
	return items;
}

function displayName(type: Type, { path, metadata }: Resource, alone: boolean): string {
	if (metadata.source === "builtin") return path.slice(BUILTIN.length);
	const file = basename(path);
	const folder = basename(dirname(path));
	if (type === "skills" && file === "SKILL.md") return folder;
	if (type !== "extensions") return file.replace(/\.md$/, "");
	if (metadata.origin === "package") {
		if (alone) return packageName(metadata.source);
		return metadata.baseDir ? relative(metadata.baseDir, path).replace(/\\/g, "/") : file;
	}
	return /^index\.[cm]?[jt]s$/.test(file) ? folder : file;
}

/** `npm:@me/tools@1.2` and `git:github.com/me/tools` as `tools`. */
function packageName(source: string): string {
	const name = source.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? source;
	return name.replace(/^npm:/, "").replace(/(?<=.)@.*$/, "").replace(/\.git$/, "") || source;
}

/** How one resource is switched in the settings files. */
class Rules {
	constructor(
		private type: Type,
		private resource: Resource,
		private cwd: string,
		private agentDir: string,
		private settings: SettingsManager,
		private inherited: boolean,
	) {}

	private get meta() {
		return this.resource.metadata;
	}

	private get ofProject() {
		return this.meta.scope === "project";
	}

	private base(project: boolean) {
		return project ? join(this.cwd, CONFIG_DIR_NAME) : this.agentDir;
	}

	/** In the files of the setup. */
	toggle(on: boolean) {
		const sign = on ? "+" : "-";
		const settings: any = this.settings.getGlobalSettings();
		if (this.meta.origin !== "package") {
			const builtin = this.meta.source === "builtin";
			const pattern = builtin
				? this.resource.path
				: relative(this.meta.baseDir ?? this.base(false), this.resource.path);
			const kept = (settings[this.type] ?? []).filter((entry: string) => target(entry) !== pattern);
			this.write(false, [...kept, sign + pattern]);
			return;
		}
		const packages = [...(settings.packages ?? [])];
		const index = packages.findIndex((entry) => sourceOf(entry) === this.meta.source);
		if (index < 0) return;
		const pattern = this.inPackage();
		const entry = typeof packages[index] === "string" ? { source: packages[index] } : { ...packages[index] };
		entry[this.type] = [...(entry[this.type] ?? []).filter((entry: string) => target(entry) !== pattern), sign + pattern];
		packages[index] = entry;
		this.settings.setPackages(packages);
	}

	/** In the file of the project; `null` takes its word back. */
	override(value: boolean | null) {
		const settings: any = this.settings.getProjectSettings();
		const sign = value ? "+" : "-";
		if (this.meta.origin !== "package") {
			const builtin = this.meta.source === "builtin";
			const pattern = this.inherited || !this.ofProject || builtin ? this.resource.path : this.fromProject();
			const names = this.names();
			const kept = (settings[this.type] ?? []).filter((entry: string) => {
				if (/^[!+-]/.test(entry) && names.has(target(entry))) return false;
				return !(value === null && this.inherited && target(entry) === pattern);
			});
			if (value !== null) {
				// The project names a file of the setup before it can switch it.
				if (this.inherited && !builtin && !kept.includes(pattern)) kept.push(pattern);
				kept.push(sign + pattern);
			}
			this.write(true, kept);
			return;
		}
		const packages = [...(settings.packages ?? [])];
		let index = packages.findIndex((entry) => this.samePackage(sourceOf(entry)));
		if (index < 0) {
			if (value === null) return;
			packages.push(this.packageForProject());
			index = packages.length - 1;
		}
		const pattern = this.inPackage();
		const entry = typeof packages[index] === "string" ? { source: packages[index] } : { ...packages[index] };
		const patterns = (entry[this.type] ?? []).filter((entry: string) => target(entry) !== pattern);
		if (value !== null) patterns.push(sign + pattern);
		entry[this.type] = patterns.length > 0 ? patterns : undefined;
		if (PACKAGE_KEYS.some((key) => entry[key] !== undefined)) packages[index] = entry;
		else if (entry.autoload === false) packages.splice(index, 1);
		else packages[index] = entry.source;
		this.settings.setProjectPackages(packages);
	}

	/** What the file of the project says about it. */
	state(): boolean | null {
		const settings: any = this.settings.getProjectSettings();
		if (this.meta.origin !== "package") return lastWord(settings[this.type] ?? [], this.names());
		const entry = (settings.packages ?? []).find((entry: any) => this.samePackage(sourceOf(entry)));
		if (typeof entry !== "object" || entry[this.type] === undefined) return null;
		if (entry[this.type].length === 0 && entry.autoload !== false) return false;
		return lastWord(entry[this.type], new Set([this.inPackage()]));
	}

	private fromProject() {
		return relative(this.meta.baseDir ?? this.base(true), this.resource.path);
	}

	private inPackage() {
		return relative(this.meta.baseDir ?? dirname(this.resource.path), this.resource.path);
	}

	/** The ways an entry of the project can name this file. */
	private names() {
		const { path } = this.resource;
		const names = new Set([path, relative(this.base(true), path)]);
		if (this.meta.baseDir) names.add(relative(this.meta.baseDir, path));
		return names;
	}

	private packageForProject() {
		const source: string = this.meta.source;
		if (!isLocal(source)) return { source, autoload: false };
		const path = inHome(source, this.base(this.ofProject));
		return { source: relative(this.base(true), path) || ".", autoload: false };
	}

	private samePackage(source: string) {
		if (source === this.meta.source) return true;
		if (!isLocal(source) || !isLocal(this.meta.source)) return false;
		return inHome(source, this.base(true)) === inHome(this.meta.source, this.base(this.ofProject));
	}

	private write(project: boolean, paths: string[]) {
		const settings = this.settings;
		if (this.type === "extensions") project ? settings.setProjectExtensionPaths(paths) : settings.setExtensionPaths(paths);
		else if (this.type === "skills") project ? settings.setProjectSkillPaths(paths) : settings.setSkillPaths(paths);
		else project ? settings.setProjectPromptTemplatePaths(paths) : settings.setPromptTemplatePaths(paths);
	}
}

const target = (entry: string) => entry.replace(/^[!+-]/, "");
const sourceOf = (entry: string | { source: string }) => (typeof entry === "string" ? entry : entry.source);

function lastWord(entries: string[], names: Set<string>): boolean | null {
	let word: boolean | null = null;
	for (const entry of entries) if (names.has(target(entry))) word = !/^[!-]/.test(entry);
	return word;
}

/** A package in a folder, as pi tells it from npm, git and links. */
function isLocal(source: string) {
	return !/^(npm|git|github|https?|ssh|builtin):/.test(source.trim());
}

function inHome(path: string, base: string) {
	const text = path.trim();
	if (text.startsWith("file:")) return fileURLToPath(text);
	if (text === "~") return homedir();
	if (/^~[\\/]/.test(text)) return join(homedir(), text.slice(2));
	return isAbsolute(text) ? text : resolve(base, text);
}
