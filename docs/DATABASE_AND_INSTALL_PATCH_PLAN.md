# Database and Install Patch Plan

Date: 2026-05-28

## Decision

llm-manager auto-installs an embedded PostgreSQL instance that requires **no admin rights**.
Docker is not used. The installer downloads the official PostgreSQL Windows binaries ZIP,
extracts them to the app's data directory, and runs `initdb` / `pg_ctl` to manage the
server. On macOS and Linux, system PostgreSQL is detected and used directly.

## Detection Order (database::detect)

1. Port 5432 accepting connections → `LocalPostgresReachable` — use configured URL.
2. Embedded binaries present (`data_dir/pgsql/bin/pg_ctl`) but port closed → `EmbeddedNotRunning` — start with `pg_ctl`.
3. System PostgreSQL installed (psql/postgres/pg_isready in PATH or in Program Files) but not listening → `LocalPostgresInstalledNotRunning` — prompt user to start it.
4. Nothing found → `Missing` — auto-download and install embedded PostgreSQL.

## Embedded Install Flow (Windows, Detection::Missing)

1. Download `postgresql-16.x-windows-x64-binaries.zip` (~350 MB) from enterprisedb.com.
2. Extract to `data_dir/pgsql/` using the `zip` crate.
3. `initdb -D data_dir/pgdata -U postgres -E UTF8 --no-locale --auth=trust`
4. `pg_ctl -D data_dir/pgdata start -l data_dir/pgdata/pg.log -o "-p 5432" -w`
5. Wait up to 15 s for port 5432 to open.
6. `CREATE USER litellm WITH PASSWORD 'litellm';`
7. `CREATE DATABASE litellm OWNER litellm;`
8. Save `DATABASE_URL = postgresql://litellm:litellm@127.0.0.1:5432/litellm` to config.
9. Restart LiteLLM if it was already running.

## Restart Flow (Detection::EmbeddedNotRunning)

1. `pg_ctl -D data_dir/pgdata start -l data_dir/pgdata/pg.log -w`
2. Wait for port 5432.
3. Save/confirm DATABASE_URL → restart LiteLLM if running.

## LiteLLM Schema

`process::ensure_database_ready` calls `prisma db push` when DATABASE_URL is set.
This is idempotent and runs on every LiteLLM start, so no separate schema step is needed
in the setup flow — the schema is applied the first time LiteLLM starts with a valid URL.

## Paths

| Purpose                | Path                               |
|------------------------|------------------------------------|
| PostgreSQL binaries    | `data_dir/pgsql/`                  |
| PostgreSQL data cluster| `data_dir/pgdata/`                 |
| PostgreSQL log         | `data_dir/pgdata/pg.log`           |
| Temporary ZIP download | `data_dir/pgsql-binaries.zip`      |

## Connection URL

```
postgresql://litellm:litellm@127.0.0.1:5432/litellm
```

## Security

- The embedded PostgreSQL is initialized with `--auth=trust` for local connections
  (127.0.0.1 only). It does not listen on external interfaces by default.
- The database user and password in the URL are set for LiteLLM/Prisma compatibility;
  PostgreSQL ignores the password for trust-authenticated connections.
- The data directory is inside the user's AppData folder, not a system directory.
- No admin privileges are required at any point.

## UI

### Settings → Server → PostgreSQL

- **"Set up PostgreSQL"** button: runs the full detect → install/start flow.
  Progress streams to the console. On success, saves DATABASE_URL and restarts LiteLLM.
- **"Open Download Page"** button: fallback — opens the official PostgreSQL Windows
  download page for users who want to install PostgreSQL themselves.
- `DATABASE_URL` text field: manual override for non-embedded installs.

### Status labels (PgSetupState)

| State                          | Label                                              |
|--------------------------------|----------------------------------------------------|
| `Idle`                         | (nothing shown)                                    |
| `Working(msg)`                 | Spinner + msg                                      |
| `PostgresFound`                | ✓ PostgreSQL found — enter connection URL below    |
| `Ready(msg)`                   | ✓ msg (green)                                      |
| `Failed(err)`                  | ✗ err (red)                                        |

## Acceptance Criteria

- Clicking "Set up PostgreSQL" on a machine with no PostgreSQL downloads, installs, and
  starts a working embedded instance without prompting for admin rights.
- DATABASE_URL is saved to config automatically; LiteLLM is restarted if running.
- LiteLLM Admin UI login works after setup.
- On second run, `detect` finds the embedded server running → skips download.
- On a machine where the embedded server exists but is stopped → starts it, no re-download.
- System PostgreSQL (native install) is detected and used if found on port 5432.
- Logs do not print full database URLs or passwords.
