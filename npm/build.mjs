#!/usr/bin/env node
// Makes the npm packages of the pmd command in target/npm, ready for
// `npm publish`: one package per platform with its binary, and
// @portable-markdown/cli, which depends on them all and runs the one that npm
// installed. The version is the workspace's, from Cargo.toml.
//
//   node npm/build.mjs <binaries>
//
// <binaries> holds one directory per Rust target, named after it, with the pmd
// binary of that target in it (pmd.exe on Windows), as the release workflow
// downloads them. A target without a directory is an error.

import { chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const out = path.join(root, "target", "npm");

// Each platform that npm names, with the Rust target its binary is built for.
// The Linux builds use musl, so that they run whatever the C library is.
const platforms = [
  { os: "darwin", cpu: "arm64", target: "aarch64-apple-darwin" },
  { os: "darwin", cpu: "x64", target: "x86_64-apple-darwin" },
  { os: "linux", cpu: "arm64", target: "aarch64-unknown-linux-musl" },
  { os: "linux", cpu: "x64", target: "x86_64-unknown-linux-musl" },
  { os: "win32", cpu: "arm64", target: "aarch64-pc-windows-msvc" },
  { os: "win32", cpu: "x64", target: "x86_64-pc-windows-msvc" },
];

// The binary embeds the Noto fonts of pmd-compile and the Unicode and HTML
// tables of pmd-parser, which are under their own licences.
const license = "MIT AND OFL-1.1 AND Unicode-3.0 AND CC-BY-4.0";

const common = {
  license,
  author: "Gianluca Esposito",
  homepage: "https://portablemarkdown.com",
  repository: { type: "git", url: "git+https://github.com/portable-markdown/pmd-rs.git" },
  bugs: { url: "https://github.com/portable-markdown/pmd-rs/issues" },
  publishConfig: { access: "public" },
};

function workspaceVersion() {
  const toml = readFileSync(path.join(root, "Cargo.toml"), "utf8");
  const section = toml.split(/^\[workspace\.package\]$/m)[1]?.split(/^\[/m)[0] ?? "";
  const version = section.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
  if (!version) throw new Error("no version in [workspace.package] of Cargo.toml");
  return version;
}

function write(dir, file, text) {
  mkdirSync(dir, { recursive: true });
  writeFileSync(path.join(dir, file), text);
}

function json(value) {
  return `${JSON.stringify(value, null, 2)}\n`;
}

function licences(dir) {
  copyFileSync(path.join(root, "LICENSE"), path.join(dir, "LICENSE"));
  copyFileSync(path.join(root, "crates", "pmd-compile", "fonts", "OFL.txt"), path.join(dir, "OFL.txt"));
}

function main() {
  const binaries = process.argv[2];
  if (!binaries) {
    process.stderr.write("usage: node npm/build.mjs <binaries>\n");
    process.exit(2);
  }
  const version = workspaceVersion();
  rmSync(out, { recursive: true, force: true });

  const optionalDependencies = {};
  for (const { os, cpu, target } of platforms) {
    const name = `@portable-markdown/cli-${os}-${cpu}`;
    const exe = os === "win32" ? "pmd.exe" : "pmd";
    const from = path.join(binaries, target, exe);
    if (!existsSync(from)) throw new Error(`no binary for ${target}: ${from}`);

    const dir = path.join(out, `cli-${os}-${cpu}`);
    mkdirSync(dir, { recursive: true });
    copyFileSync(from, path.join(dir, exe));
    if (os !== "win32") chmodSync(path.join(dir, exe), 0o755);
    licences(dir);
    write(
      dir,
      "README.md",
      `# ${name}\n\nThe \`pmd\` binary of [@portable-markdown/cli](https://www.npmjs.com/package/@portable-markdown/cli) for ${os} on ${cpu}, built for \`${target}\`. Install @portable-markdown/cli, which installs this package on this platform.\n`,
    );
    write(
      dir,
      "package.json",
      json({
        name,
        version,
        description: `The pmd command of the Portable Markdown, for ${os}-${cpu}`,
        ...common,
        os: [os],
        cpu: [cpu],
        files: [exe, "LICENSE", "OFL.txt"],
        preferUnplugged: true,
      }),
    );
    optionalDependencies[name] = version;
  }

  const dir = path.join(out, "cli");
  mkdirSync(path.join(dir, "bin"), { recursive: true });
  copyFileSync(path.join(root, "npm", "cli", "bin", "pmd.js"), path.join(dir, "bin", "pmd.js"));
  chmodSync(path.join(dir, "bin", "pmd.js"), 0o755);
  copyFileSync(path.join(root, "npm", "cli", "README.md"), path.join(dir, "README.md"));
  licences(dir);
  write(
    dir,
    "package.json",
    json({
      name: "@portable-markdown/cli",
      version,
      description: "The pmd command of the Portable Markdown: check, lay out, export to PDF and SVG, and compile from Markdown",
      keywords: ["markdown", "pmd", "portable-markdown", "pdf", "cli"],
      ...common,
      bin: { pmd: "bin/pmd.js" },
      files: ["bin", "LICENSE", "OFL.txt"],
      engines: { node: ">=18" },
      optionalDependencies,
    }),
  );

  process.stdout.write(`${out}: @portable-markdown/cli ${version} and ${platforms.length} platform packages\n`);
}

main();
