# Releasing

A release publishes, all with the version in `Cargo.toml`:

| Where | What |
|:--|:--|
| crates.io | `pmd-parser`, `pmd-font`, `pmd-style`, `pmd-layout`, `pmd-compile`, and `portable-markdown`, the `pmd` command. `pmd-web` is not published. |
| npm | `@portable-markdown/cli`, which runs `pmd`, and `@portable-markdown/cli-<os>-<cpu>`, a package with the binary for each of `darwin`, `linux` and `win32` on `arm64` and `x64`. |
| GitHub | A release with the binaries as archives, and their `SHA256SUMS`. |

`.github/workflows/release.yml` does all of it when a tag `v<version>` is pushed. It runs `just check` first, builds `pmd` for each platform, and stops if the tag is not the version in `Cargo.toml`.

## A release

1. Set the new version in `Cargo.toml`: `version` in `[workspace.package]`, and the `=<version>` of each crate in `[workspace.dependencies]`.
2. Run `cargo check` to update `Cargo.lock`, then `just check` and `just package`, which packages and builds each crate as crates.io would get it.
3. Commit, tag and push:

   ```
   git commit -am "Release 0.2.0"
   git tag v0.2.0
   git push origin main v0.2.0
   ```

4. The jobs that publish run in the GitHub environment `release`. Give that environment required reviewers in the repository's settings and a release waits for one of them before it publishes.

A job that failed can be run again. The npm job skips a package whose version is published already. `cargo publish` stops at a crate whose version is there already, so if only some crates were published, publish the rest by hand with `cargo publish -p <crate>`, in the order of the table above.

## The first release

crates.io and npm publish with trusted publishing, a short-lived token that each registry gives this workflow, with no secret kept in the repository. But a registry knows a workflow as a trusted publisher of a package only once the package exists, so the first release, which creates them, needs tokens.

1. **npm:** create the organisation `portable-markdown` at <https://www.npmjs.com/org/create>, so that the packages can be under `@portable-markdown`. Make a granular access token that can read and write the packages of that organisation, and add it to the repository's secrets as `NPM_TOKEN`.
2. **crates.io:** make an API token with the scopes `publish-new` and `publish-update` at <https://crates.io/settings/tokens>, and add it to the repository's secrets as `CARGO_REGISTRY_TOKEN`.
3. Push the tag `v0.1.0`, as above.
4. Once it has published, set this workflow as a trusted publisher of each package:
   - On crates.io, in the settings of each of the six crates, under Trusted Publishing: the owner `portable-markdown`, the repository `pmd-rs`, the workflow `release.yml`, the environment `release`.
   - On npm, in the settings of each of the seven packages, under Trusted Publisher: GitHub Actions, the same owner, repository, workflow and environment.
5. Delete the secrets `CARGO_REGISTRY_TOKEN` and `NPM_TOKEN`, and revoke the tokens. From then on the workflow publishes with trusted publishing.

A package for a new platform, added to `npm/build.mjs` and the workflow later, is created the same way: with `NPM_TOKEN` for one release, then a trusted publisher.
