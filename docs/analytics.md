# Usage counts and privacy

**The standard build works offline.** It has no collector address and sends no usage requests. It does not require a server, a subscription or an account. Administrators can retrieve public release download totals separately. Estimating how many installations are currently open requires check-ins to a shared service.

**Settings → Updates** controls a separate background check for stable [GitHub releases](UPDATES.md). This is on by default. GitHub receives ordinary HTTPS request information, including the app version and IP address. The update request carries no analytics ID, audio, device names or workspace. Disable automatic checks to use only **Check now**. Download totals include updates and standalone Linux binaries.

The optional **Download and install USBip** action contacts GitHub for the Windows installer. Windows can also contact certificate services to validate the signature. This action is separate from analytics and never includes mixer settings or audio. Checking for the client at launch is local.

## What can be counted

| Question | Measurement | What it means |
| --- | --- | --- |
| How often were release files downloaded? | `npm run downloads` | Sum of [GitHub release asset download counts](https://docs.github.com/en/rest/releases/assets) for recognized package extensions. Repeat downloads and updates count. Local copies, source checkouts and shared files are absent. |
| How many copies are open now? | `running_20m` | Unique reporting installs seen within 20 minutes. Closing the app takes up to 20 minutes to show up. |
| How many installations returned recently? | `active_24h`, `active_7d`, `active_30d` | Unique reporting installs within each rolling window, including new installations. |
| What should we support? | `usage_by_release` | Most recent version and OS family for each reporting installation active within 30 days, grouped into counts. |

These estimates count installations. One person can have multiple computers. Clearing app storage or opting out and back in creates a new ID. Offline use, sleep, suspended timers and disabled reporting reduce the totals. The collector accepts public check-ins, so fabricated requests can inflate counts. Use this for planning, never as a verified audience size or billing measure.

## User controls and data flow

- In **Settings → General**, turn **Share basic usage counts** off at any time. The switch is preselected on. A build with a collector shows a first-use notice. Reporting waits for a saved choice. Skipping setup or ignoring the notice does not consent.
- Saving **off** stops future check-ins and clears the local random ID. A request already in flight can finish. Already received data expires on the server. A previously saved setting applies to later versions with the same local profile.
- With reporting enabled and an endpoint configured, HYPEWave checks in at startup and every 15 minutes. A failed request times out after five seconds. The app has no retry queue or offline activity log.
- The request body contains exactly a random 32-character installation ID, OS family and app version. No audio, usage duration, device names, app list, filenames, plugins, routing, account or hardware identifiers are included. The transport provider can see network metadata such as the IP address and user agent. The persistent identifier makes these records pseudonymous.
- The Worker hashes the ID with SHA-256 and stores the hash, latest OS, latest version and last-seen time in one row. Updates inside a minute are coalesced. Queries exclude rows older than 30 days. A daily cleanup deletes them, normally within the following 24 hours. Check that scheduled cleanup succeeds. Provider backup and network log retention are separate.
- The public endpoint takes writes only. Read the totals from the private database dashboard or an authenticated administrative CLI. No keys ship with the desktop client. Analytics and local agent permissions stay outside all mixer and soundboard exports.

## Start with download totals

Run from a source checkout after publishing release assets. The command uses the project's repository by default. Supply a public fork as an argument if needed. The desktop app never runs this command.

```sh
npm run downloads
npm run downloads -- owner/repository
```

An unavailable or private repository produces an error. An empty public release list produces zero. No live project download figure is implied by the test fixtures.

## Optional free-tier collector

The repository contains the [Worker](../analytics/worker.mjs), [schema and views](../analytics/migrations/0001_usage.sql) and [configuration template](../analytics/wrangler.example.json). Nothing here is deployed by a normal build. A maintainer who wants activity estimates must provision an endpoint and distribute a reporting-enabled build. Review the privacy notice, opt-out behavior, local requirements and provider terms before release.

At the time of this review, the [Workers Free plan](https://developers.cloudflare.com/workers/platform/pricing/) lists 100,000 requests a day. [D1 Free](https://developers.cloudflare.com/d1/platform/pricing/) lists 100,000 rows written and five million rows read a day, with 5 GB total storage. One continuously open copy sends around 96 scheduled check-ins per day. At 700 such copies, budget around 67,200 daily requests plus launches, restarts and other traffic. Row usage also depends on database work and cleanup. This is a capacity estimate. Stay on the free plan, check actual limits and monitor usage. When counts fail the mixer continues working.

### Maintainer runbook

1. Use a free account you control. From the source root, enter `analytics` and copy `wrangler.example.json` to `wrangler.json`. The latter is ignored by Git.
2. Sign in, create the database and put its returned UUID into the existing `DB` binding in `wrangler.json`. Keep one binding. The template already defines the database name, migration path and daily schedule.
3. Apply the migration to that database, deploy, and check the assigned HTTPS origin. These commands create cloud resources. See the [D1 setup guide](https://developers.cloudflare.com/d1/get-started/) and [D1 CLI reference](https://developers.cloudflare.com/d1/cli-commands/) for current options.

```sh
cd analytics
npx wrangler@4 login
npx wrangler@4 d1 create hypewave-usage
# Set database_id in wrangler.json before proceeding.
npx wrangler@4 d1 migrations apply hypewave-usage --remote
npx wrangler@4 deploy
npx wrangler@4 d1 execute hypewave-usage --remote --command "SELECT * FROM usage_summary"
npx wrangler@4 d1 execute hypewave-usage --remote --command "SELECT * FROM usage_by_release"
```

4. From the repository root, build with the actual Worker origin. Supply HTTPS with no path or trailing slash. [The build script](../scripts/build-reporting.mjs) passes the validated origin to the native build as `HYPEWAVE_USAGE_ORIGIN`. Only the native app reports. The optional WebView client's security policy blocks outside connections. The client rejects redirects. Do not include a key.

```sh
npm run build:reporting -- https://hypewave-usage.example.workers.dev
```

5. On a disposable profile, confirm no request before a choice, then accept, verify one row, restart and confirm deduplication. Disable sharing and check that further requests stop. Verify cleanup and review provider logging before public distribution. To distribute a fully offline build again, run the ordinary build without an endpoint.

### Local verification

The Rust suite checks the GPUI payload and origin rules. `npm run test:usage` uses Node 24, a local SQLite database, simulated client storage, a Worker binding adapter and synthetic release pages. It checks the calculation windows, cleanup, accepted payload, opt-out behavior and pagination. A real Cloudflare deployment, rate limits and live GitHub counts require separate verification.
