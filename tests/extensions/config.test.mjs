// What extensions/pi-gpui-config.ts writes must be what `pi config` writes:
// every resource is switched by both, and the settings files are compared.
//
//   node --test tests/extensions/config.test.mjs
//
// Needs an installed pi (PI_BIN, or `pi` on PATH) from npm.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const extension = resolve(dirname(fileURLToPath(import.meta.url)), "../../extensions/pi-gpui-config.ts");
const pi = process.env.PI_BIN ?? execFileSync("which", ["pi"], { encoding: "utf8" }).trim();
let root = dirname(realpathSync(pi));
while (!existsSync(join(root, "package.json"))) root = dirname(root);
const internal = (path) => import(pathToFileURL(join(root, "dist", path)).href);

const write = (path, text) => {
	mkdirSync(dirname(path), { recursive: true });
	writeFileSync(path, typeof text === "string" ? text : JSON.stringify(text, null, 2));
};
const EXTENSION = "export default function () {}\n";
const skill = (name) => `---\nname: ${name}\ndescription: ${name}\n---\n`;

/** A home with a setup and a project in it, which have some of everything. */
function world() {
	const home = realpathSync(mkdtempSync(join(tmpdir(), "pi-config-")));
	const agent = join(home, ".pi", "agent");
	const project = join(home, "code", "app");
	write(join(agent, "extensions", "one.ts"), EXTENSION);
	write(join(agent, "extensions", "two", "index.ts"), EXTENSION);
	write(join(agent, "skills", "commit", "SKILL.md"), skill("commit"));
	write(join(agent, "prompts", "review.md"), "Review it.\n");
	const pack = (path, name) => {
		write(join(path, "package.json"), {
			name,
			version: "1.0.0",
			pi: { extensions: ["./index.ts"], skills: ["./skills"] },
		});
		write(join(path, "index.ts"), EXTENSION);
		write(join(path, "skills", "deep", "SKILL.md"), skill("deep"));
	};
	pack(join(agent, "npm", "node_modules", "pi-tools"), "pi-tools");
	write(join(agent, "npm", "package.json"), { private: true, dependencies: { "pi-tools": "1.0.0" } });
	pack(join(home, "shared"), "shared");
	write(join(agent, "settings.json"), {
		theme: "dark",
		extensions: ["-builtin:llama.cpp"],
		packages: ["npm:pi-tools", "../../shared"],
	});
	write(join(project, ".pi", "extensions", "own.ts"), EXTENSION);
	write(join(project, ".pi", "skills", "deploy", "SKILL.md"), skill("deploy"));
	write(join(project, ".pi", "settings.json"), { extensions: ["+builtin:llama.cpp"] });
	write(join(agent, "trust.json"), { [project]: true });
	return { home, agent, project };
}

function ours({ home, agent }, request) {
	const output = execFileSync(
		pi,
		[
			...["--mode", "rpc", "--no-session", "--no-extensions", "--no-skills", "--no-prompt-templates"],
			...["--no-themes", "--no-context-files", "--offline", "--extension", extension],
			...["--pi-gpui-config", Buffer.from(JSON.stringify(request)).toString("base64")],
		],
		{
			encoding: "utf8",
			cwd: home,
			env: { ...process.env, HOME: home, USERPROFILE: home, PI_CODING_AGENT_DIR: agent },
			stdio: ["ignore", "pipe", "pipe"],
		},
	);
	const line = output.split("\n").find((line) => line.startsWith("pi-gpui-config:"));
	assert.ok(line, output);
	return JSON.parse(line.slice("pi-gpui-config:".length));
}

/** The same through the list of `pi config`. */
async function theirs({ agent, project }, scope, change) {
	const { SettingsManager } = await internal("core/settings-manager.js");
	const { DefaultPackageManager } = await internal("core/package-manager.js");
	const { ConfigSelectorComponent } = await internal("modes/interactive/components/config-selector.js");
	const { initTheme } = await internal("modes/interactive/theme/theme.js");
	initTheme("dark", false);
	const builtinExtensions = ["llama.cpp", "codemode", "tool-search", "mcp"];
	const open = (projectTrusted) => SettingsManager.create(project, agent, { projectTrusted });
	const settings = open(true);
	const find = (settingsManager) =>
		new DefaultPackageManager({ cwd: project, agentDir: agent, settingsManager, builtinExtensions }).resolve();
	const resolved = { global: await find(open(false)), project: await find(settings) };
	const nothing = () => {};
	const list = new ConfigSelectorComponent(resolved, settings, project, agent, nothing, nothing, nothing, 40, scope)
		.getResourceList();
	const item = list.flatItems
		.filter((entry) => entry.type === "item")
		.map((entry) => entry.item)
		.find((item) => item.resourceType === change.type && item.path === change.path);
	assert.ok(item, change.path);
	if (scope === "project") {
		const state = { true: "load", false: "unload", null: "inherit" }[String(change.value)];
		list.setProjectResourceOverride(item, state);
	} else if (item.enabled !== change.value) list.toggleResource(item);
	await settings.flush();
}

const files = ({ agent, project }) =>
	[join(agent, "settings.json"), join(project, ".pi", "settings.json")].map((path) =>
		JSON.parse(readFileSync(path, "utf8")),
	);

function copied(from) {
	const keep = `${from.home}-before`;
	cpSync(from.home, keep, { recursive: true });
	return {
		back() {
			rmSync(from.home, { recursive: true });
			cpSync(keep, from.home, { recursive: true });
		},
		remove() {
			rmSync(keep, { recursive: true, force: true });
			rmSync(from.home, { recursive: true, force: true });
		},
	};
}

test("the setup is switched as pi config does it", async () => {
	const at = world();
	const saved = copied(at);
	try {
		const { items } = ours(at, {});
		assert.deepEqual(
			items.map((item) => `${item.type} ${item.name} ${item.enabled}`).sort(),
			[
				"extensions codemode true",
				"extensions llama.cpp false",
				"extensions mcp true",
				"extensions one.ts true",
				"extensions pi-tools true",
				"extensions shared true",
				"extensions tool-search true",
				"extensions two true",
				"prompts review true",
				"skills commit true",
				"skills deep true",
				"skills deep true",
			],
		);
		for (const { type, path, enabled, name } of items) {
			const change = { type, path, value: !enabled };
			// As the app asks: every field is there.
			const answer = ours(at, { project: null, changes: [change], trust: false });
			assert.equal(answer.items.find((item) => item.type === type && item.path === path).enabled, !enabled, name);
			const written = files(at);
			saved.back();
			await theirs(at, "global", change);
			assert.deepEqual(written, files(at), name);
			saved.back();
		}
	} finally {
		saved.remove();
	}
});

test("a project overrides its setup as pi config --local does it", async () => {
	const at = world();
	const saved = copied(at);
	try {
		const { items, trusted } = ours(at, { project: at.project });
		assert.equal(trusted, true);
		const own = (name) => items.find((item) => item.name === name);
		assert.deepEqual([own("own.ts").setup, own("own.ts").own], [null, null]);
		assert.deepEqual([own("llama.cpp").setup, own("llama.cpp").own, own("llama.cpp").enabled], [false, true, true]);
		assert.deepEqual([own("commit").setup, own("commit").own], [true, null]);
		for (const { type, path, name } of items) {
			for (const value of [true, false]) {
				const change = { type, path, value };
				const answer = ours(at, { project: at.project, changes: [change] });
				const now = answer.items.find((item) => item.type === type && item.path === path);
				assert.deepEqual([now.own, now.enabled], [value, value], `${name} ${value}`);
				const written = files(at);
				// And back to what the setup says.
				ours(at, { project: at.project, changes: [{ ...change, value: null }] });
				const inherited = files(at);
				saved.back();
				await theirs(at, "project", change);
				assert.deepEqual(written, files(at), `${name} ${value}`);
				await theirs(at, "project", { ...change, value: null });
				assert.deepEqual(inherited, files(at), `${name} inherit`);
				saved.back();
			}
		}
	} finally {
		saved.remove();
	}
});

test("a project nobody decided about is trusted only when it has nothing to trust", () => {
	const at = world();
	try {
		const change = { type: "extensions", path: "builtin:mcp", value: false };
		write(join(at.agent, "trust.json"), {});
		const listed = ours(at, { project: at.project });
		assert.equal(listed.trusted, false);
		assert.ok(!listed.items.some((item) => item.name === "own.ts"));
		assert.match(ours(at, { project: at.project, changes: [change] }).error, /trust/);
		assert.equal(ours(at, { project: at.project, trust: true }).trusted, true);

		const empty = join(at.home, "code", "empty");
		mkdirSync(empty);
		const answer = ours(at, { project: empty, changes: [change] });
		assert.equal(answer.items.find((item) => item.name === "mcp").enabled, false);
		assert.equal(ours(at, { project: empty }).trusted, true);
	} finally {
		rmSync(at.home, { recursive: true, force: true });
	}
});
