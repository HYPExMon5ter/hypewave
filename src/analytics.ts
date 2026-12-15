// Kept outside the mixer profile and every export. A missing collector or a
// missing preference must never generate an outbound request.
export const preferenceKey = "hypewave.usage.v1"
const installKey = "hypewave.usage.install.v1"
export const intervalMs = 15 * 60_000
export type Choice = "on" | "off" | null

export function readChoice(): Choice {
  try {
    const value = localStorage.getItem(preferenceKey)
    return value === "on" || value === "off" ? value : null
  } catch {
    return null
  }
}

export function storeChoice(enabled: boolean) {
  if (!enabled) localStorage.removeItem(installKey)
  localStorage.setItem(preferenceKey, enabled ? "on" : "off")
}

function identifier() {
  const old = localStorage.getItem(installKey)
  if (old && /^[a-f0-9]{32}$/.test(old)) return old
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  const id = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("")
  localStorage.setItem(installKey, id)
  return id
}

export function startCounts(origin: string, version: string, platform: string) {
  // Only an HTTPS origin chosen at build time. Imported settings can never
  // direct these requests or carry the random installation key.
  if (!origin || !/^https:\/\/[a-z0-9.-]+$/.test(origin) || readChoice() !== "on") return
  const os = /^win/i.test(platform)
    ? "windows"
    : /^mac/i.test(platform)
      ? "macos"
      : /^linux/i.test(platform)
        ? "linux"
        : "other"
  let pending: AbortController | undefined
  let closed = false
  const send = async () => {
    if (closed || pending || readChoice() !== "on") return
    const controller = new AbortController()
    pending = controller
    const timer = setTimeout(() => controller.abort(), 5000)
    try {
      await fetch(origin + "/v1/ping", {
        method: "POST",
        credentials: "omit",
        redirect: "error",
        referrerPolicy: "no-referrer",
        signal: controller.signal,
        body: JSON.stringify({ id: identifier(), os, version }),
      })
    } catch {
      /* No queue, retries or failure popups. Audio always takes priority. */
    } finally {
      clearTimeout(timer)
      pending = undefined
    }
  }
  void send()
  const period = setInterval(send, intervalMs)
  return () => {
    closed = true
    clearInterval(period)
    pending?.abort()
  }
}
