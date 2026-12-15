import { isTauri } from "@tauri-apps/api/core"
import { preferenceKey, readChoice, startCounts, storeChoice } from "./analytics"
import { version } from "../package.json"

class Usage {
  readonly origin: string = import.meta.env.VITE_HYPEWAVE_USAGE_ORIGIN ?? ""
  choice = $state(readChoice())
  error = $state("")
  #stop: (() => void) | undefined
  #refresh() {
    this.#stop?.()
    this.#stop = undefined
    if (this.origin && this.choice === "on" && isTauri()) {
      this.#stop = startCounts(this.origin, version, navigator.platform)
    }
  }
  select(enabled: boolean) {
    this.error = ""
    this.#stop?.()
    this.#stop = undefined
    this.choice = enabled ? "on" : "off"
    try {
      storeChoice(enabled)
      this.#refresh()
    } catch {
      this.choice = "off"
      this.error = "Could not save this preference. Usage reporting is off for this session."
    }
  }
  mount() {
    this.#refresh()
    const sync = (event: StorageEvent) => {
      if (!event.key || event.key === preferenceKey) {
        this.choice = readChoice()
        this.#refresh()
      }
    }
    window.addEventListener("storage", sync)
    return () => {
      window.removeEventListener("storage", sync)
      this.#stop?.()
      this.#stop = undefined
    }
  }
}
export const usage = new Usage()
