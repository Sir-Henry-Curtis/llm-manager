# Release Checklist

Step-by-step guide for tagging and publishing a new llm-manager release.

## Prerequisites

- Write access to the `jlbrian7/llm-manager` GitHub repository.
- `git` and `cargo` installed locally.
- CI is green on `master` before you start.

---

## Steps

### 1. Verify CI is green

```
gh run list --branch master --limit 5
```

All test and build jobs must be passing.

### 2. Bump the version

Edit `Cargo.toml`:

```toml
version = "X.Y.Z"   # MAJOR.MINOR.PATCH
```

Then update the lock file:

```
cargo check
```

### 3. Update ROADMAP.md

- Mark the completed milestone tasks as ✅.
- Add the new version to **Completed milestones** at the top.
- Update the **Summary Timeline** row to ✅.

### 4. Commit the version bump

```
git add Cargo.toml Cargo.lock ROADMAP.md
git commit -m "docs: bump version to vX.Y.Z"
```

### 5. Tag the release

```
git tag -a vX.Y.Z -m "Release vX.Y.Z"
git push origin master
git push origin vX.Y.Z
```

### 6. Watch the release workflow

```
gh run watch
```

The `release.yml` workflow triggers on the `vX.Y.Z` tag push and:

1. Builds release binaries on `ubuntu-latest`, `macos-latest`, `windows-latest`.
2. Builds `.deb` and `.rpm` packages.
3. Renames binaries to their platform-specific asset names.
4. Generates `SHA256SUMS` from all three binaries.
5. Creates a GitHub Release with `generate_release_notes: true` and attaches all artifacts.

### 7. Verify the release artifacts

```
gh release view vX.Y.Z
```

Confirm these assets are present:

| Asset | Description |
|-------|-------------|
| `llm-manager-linux-x86_64` | Linux x86_64 binary |
| `llm-manager-macos-arm64` | macOS Apple Silicon binary |
| `llm-manager-windows-x86_64.exe` | Windows x86_64 binary |
| `SHA256SUMS` | SHA-256 checksums for the three binaries |
| `llm-manager-linux.deb` | Debian/Ubuntu package |
| `llm-manager-linux.rpm` | Fedora/RHEL package |

### 8. Smoke-test the binary

Download the binary for your platform and verify it starts:

```
# Linux / macOS
chmod +x llm-manager-linux-x86_64
./llm-manager-linux-x86_64 --version
```

### 9. Announce (optional)

Post release notes or a changelog summary to the relevant channels.

---

## Versioning policy

`MAJOR.MINOR.PATCH`

| Bump | When |
|------|------|
| `MAJOR` | Breaking change to the CLI interface or `config.toml` format that requires user action on upgrade |
| `MINOR` | New feature, new milestone completed |
| `PATCH` | Bug fix, documentation update, or dependency bump with no user-visible behavior change |

Pre-release tags (e.g. `v0.15.0-rc.1`) follow the same format with a hyphen suffix; the auto-updater strips the suffix when comparing versions.
