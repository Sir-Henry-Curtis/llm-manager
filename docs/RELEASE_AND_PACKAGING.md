# Release and Packaging

## Reader and Goal

This doc is for maintainers cutting releases or changing packaging. After reading it, you should be able to prepare a versioned release, understand which artifacts should be produced, and know what to verify before publishing.

## Versioning Policy

The project follows Semantic Versioning.

Before 1.0, minor versions may contain breaking changes, but releases should still call them out clearly.

Use:

- major for breaking CLI or config changes after 1.0;
- minor for new features and compatible config additions;
- patch for bug fixes with no interface change.

The package version, release tag, README, and roadmap should agree.

## Release Trigger

Release automation runs on tags matching `v*`.

The release workflow:

1. Builds release binaries on Linux, macOS, and Windows.
2. Runs tests as part of the build matrix.
3. Builds Linux `.deb`.
4. Builds Linux `.rpm`.
5. Publishes artifacts to a GitHub Release.

Generated GitHub release notes are currently used.

## Expected Artifacts

Each tagged release should produce:

| Platform | Artifact |
| --- | --- |
| Linux x86_64 | raw binary |
| Linux Debian/Ubuntu | `.deb` package |
| Linux RPM-based distributions | `.rpm` package |
| macOS Apple Silicon | raw binary |
| Windows x86_64 | `.exe` binary |

The repository also contains WiX packaging metadata for Windows MSI builds. If MSI artifacts are added to automation, update this doc and README at the same time.

## Pre-Release Checklist

Before tagging:

1. Confirm the working tree contains only intended changes.
2. Run tests.
3. Run clippy with warnings denied.
4. Build a release binary locally if the change touches packaging, setup, or platform code.
5. Confirm README feature claims match the release.
6. Confirm roadmap current-state text matches the version.
7. Confirm config or CLI breaking changes are documented.
8. Confirm generated docs or examples do not expose secrets.

## Local Build Commands

Common local commands:

```sh
cargo test
cargo clippy -- -D warnings
cargo build --release
```

Linux package commands:

```sh
cargo install cargo-deb
cargo deb

cargo install cargo-generate-rpm
cargo generate-rpm
```

Windows MSI command, when the WiX toolchain is available:

```sh
cargo wix
```

macOS app bundling, when the bundle toolchain and assets are available:

```sh
cargo bundle --release
```

## Linux Packaging

The Debian package metadata declares runtime dependencies for the dynamically linked GUI binary and installs:

- the release binary;
- the desktop entry;
- README documentation.

The RPM metadata installs the same core assets and declares base runtime requirements.

If a new runtime dependency is introduced by the GUI stack, TLS stack, or system integration, update both package metadata blocks.

## macOS Packaging

The automated release currently publishes a raw macOS binary. Bundle metadata exists for app packaging, but signing and notarization require Apple Developer credentials.

If signed macOS distribution is added later, document:

- certificate requirements;
- notarization steps;
- whether the raw binary remains published;
- how users verify the artifact.

## Windows Packaging

The automated release currently publishes a raw Windows executable. WiX metadata exists for an MSI installer that installs the binary, updates PATH, and creates shortcuts.

If MSI publishing is automated, verify:

- PATH modifications are correct;
- upgrade behavior works;
- uninstall removes only files owned by the installer;
- Start Menu entries use the expected display name.

## Signing Status

Artifacts are currently unsigned unless a platform-specific release process adds signing outside the standard workflow.

Do not claim signed releases in README or release notes unless the workflow actually signs them.

## Post-Release Verification

After the GitHub Release is published:

1. Check that all expected artifacts are attached.
2. Download at least one artifact and confirm it runs `--version`.
3. Confirm generated release notes look sane.
4. Confirm README installation instructions match artifact names.
5. Confirm the tag points at the intended commit.

## Packaging Change Checklist

When changing packaging:

1. Update package metadata.
2. Update CI or release workflow if automation changes.
3. Update README install instructions if artifact names or formats change.
4. Update this doc if the release process changes.
5. Test on the target platform when possible.
