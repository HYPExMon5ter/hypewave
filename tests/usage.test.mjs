import { test } from "node:test"
import assert from "node:assert/strict"
import { DatabaseSync } from "node:sqlite"
import { readFileSync } from "node:fs"
import worker from "../analytics/worker.mjs"
import { releaseDownloads } from "../analytics/downloads.mjs"
import { storeChoice, readChoice, startCounts } from "../src/analytics.ts"

function fixture() {
  const db = new DatabaseSync(":memory:")
  db.exec(readFileSync("analytics/migrations/0001_usage.sql", "utf8"))
  const env = {
    DB: {
      prepare(sql) {
        const s = db.prepare(sql)
        return {
          bind(...args) {
            return { run: () => s.run(...args) }
          },
          run: () => s.run(),
        }
      },
    },
  }
  const post = (payload) => {
    const body = JSON.stringify(payload)
    return worker.fetch(
      new Request("https://counts.example/v1/ping", {
        method: "POST",
        headers: { "content-length": String(Buffer.byteLength(body)) },
        body,
      }),
      env
    )
  }
  return { db, env, post }
}
const data = { id: "a".repeat(32), os: "windows", version: "0.1.0" }
test("one installation, no event log, rolling activity and cleanup", async () => {
  const { db, env, post } = fixture()
  for (const payload of [data, data, { ...data, id: "b".repeat(32) }, { ...data, id: "c".repeat(32) }]) {
    assert.equal((await post(payload)).status, 204)
  }
  const totals = () => db.prepare("SELECT * FROM usage_summary").get()
  assert.equal(totals().running_20m, 3)
  const [a, b, c] = db.prepare("SELECT key_hash FROM installs").all()
  assert.notEqual(a.key_hash, data.id)
  const setAge = db.prepare("UPDATE installs SET last_seen=unixepoch()-? WHERE key_hash=?")
  setAge.run(1201, a.key_hash)
  setAge.run(2 * 86400, b.key_hash)
  setAge.run(31 * 86400, c.key_hash)
  assert.deepEqual({ ...totals() }, { running_20m: 0, active_24h: 1, active_7d: 2, active_30d: 2 })
  await worker.scheduled({}, env)
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM installs").get().n, 2)
  assert.equal(db.prepare("SELECT * FROM usage_by_release").get().active_30d, 2)
  db.close()
})
test("collector rejects extra fields and does not expose dashboard data", async () => {
  const { db, post, env } = fixture()
  for (const payload of [
    { ...data, audio: "forbidden" },
    { ...data, id: "test" },
    { ...data, os: "username" },
    { ...data, version: "john" },
    null,
  ]) {
    assert.equal((await post(payload)).status, 400)
  }
  assert.equal((await post({ ...data, extra: "X".repeat(250) })).status, 413)
  assert.equal((await worker.fetch(new Request("https://counts.example/v1/ping"), env)).status, 405)
  assert.equal((await worker.fetch(new Request("https://counts.example/metrics"), env)).status, 404)
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM installs").get().n, 0)
  db.close()
  assert.equal((await post(data)).status, 503)
})
test("no collector or unconfirmed preference stays local. Opt-out aborts and deletes the ID", async (t) => {
  const values = new Map()
  const origin = "https://counts.example"
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: {
      getItem: (k) => values.get(k) ?? null,
      setItem: (k, v) => values.set(k, v),
      removeItem: (k) => values.delete(k),
    },
  })
  const requests = []
  t.mock.method(globalThis, "fetch", async (url, options) => {
    requests.push({ url, options })
    return new Response(null, { status: 204 })
  })
  t.after(() => {
    delete globalThis.localStorage
  })
  assert.equal(readChoice(), null)
  assert.equal(startCounts(origin, data.version, "Win32"), undefined)
  storeChoice(true)
  assert.equal(startCounts("", data.version, "Win32"), undefined)
  assert.equal(startCounts("http://insecure.example", data.version, "Win32"), undefined)
  assert.equal(requests.length, 0)
  const stop = startCounts(origin, data.version, "Win32")
  const payload = JSON.parse(requests[0].options.body)
  assert.deepEqual(Object.keys(payload).sort(), ["id", "os", "version"])
  assert.equal(payload.os, "windows")
  assert.equal(requests[0].options.credentials, "omit")
  assert.equal(requests[0].options.redirect, "error")
  stop()
  assert.equal(requests[0].options.signal.aborted, true)
  startCounts(origin, data.version, "Win32")()
  assert.equal(JSON.parse(requests[1].options.body).id, payload.id)
  storeChoice(false)
  assert.equal(readChoice(), "off")
  assert.equal(startCounts(origin, data.version, "Win32"), undefined)
  assert.equal(requests.length, 2)
  assert.equal(Array.from(values.values()).includes(payload.id), false)
  storeChoice(true)
  startCounts(origin, data.version, "Win32")()
  assert.notEqual(JSON.parse(requests[2].options.body).id, payload.id)
})
test("release counts paginate and ignore drafts, checksums and signatures", async () => {
  const requests = []
  const release = {
    tag_name: "v1",
    assets: [
      { name: "Win.zip", state: "uploaded", download_count: 3 },
      { name: "HYPEWave-linux-x86_64", state: "uploaded", download_count: 2 },
      { name: "HYPEWave-linux-x86_64.sha256", state: "uploaded", download_count: 8 },
      { name: "Win.zip.sig", state: "uploaded", download_count: 10 },
    ],
  }
  const report = await releaseDownloads("example/app", async (url) => {
    requests.push(url)
    return Response.json(
      requests.length === 1 ? [release, ...Array(99).fill({ ...release, draft: true })] : [release]
    )
  })
  assert.equal(requests.length, 2)
  assert.equal(report.total, 10)
  await assert.rejects(
    releaseDownloads("example/app", async () => new Response(null, { status: 403 })),
    /unavailable/
  )
})
