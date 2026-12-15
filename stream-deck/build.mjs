import { build } from "esbuild"
import { copyFile, readFile, writeFile } from "node:fs/promises"

const target = "app.hypewave.mixer.sdPlugin/bin"
await copyFile("../src-tauri/icons/128x128@2x.png", "app.hypewave.mixer.sdPlugin/imgs/plugin.png")
await copyFile("../src-tauri/icons/icon.png", "app.hypewave.mixer.sdPlugin/imgs/plugin@2x.png")
await build({
  entryPoints: ["src/plugin.mjs"],
  bundle: true,
  platform: "node",
  target: "node24",
  format: "esm",
  banner: {
    js: 'import { createRequire } from "node:module"; const require = createRequire(import.meta.url);',
  },
  minify: true,
  outfile: target + "/plugin.js",
})
const notices = []
for (const name of ["@elgato/streamdeck", "@elgato/utils", "@streamdeck/core", "ws"]) {
  notices.push(name + "\n\n" + (await readFile("node_modules/" + name + "/LICENSE", "utf8")))
}
await writeFile(target + "/NOTICES.txt", notices.join("\n\n"))
await writeFile(target + "/package.json", '{"type":"module"}\n')
