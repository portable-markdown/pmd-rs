#!/usr/bin/env node
// Runs the pmd binary of this platform, which npm installed as one of the
// optional dependencies of @portable-markdown/cli, with the arguments given.
"use strict";

const { spawnSync } = require("node:child_process");
const path = require("node:path");

const { platform, arch } = process;
const exe = platform === "win32" ? "pmd.exe" : "pmd";
const pkg = `@portable-markdown/cli-${platform}-${arch}`;

function binary() {
  if (process.env.PMD_BINARY) return process.env.PMD_BINARY;
  try {
    return path.join(path.dirname(require.resolve(`${pkg}/package.json`)), exe);
  } catch {
    process.stderr.write(
      `pmd: there is no build of pmd for ${platform}-${arch} in node_modules (${pkg}).\n` +
        "If your platform is one that pmd is built for, install again without\n" +
        "--no-optional or --omit=optional. Otherwise, build it with Rust:\n" +
        "  cargo install portable-markdown\n" +
        "and set PMD_BINARY to the path of that pmd to run it through npm.\n",
    );
    process.exit(1);
  }
}

const run = spawnSync(binary(), process.argv.slice(2), { stdio: "inherit" });
if (run.error) {
  process.stderr.write(`pmd: ${run.error.message}\n`);
  process.exit(1);
}
if (run.signal) process.kill(process.pid, run.signal);
process.exit(run.status ?? 1);
