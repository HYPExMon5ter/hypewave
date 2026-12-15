// The public Worker is write-only. Read the aggregate views from the D1
// dashboard, or through Wrangler with your own Cloudflare login.
const reply = (status) =>
  new Response(null, {
    status,
    headers: { "Access-Control-Allow-Origin": "*", "Cache-Control": "no-store" },
  })
const platforms = new Set(["windows", "macos", "linux", "other"])

export default {
  async fetch(request, env) {
    if (new URL(request.url).pathname !== "/v1/ping") return reply(404)
    if (request.method !== "POST") return reply(405)
    // A plain string POST avoids a second CORS preflight per check-in.
    if (!/^text\/plain(?:;|$)/i.test(request.headers.get("Content-Type") ?? "")) return reply(415)
    const length = Number(request.headers.get("Content-Length"))
    if (!Number.isInteger(length) || length < 1 || length > 160) return reply(413)
    let data
    try {
      data = await request.json()
    } catch {
      return reply(400)
    }
    if (
      !data ||
      Object.keys(data).length !== 3 ||
      typeof data.id !== "string" ||
      !/^[0-9a-f]{32}$/.test(data.id) ||
      typeof data.version !== "string" ||
      !/^\d{1,5}\.\d{1,5}\.\d{1,5}$/.test(data.version) ||
      !platforms.has(data.os)
    )
      return reply(400)
    const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(data.id))
    const key = Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("")
    try {
      await env.DB.prepare(
        `INSERT INTO installs (key_hash, os, version, last_seen)
        VALUES (?, ?, ?, unixepoch())
        ON CONFLICT(key_hash) DO UPDATE SET
          last_seen=excluded.last_seen, os=excluded.os, version=excluded.version
        WHERE excluded.last_seen-installs.last_seen >= 60`
      )
        .bind(key, data.os, data.version)
        .run()
      return reply(204)
    } catch {
      return reply(503)
    }
  },
  async scheduled(_event, env) {
    await env.DB.prepare("DELETE FROM installs WHERE last_seen < unixepoch() - 2592000").run()
  },
}
